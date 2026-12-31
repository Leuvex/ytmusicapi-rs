//! Browser session import and request authorization.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// `setup` reads either name-value pairs or one header per line. For each signed
// request, `authorization` derives `SAPISIDHASH` from the cookie, time, and origin.

use super::{Error, Result, Session, secret};
use reqwest::header::{COOKIE, HeaderMap, HeaderName, HeaderValue};
use sha1::{Digest, Sha1};

fn recognized(name: &str) -> bool {
    matches!(
        name,
        "authorization"
            | "cookie"
            | "x-goog-authuser"
            | "x-goog-visitor-id"
            | "x-goog-pageid"
            | "x-youtube-client-name"
            | "x-youtube-client-version"
            | "user-agent"
            | "accept-language"
    )
}

pub(super) fn insert(headers: &mut HeaderMap, key: &str, value: &str) -> Result<()> {
    let name = key.to_ascii_lowercase();
    if recognized(&name) {
        let name =
            HeaderName::from_bytes(name.as_bytes()).map_err(|_| Error::Invalid("header name"))?;
        let value = secret(value.trim())?;
        if name == COOKIE {
            headers
                .try_append(name, value)
                .map_err(|_| Error::Invalid("too many cookies"))?;
        } else {
            headers.insert(name, value);
        }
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

/// Parses browser headers as `Name: value` lines or alternating names and values. Supply a
/// `Cookie` containing `__Secure-3PAPISID` and `X-Goog-AuthUser`. Only [`Session::save`] writes a
/// file. Split Cookie fields are joined in order.
pub fn setup(raw: &str) -> Result<Session> {
    Session::from_browser_headers(raw).map_err(|e| e.error)
}

/// Header import failure without any header values. Line numbers start at one.
#[derive(Debug)]
pub struct HeaderImportError {
    /// Missing required headers have no source line.
    pub line: Option<usize>,
    /// Underlying validation error.
    pub error: Error,
}

impl std::fmt::Display for HeaderImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(line) = self.line {
            write!(f, "line {line}: ")?;
        }
        self.error.fmt(f)
    }
}

impl std::error::Error for HeaderImportError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.error)
    }
}

impl Session {
    /// Parses the same input as [`setup`] and reports a one-based line for malformed fields.
    /// Never print the original input, even on failure.
    pub fn from_browser_headers(raw: &str) -> std::result::Result<Self, HeaderImportError> {
        let mut headers = HeaderMap::new();
        let mut lines = raw
            .lines()
            .enumerate()
            .map(|(i, l)| (i + 1, l.trim()))
            .filter(|(_, l)| !l.is_empty());
        let mut cookie_line = None;
        while let Some((line, field)) = lines.next() {
            let fail = |error| HeaderImportError {
                line: Some(line),
                error,
            };
            let pseudo = field.starts_with(':');
            let name = field.strip_prefix(':').unwrap_or(field);
            let (key, value) = name.split_once(':').unwrap_or((name, ""));
            if HeaderName::from_bytes(key.trim().as_bytes()).is_err() {
                return Err(fail(Error::Invalid("header name")));
            }
            let (position, value) = if value.is_empty() {
                let missing = || fail(Error::Invalid("missing header value"));
                let (pos, next) = lines.next().ok_or_else(missing)?;
                if next.starts_with(':')
                    || next.split_once(':').is_some_and(|(key, v)| {
                        !v.starts_with("//")
                            && HeaderName::from_bytes(key.as_bytes()).is_ok()
                            && (v.starts_with(' ') || recognized(&key.to_ascii_lowercase()))
                    })
                    || recognized(&next.to_ascii_lowercase())
                {
                    return Err(missing());
                }
                (pos, next)
            } else {
                (line, value)
            };
            if !pseudo {
                if key.trim().eq_ignore_ascii_case("cookie") {
                    cookie_line = Some(position);
                }
                insert(&mut headers, key.trim(), value).map_err(|error| HeaderImportError {
                    line: Some(position),
                    error,
                })?;
            }
        }
        Self::validated(headers).map_err(|error| HeaderImportError {
            line: if matches!(error, Error::Invalid("browser cookie")) {
                cookie_line
            } else {
                None
            },
            error,
        })
    }
}
