//! Resolve YouTube links without requesting a user-supplied URL.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT

use crate::{
    Error, Result, YTMusic,
    content::{playlist_id, valid_id},
    http::MUSIC_ORIGIN,
};
use crate::{Link, ResolvedLink};
use serde_json::json;

impl YTMusic {
    /// Resolves a public YouTube or YouTube Music URL. Direct IDs are parsed locally. For handles,
    /// `/c/` and `/user/`, only the path is sent to `navigation/resolve_url`. Video links can
    /// retain both a video and a playlist ID. For podcast and episode pages, use
    /// [`Self::resolve_url_detailed`].
    pub async fn resolve_url(&self, url: &str) -> Result<Link> {
        self.resolve_link(url, browse_link).await
    }

    /// Resolves the same URLs as [`Self::resolve_url`] and also recognizes podcast and
    /// episode pages. Pass their browse IDs to [`Self::get_podcast`] or [`Self::get_episode`].
    pub async fn resolve_url_detailed(&self, url: &str) -> Result<ResolvedLink> {
        self.resolve_link(url, |id| {
            if !valid_id(id) {
                return None;
            }
            if id.starts_with("MPSP") && id.len() > 4 {
                Some(ResolvedLink::Podcast {
                    browse_id: id.into(),
                })
            } else if id.starts_with("MPED") && id.len() > 4 {
                Some(ResolvedLink::Episode {
                    browse_id: id.into(),
                })
            } else {
                browse_link(id).map(ResolvedLink::Standard)
            }
        })
        .await
    }

    async fn resolve_link<T: From<Link>>(
        &self,
        url: &str,
        browse: fn(&str) -> Option<T>,
    ) -> Result<T> {
        let invalid = || Error::Invalid("YouTube URL");
        let (url, direct) = direct_link(url)?;
        if let Some(link) = direct {
            return Ok(T::from(link));
        }
        let path = url.path().strip_suffix('/').unwrap_or(url.path());
        let path = path.strip_prefix('/').ok_or_else(invalid)?;
        let (kind, id) = path.split_once('/').unwrap_or((path, ""));
        match kind {
            "channel" if id.starts_with("UC") => browse(id),
            "browse" => browse(id),
            _ => {
                let name = match kind {
                    "c" | "user" => id,
                    _ if id.is_empty() => kind.strip_prefix('@').ok_or_else(invalid)?,
                    _ => return Err(invalid()),
                };
                if !channel_name(name) {
                    return Err(invalid());
                }
                let body = json!({"url":format!("{MUSIC_ORIGIN}/{path}")});
                let data = self.post("navigation/resolve_url", &body, None).await?;
                let endpoint = &data["endpoint"];
                let list = playlist_id(endpoint).filter(|id| valid_id(id));
                let result = if let Some(id) = endpoint["watchEndpoint"]["videoId"].as_str() {
                    video_link(id, list).map(T::from)
                } else if let Some(id) = endpoint["browseEndpoint"]["browseId"].as_str() {
                    browse(id)
                } else {
                    list.map(playlist_link).map(T::from)
                };
                return result.ok_or(Error::Format("resolve_url.endpoint"));
            }
        }
        .ok_or_else(invalid)
    }
}

// Shared with playlist import. Never resolve handles or request a supplied URL here.
pub(super) fn direct_link(url: &str) -> Result<(reqwest::Url, Option<Link>)> {
    let invalid = || Error::Invalid("YouTube URL");
    let link = reqwest::Url::parse(url).map_err(|_| invalid())?;
    if !matches!(link.scheme(), "https" | "http")
        || !link.username().is_empty()
        || link.password().is_some()
        || link.port().is_some()
        || url.contains(['\\', '\r', '\n', '\t'])
    {
        return Err(invalid());
    }
    let short = match link.host_str() {
        Some("youtube.com" | "www.youtube.com" | "m.youtube.com" | "music.youtube.com") => false,
        Some("youtu.be") => true,
        _ => return Err(invalid()),
    };
    let path = link.path().strip_suffix('/').unwrap_or(link.path());
    let mut video = None;
    let mut playlist = None;
    for (key, value) in link.query_pairs() {
        let target = match key.as_ref() {
            "v" => &mut video,
            "list" => &mut playlist,
            _ => continue,
        };
        if !valid_id(&value) || target.replace(value).is_some() {
            return Err(invalid());
        }
    }
    let list = playlist.as_deref();
    let path = path.strip_prefix('/').ok_or_else(invalid)?;
    let (kind, id) = path.split_once('/').unwrap_or((path, ""));
    let direct = match kind {
        _ if short => video_link(path, list),
        "watch" if id.is_empty() => video_link(video.as_deref().ok_or_else(invalid)?, list),
        "shorts" | "live" | "embed" => video_link(id, list),
        "playlist" if id.is_empty() => list.map(playlist_link),
        _ => return Ok((link, None)),
    };
    Ok((link, Some(direct.ok_or_else(invalid)?)))
}

// Url escapes non-ASCII names. Keep those bytes, but reject escaped ASCII separators.
fn channel_name(name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    for (i, part) in name.split('%').enumerate() {
        if i > 0
            && !part
                .get(..2)
                .is_some_and(|hex| u8::from_str_radix(hex, 16).is_ok_and(|b| b >= 128))
        {
            return false;
        }
        if !part
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return false;
        }
    }
    true
}

fn video_link(id: &str, playlist: Option<&str>) -> Option<Link> {
    valid_id(id).then(|| Link::Video {
        video_id: id.into(),
        playlist_id: playlist.map(str::to_owned),
    })
}

fn playlist_link(id: &str) -> Link {
    Link::Playlist {
        playlist_id: id.into(),
    }
}

fn browse_link(id: &str) -> Option<Link> {
    if !valid_id(id) {
        return None;
    }
    if let Some(list) = id.strip_prefix("VL") {
        return (!list.is_empty()).then(|| playlist_link(list));
    }
    if id.starts_with("MPRE") && id.len() > 4 {
        Some(Link::Album {
            browse_id: id.into(),
        })
    } else if id.starts_with("UC") && id.len() > 2 {
        Some(Link::Channel {
            browse_id: id.into(),
        })
    } else {
        None
    }
}
