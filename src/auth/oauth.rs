//! OAuth device authorization and token renewal.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// `get_code` starts device sign-in. `setup_oauth` adjusts polling when the server
// asks it to slow down. `access` refreshes a token before it expires.

use super::{Error, Result, Session, secret};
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

/// Данные приложения Google и HTTP-клиент для входа и обновления токенов.
pub struct OAuthCredentials {
    client_id: String,
    client_secret: String,
    http: Client,
}

#[derive(Deserialize)]
/// Одноразовый код и адрес страницы, где пользователь подтверждает вход в Google.
pub struct DeviceCode {
    /// Код, который пользователь вводит на странице Google.
    pub user_code: String,
    #[serde(alias = "verification_uri")]
    /// Адрес страницы подтверждения входа.
    pub verification_url: String,
    device_code: String,
    expires_in: u64,
    interval: Option<u64>,
    #[serde(skip, default = "Instant::now")]
    issued: Instant,
}

impl OAuthCredentials {
    /// Настраивает вход по коду устройства для своего приложения Google.
    ///
    /// Возьми ID и секрет OAuth-клиента типа TVs and Limited Input devices. Не добавляй секрет
    /// в исходники. Для начала входа вызови `get_code`.
    pub fn new(id: &str, secret: &str) -> Result<Self> {
        Self::with_http(id, secret, Client::builder())
    }

    /// Создает OAuth-клиент со своими настройками `reqwest`.
    ///
    /// Передай `reqwest::ClientBuilder`, например с корпоративным прокси. Настройки действуют
    /// только для OAuth. Для запросов к YouTube Music настрой `ClientOptions::http` отдельно.
    pub fn with_http(id: &str, secret: &str, builder: reqwest::ClientBuilder) -> Result<Self> {
        if id.is_empty() || secret.is_empty() {
            return Err(Error::Invalid("OAuth credentials"));
        }
        let http = builder
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(Duration::from_secs(30))
            .user_agent(format!("{} Cobalt/Version", crate::client::USER_AGENT))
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
        let response = self.http.post(url).form(&form).send().await?;
        let status = response.status();
        let data: Value = serde_json::from_slice(&response.bytes().await?)
            .map_err(|_| Error::OAuth("invalid response"))?;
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

    /// Запрашивает одноразовый код входа.
    ///
    /// Покажи пользователю `verification_url` и `user_code`. Затем передай весь `DeviceCode` в
    /// `setup_oauth`. Код действует ограниченное время.
    pub async fn get_code(&self) -> Result<DeviceCode> {
        let data = self
            .request(
                CODE_URL,
                &[("scope", "https://www.googleapis.com/auth/youtube")],
            )
            .await?;
        serde_json::from_value(data).map_err(|_| Error::OAuth("invalid device code"))
    }

    /// Ждет подтверждения входа и возвращает сессию.
    ///
    /// Метод забирает `self` и `code`. При истечении срока запроси новый код. Чтобы прервать
    /// ожидание, отмени задачу. Сохрани полученную сессию вызовом `save`.
    pub async fn setup_oauth(self, code: DeviceCode) -> Result<Session> {
        let deadline = code
            .issued
            .checked_add(Duration::from_secs(code.expires_in))
            .ok_or(Error::OAuth("invalid expiry"))?;
        if deadline <= Instant::now() {
            return Err(Error::OAuth("expired_token"));
        }
        let mut interval = code.interval.unwrap_or(5).max(1);
        let poll = async {
            loop {
                sleep(Duration::from_secs(interval.min(code.expires_in))).await;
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
    /// Создает сессию из объекта JSON с токенами и данных OAuth-клиента.
    ///
    /// Обязательны `access_token` и `refresh_token`. Поле `expires_at` содержит время в
    /// секундах Unix. При отсутствии срока клиент запросит обновление перед обращением к API.
    pub(super) fn oauth(token: Value, credentials: OAuthCredentials) -> Result<Self> {
        bearer(&token)?;
        refresh_token(&token)?;
        Ok(Self {
            headers: Default::default(),
            browser: false,
            oauth: Some((credentials, Mutex::new(token))),
        })
    }
}
