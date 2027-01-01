//! HTTP transport for YouTube Music requests.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// `send_api` attaches headers and request context, then decodes the response.
// Playback and upload requests validate their destinations before sending credentials.

use crate::{Error, Result, YTMusic, decode::Read};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(crate) struct Site {
    pub(crate) visitor: String,
    api_key: Option<String>,
    pub script: Option<String>,
}

fn setting(html: &str, key: &str) -> Option<String> {
    html.match_indices(key).find_map(|(i, _)| {
        let value = html[i + key.len()..].trim_start().strip_prefix(':')?;
        String::deserialize(&mut serde_json::Deserializer::from_str(value))
            .ok()
            .filter(|s| !s.trim().is_empty())
    })
}

#[derive(Serialize)]
struct Request<'a> {
    context: &'a Value,
    #[serde(flatten)]
    body: &'a Value,
}

fn utc_date() -> String {
    time::OffsetDateTime::now_utc()
        .date()
        .to_string()
        .replace('-', "")
}

fn remix_version() -> String {
    format!("1.{}.01.00", utc_date())
}

const RESPONSE_LIMIT: usize = 32 * 1024 * 1024;

#[cfg(feature = "diagnostics")]
pub(crate) use crate::diagnostics::send as execute;
#[cfg(not(feature = "diagnostics"))]
pub(crate) async fn execute(
    request: reqwest::RequestBuilder,
    _retry: bool,
) -> reqwest::Result<reqwest::Response> {
    request.send().await
}

pub(crate) async fn read_body(
    response: &mut reqwest::Response,
    limit: usize,
    too_large: Error,
) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        #[cfg(feature = "diagnostics")]
        crate::diagnostics::received(response, chunk.len());
        if chunk.len() > limit - bytes.len() {
            return Err(too_large);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

async fn read_text(request: reqwest::RequestBuilder) -> Result<String> {
    let bytes = read_body(
        &mut send(request).await?,
        RESPONSE_LIMIT,
        Error::Format("response too large"),
    )
    .await?;
    String::from_utf8(bytes).map_err(|_| Error::Format("response encoding"))
}

async fn send(request: reqwest::RequestBuilder) -> Result<reqwest::Response> {
    let response = execute(request, false).await?;
    if !response.status().is_success() {
        return Err(Error::Http(response.status().as_u16()));
    }
    Ok(response)
}

fn upload_error(error: Error) -> Error {
    match error {
        Error::Http(401) => Error::SessionExpired,
        other => other,
    }
}

// Only reuse the slot ID. Never forward credentials or image bytes to a returned URL.
fn cover_upload_id(headers: &reqwest::header::HeaderMap, target: &str) -> Option<String> {
    let slot = ["x-goog-upload-id", "x-guploader-uploadid"]
        .iter()
        .filter_map(|key| headers.get(*key)?.to_str().ok())
        .find(|id| !id.trim().is_empty());
    if let Some(id) = slot {
        return Some(id.to_owned());
    }
    let mut url = reqwest::Url::parse(headers.get("x-goog-upload-url")?.to_str().ok()?).ok()?;
    let (_, id) = url
        .query_pairs()
        .find(|(key, id)| key == "upload_id" && !id.trim().is_empty())?;
    let id = id.into_owned();
    url.set_query(None);
    (url.as_str() == target).then_some(id)
}

// Guest site and API requests use the same YouTube consent cookie value.
pub(crate) const GUEST_COOKIE: &str = "SOCS=CAI";

pub(crate) const MUSIC_ORIGIN: &str = "https://music.youtube.com";

impl YTMusic {
    pub(crate) async fn site(&self) -> Result<&Site> {
        self.site
            .get_or_try_init(|| async {
                let html =
                    read_text(self.http.get(MUSIC_ORIGIN).header("Cookie", GUEST_COOKIE)).await?;
                Ok(Site {
                    visitor: setting(&html, "\"VISITOR_DATA\"")
                        .filter(|s| s.bytes().all(|b| b.is_ascii_graphic()))
                        .ok_or(Error::Format("site.visitor"))?,
                    api_key: setting(&html, "\"INNERTUBE_API_KEY\""),
                    script: setting(&html, "\"jsUrl\""),
                })
            })
            .await
    }

    pub(crate) async fn player_script(&self, url: &str) -> Result<String> {
        let url = reqwest::Url::parse(url).map_err(|_| Error::Invalid("player URL"))?;
        if url.origin().ascii_serialization() != MUSIC_ORIGIN
            || !url.path().ends_with("/base.js")
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err(Error::Invalid("player URL"));
        }
        read_text(self.http.get(url)).await
    }

    pub(crate) async fn playlist_html(&self, id: &str) -> Result<String> {
        let request = self
            .http
            .get(format!("{MUSIC_ORIGIN}/playlist"))
            .query(&[("list", id)]);
        read_text(request).await
    }

    fn remix_context(&self) -> Value {
        let mut context = self.context.clone();
        context["client"]["clientVersion"] = remix_version().into();
        context
    }

    pub(crate) async fn post(
        &self,
        endpoint: &str,
        body: &Value,
        token: Option<&str>,
    ) -> Result<Value> {
        self.send_api(endpoint, body, token, &self.remix_context(), Read::Full)
            .await
    }

    pub(crate) async fn browse_page(&self, body: &Value, mode: Read) -> Result<Value> {
        self.send_api("browse", body, None, &self.remix_context(), mode)
            .await
    }

    pub(crate) async fn browse_tracks(&self, body: &Value, token: Option<&str>) -> Result<Value> {
        self.send_api("browse", body, token, &self.remix_context(), Read::Tracks)
            .await
    }

    pub(crate) async fn send_api(
        &self,
        endpoint: &str,
        body: &Value,
        token: Option<&str>,
        context: &Value,
        mode: Read,
    ) -> Result<Value> {
        let request = self.api_request(endpoint, body, token, context).await?;
        let signed = context["client"]["clientName"] != "ANDROID_MUSIC" && self.session.is_some();
        self.read_json(request, signed, mode).await
    }

    async fn api_request(
        &self,
        endpoint: &str,
        body: &Value,
        token: Option<&str>,
        context: &Value,
    ) -> Result<reqwest::RequestBuilder> {
        // The mobile lyrics endpoint rejects browser credentials with HTTP 400.
        let guest = context["client"]["clientName"] == "ANDROID_MUSIC";
        let headers = if guest {
            self.base_headers_for(None, MUSIC_ORIGIN).await?
        } else {
            self.headers().await?
        };
        let mut request = self
            .http
            .post(format!("{MUSIC_ORIGIN}/youtubei/v1/{endpoint}?alt=json"))
            .headers(headers)
            .json(&Request { context, body });
        if !guest
            && self.browser_session()
            && let Some(key) = self.site().await?.api_key.as_deref()
        {
            request = request.query(&[("key", key)]);
        }
        if let Some(t) = token {
            request = request.query(&[("ctoken", t), ("continuation", t)]);
        }
        Ok(request)
    }

    // Recap and the channel switcher need the main YouTube WEB client.
    pub(crate) async fn post_web(&self, endpoint: &str, body: &Value) -> Result<Value> {
        self.require_auth()?;
        const ORIGIN: &str = "https://www.youtube.com";
        let mut headers = self.headers_for(ORIGIN).await?;
        let mut context = self.context.clone();
        if endpoint == "account/accounts_list" {
            context["user"] = json!({});
        }
        let version = format!("2.{}.00.00", utc_date());
        context["client"]["clientName"] = "WEB".into();
        context["client"]["clientVersion"] = json!(version);
        headers.insert(
            "x-origin",
            reqwest::header::HeaderValue::from_static(ORIGIN),
        );
        headers.insert(
            "x-youtube-client-name",
            reqwest::header::HeaderValue::from_static("1"),
        );
        headers.insert(
            "x-youtube-client-version",
            version
                .parse()
                .map_err(|_| Error::Invalid("client version"))?,
        );
        let request = self
            .http
            .post(format!("{ORIGIN}/youtubei/v1/{endpoint}?alt=json"))
            .headers(headers)
            .json(&Request {
                context: &context,
                body,
            });
        self.read_json(request, true, Read::Full).await
    }

    pub(crate) async fn decode_api(
        mut response: reqwest::Response,
        authenticated: bool,
        mode: Read,
    ) -> Result<Value> {
        let status = response.status();
        if !status.is_success() {
            return Err(if status.as_u16() == 401 && authenticated {
                Error::SessionExpired
            } else {
                Error::Http(status.as_u16())
            });
        }
        let bytes = read_body(
            &mut response,
            RESPONSE_LIMIT,
            Error::Format("response too large"),
        )
        .await?;
        let data = crate::decode::decode(&bytes, mode)?;
        #[cfg(feature = "diagnostics")]
        crate::diagnostics::decoded(&response, &data);
        if authenticated {
            crate::auth::check_login(&data)?;
        }
        if data.get("error").is_some() {
            return Err(Error::Rejected);
        }
        if !data.is_object() {
            return Err(Error::Format("non-object response"));
        }
        Ok(data)
    }

    pub(crate) async fn change(&self, endpoint: &str, body: &Value) -> Result<Value> {
        self.require_auth()?;
        let request = self
            .api_request(endpoint, body, None, &self.remix_context())
            .await?;
        let _guard = self.mutating();
        let result = async {
            let response = execute(request, false).await?;
            #[cfg(feature = "diagnostics")]
            if response.status() == reqwest::StatusCode::BAD_REQUEST {
                crate::diagnostics::bad_request(response).await;
                return Err(Error::Http(400));
            }
            Self::decode_api(response, true, Read::Full).await
        }
        .await
        .map_err(Error::after_write)?;
        if crate::content::list(&result["actions"])
            .iter()
            .any(|action| action.get("showEngagementPanelEndpoint").is_some())
        {
            return Err(Error::ConfirmationRequired);
        }
        Ok(result)
    }

    pub(crate) async fn browse(&self, id: &str) -> Result<Value> {
        crate::content::check_id(id, "browseId")?;
        self.post("browse", &json!({"browseId":id}), None).await
    }

    fn playback_url(raw: &str) -> Result<reqwest::Url> {
        let url = reqwest::Url::parse(raw).map_err(|_| Error::Invalid("playback URL"))?;
        let origin = url.origin().ascii_serialization();
        if !(origin == MUSIC_ORIGIN
            || matches!(
                origin.as_str(),
                "https://www.youtube.com" | "https://s.youtube.com"
            ))
            || url.path() != "/api/stats/playback"
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err(Error::Invalid("playback URL"));
        }
        Ok(url)
    }

    pub(crate) async fn send_playback(&self, raw: &str) -> Result<reqwest::Response> {
        let mut url = Self::playback_url(raw)?;
        let _guard = self.mutating();
        // Playback tracking v2 uses a 16-character cpn. Each character uses six random bits.
        const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_";
        let cpn: String = rand::random::<[u8; 16]>()
            .into_iter()
            .map(|v| ALPHABET[(v & 63) as usize] as char)
            .collect();
        url.query_pairs_mut()
            .extend_pairs([("ver", "2"), ("c", "WEB_REMIX"), ("cpn", &cpn)]);
        let request = self.http.get(url).headers(self.headers().await?);
        execute(request, false)
            .await
            .map_err(|e| Error::from(e).after_write())
    }

    pub(crate) async fn upload_cover(&self, image: Vec<u8>) -> Result<String> {
        // The WEB_REMIX cover uploader sends numeric client ID 67 and API format version 1.
        let url = format!("{MUSIC_ORIGIN}/playlist_image_upload/playlist_custom_thumbnail");
        let mut headers = self.headers().await?;
        headers.insert(
            "x-youtube-client-name",
            reqwest::header::HeaderValue::from_static("67"),
        );
        let version = remix_version();
        headers.insert(
            "x-youtube-client-version",
            version
                .parse()
                .map_err(|_| Error::Invalid("client version"))?,
        );
        let request = || {
            self.http
                .post(&url)
                .headers(headers.clone())
                .header("x-origin", MUSIC_ORIGIN)
                .header("x-goog-api-format-version", "1")
                .header("referer", "https://music.youtube.com/")
        };
        let start = send(
            request()
                .header(reqwest::header::CONTENT_LENGTH, 0)
                .header("x-goog-upload-command", "start")
                .header("x-goog-upload-protocol", "resumable")
                .header("x-goog-upload-header-content-length", image.len()),
        )
        .await
        .map_err(upload_error)?;
        let id = cover_upload_id(start.headers(), &url).ok_or(Error::Format("cover upload ID"))?;
        let mut upload = send(
            request()
                .query(&[("upload_id", id.as_str()), ("upload_protocol", "resumable")])
                .header("x-goog-upload-command", "upload, finalize")
                .header("x-goog-upload-offset", "0")
                .timeout(self.upload_timeout)
                .body(image),
        )
        .await
        .map_err(upload_error)?;
        // The response can be JSON served with a text/html content type.
        let bytes = read_body(
            &mut upload,
            1024 * 1024,
            Error::Format("cover upload response"),
        )
        .await?;
        let data: Value = serde_json::from_slice(&bytes)?;
        crate::auth::check_login(&data)?;
        if data.get("error").is_some() {
            return Err(Error::Rejected);
        }
        data["encryptedBlobId"]
            .as_str()
            .filter(|id| !id.trim().is_empty())
            .map(str::to_owned)
            .ok_or(Error::Format("cover blob"))
    }

    pub(crate) async fn send_upload(
        &self,
        name: &str,
        size: u64,
        body: reqwest::Body,
    ) -> Result<reqwest::Response> {
        let headers = self.headers().await?;
        let account = headers
            .get("x-goog-authuser")
            .and_then(|s| s.to_str().ok())
            .ok_or(Error::Invalid("authuser"))?;
        let origin = "https://upload.youtube.com";
        let _guard = self.mutating();
        let first = execute(
            self.http
                .post(format!("{origin}/upload/usermusic/http"))
                .query(&[("authuser", account)])
                .headers(headers.clone())
                .header("X-Goog-Upload-Command", "start")
                .header("X-Goog-Upload-Header-Content-Length", size)
                .header("X-Goog-Upload-Protocol", "resumable")
                .form(&[("filename", name)]),
            false,
        )
        .await?;
        if !first.status().is_success() {
            return Ok(first);
        }
        let url = first
            .headers()
            .get("x-goog-upload-url")
            .and_then(|h| h.to_str().ok())
            .and_then(|s| reqwest::Url::parse(s).ok())
            .filter(|u| {
                u.origin().ascii_serialization() == origin
                    && u.username().is_empty()
                    && u.password().is_none()
            })
            .ok_or(Error::Format("upload URL"))?;
        let response = execute(
            self.http
                .post(url)
                .headers(headers)
                .header("X-Goog-Upload-Command", "upload, finalize")
                .header("X-Goog-Upload-Offset", "0")
                .header("X-Goog-Upload-Protocol", "resumable")
                .header("Content-Length", size)
                .timeout(self.upload_timeout)
                .body(body),
            false,
        )
        .await
        .map_err(|e| Error::from(e).after_write())?;
        if response.status().is_server_error() {
            return Err(Error::UnknownOutcome);
        }
        Ok(response)
    }
}
