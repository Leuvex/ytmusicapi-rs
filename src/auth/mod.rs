//! YouTube Music session management.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// `Session` accepts explicit browser headers or OAuth tokens and supplies request
// headers. Only an explicit save replaces the session file atomically.

mod browser;
mod oauth;

pub use browser::{HeaderImportError, setup};
pub use oauth::{DeviceCode, OAuthCredentials};

use crate::{Error, Result, YTMusic};
use reqwest::header::{AUTHORIZATION, COOKIE, HeaderMap, HeaderValue, ORIGIN};
use serde_json::Value;
use std::{io::Write, path::Path};
use tokio::sync::Mutex;

struct OAuthToken {
    data: Value,
    last_failure: Option<(tokio::time::Instant, &'static str)>,
}

/// Credentials for one account. Guest requests do not require a session.
pub struct Session {
    headers: HeaderMap,
    browser: bool,
    oauth: Option<(OAuthCredentials, Mutex<OAuthToken>)>,
}

fn secret(s: &str) -> Result<HeaderValue> {
    let mut value = HeaderValue::from_str(s).map_err(|_| Error::Invalid("session header"))?;
    value.set_sensitive(true);
    Ok(value)
}

impl Session {
    /// Reads a JSON file synchronously. Pass `None` for browser credentials or the original
    /// application's credentials for OAuth.
    pub fn from_file(
        path: impl AsRef<Path>,
        credentials: Option<OAuthCredentials>,
    ) -> Result<Self> {
        Self::from_json(&std::fs::read_to_string(path)?, credentials)
    }

    /// Parses an in-memory JSON object of string headers. A `refresh_token` requires the
    /// application's OAuth credentials.
    pub fn from_json(json: &str, credentials: Option<OAuthCredentials>) -> Result<Self> {
        let data: Value = serde_json::from_str(json).map_err(|_| Error::Invalid("session JSON"))?;
        if let Some(refresh) = data.get("refresh_token") {
            if !refresh.is_string() {
                return Err(Error::Invalid("refresh_token"));
            }
            return Self::oauth(
                data,
                credentials.ok_or(Error::Invalid("OAuth credentials required"))?,
            );
        }
        let mut headers = HeaderMap::new();
        for (key, value) in data.as_object().ok_or(Error::Invalid("session"))? {
            browser::insert(
                &mut headers,
                key,
                value.as_str().ok_or(Error::Invalid("header value"))?,
            )?;
        }
        Self::validated(headers)
    }

    /// Keeps only supported request headers. A supplied bearer token replaces cookies and must be
    /// refreshed by the caller.
    pub fn from_headers(headers: HeaderMap) -> Result<Self> {
        let mut clean = HeaderMap::new();
        for (key, value) in &headers {
            browser::insert(
                &mut clean,
                key.as_str(),
                value.to_str().map_err(|_| Error::Invalid("header"))?,
            )?;
        }
        Self::validated(clean)
    }

    fn validated(mut clean: HeaderMap) -> Result<Self> {
        let value = clean
            .get(AUTHORIZATION)
            .map(HeaderValue::to_str)
            .transpose()
            .map_err(|_| Error::Invalid("authorization header"))?
            .unwrap_or_default();
        let (scheme, token) = value.split_once(char::is_whitespace).unwrap_or((value, ""));
        let browser = !scheme.eq_ignore_ascii_case("Bearer");
        if browser {
            let cookies = clean.get_all(COOKIE);
            if cookies.iter().nth(1).is_some() {
                let joined = cookies
                    .iter()
                    .map(|v| v.to_str().map_err(|_| Error::Invalid("cookie")))
                    .collect::<Result<Vec<_>>>()?
                    .join("; ");
                clean.insert(COOKIE, secret(&joined)?);
            }
            browser::cookie(&clean)?;
            if clean.get("x-goog-authuser").is_none_or(|v| v.is_empty()) {
                return Err(Error::Invalid("x-goog-authuser"));
            }
            clean.remove(AUTHORIZATION);
        } else {
            let token = token.trim_start();
            if token.is_empty() || token.contains(char::is_whitespace) {
                return Err(Error::Invalid("bearer token"));
            }
            clean.insert(AUTHORIZATION, secret(&format!("Bearer {token}"))?);
            clean.remove(COOKIE);
        }
        Ok(Self {
            headers: clean,
            browser,
            oauth: None,
        })
    }

    /// Replaces the destination with a plaintext JSON session file. The parent directory must
    /// exist. The file gets mode `0600` on Unix. Store it outside the project.
    pub async fn save(&self, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref().to_owned();
        let bytes = if let Some((_, token)) = &self.oauth {
            serde_json::to_vec(&token.lock().await.data)?
        } else {
            let mut data = serde_json::Map::new();
            for (name, value) in &self.headers {
                data.insert(
                    name.to_string(),
                    value.to_str().map_err(|_| Error::Invalid("header"))?.into(),
                );
            }
            serde_json::to_vec(&data)?
        };
        tokio::task::spawn_blocking(move || {
            let dir = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
            tmp.write_all(&bytes)?;
            tmp.flush()?;
            tmp.as_file().sync_all()?;
            tmp.persist(path).map_err(|e| e.error)?;
            Ok(())
        })
        .await
        .map_err(|_| Error::Io(std::io::Error::other("session writer failed")))?
    }
}

// Some private reads return a guest response with HTTP 200 after sign-out.
pub(crate) fn check_login(data: &Value) -> Result<()> {
    let context = &data["responseContext"];
    let logged_out = context["mainAppWebResponseContext"]["loggedOut"]
        .as_bool()
        .unwrap_or_else(|| {
            crate::content::list(&context["serviceTrackingParams"])
                .iter()
                .any(|entry| {
                    entry["service"] == "GFEEDBACK"
                        && crate::content::list(&entry["params"])
                            .iter()
                            .any(|p| p["key"] == "logged_in" && p["value"] == "0")
                })
        });
    if logged_out {
        return Err(Error::SessionExpired);
    }
    Ok(())
}

impl YTMusic {
    /// Returns the current session, if any. Use [`Self::get_account_info`] to check that it still
    /// works and [`Session::save`] to persist refreshed tokens.
    pub fn session(&self) -> Option<&Session> {
        self.session.as_ref()
    }

    pub(crate) fn require_auth(&self) -> Result<&Session> {
        self.session().ok_or(Error::AuthenticationRequired)
    }

    pub(crate) fn access_kind(&self) -> crate::AccessKind {
        use crate::AccessKind::*;
        match self.session() {
            None => Guest,
            Some(s) if s.browser => Browser,
            Some(s) if s.oauth.is_some() => OAuth,
            Some(_) => ExternalBearer,
        }
    }
    pub(crate) async fn device_header(&self) -> Result<HeaderValue> {
        let (credentials, token) = self
            .require_auth()?
            .oauth
            .as_ref()
            .ok_or(Error::AuthenticationRequired)?;
        let mut guard = token.lock().await;
        if let Some((failed, reason)) = guard.last_failure
            && failed.elapsed() < std::time::Duration::from_secs(5)
        {
            return Err(Error::OAuth(reason));
        }
        let result = credentials.access(&mut guard.data).await;
        guard.last_failure = result.as_ref().err().map(|e| {
            let reason = match e {
                Error::OAuth(code) => *code,
                _ => "refresh temporarily unavailable",
            };
            (tokio::time::Instant::now(), reason)
        });
        result
    }

    pub(crate) fn browser_session(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.browser)
    }

    /// Builds base headers, fetching a visitor ID if necessary. Headers may contain cookies or a
    /// bearer token. Never log them. Missing visitor IDs are retried on the next request.
    pub async fn base_headers(&self) -> Result<HeaderMap> {
        self.base_headers_for(self.session(), crate::http::MUSIC_ORIGIN)
            .await
    }

    pub(crate) async fn base_headers_for(
        &self,
        session: Option<&Session>,
        origin: &str,
    ) -> Result<HeaderMap> {
        let mut headers = session.map(|s| s.headers.clone()).unwrap_or_default();
        headers.insert(ORIGIN, secret(origin)?);
        if !headers.contains_key(COOKIE) {
            headers.insert(COOKIE, HeaderValue::from_static(crate::http::GUEST_COOKIE));
        }
        if !headers.contains_key("x-goog-visitor-id") {
            headers.insert("x-goog-visitor-id", secret(&self.site().await?.visitor)?);
        }
        Ok(headers)
    }

    /// Builds headers for one request. Signs browser requests or refreshes OAuth credentials when
    /// needed. Do not cache these headers.
    pub async fn headers(&self) -> Result<HeaderMap> {
        self.headers_for(crate::http::MUSIC_ORIGIN).await
    }

    pub(crate) async fn headers_for(&self, origin: &'static str) -> Result<HeaderMap> {
        let mut headers = self.base_headers_for(self.session(), origin).await?;
        if let Some(session) = &self.session {
            if session.browser {
                headers.insert(AUTHORIZATION, browser::authorization(&headers, origin)?);
            } else if session.oauth.is_some() {
                headers.insert(AUTHORIZATION, self.device_header().await?);
                headers.insert(
                    "x-goog-request-time",
                    time::OffsetDateTime::now_utc().unix_timestamp().into(),
                );
            }
        }
        Ok(headers)
    }
}
