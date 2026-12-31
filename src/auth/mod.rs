//! YouTube Music session management.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// `Session` accepts explicit browser headers or OAuth tokens and supplies request
// headers. Only an explicit save replaces the session file atomically.

mod browser;
mod oauth;

pub use browser::setup;
pub use oauth::{DeviceCode, OAuthCredentials};

use crate::{Error, Result, YTMusic};
use reqwest::header::{AUTHORIZATION, COOKIE, HeaderMap, HeaderValue, ORIGIN};
use serde_json::Value;
use std::{io::Write, path::Path};
use tokio::sync::Mutex;

/// Данные входа одного аккаунта. Для гостевого режима сессия не нужна.
pub struct Session {
    headers: HeaderMap,
    browser: bool,
    oauth: Option<(OAuthCredentials, Mutex<Value>)>,
}

fn secret(s: &str) -> Result<HeaderValue> {
    let mut value = HeaderValue::from_str(s).map_err(|_| Error::Invalid("session header"))?;
    value.set_sensitive(true);
    Ok(value)
}

impl Session {
    /// Читает сессию из файла JSON.
    ///
    /// Для браузерного входа передай `None`. Для файла OAuth передай `Some(credentials)` с
    /// данными того же приложения. Чтение файла синхронное.
    pub fn from_file(
        path: impl AsRef<Path>,
        credentials: Option<OAuthCredentials>,
    ) -> Result<Self> {
        Self::from_json(&std::fs::read_to_string(path)?, credentials)
    }

    /// Разбирает сессию из строки JSON в памяти.
    ///
    /// Для заголовков нужен объект со строковыми значениями. Если в нем есть `refresh_token`,
    /// передай данные приложения вторым аргументом.
    pub fn from_json(json: &str, credentials: Option<OAuthCredentials>) -> Result<Self> {
        let data: Value = serde_json::from_str(json).map_err(|_| Error::Invalid("session JSON"))?;
        if data.get("refresh_token").is_some() {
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

    /// Собирает сессию из `reqwest::header::HeaderMap`.
    ///
    /// Клиент оставляет только разрешенные заголовки. При `Authorization: Bearer ...` он
    /// удаляет cookie. Такой токен придется обновлять самостоятельно.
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
        let browser = !clean
            .get(AUTHORIZATION)
            .is_some_and(|v| v.as_bytes().starts_with(b"Bearer ") && v.len() > 7);
        if browser {
            browser::cookie(&clean)?;
            if clean.get("x-goog-authuser").is_none_or(|v| v.is_empty()) {
                return Err(Error::Invalid("x-goog-authuser"));
            }
            clean.remove(AUTHORIZATION);
        } else {
            clean.remove(COOKIE);
        }
        Ok(Self {
            headers: clean,
            browser,
            oauth: None,
        })
    }

    /// Записывает сессию в JSON и заменяет файл по указанному пути.
    ///
    /// На Unix новый файл получает права `0600`. Каталог должен существовать. Файл содержит
    /// секреты в открытом виде, храни его вне проекта.
    pub async fn save(&self, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref();
        let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
        if let Some((_, token)) = &self.oauth {
            serde_json::to_writer(tmp.as_file_mut(), &*token.lock().await)?;
        } else {
            let mut data = serde_json::Map::new();
            for (name, value) in &self.headers {
                data.insert(
                    name.to_string(),
                    value.to_str().map_err(|_| Error::Invalid("header"))?.into(),
                );
            }
            serde_json::to_writer(tmp.as_file_mut(), &data)?;
        }
        tmp.flush()?;
        tmp.as_file().sync_all()?;
        tmp.persist(path).map_err(|e| e.error)?;
        Ok(())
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
    /// Возвращает ссылку на текущую сессию или `None` у гостя.
    ///
    /// Наличие сессии не гарантирует, что она еще действует. Для проверки входа вызови
    /// `get_account_info`. Для записи обновленных токенов вызови `save` у сессии.
    pub fn session(&self) -> Option<&Session> {
        self.session.as_ref()
    }

    pub(crate) fn require_auth(&self) -> Result<&Session> {
        self.session().ok_or(Error::AuthenticationRequired)
    }

    pub(crate) fn browser_session(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.browser)
    }

    /// Собирает базовые заголовки запроса.
    ///
    /// Если нет ID посетителя, клиент запросит его у сайта. Заголовки могут содержать cookie
    /// или переданный вручную токен. Не выводи их в журнал.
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
            headers.insert(COOKIE, HeaderValue::from_static("SOCS=CAI"));
        }
        if !headers.contains_key("x-goog-visitor-id") {
            headers.insert("x-goog-visitor-id", secret(&self.site().await?.visitor)?);
        }
        Ok(headers)
    }

    /// Готовит заголовки с авторизацией для текущего запроса.
    ///
    /// Для браузерного входа клиент вычисляет подпись, для OAuth при необходимости обновляет
    /// токен. Не сохраняй полученные заголовки для последующих запросов.
    pub async fn headers(&self) -> Result<HeaderMap> {
        self.headers_for(crate::http::MUSIC_ORIGIN).await
    }

    pub(crate) async fn headers_for(&self, origin: &'static str) -> Result<HeaderMap> {
        let mut headers = self.base_headers_for(self.session(), origin).await?;
        if let Some(session) = &self.session {
            if session.browser {
                headers.insert(AUTHORIZATION, browser::authorization(&headers, origin)?);
            } else if let Some((credentials, token)) = &session.oauth {
                let mut token = token.lock().await;
                headers.insert(AUTHORIZATION, credentials.access(&mut token).await?);
                headers.insert(
                    "x-goog-request-time",
                    time::OffsetDateTime::now_utc().unix_timestamp().into(),
                );
            }
        }
        Ok(headers)
    }
}
