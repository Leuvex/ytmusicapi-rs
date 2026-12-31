//! Configuration and shared state for the YouTube Music client.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// `YTMusic::with_options` validates the locale and builds the request context.
// Each client reuses its HTTP connections and caches site metadata on first use.

use crate::{Error, Result, locale};
use serde_json::{Value, json};
use std::{collections::HashMap, time::Duration};
use tokio::sync::{Mutex, OnceCell};

// Fixed desktop identity for the web request flow. This is a compatibility default.
pub(crate) const USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:153.0) Gecko/20100101 Firefox/153.0";

/// Settings for one [`YTMusic`] client. Pass them to [`YTMusic::with_options`] or use
/// [`YTMusic::builder`].
pub struct ClientOptions<'a> {
    /// Interface language, such as `fr`. Defaults to `en`.
    pub language: &'a str,
    /// Two-letter country code, such as `US`. The service chooses the region by default.
    pub region: Option<&'a str>,
    /// Timeout per HTTP request. Defaults to 30 seconds.
    pub timeout: Duration,
    /// Account credentials, or `None` for public access.
    pub session: Option<crate::Session>,
    /// Brand channel ID for requests made on behalf of a user (`onBehalfOfUser`).
    pub user: Option<&'a str>,
    /// Proxy URL for client requests.
    pub proxy: Option<&'a str>,
    /// Custom HTTP settings. The client overrides the timeout and user agent and disables
    /// redirects and automatic retries.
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

impl<'a> ClientOptions<'a> {
    /// Sets the interface language.
    #[must_use]
    pub fn language(mut self, language: &'a str) -> Self {
        self.language = language;
        self
    }

    /// Overrides the country chosen by the service.
    #[must_use]
    pub fn region(mut self, region: &'a str) -> Self {
        self.region = Some(region);
        self
    }

    /// Sets the ordinary request timeout. See [`YTMusic::with_upload_timeout`] for file transfers.
    #[must_use]
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Uses this session for authenticated requests.
    #[must_use]
    pub fn session(mut self, session: crate::Session) -> Self {
        self.session = Some(session);
        self
    }

    /// Selects the brand channel from an account switcher entry.
    #[must_use]
    pub fn user(mut self, user: &'a str) -> Self {
        self.user = Some(user);
        self
    }

    /// Routes requests through this proxy URL.
    #[must_use]
    pub fn proxy(mut self, proxy: &'a str) -> Self {
        self.proxy = Some(proxy);
        self
    }

    /// Starts with custom HTTP settings. Client safety policies still apply.
    #[must_use]
    pub fn http(mut self, http: reqwest::ClientBuilder) -> Self {
        self.http = Some(http);
        self
    }

    /// Validates the settings and builds the client without sending a request.
    pub fn build(self) -> Result<YTMusic> {
        YTMusic::with_options(self)
    }
}

/// A reusable YouTube Music client. Use a separate client for each account.
pub struct YTMusic {
    pub(crate) session: Option<crate::Session>,
    pub(crate) reads: crate::reads::Reads,
    pub(crate) request_timeout: Duration,
    pub(crate) page_limit: usize,
    pub(crate) upload_timeout: Duration,
    pub(crate) playlist_edits: Mutex<HashMap<String, HashMap<String, usize>>>,
    pub(crate) http: reqwest::Client,
    pub(crate) context: Value,
    pub(crate) labels: &'static locale::Labels,
    pub(crate) site: OnceCell<crate::http::Site>,
}

impl YTMusic {
    /// Sets the deadline for sending audio or cover data and receiving the response.
    /// Defaults to 30 minutes or the ordinary timeout, whichever is longer.
    /// Slot creation, playlist edits and other requests keep their ordinary timeout.
    pub fn with_upload_timeout(mut self, timeout: Duration) -> Result<Self> {
        if timeout.is_zero() {
            return Err(Error::Invalid("upload timeout"));
        }
        self.upload_timeout = timeout;
        Ok(self)
    }

    /// Starts a fluent configuration with the same defaults as [`Self::new`].
    ///
    /// ```
    /// use ytmusicapi::YTMusic;
    /// let yt = YTMusic::builder().language("fr").region("FR").build()?;
    /// # Ok::<(), ytmusicapi::Error>(())
    /// ```
    pub fn builder<'a>() -> ClientOptions<'a> {
        ClientOptions::default()
    }

    /// Creates a guest client with English labels and a 30-second timeout. Visitor data is fetched
    /// on demand. Reuse the client across requests.
    pub fn new() -> Result<Self> {
        Self::with_options(ClientOptions::default())
    }

    /// Creates a client from explicit settings. Use `..Default::default()` for the remaining
    /// fields. Unsupported language and region codes return [`Error::Invalid`] before any request.
    pub fn with_options(options: ClientOptions<'_>) -> Result<Self> {
        let labels = locale::labels(options.language)?;
        let mut client = json!({"clientName":"WEB_REMIX","hl":options.language});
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
            request_timeout: options.timeout,
            page_limit: 1_000,
            upload_timeout: options.timeout.max(Duration::from_secs(30 * 60)),
            reads: Default::default(),
            playlist_edits: Default::default(),
            session: options.session,
            labels,
            site: OnceCell::new(),
            context: json!({"client":client,"user":user}),
        })
    }
}
