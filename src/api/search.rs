//! YouTube Music search and query suggestions.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// `search` encodes the scope and filters, then parses the matching results tab.
// History suggestions include the feedback token needed to remove them.

use crate::{
    Album, Artist, Card, EpisodeSummary, Feedback, Playlist, PodcastSummary, SearchCorrection,
    SearchResults, Suggestion, TextRun, Track, VideoType,
};
use crate::{
    Error, Pager, Result, YTMusic,
    content::*,
    page::{Page, contents},
};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Тип результатов поиска. Без фильтра сервис может вернуть сразу несколько типов
/// карточек.
pub enum Filter {
    /// Альбомы.
    Albums,
    /// Исполнители.
    Artists,
    /// Все типы плейлистов.
    Playlists,
    /// Пользовательские плейлисты.
    CommunityPlaylists,
    /// Редакционные плейлисты.
    FeaturedPlaylists,
    /// Треки.
    Songs,
    /// Видео.
    Videos,
    /// Профили пользователей.
    Profiles,
    /// Подкасты.
    Podcasts,
    /// Выпуски подкастов.
    Episodes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Раздел аккаунта для поиска. Оба варианта требуют сессии.
pub enum Scope {
    /// Поиск в медиатеке. Фильтры `CommunityPlaylists` и `FeaturedPlaylists` недоступны.
    Library,
    /// Поиск в личных загрузках. Оставь `filter: None`.
    Uploads,
}

#[derive(Debug, Clone, Copy)]
/// Фильтр, область и размер выдачи для `YTMusic::search`.
pub struct SearchOptions {
    /// Один тип результатов. По умолчанию поиск по всем типам.
    pub filter: Option<Filter>,
    /// Где искать. При `None` поиск идет по всему каталогу.
    pub scope: Option<Scope>,
    /// Сколько результатов запрашивать при загрузке следующих страниц. По умолчанию 20.
    pub limit: usize,
    /// При `true` искать исходный запрос без исправлений. По умолчанию `false`.
    pub ignore_spelling: bool,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            filter: None,
            scope: None,
            limit: 20,
            ignore_spelling: false,
        }
    }
}

impl Filter {
    fn spec(self) -> (&'static str, &'static str) {
        match self {
            Self::Songs => ("song", "II"),
            Self::Videos => ("video", "IQ"),
            Self::Albums => ("album", "IY"),
            Self::Artists => ("artist", "Ig"),
            Self::Playlists => ("playlist", "Io"),
            Self::Profiles => ("profile", "JY"),
            Self::Podcasts => ("podcast", "JQ"),
            Self::Episodes => ("episode", "JI"),
            Self::FeaturedPlaylists => ("playlist", "Dg"),
            Self::CommunityPlaylists => ("playlist", "EA"),
        }
    }
}

impl SearchOptions {
    // WEB_REMIX search params are already encoded. See the filter matrix in tests/integration/search.rs.
    fn params(self) -> Result<Option<String>> {
        use Filter::*;
        let exact = self.ignore_spelling;
        let params = match (self.scope, self.filter) {
            (Some(Scope::Uploads), Some(_)) => {
                return Err(Error::Invalid("uploads do not support filters"));
            }
            (Some(Scope::Library), Some(CommunityPlaylists | FeaturedPlaylists)) => {
                return Err(Error::Invalid("playlist category in library"));
            }
            (Some(Scope::Uploads), None) => "agIYAw%3D%3D".into(),
            (Some(Scope::Library), None) => "agIYBA%3D%3D".into(),
            (Some(Scope::Library), Some(f)) => {
                format!("EgWKAQ{}AWoKEAUQCRADEAoYBA%3D%3D", f.spec().1)
            }
            (None, None) if exact => "EhGKAQ4IARABGAEgASgAOAFAAUICCAE%3D".into(),
            (None, None) => return Ok(None),
            (None, Some(Playlists)) => {
                let tail = if exact {
                    "MABCAggBagoQBBADEAkQBRAK"
                } else {
                    "MABqChAEEAMQCRAFEAo%3D"
                };
                format!("Eg-KAQwIABAAGAAgACgB{tail}")
            }
            (None, Some(f @ (CommunityPlaylists | FeaturedPlaylists))) => {
                let tail = if exact {
                    "BQgIIAWoMEA4QChADEAQQCRAF"
                } else {
                    "BagwQDhAKEAMQBBAJEAU%3D"
                };
                format!("EgeKAQQoA{}{tail}", f.spec().1)
            }
            (None, Some(f)) => {
                let tail = if exact {
                    "AUICCAFqDBAOEAoQAxAEEAkQBQ%3D%3D"
                } else {
                    "AWoMEA4QChADEAQQCRAF"
                };
                format!("EgWKAQ{}{tail}", f.spec().1)
            }
        };
        Ok(Some(params))
    }
}

fn check_search_rows(rows: &[Value], renderers: &[&str], field: &'static str) -> Result<()> {
    // Keep optional notices, but never turn an entirely unknown page into zero hits.
    if !rows.is_empty()
        && !rows.iter().any(|row| {
            renderers
                .iter()
                .chain(&[
                    "messageRenderer",
                    "didYouMeanRenderer",
                    "showingResultsForRenderer",
                    "continuationItemRenderer",
                ])
                .any(|key| row.get(*key).is_some())
        })
    {
        return Err(Error::Format(field));
    }
    Ok(())
}

fn search_contents(response: &Value) -> Result<Option<&Value>> {
    if let Some(data) = response.get("contents") {
        return Ok(Some(data));
    }
    if metadata_only(response) {
        return Ok(None);
    }
    Err(Error::Format("search.contents"))
}

fn search_correction(section: &Value) -> Option<SearchCorrection> {
    for (key, applied) in [
        ("showingResultsForRenderer", true),
        ("didYouMeanRenderer", false),
    ] {
        let Some(notice) = find_object(section, key) else {
            continue;
        };
        let query = text(&notice["correctedQuery"]).or_else(|| {
            ["correctedQueryEndpoint", "navigationEndpoint"]
                .iter()
                .find_map(|endpoint| {
                    notice[*endpoint]["searchEndpoint"]["query"]
                        .as_str()
                        .filter(|s| !s.trim().is_empty())
                        .map(str::to_owned)
                })
        });
        if let Some(query) = query {
            return Some(SearchCorrection { query, applied });
        }
    }
    None
}

impl YTMusic {
    /// Ищет музыку, плейлисты, профили и подкасты по строке `query`.
    ///
    /// Выбери вариант [`Card`] или вызови [`Card::track`]. Для трека пригодится `video_id`, для альбома и
    /// исполнителя `browse_id`. Фильтр или поиск по загрузкам включает догрузку страниц до
    /// `limit`. Для личного поиска нужна сессия.
    pub async fn search(&self, query: &str, options: SearchOptions) -> Result<Vec<Card>> {
        Ok(self.search_results(query, options, None).await?.items)
    }

    /// Ищет музыку и показывает, предложил ли сервис исправление или применил его.
    ///
    /// `query` содержит исходную строку. В `correction` лежат `query` и `applied`
    /// либо `None`, если исправления нет. `results` совпадает с выдачей [`Self::search`].
    /// Использует те же [`SearchOptions`] и не повторяет поиск по предложенному тексту.
    pub async fn search_with_corrections(
        &self,
        query: &str,
        options: SearchOptions,
    ) -> Result<SearchResults> {
        let mut correction = None;
        let results = self
            .search_results(query, options, Some(&mut correction))
            .await?;
        Ok(SearchResults {
            query: query.to_owned(),
            correction,
            results: results.items,
        })
    }

    /// Загружает только первую страницу поиска. `options.limit` здесь не используется.
    /// Для продолжения выбери фильтр или поиск по загрузкам. Клиент сохраняет запрос,
    /// параметры и категорию каждого раздела для [`Pager::next_page`].
    pub async fn search_page(
        &self,
        query: &str,
        options: SearchOptions,
    ) -> Result<Pager<'_, Card>> {
        self.search_results(
            query,
            SearchOptions {
                limit: 0,
                ..options
            },
            None,
        )
        .await
    }

    async fn search_results(
        &self,
        query: &str,
        options: SearchOptions,
        correction: Option<&mut Option<SearchCorrection>>,
    ) -> Result<Pager<'_, Card>> {
        if query.trim().is_empty() {
            return Err(Error::Invalid("search query"));
        }
        let mut body = json!({"query":query});
        if let Some(params) = options.params()? {
            body["params"] = params.into();
        }
        if options.scope.is_some() {
            self.require_auth()?;
        }
        let response = self.post("search", &body, None).await?;
        let mut results = Pager::new(self, body, Vec::new());
        let Some(mut data) = search_contents(&response)? else {
            return Ok(results);
        };
        if let Some(tabs) = data.get("tabbedSearchResultsRenderer") {
            let index = match (options.filter, options.scope) {
                (None, Some(Scope::Library)) => 1,
                (None, Some(Scope::Uploads)) => 2,
                _ => 0,
            };
            data = &tabs["tabs"][index]["tabRenderer"]["content"];
        }
        if let Some(out) = correction {
            *out = search_correction(&data["sectionListRenderer"]);
        }
        let filter = options.filter.map(|f| f.spec().0);
        let kind = if options.scope == Some(Scope::Uploads) {
            Some("upload")
        } else {
            filter
        };
        let rows = contents(&data["sectionListRenderer"])?;
        check_search_rows(
            rows,
            &[
                "musicCardShelfRenderer",
                "musicShelfRenderer",
                "itemSectionRenderer",
            ],
            "search.sections",
        )?;
        let single_shelf = rows
            .iter()
            .filter(|row| row.get("musicShelfRenderer").is_some())
            .nth(1)
            .is_none();
        for row in rows {
            let (shelf, items, category) = if let Some(card) = row.get("musicCardShelfRenderer") {
                results.items.push(self.top_result(card)?);
                let mut items = if card.get("contents").is_some() {
                    contents(card)?
                } else {
                    &[]
                };
                let message = items.first().and_then(|r| r.get("messageRenderer"));
                if message.is_some() {
                    items = &items[1..];
                }
                (card, items, message.and_then(|m| text(&m["text"])))
            } else if let Some(shelf) = row
                .get("musicShelfRenderer")
                .or_else(|| row.get("itemSectionRenderer"))
            {
                let category = text(&shelf["title"]);
                // Empty library categories may contain just a title and a divider.
                if options.scope == Some(Scope::Library)
                    && row.get("musicShelfRenderer").is_some()
                    && shelf.get("title").is_some()
                    && shelf.get("shelfDivider").is_some()
                    && shelf.get("contents").is_none()
                    && shelf.get("continuations").is_none()
                {
                    continue;
                }
                let items = contents(shelf)?;
                if let Some(wanted) = filter {
                    // Shelf headings often use a different word than the singular card label.
                    let kind = items
                        .iter()
                        .filter_map(|row| row.get(ROW))
                        .find_map(|v| infer_kind(search_browse_id(v), search_tap(v)));
                    let matches = match (kind, wanted) {
                        (Some("artist"), "profile") => true, // Both can have a UC browse ID.
                        (Some(actual), _) => actual == wanted,
                        (None, _) => category
                            .as_deref()
                            .is_none_or(|s| self.labels.matches(wanted, s, single_shelf)),
                    };
                    if !matches {
                        continue;
                    }
                }
                (shelf, items, category)
            } else {
                continue;
            };
            let parse = move |rows: &[Value], category: Option<&str>| {
                check_search_rows(rows, &[ROW], "search.items")?;
                rows.iter()
                    .filter_map(|r| r.get(ROW))
                    .map(|v| search_item(v, kind, category))
                    .collect::<Result<Vec<_>>>()
            };
            results.items.extend(parse(items, category.as_deref())?);
            if kind.is_some()
                && let Some(token) = Page::Search.token(shelf)
            {
                results.follow(Page::Search, Some(token), move |rows| {
                    parse(rows, category.as_deref())
                });
                results.fill(options.limit).await?;
            }
        }
        Ok(results)
    }

    /// Подбирает продолжения поисковой строки.
    ///
    /// В каждой подсказке есть `text`, `runs`,
    /// `from_history` и `feedback_token`. Для удаления подсказки сохрани весь объект.
    pub async fn get_search_suggestions(&self, query: &str) -> Result<Vec<Suggestion>> {
        let response = self
            .post(
                "music/get_search_suggestions",
                &json!({"input":query}),
                None,
            )
            .await?;
        let Some(data) = search_contents(&response)? else {
            return Ok(Vec::new());
        };
        let sections = data
            .as_array()
            .ok_or(Error::Format("suggestions.contents"))?;
        let Some(section) = sections.first() else {
            return Ok(Vec::new());
        };
        let group = section.get("searchSuggestionsSectionRenderer");
        let mut rows = group.map(contents).transpose()?.unwrap_or_default();
        if rows.is_empty() && (group.is_none() || section.get("sectionListRenderer").is_some()) {
            let groups = contents(&section["sectionListRenderer"])?;
            let Some(group) = groups.first() else {
                return Ok(Vec::new());
            };
            rows = contents(&group["musicShelfRenderer"])?;
        }
        let mut suggestions = Vec::new();
        for row in rows {
            let history = row.get("historySuggestionRenderer");
            let Some(v) = history.or_else(|| row.get("searchSuggestionRenderer")) else {
                continue;
            };
            let text = v["navigationEndpoint"]["searchEndpoint"]["query"]
                .as_str()
                .ok_or(Error::Format("suggestion.query"))?;
            let token = history
                .and_then(|h| h["serviceEndpoint"]["feedbackEndpoint"]["feedbackToken"].as_str());
            suggestions.push(Suggestion {
                text: text.to_owned(),
                from_history: history.is_some(),
                feedback_token: token.map(str::to_owned),
                runs: list(&v["suggestion"]["runs"])
                    .iter()
                    .map(|r| TextRun {
                        text: string(&r["text"]),
                        ..Default::default()
                    })
                    .collect(),
            });
        }
        Ok(suggestions)
    }

    fn top_result(&self, card: &Value) -> Result<Card> {
        let runs = &card["subtitle"]["runs"];
        let name = title(card);
        let kind = infer_kind(browse_id(name).as_str(), &card["onTap"])
            .or_else(|| {
                runs[0]["text"]
                    .as_str()
                    .map(|label| self.labels.kind(label))
            })
            .ok_or(Error::Format("search.subtitle"))?;
        let category = text(&card["header"]["musicCardShelfHeaderBasicRenderer"]["title"]);
        let thumbnails = images(thumbnails(card));
        let meta = list(runs).get(2..).unwrap_or_default();
        let title = string(&name["text"]);
        let browse_id = string(browse_id(name));
        Ok(match kind {
            "artist" => Card::Artist(Artist {
                name: title,
                browse_id,
                category,
                thumbnails,
                subscribers: first_word(&runs[2]["text"]).map(str::to_owned),
                ..Default::default()
            }),
            "song" | "video" => {
                let mut track = Track {
                    title,
                    category,
                    thumbnails,
                    video_id: string(&card["onTap"]["watchEndpoint"]["videoId"]),
                    video_type: string(video_type(&card["onTap"])),
                    ..Default::default()
                };
                song_runs(&mut track, meta, false);
                song_menu(&mut track, card);
                if kind == "song" {
                    Card::Song(track)
                } else {
                    Card::Video(track)
                }
            }
            "album" => {
                let mut album = Album {
                    title,
                    category,
                    thumbnails,
                    browse_id,
                    audio_playlist_id: playlist_id(
                        &card["buttons"][0]["buttonRenderer"]["command"],
                    )
                    .map(str::to_owned),
                    ..Default::default()
                };
                album_runs(&mut album, meta, false);
                Card::Album(album)
            }
            "playlist" => Card::Playlist(Playlist {
                title,
                category,
                thumbnails,
                playlist_id: string(menu_playlist_id(card))
                    .or_else(|| browse_id.as_deref()?.strip_prefix("VL").map(str::to_owned)),
                browse_id,
                authors: meta.iter().step_by(2).map(credit).collect(),
                ..Default::default()
            }),
            "episode" => {
                let tap = play(&card["thumbnailOverlay"]);
                Card::Episode(EpisodeSummary {
                    title,
                    category,
                    thumbnails,
                    browse_id,
                    video_id: string(&tap["watchEndpoint"]["videoId"]),
                    video_type: string(video_type(tap)),
                    date: string(&runs[2]["text"]),
                    podcast: runs.get(4).map(credit),
                    ..Default::default()
                })
            }
            _ => Card::Unknown(card.clone()),
        })
    }
}

fn search_browse_id(v: &Value) -> Option<&str> {
    browse_id(v)
        .as_str()
        .or_else(|| browse_id(&column(v, 0)[0]).as_str())
}

fn search_tap(data: &Value) -> &Value {
    let tap = play(&data["overlay"]);
    if !tap.is_null() {
        tap
    } else if data["navigationEndpoint"]["watchEndpoint"].is_object() {
        &data["navigationEndpoint"]
    } else {
        &column(data, 0)[0]["navigationEndpoint"]
    }
}

fn infer_kind(id: Option<&str>, tap: &Value) -> Option<&'static str> {
    if let Some(id) = id {
        return [
            ("VM", "playlist"),
            ("RD", "playlist"),
            ("VL", "playlist"),
            ("MPLA", "artist"),
            ("MPRE", "album"),
            ("MPSP", "podcast"),
            ("MPED", "episode"),
            ("UC", "artist"),
        ]
        .into_iter()
        .find_map(|(prefix, kind)| id.starts_with(prefix).then_some(kind));
    }
    match VideoType::from(video_type(tap).as_str()?) {
        VideoType::Audio => Some("song"),
        VideoType::PodcastEpisode => Some("episode"),
        VideoType::OfficialVideo | VideoType::UserVideo => Some("video"),
        VideoType::Unknown(_) => None,
    }
}

fn search_item(v: &Value, filter: Option<&str>, category: Option<&str>) -> Result<Card> {
    let name = &column(v, 0)[0];
    let title = Some(
        name["text"]
            .as_str()
            .ok_or(Error::Format("search.title"))?
            .to_owned(),
    );
    let tap = if filter == Some("upload") {
        &name["navigationEndpoint"]
    } else {
        search_tap(v)
    };
    let browse_id = search_browse_id(v).map(str::to_owned);
    let kind = if filter == Some("upload") {
        match &browse_id {
            Some(id) if id.contains("artist") => Some("artist"),
            Some(_) => Some("album"),
            None => Some("song"),
        }
    } else {
        filter
            .or_else(|| infer_kind(browse_id.as_deref(), tap))
            .or_else(|| browse_id.is_none().then_some("video"))
    };
    let runs = column(v, 1);
    let meta = || {
        runs.as_array()
            .ok_or(Error::Format("search.flexColumns[1]"))
    };
    let offset = if filter.is_none() { 2 } else { 0 };
    let category = category.map(str::to_owned);
    let thumbnails = images(thumbnails(v));
    let available =
        Some(v["musicItemRendererDisplayPolicy"] != "MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT");
    Ok(match kind {
        Some("artist") => {
            let mut artist = Artist {
                name: title,
                browse_id,
                category,
                thumbnails,
                ..Default::default()
            };
            menu_playlists(&mut artist, v);
            Card::Artist(artist)
        }
        Some("album") => {
            let mut album = Album {
                title,
                browse_id,
                category,
                thumbnails,
                ..Default::default()
            };
            if filter == Some("upload") {
                album.artist = string(&runs[2]["text"]);
                album.release_date = string(&runs[4]["text"]);
            } else {
                album.kind = string(&runs[0]["text"]);
                album.audio_playlist_id = playlist_id(tap).map(str::to_owned);
                album.is_explicit = Some(explicit(&v["badges"]));
                album_runs(&mut album, meta()?, true);
                album_runs(&mut album, list(column(v, 2)), false);
            }
            Card::Album(album)
        }
        Some("playlist") => {
            let author = list(runs).len() == offset + 3;
            let count = &runs[offset + if author { 2 } else { 0 }]["text"];
            Card::Playlist(Playlist {
                title,
                category,
                thumbnails,
                playlist_id: browse_id
                    .as_deref()
                    .map(|id| id.strip_prefix("VL").unwrap_or(id).to_owned()),
                browse_id,
                track_count: number(count),
                authors: if author {
                    vec![credit(&runs[offset])]
                } else {
                    Vec::new()
                },
                ..Default::default()
            })
        }
        Some("profile") => Card::Profile(Artist {
            name: title,
            handle: string(&runs[2]["text"]),
            browse_id,
            category,
            thumbnails,
            ..Default::default()
        }),
        Some("podcast") => Card::Podcast(PodcastSummary {
            title,
            browse_id,
            category,
            thumbnails,
            channel: runs.get(offset).map(credit),
            podcast_id: playlist_id(tap).map(str::to_owned),
        }),
        Some("song" | "video") => {
            let mut track = Track {
                title,
                category,
                thumbnails,
                video_id: string(&tap["watchEndpoint"]["videoId"]),
                video_type: string(video_type(tap)),
                playlist_id: playlist_id(tap).map(str::to_owned),
                is_available: available,
                ..Default::default()
            };
            if filter == Some("upload") {
                song_runs(&mut track, list(runs), false);
            } else {
                song_runs(&mut track, meta()?, true);
                song_runs(&mut track, list(column(v, 2)), false);
            }
            song_menu(&mut track, v);
            if kind == Some("song") {
                track.is_explicit = Some(explicit(&v["badges"]));
                Card::Song(track)
            } else {
                Card::Video(track)
            }
        }
        Some("episode") => {
            let dated = list(runs).len() > offset + 1;
            Card::Episode(EpisodeSummary {
                title,
                browse_id,
                category,
                thumbnails,
                live: Some(v["badges"][0]["liveBadgeRenderer"].is_object()),
                date: if dated {
                    string(&runs[offset]["text"])
                } else {
                    None
                },
                podcast: runs.get(offset + if dated { 2 } else { 0 }).map(credit),
                video_id: string(&tap["watchEndpoint"]["videoId"]),
                video_type: string(video_type(tap)),
                is_available: available,
                ..Default::default()
            })
        }
        _ => Card::Unknown(v.clone()),
    })
}

impl YTMusic {
    /// Удаляет выбранные запросы из истории поиска текущего аккаунта.
    ///
    /// Передай список из `get_search_suggestions`. Индексы начинаются с
    /// нуля. `None` выбирает все записи с токеном. Если в списке нет истории, вернется
    /// `Error::Invalid`. Результат `true` подтверждает обработку первого токена.
    pub async fn remove_search_suggestions(
        &self,
        suggestions: &[Suggestion],
        indices: Option<&[usize]>,
    ) -> Result<bool> {
        let data = self
            .remove_search_suggestions_detailed(suggestions, indices)
            .await?;
        Ok(data.first().and_then(|item| item.is_processed) == Some(true))
    }

    /// Возвращает результаты в порядке ответа сервиса. Отсутствие результата не подтверждает удаление.
    pub async fn remove_search_suggestions_detailed(
        &self,
        suggestions: &[Suggestion],
        indices: Option<&[usize]>,
    ) -> Result<Vec<Feedback>> {
        if !suggestions.iter().any(|s| s.from_history) {
            return Err(Error::Invalid("no suggestions from history"));
        }
        let mut tokens = Vec::new();
        if let Some(indices) = indices {
            for &i in indices {
                let item = suggestions
                    .get(i)
                    .ok_or(Error::Invalid("suggestion index"))?;
                if let Some(token) = item.feedback_token.as_deref() {
                    tokens.push(token);
                }
            }
        } else {
            tokens.extend(
                suggestions
                    .iter()
                    .filter_map(|v| v.feedback_token.as_deref()),
            );
        }
        if tokens.is_empty() {
            return Ok(Vec::new());
        }
        self.edit_song_library_status(&tokens).await
    }
}
