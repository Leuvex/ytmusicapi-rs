//! Opt-in, task-scoped HTTP diagnostics. No headers, URLs, IDs from the service or body text.

use reqwest::{RequestBuilder, Response};
use std::sync::atomic::{AtomicUsize, Ordering};

tokio::task_local! {
    /// Scope a synchronous observer to a future. Spawned tasks do not inherit it.
    /// The callback must not block or panic. No observer is installed by default.
    ///
    /// Enable `diagnostics` in Cargo to receive [`HttpEvent`] values. Pass a function
    /// pointer or a non-capturing closure to `HTTP_EVENTS.scope` and await the result.
    /// This example counts retry attempts. With the default read policy the count is zero.
    ///
    /// ```no_run
    /// use std::sync::atomic::{AtomicUsize, Ordering};
    /// use ytmusicapi::{HTTP_EVENTS, HttpEvent, Result, YTMusic};
    ///
    /// static RETRIES: AtomicUsize = AtomicUsize::new(0);
    ///
    /// fn observe(event: HttpEvent) {
    ///     if let HttpEvent::Request { retry: true, .. } = event {
    ///         RETRIES.fetch_add(1, Ordering::Relaxed);
    ///     }
    /// }
    ///
    /// #[tokio::main(flavor = "current_thread")]
    /// async fn main() -> Result<()> {
    ///     let yt = YTMusic::new()?;
    ///     let result = HTTP_EVENTS.scope(observe, yt.get_home(1)).await;
    ///     println!("Retries: {}", RETRIES.load(Ordering::Relaxed));
    ///     result?;
    ///     Ok(())
    /// }
    /// ```
    pub static HTTP_EVENTS: fn(HttpEvent);
}

/// Metadata emitted by [`HTTP_EVENTS`] with the `diagnostics` feature.
///
/// Each HTTP attempt has a process-local `id`, including retries. A single
/// operation may make several requests or use a cached result. Events omit
/// headers, full URLs, request and response text, and service identifiers.
/// Byte counts exclude headers and transport overhead. Match with a wildcard
/// to allow for additional variants.
#[derive(Debug)]
#[non_exhaustive]
pub enum HttpEvent {
    /// `path` is a static route label. `bytes` is the submitted body size (declared
    /// length for a stream, zero if unknown). `retry` marks a repeated read attempt.
    Request {
        id: usize,
        method: &'static str,
        path: &'static str,
        bytes: u64,
        retry: bool,
    },
    /// Response headers arrived. A transport failure may produce no such event.
    Status { id: usize, status: u16 },
    /// Response body bytes actually read by the library, after decompression.
    Received { id: usize, bytes: u64 },
    /// A deletion could not be verified. The issue is a static label without service data.
    /// This operation-level event has no HTTP sequence number.
    UploadVerificationFailed { issue: &'static str },
    /// Allowlisted container sizes, or indicators of known error categories on HTTP 400.
    Json {
        id: usize,
        fields: Vec<(&'static str, usize)>,
    },
}

#[derive(Clone, Copy)]
struct Sequence(usize);

fn path(url: &reqwest::Url) -> &'static str {
    // Even an upload URL's path can contain credentials.
    match url.host_str() {
        Some("oauth2.googleapis.com" | "accounts.google.com") => "OAuth",
        Some("upload.youtube.com") => "/upload",
        Some("music.youtube.com" | "www.youtube.com" | "s.youtube.com") => match url.path() {
            "/" => "/",
            "/playlist" => "/playlist",
            "/api/stats/playback" => "/api/stats/playback",
            "/playlist_image_upload/playlist_custom_thumbnail" => "/playlist_image_upload",
            p if p.starts_with("/s/player/") => "/s/player/…",
            p => [
                "browse",
                "search",
                "next",
                "player",
                "music/get_queue",
                "music/get_search_suggestions",
                "navigation/resolve_url",
                "account/account_menu",
                "account/accounts_list",
                "browse/edit_playlist",
                "like/like",
                "like/removelike",
                "like/dislike",
                "music/delete_privately_owned_entity",
                "feedback",
                "playlist/create",
                "playlist/delete",
                "playlist/get_add_to_playlist",
                "subscription/subscribe",
                "subscription/unsubscribe",
            ]
            .into_iter()
            .find(|&name| p.strip_prefix("/youtubei/v1/") == Some(name))
            .unwrap_or("YouTube"),
        },
        _ => "HTTP",
    }
}

pub(crate) async fn send(builder: RequestBuilder, retry: bool) -> reqwest::Result<Response> {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    let Ok(emit) = HTTP_EVENTS.try_with(|f| *f) else {
        return builder.send().await;
    };
    let (client, req) = builder.build_split();
    let req = req?;
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let bytes = req
        .body()
        .and_then(|b| b.as_bytes())
        .map(|b| b.len() as u64)
        .or_else(|| {
            req.headers()
                .get(reqwest::header::CONTENT_LENGTH)?
                .to_str()
                .ok()?
                .parse()
                .ok()
        })
        .unwrap_or(0);
    emit(HttpEvent::Request {
        id,
        method: if req.method() == reqwest::Method::GET {
            "GET"
        } else {
            "POST"
        },
        path: path(req.url()),
        bytes,
        retry,
    });
    let mut response = client.execute(req).await?;
    emit(HttpEvent::Status {
        id,
        status: response.status().as_u16(),
    });
    response.extensions_mut().insert(Sequence(id));
    Ok(response)
}

pub(crate) fn received(response: &Response, n: usize) {
    if let Some(&Sequence(id)) = response.extensions().get::<Sequence>() {
        let _ = HTTP_EVENTS.try_with(|emit| {
            emit(HttpEvent::Received {
                id,
                bytes: n as u64,
            })
        });
    }
}

// A rejected write stays rejected even when the error body is missing or slow.
pub(crate) async fn bad_request(mut response: Response) {
    let Some(&Sequence(id)) = response.extensions().get::<Sequence>() else {
        return;
    };
    let read = crate::http::read_body(&mut response, 32 * 1024, crate::Error::Format("error body"));
    let Ok(Ok(bytes)) = tokio::time::timeout(std::time::Duration::from_millis(500), read).await
    else {
        return;
    };
    let Ok(data) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return;
    };
    let error = &data["error"];
    let mut fields = Vec::new();
    // Record only static categories. Even server-generated messages can include user input.
    for value in std::iter::once(&error["status"]).chain(
        ["errors", "details"]
            .into_iter()
            .flat_map(|key| crate::content::list(&error[key]))
            .map(|v| &v["reason"]),
    ) {
        if let Some(name) = [
            "INVALID_ARGUMENT",
            "FAILED_PRECONDITION",
            "PERMISSION_DENIED",
            "RESOURCE_EXHAUSTED",
            "INVALID_PLAYLIST_ID",
            "PLAYLIST_NOT_FOUND",
            "PLAYLIST_FORBIDDEN",
            "badRequest",
            "invalidValue",
            "forbidden",
            "quotaExceeded",
            "rateLimitExceeded",
            "playlistForbidden",
            "playlistNotFound",
            "playlistOperationUnsupported",
        ]
        .into_iter()
        .find(|code| value.as_str() == Some(*code))
            && !fields.contains(&(name, 1))
        {
            fields.push((name, 1));
        }
    }
    let _ = HTTP_EVENTS.try_with(|emit| emit(HttpEvent::Json { id, fields }));
}

pub(crate) fn decoded(response: &Response, data: &serde_json::Value) {
    if let Some(&Sequence(id)) = response.extensions().get::<Sequence>() {
        let fields = [
            "contents",
            "continuationContents",
            "header",
            "actions",
            "items",
            "results",
            "tabs",
            "queueDatas",
            "videoDetails",
            "playabilityStatus",
            "playlistEditResults",
            "error",
        ]
        .into_iter()
        .filter_map(|name| {
            let v = data.get(name)?;
            Some((
                name,
                v.as_array()
                    .map(Vec::len)
                    .or_else(|| v.as_object().map(|m| m.len()))?,
            ))
        })
        .collect();
        let _ = HTTP_EVENTS.try_with(|emit| emit(HttpEvent::Json { id, fields }));
    }
}
