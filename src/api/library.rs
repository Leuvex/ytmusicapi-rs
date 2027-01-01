//! YouTube Music library collections and saved tracks.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// The collection methods share sorting and pagination. When song validation
// is enabled, the client retries short pages and keeps the longest response.

use super::artists::artist_albums;
use super::{ReadReport, Reading};
use crate::{Album, Artist, Feedback, Playlist, PodcastSummary, Track, cards::parse};
use crate::{
    Error, Pager, Result, YTMusic,
    content::*,
    page::{Continuation, checked_next_token, checked_rows, continuation_items},
};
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

fn library_body(id: &str, order: Option<LibraryOrder>) -> Value {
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
    body
}

// Only collapse a prefix that repeats the previous suffix with the same occurrence IDs.
// Different entries of one video and rows lacking an occurrence ID must stay in order.
#[derive(Default)]
struct Boundary(Vec<(String, String)>);

fn occurrence(row: &Value) -> Option<(&str, &str)> {
    let row = row.get(ROW)?;
    let data = &row["playlistItemData"];
    let edit = menu(row)
        .iter()
        .map(|entry| {
            &entry["menuServiceItemRenderer"]["serviceEndpoint"]["playlistEditEndpoint"]["actions"]
                [0]
        })
        .find(|e| e["setVideoId"].is_string());
    let entry = data["playlistSetVideoId"]
        .as_str()
        .or_else(|| edit?["setVideoId"].as_str())?;
    let video = data["videoId"]
        .as_str()
        .or_else(|| edit?["removedVideoId"].as_str())
        .or_else(|| {
            linked_run(column(row, 0))["navigationEndpoint"]["watchEndpoint"]["videoId"].as_str()
        })?;
    check_id(entry, "entry ID").ok()?;
    valid_id(video).then_some((entry, video))
}

impl Boundary {
    fn trim<'a>(&self, rows: &'a [Value]) -> &'a [Value] {
        let Some((first, _)) = rows.first().and_then(occurrence) else {
            return rows;
        };
        let Some(start) = self.0.iter().position(|(id, _)| id == first) else {
            return rows;
        };
        let tail = &self.0[start..];
        if tail.len() <= rows.len()
            && tail
                .iter()
                .zip(rows)
                .all(|((id, video), row)| occurrence(row) == Some((id.as_str(), video.as_str())))
        {
            &rows[tail.len()..]
        } else {
            rows
        }
    }

    fn capture(rows: &[Value]) -> Self {
        let mut keys: Vec<_> = rows
            .iter()
            .rev()
            .map_while(occurrence)
            .map(|(id, v)| (id.to_owned(), v.to_owned()))
            .collect();
        keys.reverse();
        Self(keys)
    }
}

impl YTMusic {
    /// Reads a page of saved songs without retaining the whole library. Use `next_page` or
    /// `into_stream` for bounded memory. Only confirmed overlaps of entry IDs are removed.
    pub async fn get_library_songs_page(
        &self,
        order: Option<LibraryOrder>,
    ) -> Result<Pager<'_, Track>> {
        self.require_auth()?;
        let body = library_body("FEmusic_liked_videos", order);
        let data = self.browse_tracks(&body, None).await?;
        let (rows, token) = Songs.page(&data, true)?;
        let mut previous = Boundary::capture(rows);
        let mut page = Pager::new(self, body, track_list(rows, TrackList::Regular)?);
        page.follow(crate::page::Page::SavedSongs, token, move |rows| {
            let tracks = track_list(previous.trim(rows), TrackList::Regular)?;
            if !rows.is_empty() {
                previous = Boundary::capture(rows);
            }
            Ok(tracks)
        });
        Ok(page)
    }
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
        mode.finish(songs)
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
        mode.finish(items)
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
        let body = library_body(id, order);
        let mut boundary = Boundary::default();
        let mut results = Vec::new();
        let mut seen = HashSet::new();
        let mut token: Option<Continuation> = None;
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
                let data = match &token {
                    Some(next) => {
                        next.load(self, "browse", &body, matches!(kind, Songs))
                            .await?
                    }
                    None if matches!(kind, Songs) => self.browse_tracks(&body, None).await?,
                    None => self.post("browse", &body, None).await?,
                };
                let (rows, next) = kind.page(&data, token.is_none())?;
                let items = read(if matches!(kind, Songs) {
                    boundary.trim(rows)
                } else {
                    rows
                })?;
                let complete = items.len() >= required;
                let last_page = next.is_none();
                if best
                    .as_ref()
                    .is_none_or(|(v, _, _): &(Vec<T>, _, _)| items.len() > v.len())
                {
                    let tail = (matches!(kind, Songs) && !rows.is_empty())
                        .then(|| Boundary::capture(rows));
                    best = Some((items, next, tail));
                }
                if complete
                    || (last_page
                        && previous.as_ref().is_some_and(|prior| {
                            kind.page(prior, token.is_none())
                                .is_ok_and(|(last, _)| last == rows)
                        }))
                {
                    break;
                }
                previous = last_page.then_some(data);
            }
            let (items, next, tail) = best.ok_or(Error::Format("library page"))?;
            if let Some(tail) = tail {
                boundary = tail;
            }
            results.extend(items);
            let Some(next) = next.filter(|_| results.len() < limit) else {
                break;
            };
            if let Some(used) = token {
                seen.insert(used.token);
            }
            crate::page::check_continuation(&seen, &next.token, self.page_limit)?;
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

    // Only exact empty-state messages are evidence, and only in the matching unfiltered view.
    fn empty_upload_message(self, label: &str) -> bool {
        let normalized = label
            .trim()
            .trim_end_matches('.')
            .replace('’', "'")
            .to_lowercase();
        let plain = normalized.strip_suffix(" yet").unwrap_or(&normalized);
        match plain {
            "no uploads"
            | "no music uploaded"
            | "you haven't uploaded any music"
            | "you haven't uploaded music"
            | "you don't have any uploads"
            | "you have no uploads"
            | "you haven't uploaded anything"
            | "нет загрузок"
            | "вы пока не загрузили музыку"
            | "вы ещё не загрузили музыку" => true,
            "no songs"
            | "no uploaded songs"
            | "no songs uploaded"
            | "нет загруженных треков"
            | "you haven't uploaded any songs"
            | "you don't have any uploaded songs" => matches!(self, VerifyUploadTracks),
            "no albums"
            | "no uploaded albums"
            | "no albums uploaded"
            | "нет загруженных альбомов"
            | "you haven't uploaded any albums"
            | "you don't have any uploaded albums" => matches!(self, VerifyUploadAlbums),
            _ => false,
        }
    }

    fn page(self, data: &Value, first: bool) -> Result<(&[Value], Option<Continuation>)> {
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
                if self.verifying()
                    && row.get("itemSectionRenderer").is_some()
                    && row.as_object().is_some_and(|v| {
                        v.keys().any(|k| {
                            !matches!(k.as_str(), "itemSectionRenderer" | "trackingParams")
                        })
                    })
                {
                    return Err(Error::Format("upload.mixedSection"));
                }
                let group = match row.get("itemSectionRenderer") {
                    Some(group) => {
                        if self.verifying() && checked_next_token(group)?.is_some() {
                            return Err(Error::Format("library.sections"));
                        }
                        crate::page::contents(group)?
                    }
                    None => std::slice::from_ref(row),
                };
                if self.verifying()
                    && group
                        .iter()
                        .any(|r| r.get("continuationItemRenderer").is_some())
                {
                    return Err(Error::Format("library.sections"));
                }
                // An empty uploads tab can contain a single message, optionally inside an item section.
                // A generic notice is never sufficient evidence for an empty collection.
                if self.verifying()
                    && rows.len() == 1
                    && let [entry] = group
                    && let Some(notice) = entry
                        .get("musicNotifierShelfRenderer")
                        .or_else(|| entry.get("messageRenderer"))
                    && entry.as_object().is_some_and(|o| {
                        o.keys().filter(|k| k.as_str() != "trackingParams").count() == 1
                    })
                    && notice.get("contents").is_none()
                    && notice.get("items").is_none()
                    && checked_next_token(notice)?.is_none()
                {
                    let label = text(&notice["title"])
                        .or_else(|| text(&notice["text"]))
                        .or_else(|| notice["text"].as_str().map(str::to_owned))
                        .unwrap_or_default();
                    if self.empty_upload_message(&label) {
                        return Err(Error::Format("upload.emptyNotice"));
                    }
                    // An invitation to upload is not evidence on its own. Require an empty grid.
                    if matches!(self, VerifyUploadTracks)
                        && matches!(
                            label.trim().to_ascii_lowercase().trim_end_matches('.'),
                            "no results"
                                | "no results found"
                                | "upload music"
                                | "upload your music"
                        )
                    {
                        return Err(Error::Format("upload.notice"));
                    }
                    return Err(Error::Format(if label.trim().is_empty() {
                        "upload.missingLabel"
                    } else if entry.get("messageRenderer").is_none() {
                        "upload.notifier"
                    } else if label.to_lowercase().contains("загруз") {
                        "upload.messageLocalized"
                    } else if label.to_ascii_lowercase().contains("upload") {
                        "upload.messageUpload"
                    } else {
                        "upload.messageOther"
                    }));
                }
                if self.verifying()
                    && group.iter().any(|r| {
                        r.get("messageRenderer").is_some()
                            || r.get("musicNotifierShelfRenderer").is_some()
                    })
                {
                    return Err(Error::Format("upload.ambiguousNotice"));
                }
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
                None if self.verifying() && rows.is_empty() => {
                    return Err(Error::Format("upload.noSections"));
                }
                None if unknown || self.verifying() => return Err(Error::Format("library.shelf")),
                None => return Ok((&[], None)),
            }
        } else {
            let (page, rows) = continuation_items(
                data,
                if grid {
                    "gridContinuation"
                } else {
                    "musicShelfContinuation"
                },
            )?;
            return checked_rows(page, rows);
        };
        let rows = shelf[if grid { "items" } else { "contents" }]
            .as_array()
            .ok_or(Error::Format("library.items"))?
            .as_slice();
        let (mut rows, token) = checked_rows(shelf, rows)?;
        if let Some((head, tail)) = rows.split_first() {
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
        Ok((rows, token))
    }
}

pub(super) fn artists(items: &[Value]) -> Result<Vec<Artist>> {
    items
        .iter()
        .filter_map(|v| v.get(ROW))
        .map(|v| {
            let mut artist = Artist {
                browse_id: Some(string(browse_id(v)).ok_or(Error::Format("artist.browseId"))?),
                name: text(column_text(v, 0)),
                thumbnails: images(thumbnails(v)),
                kind: match page_type(v) {
                    Some("MUSIC_PAGE_TYPE_USER_CHANNEL") => Some("channel".into()),
                    Some("MUSIC_PAGE_TYPE_ARTIST") => Some("artist".into()),
                    other => other.map(str::to_owned),
                },
                subscribers: subscriber_count(column_text(v, 1)),
                ..Default::default()
            };
            menu_playlists(&mut artist, v);
            Ok(artist)
        })
        .collect()
}
