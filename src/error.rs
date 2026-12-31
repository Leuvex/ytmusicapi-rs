//! YouTube Music client errors and result types.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// Network errors omit request URLs. `after_write` marks uncertain outcomes so
// callers can check the remote state before repeating a change.

/// The result of a library operation.
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
/// A request, response or local setup failure. Check the remote state before retrying a write with
/// an unknown outcome.
pub enum Error {
    #[error("authentication required")]
    /// This operation requires a session.
    AuthenticationRequired,
    #[error("session expired or rejected")]
    /// The service rejected the session or reported a signed-out account.
    SessionExpired,
    #[error("OAuth: {0}")]
    /// Device authorization or token refresh failed.
    OAuth(&'static str),
    #[error("request rejected by YouTube Music")]
    /// The service explicitly rejected the request.
    Rejected,
    #[error("playlist unavailable")]
    /// The requested playlist is unavailable to this client.
    PlaylistUnavailable,
    #[error("confirmation required by YouTube Music")]
    /// The service requires user confirmation.
    ConfirmationRequired,
    #[error("write result unknown; check the remote state before retrying")]
    /// The client could not confirm a write. Check the remote state before retrying.
    UnknownOutcome,
    #[error("I/O failed: {0}")]
    /// File I/O, a read deadline, or a shared network request failed.
    Io(#[from] std::io::Error),
    #[error("invalid argument: {0}")]
    /// An argument failed validation. The message names the field or constraint.
    Invalid(&'static str),
    #[error("request failed: {0}")]
    /// Sending the request or reading its response failed. The URL is removed.
    Network(#[source] reqwest::Error),
    #[error("HTTP status {0}")]
    /// The service returned an unsuccessful HTTP status code.
    Http(u16),
    #[error("invalid JSON at line {}, column {}", .0.line(), .0.column())]
    /// The response could not be decoded as JSON.
    Json(#[from] serde_json::Error),
    #[error("unexpected response: {0}")]
    /// A required part of the response was missing or malformed.
    Format(&'static str),
    #[error("repeated continuation token")]
    /// A continuation token was returned more than once.
    PaginationLoop,
}

impl From<reqwest::Error> for Error {
    fn from(error: reqwest::Error) -> Self {
        Self::Network(error.without_url())
    }
}

impl Error {
    /// Suggests a next step without including response bodies, URLs or account data.
    /// A read can be retried after a transient failure. Check the remote state before repeating a write.
    pub fn hint(&self) -> &'static str {
        match self {
            Self::AuthenticationRequired => "Configure a session before calling this method.",
            Self::SessionExpired => "Renew the session and verify the active account.",
            Self::OAuth(_) => "Check the OAuth client and the device code or refresh token.",
            Self::Rejected => "Check the submitted values and the account's permissions.",
            Self::PlaylistUnavailable => {
                "Check the playlist ID and access from the active account."
            }
            Self::ConfirmationRequired => "Review the confirmation in YouTube Music.",
            Self::UnknownOutcome => {
                "Read the remote state before retrying. The change may already be applied."
            }
            Self::Io(e) if e.kind() == std::io::ErrorKind::TimedOut => {
                "Check the timeout, network connection and concurrent read limit."
            }
            Self::Io(e) if e.kind() == std::io::ErrorKind::NotConnected => {
                "Check the connection and HTTP client settings."
            }
            Self::Io(_) => "Check the local path and file permissions.",
            Self::Invalid(_) => "Correct the named argument before sending another request.",
            Self::Network(e) if e.is_timeout() => "Check connectivity and the request timeout.",
            Self::Network(e) if e.is_connect() => "Check DNS, proxy settings and the connection.",
            Self::Network(_) => "Check the connection and HTTP client settings.",
            Self::Http(401) => "Verify the session credentials.",
            Self::Http(403) => "Check the active profile and its access to this resource.",
            Self::Http(404) => "Check the resource ID and whether it is still available.",
            Self::Http(429) => "Reduce the request rate and wait before trying again.",
            Self::Http(500..=599) => {
                "The service may be temporarily unavailable. Retry reads later."
            }
            Self::Http(_) => "Check the HTTP status and request parameters.",
            Self::Json(_) | Self::Format(_) => {
                "Check the client version and response format. Keep private responses out of logs."
            }
            Self::PaginationLoop => {
                "Stop paging and start a new read to obtain fresh continuation tokens."
            }
        }
    }

    pub(crate) fn after_write(self) -> Self {
        match self {
            Self::Network(ref e) if !e.is_connect() && !e.is_builder() => Self::UnknownOutcome,
            Self::Json(_) | Self::Format(_) | Self::Http(500..=599) => Self::UnknownOutcome,
            other => other,
        }
    }
}
