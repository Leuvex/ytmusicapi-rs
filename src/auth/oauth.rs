//! OAuth device authorization and token renewal.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// `get_code` starts device sign-in. `setup_oauth` adjusts polling when the server
// asks it to slow down. `access` refreshes a token before it expires.

use super::{Error, OAuthToken, Result, Session, secret};
use reqwest::{Client, header::HeaderValue};
use serde::Deserialize;
use serde_json::Value;
use std::time::Duration;
use tokio::{
    sync::Mutex,
    time::{Instant, sleep, timeout_at},
};

const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const CODE_URL: &str = "https://www.youtube.com/o/oauth2/device/code";

/// Google application credentials and the HTTP client used for authorization and refresh.
pub struct OAuthCredentials {
    client_id: String,
    client_secret: String,
    http: Client,
}

#[derive(Deserialize)]
/// A temporary code and the page where the user authorizes the device.
pub struct DeviceCode {
    /// Code to enter on Google's verification page.
    pub user_code: String,
    #[serde(alias = "verification_uri")]
    /// URL of the verification page.
    pub verification_url: String,
    device_code: String,
    expires_in: u64,
    interval: Option<u64>,
    #[serde(skip, default = "Instant::now")]
    issued: Instant,
}

impl OAuthCredentials {
    /// Configures Google device authorization. Use a client for TVs and limited-input devices.
    /// Keep the secret out of source control and call [`Self::get_code`] to start.
    pub fn new(id: &str, secret: &str) -> Result<Self> {
        Self::with_http(id, secret, Client::builder())
    }

    /// Uses a custom HTTP client builder for OAuth, for example to configure a proxy. Set
    /// [`crate::ClientOptions::http`] separately for YouTube Music requests.
    pub fn with_http(id: &str, secret: &str, builder: reqwest::ClientBuilder) -> Result<Self> {
        if id.is_empty() || secret.is_empty() {
            return Err(Error::Invalid("OAuth credentials"));
        }
        let http = builder
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(Duration::from_secs(30))
            .user_agent(crate::client::USER_AGENT)
            .build()?;
        Ok(Self {
            client_id: id.into(),
            client_secret: secret.into(),
            http,
        })
    }

    async fn request(&self, url: &str, params: &[(&str, &str)]) -> Result<Value> {
        let mut form = params.to_vec();
        form.push(("client_id", &self.client_id));
        let mut response = crate::http::execute(self.http.post(url).form(&form), false).await?;
        let status = response.status();
        // Device polling may encounter a proxy's non-JSON error page.
        if matches!(status.as_u16(), 500 | 502..=504) {
            return Err(Error::Http(status.as_u16()));
        }
        let bytes = crate::http::read_body(
            &mut response,
            1024 * 1024,
            Error::OAuth("response too large"),
        )
        .await?;
        let data: Value =
            serde_json::from_slice(&bytes).map_err(|_| Error::OAuth("invalid response"))?;
        if let Some(code) = data["error"].as_str() {
            return Err(Error::OAuth(match code {
                "authorization_pending" => "authorization_pending",
                "slow_down" => "slow_down",
                "access_denied" => "access_denied",
                "expired_token" => "expired_token",
                "invalid_client" => "invalid_client",
                "unauthorized_client" => "unauthorized_client",
                "invalid_grant" => "invalid_grant",
                _ => "authorization failed",
            }));
        }
        if !status.is_success() {
            return Err(Error::Http(status.as_u16()));
        }
        Ok(data)
    }

    /// Requests a short-lived code. Show `verification_url` and `user_code` to the user, then pass
    /// the entire [`DeviceCode`] to [`Self::setup_oauth`].
    pub async fn get_code(&self) -> Result<DeviceCode> {
        let data = self
            .request(
                CODE_URL,
                &[("scope", "https://www.googleapis.com/auth/youtube")],
            )
            .await?;
        serde_json::from_value(data).map_err(|_| Error::OAuth("invalid device code"))
    }

    /// Waits for authorization and consumes both credentials and code. Cancel the task to stop
    /// waiting. Transient network failures and HTTP 500/502–504 double the polling interval
    /// within the original deadline. Request a new code after expiration. Persist the session
    /// with [`Session::save`].
    pub async fn setup_oauth(self, code: DeviceCode) -> Result<Session> {
        let deadline = code
            .issued
            .checked_add(Duration::from_secs(code.expires_in))
            .ok_or(Error::OAuth("invalid expiry"))?;
        if deadline <= Instant::now() {
            return Err(Error::OAuth("expired_token"));
        }
        // RFC 8628 section 3.5: default to five seconds and add five on each slow_down.
        let mut interval = code.interval.unwrap_or(5).max(1);
        let poll = async {
            loop {
                sleep(Duration::from_secs(interval.min(code.expires_in))).await;
                if Instant::now() >= deadline {
                    return Err(Error::OAuth("expired_token"));
                }
                match self
                    .request(
                        TOKEN_URL,
                        &[
                            ("client_secret", &self.client_secret),
                            ("grant_type", "http://oauth.net/grant_type/device/1.0"),
                            ("code", &code.device_code),
                        ],
                    )
                    .await
                {
                    Err(Error::OAuth("authorization_pending")) => continue,
                    Err(Error::OAuth("slow_down")) => interval = interval.saturating_add(5),
                    Err(Error::Network(e))
                        if e.is_connect() || e.is_timeout() || e.is_body() || e.is_request() =>
                    {
                        interval = interval.saturating_mul(2);
                    }
                    Err(Error::Http(500 | 502..=504)) => interval = interval.saturating_mul(2),
                    result => return result,
                }
            }
        };
        let mut token = timeout_at(deadline, poll)
            .await
            .map_err(|_| Error::OAuth("expired_token"))??;
        set_expiry(&mut token)?;
        Session::oauth(token, self)
    }

    pub(super) async fn access(&self, token: &mut Value) -> Result<HeaderValue> {
        let expiry = token["expires_at"].as_i64().unwrap_or_default();
        // Allow one minute of clock skew and network latency before expiration.
        if expiry < time::OffsetDateTime::now_utc().unix_timestamp() + 60 {
            let refresh = refresh_token(token)?;
            let mut next = self
                .request(
                    TOKEN_URL,
                    &[
                        ("client_secret", &self.client_secret),
                        ("grant_type", "refresh_token"),
                        ("refresh_token", refresh),
                    ],
                )
                .await?;
            set_expiry(&mut next)?;
            let access = bearer(&next)?;
            for key in ["refresh_token", "scope", "token_type"] {
                if next.get(key).is_none()
                    && let Some(value) = token.get(key)
                {
                    next[key] = value.clone();
                }
            }
            refresh_token(&next)?;
            *token = next;
            return Ok(access);
        }
        bearer(token)
    }
}

fn set_expiry(token: &mut Value) -> Result<()> {
    let seconds = token["expires_in"]
        .as_i64()
        .filter(|n| *n > 0)
        .ok_or(Error::OAuth("invalid expiry"))?;
    token["expires_at"] = time::OffsetDateTime::now_utc()
        .unix_timestamp()
        .checked_add(seconds)
        .ok_or(Error::OAuth("invalid expiry"))?
        .into();
    Ok(())
}

fn refresh_token(token: &Value) -> Result<&str> {
    token["refresh_token"]
        .as_str()
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic()))
        .ok_or(Error::OAuth("invalid refresh token"))
}

fn bearer(token: &Value) -> Result<HeaderValue> {
    let value = token["access_token"]
        .as_str()
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic()))
        .ok_or(Error::OAuth("invalid access token"))?;
    secret(&format!("Bearer {value}"))
}

impl Session {
    /// Builds a session from `access_token`, `refresh_token` and application credentials.
    /// `expires_at` is a Unix timestamp in seconds. Without it, the client refreshes the token
    /// before the next API request.
    pub(super) fn oauth(token: Value, credentials: OAuthCredentials) -> Result<Self> {
        bearer(&token)?;
        refresh_token(&token)?;
        Ok(Self {
            headers: Default::default(),
            browser: false,
            oauth: Some((
                credentials,
                Mutex::new(OAuthToken {
                    data: token,
                    last_failure: None,
                }),
            )),
        })
    }
}
