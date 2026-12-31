//! YouTube Music album lookup and track listings.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// `get_album_browse_id` extracts the album ID from an audio playlist page.
// `get_album` uses that ID to fetch release details, tracks, and total duration.

use crate::{Album, MusicRef, cards::parse};
use crate::{
    Error, Result, YTMusic,
    content::*,
    page::{contents, section_list},
};
use serde_json::{Value, json};

impl YTMusic {
    /// Looks up an album's `MPRE` browse ID from its audio playlist page. Returns `None` when the
    /// page has no album link.
    pub async fn get_album_browse_id(&self, audio_playlist_id: &str) -> Result<Option<String>> {
        check_id(audio_playlist_id, "audio playlist ID")?;
        let page = self.playlist_html(audio_playlist_id).await?;
        Ok(album_id(&page))
    }

    /// Loads the release page and its tracks. Pass the `MPRE` browse ID from search or
    /// [`Self::get_album_browse_id`].
    /// Concurrent callers share a single request. On failure the initiating caller gets the
    /// original error; waiters receive [`Error::Io`] for transport errors (including timeouts)
    /// or [`Error::Format`] for malformed JSON. Failures are never retained for later calls.
    pub async fn get_album(&self, id: &str) -> Result<Album> {
        if !id.starts_with("MPRE") || id == "MPRE" {
            return Err(Error::Invalid("album ID must start with MPRE"));
        }
        check_id(id, "album ID")?;
        self.shared_album(id, async {
            album_page(
                id,
                &self
                    .browse_page(&json!({"browseId":id}), crate::decode::Read::Tracks)
                    .await?,
            )
        })
        .await
    }
}

fn album_id(html: &str) -> Option<String> {
    ["\"", r"\x22", r"\u0022"].into_iter().find_map(|quote| {
        html.split(&format!("{quote}MPRE")).skip(1).find_map(|s| {
            let id = s.split_once(quote)?.0.trim_end_matches('\\');
            (!id.is_empty()
                && id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')))
            .then(|| format!("MPRE{id}"))
        })
    })
}

fn album_page(id: &str, data: &Value) -> Result<Album> {
    let header = &section_list(data)?["contents"][0]["musicResponsiveHeaderRenderer"];
    let name = title(header)["text"]
        .as_str()
        .ok_or(Error::Format("album.title"))?;
    let subtitle = &header["subtitle"]["runs"];
    let buttons = list(&header["buttons"]);
    let audio_id = buttons
        .iter()
        .find_map(|b| playlist_id(&b["musicPlayButtonRenderer"]["playNavigationEndpoint"]));
    let rating = buttons
        .iter()
        .find_map(|b| rating_before_toggle(&b["toggleButtonRenderer"]["defaultServiceEndpoint"]));
    let mut out = json!({"title":name,"type":subtitle[0]["text"],"thumbnails":thumbnails(header),
        "isExplicit":explicit(&header["subtitleBadges"]),"audioPlaylistId":audio_id,
        "likeStatus":rating});
    description(
        &mut out,
        &header["description"]["musicDescriptionShelfRenderer"]["description"]["runs"],
    );
    let artists = list(&header["straplineTextOne"]["runs"]);
    out["artists"] = if artists.is_empty() {
        Value::Null
    } else {
        artists.iter().step_by(2).map(name_id).collect()
    };
    album_summary(&mut out, header);
    let second = &data["contents"]["twoColumnBrowseResultsRenderer"]["secondaryContents"]["sectionListRenderer"];
    let (main, rows) = contents(second)?
        .split_first()
        .ok_or(Error::Format("album.tracks"))?;
    let mut tracks = track_list(contents(&main["musicShelfRenderer"])?, TrackList::Album)?;
    for row in rows {
        let shelf = &row["musicCarouselShelfRenderer"];
        let key = match shelf["itemSize"].as_str() {
            Some("COLLECTION_STYLE_ITEM_SIZE_SMALL") => "related_recommendations",
            Some("COLLECTION_STYLE_ITEM_SIZE_MEDIUM") => "other_versions",
            _ => continue,
        };
        out[key] = contents(shelf)?
            .iter()
            .filter_map(|r| r.get(TILE))
            .map(album)
            .collect();
    }
    let mut album: Album = parse(out, "album")?;
    let artists = std::mem::take(&mut album.artists);
    album_runs(
        &mut album,
        list(subtitle).get(2..).unwrap_or_default(),
        false,
    );
    if !artists.is_empty() {
        album.artists = artists;
    }
    for track in &mut tracks {
        track.album = Some(MusicRef {
            name: Some(name.into()),
            id: Some(id.into()),
        });
        if track.artists.is_empty() {
            track.artists.clone_from(&album.artists);
        }
    }
    album.browse_id = Some(id.into());
    album.duration_seconds = Some(total_duration(&tracks));
    album.tracks = tracks;
    Ok(album)
}
