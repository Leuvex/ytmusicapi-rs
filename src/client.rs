//! Configuration and shared state for the YouTube Music client.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// `YTMusic::with_options` validates the locale and builds the request context.
// Each client reuses its HTTP connections and caches site metadata on first use.

use crate::{Error, Result, locale};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::sync::OnceCell;

pub(crate) const USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:88.0) Gecko/20100101 Firefox/88.0";

/// Настройки одного клиента. Передай их в `YTMusic::with_options`.
pub struct ClientOptions<'a> {
    /// Язык интерфейса, например `ru`. По умолчанию `en`.
    pub language: &'a str,
    /// Код страны, например `US`. По умолчанию страну определяет сервис.
    pub region: Option<&'a str>,
    /// Таймаут одного HTTP-запроса, по умолчанию 30 секунд.
    pub timeout: Duration,
    /// Данные входа или `None` для гостя.
    pub session: Option<crate::Session>,
    /// ID профиля для действий от имени канала бренда (`onBehalfOfUser`).
    pub user: Option<&'a str>,
    /// Адрес прокси для запросов клиента.
    pub proxy: Option<&'a str>,
    /// Настройки `reqwest`. Клиент задает свой таймаут и User-Agent, запрещает редиректы и
    /// автоматические повторы.
    pub http: Option<reqwest::ClientBuilder>,
}

impl Default for ClientOptions<'_> {
    fn default() -> Self {
        Self {
            language: "en",
            region: None,
            timeout: Duration::from_secs(30),
            session: None,
            user: None,
            proxy: None,
            http: None,
        }
    }
}

/// Клиент YouTube Music. Сохраняет соединения между вызовами. Для отдельного аккаунта
/// создай свой экземпляр.
pub struct YTMusic {
    pub(crate) session: Option<crate::Session>,
    pub(crate) http: reqwest::Client,
    pub(crate) context: Value,
    pub(crate) labels: &'static locale::Labels,
    pub(crate) site: OnceCell<crate::http::Site>,
}

impl YTMusic {
    /// Создает гостевой клиент с языком `en` и таймаутом 30 секунд.
    ///
    /// Создай клиент один раз и передавай `&YTMusic` в функции. Сведения о посетителе клиент
    /// получит при первом запросе.
    pub fn new() -> Result<Self> {
        Self::with_options(ClientOptions::default())
    }

    /// Создает клиент с выбранным языком, регионом и сессией.
    ///
    /// Незаполненные поля возьми из `Default::default()`. Если код языка или региона не
    /// поддерживается, метод вернет `Error::Invalid` до первого запроса.
    pub fn with_options(options: ClientOptions<'_>) -> Result<Self> {
        let labels = locale::labels(options.language)?;
        let date = time::OffsetDateTime::now_utc()
            .date()
            .to_string()
            .replace('-', "");
        let mut client = json!({
            "clientName":"WEB_REMIX", "clientVersion":format!("1.{date}.01.00"), "hl":options.language
        });
        if let Some(region) = options.region {
            if !locale::REGIONS.contains(&region) {
                return Err(Error::Invalid("region"));
            }
            client["gl"] = region.into();
        }
        let mut builder = options.http.unwrap_or_else(reqwest::Client::builder);
        if let Some(proxy) = options.proxy {
            builder =
                builder.proxy(reqwest::Proxy::all(proxy).map_err(|_| Error::Invalid("proxy"))?);
        }
        let http = builder
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(options.timeout)
            .user_agent(USER_AGENT)
            .build()?;
        let mut user = json!({});
        if let Some(id) = options.user {
            user["onBehalfOfUser"] = id.into();
        }
        Ok(Self {
            http,
            session: options.session,
            labels,
            site: OnceCell::new(),
            context: json!({"client":client,"user":user}),
        })
    }
}
