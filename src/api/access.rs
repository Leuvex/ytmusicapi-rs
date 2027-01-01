//! Separate read paths for Music web, TV and the official YouTube Data API.
use crate::{
    Error, Playlist, Result, YTMusic,
    content::{list, text, valid_id},
    decode::Read,
};
use serde_json::{Value, json};
use std::collections::HashSet;

/// Local credential type. This is not evidence of a valid login.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AccessKind {
    Guest,
    Browser,
    OAuth,
    ExternalBearer,
}

/// Locally available routes. Server permissions and quotas are checked on each request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
    pub kind: AccessKind,
    /// A browser session is configured for personal WEB_REMIX calls.
    pub browser: bool,
    /// A managed device session can try the TV playlist grid.
    pub tv_playlists: bool,
    /// A managed device session can request its own YouTube channel and playlists.
    pub data_api: bool,
}

impl YTMusic {
    /// Describes configured clients without sending a request or testing writes.
    pub fn get_capabilities(&self) -> Capabilities {
        let kind = self.access_kind();
        let oauth = kind == AccessKind::OAuth && self.context["user"]["onBehalfOfUser"].is_null();
        Capabilities {
            kind,
            browser: kind == AccessKind::Browser,
            tv_playlists: oauth,
            data_api: oauth,
        }
    }

    /// Checks Music account access for browser/external headers or channels.list for managed
    /// OAuth. A valid Google token does not imply WEB_REMIX access. Guests have no session.
    pub async fn check_session(&self) -> Result<AccessKind> {
        self.require_auth()?;
        let kind = self.access_kind();
        if kind == AccessKind::OAuth {
            let page = self
                .youtube_data("channels", "id", "pageInfo(totalResults)", None)
                .await?;
            page["pageInfo"]["totalResults"]
                .as_u64()
                .ok_or(Error::Format("data.channels"))?;
        } else {
            self.get_account_info().await?;
        }
        Ok(kind)
    }

    async fn youtube_data(
        &self,
        resource: &str,
        part: &str,
        fields: &str,
        token: Option<&str>,
    ) -> Result<Value> {
        if !self.get_capabilities().data_api {
            return Err(Error::Invalid("Data API requires unscoped device OAuth"));
        }
        let auth = self.device_header().await?;
        let size = if resource == "channels" { "1" } else { "50" };
        let mut req = self
            .http
            .get(format!("https://www.googleapis.com/youtube/v3/{resource}"))
            .header(reqwest::header::AUTHORIZATION, auth)
            .query(&[
                ("part", part),
                ("mine", "true"),
                ("maxResults", size),
                ("fields", fields),
            ]);
        if let Some(t) = token {
            req = req.query(&[("pageToken", t)]);
        }
        self.read_json(req, true, Read::Full).await
    }

    /// Owned YouTube playlists only, including non-music playlists. Uses Data API quota.
    /// Some(0) reads the first page, None reads all available pages.
    pub async fn get_youtube_playlists(&self, limit: Option<usize>) -> Result<Vec<Playlist>> {
        self.require_auth()?;
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut token = None::<String>;
        loop {
            let fields = "nextPageToken,items(id,snippet(title),contentDetails(itemCount),status(privacyStatus))";
            let page = self
                .youtube_data(
                    "playlists",
                    "snippet,contentDetails,status",
                    fields,
                    token.as_deref(),
                )
                .await?;
            for item in page["items"]
                .as_array()
                .ok_or(Error::Format("data.playlists"))?
            {
                let id = item["id"]
                    .as_str()
                    .filter(|id| valid_id(id))
                    .ok_or(Error::Format("data.playlist.id"))?;
                out.push(Playlist {
                    playlist_id: Some(id.to_owned()),
                    title: item["snippet"]["title"].as_str().map(str::to_owned),
                    track_count: item["contentDetails"]["itemCount"].as_u64(),
                    owned: Some(true),
                    privacy: item["status"]["privacyStatus"]
                        .as_str()
                        .map(str::to_ascii_uppercase),
                    ..Default::default()
                });
            }
            if out.len() >= limit.unwrap_or(usize::MAX) {
                break;
            }
            let Some(next) = page.get("nextPageToken") else {
                break;
            };
            let next = next
                .as_str()
                .filter(|v| !v.is_empty())
                .ok_or(Error::Format("data.nextPageToken"))?;
            crate::page::check_continuation(&seen, next, self.page_limit)?;
            seen.insert(next.into());
            token = Some(next.into());
        }
        Ok(out)
    }

    /// Reads playlist tiles on the selected TV library tab. Titles and artwork may be absent.
    /// Does not fall back to owned-only Data API results.
    pub async fn get_tv_playlists(&self, limit: Option<usize>) -> Result<Vec<Playlist>> {
        self.require_auth()?;
        if !self.get_capabilities().tv_playlists {
            return Err(Error::Invalid("TV requires unscoped device OAuth"));
        }
        let mut context = self.context.clone();
        context["client"]["clientName"] = "TVHTML5".into();
        context["client"]["clientVersion"] = "7.20250923.13.00".into();
        let mut body = json!({"browseId":"FEmusic_liked_playlists"});
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        loop {
            let data = self
                .send_api("browse", &body, None, &context, Read::Full)
                .await?;
            let grid = if seen.is_empty() {
                let sections = &data["contents"]["tvBrowseRenderer"]["content"]["tvSecondaryNavRenderer"]
                    ["sections"];
                list(sections)
                    .iter()
                    .flat_map(|s| list(&s["tvSecondaryNavSectionRenderer"]["tabs"]))
                    .map(|t| &t["tabRenderer"])
                    .find(|t| t["selected"] == true)
                    .and_then(|t| {
                        t.pointer("/content/tvSurfaceContentRenderer/content/gridRenderer")
                    })
                    .ok_or(Error::Format("tv.grid"))?
            } else {
                &data["continuationContents"]["gridContinuation"]
            };
            let items = grid["items"].as_array().ok_or(Error::Format("tv.items"))?;
            for item in items {
                if item.get("continuationItemRenderer").is_some() {
                    continue;
                }
                let tile = item.get("tileRenderer").ok_or(Error::Format("tv.tile"))?;
                let Some(id) = tile["onSelectCommand"]["browseEndpoint"]["browseId"]
                    .as_str()
                    .and_then(|s| s.strip_prefix("VL"))
                else {
                    continue;
                };
                if !valid_id(id) {
                    return Err(Error::Format("tv.playlist.id"));
                }
                let metadata = &tile["metadata"]["tileMetadataRenderer"];
                out.push(Playlist {
                    playlist_id: Some(id.into()),
                    title: text(&metadata["title"]).or_else(|| text(&tile["title"])),
                    ..Default::default()
                });
            }
            if out.len() >= limit.unwrap_or(usize::MAX) {
                break;
            }
            let Some(next) =
                crate::page::playlist_token(items).or_else(|| crate::page::next_token(grid))
            else {
                break;
            };
            crate::page::check_continuation(&seen, next, self.page_limit)?;
            body = json!({"continuation":next});
            seen.insert(next.to_owned());
        }
        Ok(out)
    }
}
