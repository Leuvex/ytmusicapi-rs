//! YouTube Music search and query suggestions.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// `search` encodes the scope and filters, then parses the matching results tab.
// History suggestions include the feedback token needed to remove them.

use super::{ReadReport, Reading};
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
/// Result category for a filtered search.
pub enum Filter {
    /// Albums.
    Albums,
    /// Artists.
    Artists,
    /// All playlist categories.
    Playlists,
    /// Community playlists.
    CommunityPlaylists,
    /// Editorial playlists.
    FeaturedPlaylists,
    /// Songs.
    Songs,
    /// Videos.
    Videos,
    /// User profiles.
    Profiles,
    /// Podcasts.
    Podcasts,
    /// Podcast episodes.
    Episodes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Personal collection to search. Requires a session.
pub enum Scope {
    /// Search saved library items.
    Library,
    /// Search personal uploads. Category filters are unavailable in this scope.
    Uploads,
}

#[derive(Debug, Clone, Copy)]
/// Category, scope and pagination settings for a search.
pub struct SearchOptions {
    /// A single category, or `None` for mixed results.
    pub filter: Option<Filter>,
    /// Where to search. `None` searches the public catalog.
    pub scope: Option<Scope>,
    /// Target number of results for searches with continuations. Whole pages are kept. Defaults to
    /// 20.
    pub limit: usize,
    /// Disable automatic spelling correction.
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
    // The second value is the varying fragment of the search filter chip params.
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

fn search_notice(row: &Value) -> bool {
    [
        "messageRenderer",
        "didYouMeanRenderer",
        "showingResultsForRenderer",
        "continuationItemRenderer",
    ]
    .iter()
    .any(|key| row.get(*key).is_some())
}

fn check_search_rows(rows: &[Value], renderers: &[&str], field: &'static str) -> Result<()> {
    // Keep optional notices, but never turn an entirely unknown page into zero hits.
    if !rows.is_empty()
        && !rows
            .iter()
            .any(|row| search_notice(row) || renderers.iter().any(|key| row.get(*key).is_some()))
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
    /// Searches the catalog or a personal collection. Use `video_id` for tracks and `browse_id`
    /// for albums and artists. Filtered searches and uploads can follow continuations up to
    /// `limit`. Malformed continuations return [`Error::Format`]. Personal searches require a session.
    pub async fn search(&self, query: &str, options: SearchOptions) -> Result<Vec<Card>> {
        Ok(self
            .search_results(query, options, None, Reading::Normal)
            .await?
            .items)
    }

    /// Displays usable hits and reports malformed cards across all requested pages.
    pub async fn search_with_report(
        &self,
        query: &str,
        options: SearchOptions,
    ) -> Result<ReadReport<Vec<Card>>> {
        let mode = Reading::report();
        let page = self
            .search_results(query, options, None, mode.clone())
            .await?;
        mode.finish(page.items)
    }

    /// Returns results and any proposed or applied spelling correction in one request sequence.
    /// Does not run a second search for the corrected text.
    pub async fn search_with_corrections(
        &self,
        query: &str,
        options: SearchOptions,
    ) -> Result<SearchResults> {
        let mut correction = None;
        let results = self
            .search_results(query, options, Some(&mut correction), Reading::Normal)
            .await?;
        Ok(SearchResults {
            query: query.to_owned(),
            correction,
            results: results.items,
        })
    }

    /// Loads the first page regardless of `options.limit`. Use a filter or the uploads scope for
    /// pagination. [`Pager::next_page`] reuses the query and section metadata.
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
            Reading::Normal,
        )
        .await
    }

    async fn search_results(
        &self,
        query: &str,
        options: SearchOptions,
        correction: Option<&mut Option<SearchCorrection>>,
        mode: Reading,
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
            data = crate::page::tab_content(&tabs["tabs"], index);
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
        let parse = move |rows: &[Value], category: Option<&str>, mode: &Reading| {
            check_search_rows(rows, &[ROW], "search.items")?;
            let mut hits = Vec::new();
            for row in rows {
                if let Some(v) = row.get(ROW) {
                    if channel_matches(kind, row_page_type(v)) {
                        hits.extend(mode.row(search_item(v, kind, category))?);
                    }
                } else if !search_notice(row) {
                    mode.skip("search.row");
                }
            }
            Ok::<_, Error>(hits)
        };
        let mut shelves = Vec::new();
        let mut remaining = 0;
        for row in rows {
            let mut cards = Vec::new();
            let (shelf, items, category) = if let Some(card) = row.get("musicCardShelfRenderer") {
                if channel_matches(
                    kind,
                    page_type(title_link(card)).or_else(|| page_type(card)),
                ) {
                    cards.extend(mode.row(self.top_result(card))?);
                }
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
                        .filter(|v| channel_matches(filter, row_page_type(v)))
                        .find_map(row_kind);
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
                if !search_notice(row) {
                    mode.skip("search.section");
                }
                continue;
            };
            let (items, token) = if kind.is_some() {
                crate::page::feed_rows(shelf, items)?
            } else {
                (items, None)
            };
            cards.extend(parse(items, category.as_deref(), &mode)?);
            remaining += cards.len();
            shelves.push((cards, token, category));
        }
        // Count all first pages before fetching more, keeping each shelf together.
        for (cards, token, category) in shelves {
            remaining -= cards.len();
            results.items.extend(cards);
            if token.is_some() {
                let mode = mode.clone();
                results.follow(Page::Search, token, move |rows| {
                    parse(rows, category.as_deref(), &mode)
                });
                results
                    .fill(options.limit.saturating_sub(remaining))
                    .await?;
            }
        }
        Ok(results)
    }

    /// Lists completions for a query prefix. Keep the full suggestions to remove history entries
    /// later.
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
        let mut rows = Vec::new();
        for section in sections {
            if let Some(group) = section.get("searchSuggestionsSectionRenderer") {
                rows.extend(contents(group)?);
            }
            if let Some(group) = section.get("sectionListRenderer") {
                for shelf in contents(group)? {
                    if let Some(shelf) = shelf.get("musicShelfRenderer") {
                        rows.extend(contents(shelf)?);
                    }
                }
            }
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
        let name = title_link(card);
        let tap = card
            .get("onTap")
            .filter(|t| t["watchEndpoint"].is_object())
            .unwrap_or(&name["navigationEndpoint"]);
        let id = tile_browse_id(card);
        let kind = match infer_kind(id, page_type(name).or_else(|| page_type(card)), tap) {
            Some(kind) => kind,
            None => {
                let label = runs[0]["text"]
                    .as_str()
                    .ok_or(Error::Format("search.subtitle"))?;
                let Some(kind) = self.labels.kind(label) else {
                    return Ok(Card::Unknown(card.clone()));
                };
                kind
            }
        };
        let category = text(&card["header"]["musicCardShelfHeaderBasicRenderer"]["title"]);
        let thumbnails = images(thumbnails(card));
        let meta = list(runs).get(2..).unwrap_or_default();
        let title = text(&card["title"]);
        let browse_id = id.map(str::to_owned);
        Ok(match kind {
            "profile" => Card::Profile(Artist {
                name: title,
                browse_id,
                category,
                thumbnails,
                handle: string(&runs[2]["text"]),
                ..Default::default()
            }),
            "artist" => Card::Artist(Artist {
                name: title,
                browse_id,
                category,
                thumbnails,
                subscribers: count_label(&runs[2]["text"]).map(str::to_owned),
                ..Default::default()
            }),
            "song" | "video" => {
                let mut track = Track {
                    title,
                    category,
                    thumbnails,
                    video_id: string(&tap["watchEndpoint"]["videoId"]),
                    video_type: string(video_type(tap)),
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
                    audio_playlist_id: list(&card["buttons"])
                        .iter()
                        .find_map(|b| playlist_id(&b["buttonRenderer"]["command"]))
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
        .or_else(|| browse_id(linked_run(column(v, 0))).as_str())
}

fn search_tap(data: &Value) -> &Value {
    let tap = play(&data["overlay"]);
    if !tap.is_null() {
        tap
    } else if data["navigationEndpoint"]["watchEndpoint"].is_object() {
        &data["navigationEndpoint"]
    } else {
        &linked_run(column(data, 0))["navigationEndpoint"]
    }
}

fn row_page_type(row: &Value) -> Option<&str> {
    page_type(row).or_else(|| page_type(linked_run(column(row, 0))))
}

fn channel_matches(filter: Option<&str>, page: Option<&str>) -> bool {
    !matches!(
        (filter, page),
        (Some("profile"), Some("MUSIC_PAGE_TYPE_ARTIST"))
            | (Some("artist"), Some("MUSIC_PAGE_TYPE_USER_CHANNEL"))
    )
}

fn row_kind(row: &Value) -> Option<&'static str> {
    infer_kind(search_browse_id(row), row_page_type(row), search_tap(row))
}

fn infer_kind(id: Option<&str>, kind: Option<&str>, tap: &Value) -> Option<&'static str> {
    match kind {
        Some("MUSIC_PAGE_TYPE_USER_CHANNEL") => return Some("profile"),
        Some("MUSIC_PAGE_TYPE_ARTIST") => return Some("artist"),
        _ => {}
    }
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
    let name = linked_run(column(v, 0));
    let title = Some(text(column_text(v, 0)).ok_or(Error::Format("search.title"))?);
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
            .or_else(|| row_kind(v))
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
                live: Some(
                    list(&v["badges"])
                        .iter()
                        .any(|b| b["liveBadgeRenderer"].is_object()),
                ),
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
    /// Removes history entries by zero-based index. With `None`, requires at least one history
    /// entry and sends all history tokens. A `true` value confirms only the first token.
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

    /// Returns all removal results in service order. Missing results do not confirm deletion.
    pub async fn remove_search_suggestions_detailed(
        &self,
        suggestions: &[Suggestion],
        indices: Option<&[usize]>,
    ) -> Result<Vec<Feedback>> {
        let mut tokens = Vec::new();
        if let Some(indices) = indices {
            for &i in indices {
                let item = suggestions
                    .get(i)
                    .ok_or(Error::Invalid("suggestion index"))?;
                if item.from_history
                    && let Some(token) = item.feedback_token.as_deref()
                {
                    tokens.push(token);
                }
            }
        } else {
            if !suggestions.iter().any(|s| s.from_history) {
                return Err(Error::Invalid("no suggestions from history"));
            }
            tokens.extend(
                suggestions
                    .iter()
                    .filter(|s| s.from_history)
                    .filter_map(|s| s.feedback_token.as_deref()),
            );
        }
        if tokens.is_empty() {
            return Ok(Vec::new());
        }
        self.edit_song_library_status(&tokens).await
    }
}
