//! Browser session import and request authorization.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// `setup` reads either name-value pairs or one header per line. For each signed
// request, `authorization` derives `SAPISIDHASH` from the cookie, time, and origin.

use super::{Error, Result, Session, secret};
use reqwest::header::{COOKIE, HeaderMap, HeaderName, HeaderValue};
use sha1::{Digest, Sha1};

pub(super) fn insert(headers: &mut HeaderMap, key: &str, value: &str) -> Result<()> {
    let name = key.to_ascii_lowercase();
    if matches!(
        name.as_str(),
        "authorization"
            | "cookie"
            | "x-goog-authuser"
            | "x-goog-visitor-id"
            | "x-goog-pageid"
            | "x-youtube-client-name"
            | "x-youtube-client-version"
            | "user-agent"
            | "accept-language"
    ) {
        let name =
            HeaderName::from_bytes(name.as_bytes()).map_err(|_| Error::Invalid("header name"))?;
        headers.insert(name, secret(value.trim())?);
    }
    Ok(())
}

pub(super) fn cookie(headers: &HeaderMap) -> Result<&str> {
    headers
        .get(COOKIE)
        .and_then(|v| v.to_str().ok())
        .into_iter()
        .flat_map(|s| s.split(';'))
        .rev()
        .filter_map(|s| s.split_once('='))
        .find(|(k, _)| k.trim() == "__Secure-3PAPISID")
        .map(|(_, v)| v.trim().trim_matches('"'))
        .filter(|s| !s.is_empty())
        .ok_or(Error::Invalid("browser cookie"))
}

pub(super) fn authorization(headers: &HeaderMap, origin: &str) -> Result<HeaderValue> {
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    // The YouTube browser protocol requires SHA-1 specifically for SAPISIDHASH.
    let hash = Sha1::digest(format!("{now} {} {origin}", cookie(headers)?));
    use std::fmt::Write;
    let mut value = format!("SAPISIDHASH {now}_");
    for byte in hash {
        write!(value, "{byte:02x}").expect("writing to String");
    }
    secret(&value)
}

/// Создает браузерную сессию из текста заголовков.
///
/// Подходят строки `Имя: значение` или пары строк с именем и значением. Нужны `Cookie` с
/// `__Secure-3PAPISID` и `X-Goog-AuthUser`. Файл появится только после `save`.
pub fn setup(raw: &str) -> Result<Session> {
    let mut headers = HeaderMap::new();
    let mut pending = None;
    for line in raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with(':'))
    {
        if let Some(key) = pending.take() {
            insert(&mut headers, key, line)?;
            continue;
        }
        match line.split_once(':') {
            Some((key, value)) if !value.is_empty() => insert(&mut headers, key, value)?,
            _ => pending = Some(line.trim_end_matches(':')),
        }
    }
    Session::validated(headers)
}
