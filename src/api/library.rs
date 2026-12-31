//! YouTube Music library collections and saved tracks.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// The collection methods share sorting and pagination. When song validation
// is enabled, the client retries short pages and keeps the longest response.

use super::artists::artist_albums;
use super::{ReadReport, Reading};
use crate::{Album, Artist, Feedback, Playlist, PodcastSummary, Track, cards::parse};
use crate::{Error, Result, YTMusic, content::*, page::checked_next_token};
use serde_json::{Value, json};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug)]
/// Sort order for a library collection.
pub enum LibraryOrder {
    /// Alphabetical order.
    AToZ,
    /// Reverse alphabetical order.
    ZToA,
    /// Most recently added first.
    RecentlyAdded,
}

#[derive(Clone, Copy)]
pub(super) enum Collection {
    Playlists,
    Albums,
    Artists,
    Podcasts,
    Songs,
    Uploads,
    VerifyUploadTracks,
    VerifyUploadAlbums,
}
use Collection::*;

impl YTMusic {
    /// Lists owned and saved playlists. Pass `None` to load all pages. Fetch tracks separately
    /// with [`Self::get_playlist`].
    pub async fn get_library_playlists(&self, limit: Option<usize>) -> Result<Vec<Playlist>> {
        self.library(
            "FEmusic_liked_playlists",
            Playlists,
            limit,
            None,
            false,
            |items| {
                items
                    .iter()
                    .filter_map(|r| r.get(TILE))
                    .map(|v| parse(playlist(v, false)?, "library.playlist"))
                    .collect()
            },
        )
        .await
    }
    /// Lists saved songs. Response validation requires a finite limit. For short pages the client
    /// tries up to four reads and keeps the longest response. Matching final pages end validation.
    pub async fn get_library_songs(
        &self,
        limit: Option<usize>,
        validate_responses: bool,
        order: Option<LibraryOrder>,
    ) -> Result<Vec<Track>> {
        self.library(
            "FEmusic_liked_videos",
            Songs,
            limit,
            order,
            validate_responses,
            |items| track_list(items, TrackList::Regular),
        )
        .await
    }
    /// Displays saved songs with a count of discarded rows. Reads each page once.
    pub async fn get_library_songs_with_report(
        &self,
        limit: Option<usize>,
        order: Option<LibraryOrder>,
    ) -> Result<ReadReport<Vec<Track>>> {
        let mode = Reading::report();
        let songs = self
            .library(
                "FEmusic_liked_videos",
                Songs,
                limit,
                order,
                false,
                |items| mode.rows(items, |rows| track_list(rows, TrackList::Regular)),
            )
            .await?;
        Ok(mode.finish(songs))
    }

    /// Lists saved albums in the requested order. Pass `None` as the limit for all pages.
    pub async fn get_library_albums(
        &self,
        limit: Option<usize>,
        order: Option<LibraryOrder>,
    ) -> Result<Vec<Album>> {
        self.library(
            "FEmusic_liked_albums",
            Albums,
            limit,
            order,
            false,
            artist_albums,
        )
        .await
    }
    /// Displays library artists and reports malformed rows such as missing browse IDs.
    pub async fn get_library_artists_with_report(
        &self,
        limit: Option<usize>,
        order: Option<LibraryOrder>,
    ) -> Result<ReadReport<Vec<Artist>>> {
        let mode = Reading::report();
        let items = self
            .library(
                "FEmusic_library_corpus_track_artists",
                Artists,
                limit,
                order,
                false,
                |rows| mode.rows(rows, artists),
            )
            .await?;
        Ok(mode.finish(items))
    }

    /// Lists artists represented in the library. Use [`Self::get_library_subscriptions`] for
    /// followed channels.
    pub async fn get_library_artists(
        &self,
        limit: Option<usize>,
        order: Option<LibraryOrder>,
    ) -> Result<Vec<Artist>> {
        self.library(
            "FEmusic_library_corpus_track_artists",
            Artists,
            limit,
            order,
            false,
            artists,
        )
        .await
    }
    /// Lists subscribed artists for the current account.
    pub async fn get_library_subscriptions(
        &self,
        limit: Option<usize>,
        order: Option<LibraryOrder>,
    ) -> Result<Vec<Artist>> {
        self.library(
            "FEmusic_library_corpus_artists",
            Artists,
            limit,
            order,
            false,
            artists,
        )
        .await
    }
    /// Lists podcasts saved to the library.
    pub async fn get_library_podcasts(
        &self,
        limit: Option<usize>,
        order: Option<LibraryOrder>,
    ) -> Result<Vec<PodcastSummary>> {
        self.library(
            "FEmusic_library_non_music_audio_list",
            Podcasts,
            limit,
            order,
            false,
            |items| {
                items
                    .iter()
                    .filter_map(|r| r.get(TILE))
                    .map(|v| parse(podcast_card(v), "library.podcast"))
                    .collect()
            },
        )
        .await
    }
    /// Lists channels in the podcast library.
    pub async fn get_library_channels(
        &self,
        limit: Option<usize>,
        order: Option<LibraryOrder>,
    ) -> Result<Vec<Artist>> {
        self.library(
            "FEmusic_library_non_music_audio_channels_list",
            Artists,
            limit,
            order,
            false,
            artists,
        )
        .await
    }

    pub(super) async fn library<T>(
        &self,
        id: &str,
        kind: Collection,
        limit: Option<usize>,
        order: Option<LibraryOrder>,
        validate: bool,
        read: impl Fn(&[Value]) -> Result<Vec<T>>,
    ) -> Result<Vec<T>> {
        self.require_auth()?;
        if validate && limit.is_none() {
            return Err(Error::Invalid("validation requires a limit"));
        }
        let limit = limit.unwrap_or(usize::MAX);
        let mut body = json!({"browseId":id});
        if let Some(order) = order {
            // Opaque params from WEB_REMIX library sort menu commands. Send them unchanged.
            body["params"] = match order {
                LibraryOrder::AToZ => "ggMGKgQIARAA",
                LibraryOrder::ZToA => "ggMGKgQIARAB",
                LibraryOrder::RecentlyAdded => "ggMGKgQIABAB",
            }
            .into();
        }
        let mut results = Vec::new();
        let mut seen = HashSet::new();
        let mut token = None;
        loop {
            let mut best = None;
            // Local policy: check for a typical 25-song page and cap short-page reads at four.
            let required = if validate {
                25.min(limit - results.len())
            } else {
                0
            };
            let mut previous = None;
            for _ in 0..4 {
                let data = self.post("browse", &body, token.as_deref()).await?;
                let (rows, next) = kind.page(&data, token.is_none())?;
                let items = read(rows)?;
                let complete = items.len() >= required;
                if best
                    .as_ref()
                    .is_none_or(|(v, _): &(Vec<T>, _)| items.len() > v.len())
                {
                    best = Some((items, next.map(str::to_owned)));
                }
                if complete || (next.is_none() && previous.as_deref() == Some(rows)) {
                    break;
                }
                previous = next.is_none().then(|| rows.to_vec());
            }
            let (items, next) = best.ok_or(Error::Format("library page"))?;
            if items.is_empty() && token.is_some() && next == token && !kind.verifying() {
                break;
            }
            results.extend(items);
            let Some(next) = next.filter(|_| results.len() < limit) else {
                break;
            };
            if let Some(used) = token {
                seen.insert(used);
            }
            crate::page::check_continuation(&seen, &next)?;
            token = Some(next);
        }
        Ok(results)
    }

    /// Adds or removes library items using a nonempty list of `feedback_tokens.add` or
    /// `feedback_tokens.remove` values. Check each returned result.
    pub async fn edit_song_library_status(&self, tokens: &[&str]) -> Result<Vec<Feedback>> {
        if tokens.is_empty() || tokens.iter().any(|t| t.trim().is_empty()) {
            return Err(Error::Invalid("feedback tokens"));
        }
        let mut data = self
            .change("feedback", &json!({"feedbackTokens":tokens}))
            .await?;
        match data.get_mut("feedbackResponses") {
            Some(items) => {
                parse(items.take(), "feedback.responses").map_err(|_| Error::UnknownOutcome)
            }
            None => Ok(Vec::new()),
        }
    }
}

impl Collection {
    fn verifying(self) -> bool {
        matches!(self, VerifyUploadTracks | VerifyUploadAlbums)
    }

    fn page(self, data: &Value, first: bool) -> Result<(&[Value], Option<&str>)> {
        let grid = matches!(self, Playlists | Albums | Podcasts | VerifyUploadAlbums);
        let shelf = if first {
            let tabs = &data["contents"]["singleColumnBrowseResultsRenderer"]["tabs"];
            let all = tabs.as_array().ok_or(Error::Format("library.tabs"))?;
            let section = &crate::page::tab_content(tabs, 0)["sectionListRenderer"];
            // An unrelated tab or another section could hide the item being verified.
            if self.verifying() && checked_next_token(section)?.is_some() {
                return Err(Error::Format("library.sections"));
            }
            let mut rows = section["contents"].as_array();
            if rows.is_none() && !self.verifying() {
                rows = all.iter().find_map(|tab| {
                    tab["tabRenderer"]["content"]["sectionListRenderer"]["contents"].as_array()
                });
            }
            let rows = rows.ok_or(Error::Format("library.sections"))?;
            let key = if grid {
                "gridRenderer"
            } else {
                "musicShelfRenderer"
            };
            let mut shelf = None;
            let mut unknown = false;
            for row in rows {
                let group = match row.get("itemSectionRenderer") {
                    Some(group) => crate::page::contents(group)?,
                    None => std::slice::from_ref(row),
                };
                let mut candidates = group.iter().filter_map(|entry| entry.get(key));
                if let Some(candidate) = candidates.next() {
                    if self.verifying() && (shelf.is_some() || candidates.next().is_some()) {
                        return Err(Error::Format("library.shelf"));
                    }
                    shelf = Some(candidate);
                    if !self.verifying() {
                        break;
                    }
                }
                unknown |= group.iter().any(|entry| {
                    entry.get("messageRenderer").is_none()
                        && entry.get("musicNotifierShelfRenderer").is_none()
                });
            }
            match shelf {
                Some(shelf) => shelf,
                None if unknown || self.verifying() => return Err(Error::Format("library.shelf")),
                None => return Ok((&[], None)),
            }
        } else {
            &data["continuationContents"][if grid {
                "gridContinuation"
            } else {
                "musicShelfContinuation"
            }]
        };
        let mut rows = shelf[if grid { "items" } else { "contents" }]
            .as_array()
            .ok_or(Error::Format("library.items"))?
            .as_slice();
        if first && let Some((head, tail)) = rows.split_first() {
            let skip = match self {
                // The create button is optional. A real card can be first.
                Playlists => {
                    tile_playlist_id(&head[TILE]).is_none() && tile_browse_id(&head[TILE]).is_none()
                }
                Podcasts => tile_browse_id(&head[TILE]).is_none(),
                Songs | Uploads | VerifyUploadTracks => {
                    head[ROW]["thumbnail"]["musicIconBadgeRenderer"]["icon"]["iconType"]
                        == "MUSIC_SHUFFLE"
                }
                _ => false,
            };
            if skip {
                rows = tail;
            }
        }
        Ok((rows, checked_next_token(shelf)?))
    }
}

pub(super) fn artists(items: &[Value]) -> Result<Vec<Artist>> {
    items
        .iter()
        .filter_map(|v| v.get(ROW))
        .map(|v| {
            let mut artist = Artist {
                browse_id: Some(string(browse_id(v)).ok_or(Error::Format("artist.browseId"))?),
                name: string(&column(v, 0)[0]["text"]),
                thumbnails: images(thumbnails(v)),
                kind: match page_type(v) {
                    Some("MUSIC_PAGE_TYPE_USER_CHANNEL") => Some("channel".into()),
                    Some("MUSIC_PAGE_TYPE_ARTIST") => Some("artist".into()),
                    other => other.map(str::to_owned),
                },
                subscribers: count_label(&column(v, 1)[0]["text"])
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                ..Default::default()
            };
            menu_playlists(&mut artist, v);
            Ok(artist)
        })
        .collect()
}
