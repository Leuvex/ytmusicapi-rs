//! YouTube Music library collections and saved tracks.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// The collection methods share sorting and pagination. When song validation
// is enabled, the client retries short pages and keeps the longest response.

use super::artists::artist_albums;
use crate::{Album, Artist, Feedback, Playlist, PodcastSummary, Track, cards::parse};
use crate::{Error, Result, YTMusic, content::*, page::next_token};
use serde_json::{Value, json};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug)]
/// Порядок записей в медиатеке. Параметр `None` оставляет порядок сервиса.
pub enum LibraryOrder {
    /// По алфавиту.
    AToZ,
    /// В обратном алфавитном порядке.
    ZToA,
    /// Сначала недавно добавленные.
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
}
use Collection::*;

impl YTMusic {
    /// Загружает плейлисты из личной медиатеки.
    ///
    /// Передай `Some(25)` для первых страниц или `None` для всего списка. Содержимое каждого
    /// плейлиста запрашивай отдельно по `playlist_id`.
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
    /// Загружает сохраненные треки текущего аккаунта.
    ///
    /// С `validate_responses: true` нужен числовой лимит. Если ответ короче ожидаемого, клиент
    /// запрашивает страницу до четырех раз и сохраняет самый длинный вариант. Для всей
    /// медиатеки передай `None, false, None`.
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
    /// Загружает альбомы из медиатеки.
    ///
    /// Выбери порядок через `LibraryOrder` или оставь `None`. У карточки есть `browse_id` для
    /// `get_album`. Личные загрузки доступны через `get_library_upload_albums`.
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
    /// Показывает исполнителей, чья музыка есть в медиатеке.
    ///
    /// Для страницы исполнителя возьми `browse_id`. Список подписок доступен отдельно через
    /// `get_library_subscriptions`.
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
    /// Показывает исполнителей, на которых подписан аккаунт.
    ///
    /// Возьми `browse_id` нужной записи для `unsubscribe_artists`. Параметр `order` задает
    /// порядок выдачи.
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
    /// Показывает подкасты, сохраненные в медиатеке.
    ///
    /// Для запроса выпусков передай `podcast_id` выбранного шоу в `get_podcast`. Отдельные
    /// сохраненные выпуски доступны через `get_saved_episodes`.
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
    /// Загружает каналы подкастов из медиатеки.
    ///
    /// Для страницы канала используй `browse_id` из карточки и метод `get_channel`.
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
        read: fn(&[Value]) -> Result<Vec<T>>,
    ) -> Result<Vec<T>> {
        self.require_auth()?;
        if validate && limit.is_none() {
            return Err(Error::Invalid("validation requires a limit"));
        }
        let limit = limit.unwrap_or(usize::MAX);
        let mut body = json!({"browseId":id});
        if let Some(order) = order {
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
            let required = if validate {
                25.min(limit - results.len())
            } else {
                0
            };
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
                if complete {
                    break;
                }
            }
            let (items, next) = best.ok_or(Error::Format("library page"))?;
            if items.is_empty() && token.is_some() {
                break;
            }
            results.extend(items);
            let Some(next) = next.filter(|_| results.len() < limit) else {
                break;
            };
            if !seen.insert(next.clone()) {
                return Err(Error::PaginationLoop);
            }
            token = Some(next);
        }
        Ok(results)
    }

    /// Добавляет треки в медиатеку или убирает их оттуда.
    ///
    /// Передай непустой список токенов из `feedback_tokens.add` или `feedback_tokens.remove`.
    /// Для проверки результата смотри `is_processed` у каждой позиции.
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
    fn page(self, data: &Value, first: bool) -> Result<(&[Value], Option<&str>)> {
        let grid = matches!(self, Playlists | Albums | Podcasts);
        let shelf = if first {
            let tabs = data["contents"]["singleColumnBrowseResultsRenderer"]["tabs"]
                .as_array()
                .ok_or(Error::Format("library.tabs"))?;
            let sections = |i: usize| {
                &tabs.get(i).unwrap_or(&Value::Null)["tabRenderer"]["content"]["sectionListRenderer"]
                    ["contents"]
            };
            let rows = sections(0)
                .as_array()
                .or_else(|| sections(if tabs.len() < 3 { 1 } else { 2 }).as_array())
                .ok_or(Error::Format("library.sections"))?;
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
                shelf = group.iter().find_map(|entry| entry.get(key));
                if shelf.is_some() {
                    break;
                }
                unknown |= group.iter().any(|entry| {
                    entry.get("messageRenderer").is_none()
                        && entry.get("musicNotifierShelfRenderer").is_none()
                });
            }
            match shelf {
                Some(shelf) => shelf,
                None if unknown => return Err(Error::Format("library.shelf")),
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
                Songs | Uploads => {
                    head[ROW]["thumbnail"]["musicIconBadgeRenderer"]["icon"]["iconType"]
                        == "MUSIC_SHUFFLE"
                }
                _ => false,
            };
            if skip {
                rows = tail;
            }
        }
        Ok((rows, next_token(shelf)))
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
                subscribers: first_word(&column(v, 1)[0]["text"])
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                ..Default::default()
            };
            menu_playlists(&mut artist, v);
            Ok(artist)
        })
        .collect()
}
