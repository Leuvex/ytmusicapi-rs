//! YouTube Music discovery, mood playlists, and charts.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// `get_moods_genres` follows the parameters of a category button to load its
// sections. `get_mood_playlists` selects playlists from those mixed results.

use crate::{
    Album, Artist, Card, Charts, Countries, EpisodeSummary, Explore, Mood, Playlist, RankedTracks,
    Track, cards::parse,
};
use crate::{
    Error, Result, Section, SectionContents, YTMusic,
    content::*,
    page::{Page, contents, section_list},
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

// Browse IDs used by the corresponding WEB_REMIX navigation endpoints.
const MIXES: &str = "FEmusic_mixed_for_you";
const NEW_ALBUMS: &str = "FEmusic_new_releases_albums";
const NEW_VIDEOS: &str = "FEmusic_new_releases_videos";

impl YTMusic {
    /// Lists mood and genre buttons under their localized headings. Keep each button's `params`
    /// for the next request.
    pub async fn get_mood_categories(&self) -> Result<BTreeMap<String, Vec<Mood>>> {
        let response = self.browse("FEmusic_moods_and_genres").await?;
        let mut result = BTreeMap::new();
        for row in contents(section_list(&response)?)? {
            let Some(grid) = row.get("gridRenderer") else {
                continue;
            };
            let heading = text(&grid["header"]["gridHeaderRenderer"]["title"])
                .ok_or(Error::Format("moods.heading"))?;
            result.insert(heading, categories(&grid["items"])?);
        }
        Ok(result)
    }

    /// Loads all section pages for a mood or genre using the parameters from [`Self::get_mood_categories`].
    pub async fn get_moods_genres(&self, params: &str) -> Result<Vec<Section>> {
        let body = json!({"browseId":"FEmusic_moods_and_genres_category","params":params});
        self.mixed_sections(body).await
    }

    pub(super) async fn mixed_sections(&self, body: Value) -> Result<Vec<Section>> {
        let response = self.post("browse", &body, None).await?;
        let section = match response["contents"].get("sectionListRenderer") {
            Some(section) => section,
            None => section_list(&response)?,
        };
        let (rows, token) = crate::page::feed_rows(section, contents(section)?)?;
        let mut sections = mixed(rows)?;
        drop(response);
        self.extend(Page::Home, &body, token, &mut sections, usize::MAX, mixed)
            .await?;
        Ok(sections)
    }

    /// Collects just the playlists from a mood or genre page, preserving display order.
    pub async fn get_mood_playlists(&self, params: &str) -> Result<Vec<Playlist>> {
        let mut playlists = Vec::new();
        for row in self.get_moods_genres(params).await? {
            if let SectionContents::Items(items) = row.contents {
                playlists.extend(items.into_iter().filter_map(|item| match item {
                    Card::Playlist(p) => Some(p),
                    _ => None,
                }));
            }
        }
        Ok(playlists)
    }

    /// Loads the sections currently available on the Explore page.
    pub async fn get_explore(&self) -> Result<Explore> {
        let body = json!({"browseId":"FEmusic_explore"});
        explore(&self.browse_page(&body, crate::decode::Read::Card).await?)
    }

    /// Loads personalized mixes for the signed-in account. Use [`Self::get_playlist`] to fetch
    /// their tracks.
    pub async fn get_personal_mixes(&self, limit: Option<usize>) -> Result<Vec<Playlist>> {
        self.require_auth()?;
        self.grid_items(MIXES, limit, personal_mix).await
    }

    /// Loads new album cards in page order. Pass `None` to follow all continuations.
    pub async fn get_new_albums(&self, limit: Option<usize>) -> Result<Vec<Album>> {
        self.grid_items(NEW_ALBUMS, limit, new_album).await
    }

    /// Loads new video cards in page order. Pass `None` to follow all continuations.
    pub async fn get_new_videos(&self, limit: Option<usize>) -> Result<Vec<Track>> {
        self.grid_items(NEW_VIDEOS, limit, new_video).await
    }

    async fn grid_items<T: serde::de::DeserializeOwned>(
        &self,
        id: &str,
        limit: Option<usize>,
        card: fn(&Value) -> Option<Value>,
    ) -> Result<Vec<T>> {
        let body = json!({"browseId":id});
        let data = self.browse_page(&body, crate::decode::Read::Card).await?;
        let sections = contents(section_list(&data)?)?;
        if sections.is_empty() {
            return Ok(Vec::new());
        }
        let grid = sections
            .iter()
            .find_map(|r| r.get("gridRenderer"))
            .ok_or(Error::Format("releases.grid"))?;
        let rows = grid["items"]
            .as_array()
            .ok_or(Error::Format("releases.items"))?;
        let parse = |rows: &[Value]| {
            Ok(rows
                .iter()
                .filter_map(|r| r.get(TILE))
                .filter_map(card)
                .collect::<Vec<_>>())
        };
        let (rows, token) = crate::page::checked_rows(grid, rows)?;
        let mut items = parse(rows)?;
        drop(data);
        self.extend(
            Page::Grid,
            &body,
            token,
            &mut items,
            limit.unwrap_or(usize::MAX),
            parse,
        )
        .await?;
        crate::cards::rows(items, "grid.item")
    }

    /// Loads regional charts. Use a supported two-letter country code (case insensitive),
    /// `ZZ` for global charts or an empty string for the service default.
    pub async fn get_charts(&self, country: &str) -> Result<Charts> {
        let code = country.to_ascii_uppercase();
        let country = code.as_str();
        if !matches!(country, "" | "ZZ") && !crate::locale::REGIONS.contains(&country) {
            return Err(Error::Invalid("chart country"));
        }
        let mut body = json!({"browseId":"FEmusic_charts"});
        if !country.is_empty() {
            body["formData"] = json!({"selectedValues":[country]});
        }
        charts(
            &self.browse_page(&body, crate::decode::Read::Card).await?,
            country,
        )
    }
}

fn personal_mix(v: &Value) -> Option<Value> {
    if page_type(v)
        .or_else(|| page_type(title_link(v)))
        .is_some_and(|kind| kind != "MUSIC_PAGE_TYPE_PLAYLIST")
    {
        return None;
    }
    let id = tile_playlist_id(v)?;
    Some(json!({"title":text(&v["title"])?, "playlistId":id, "thumbnails":thumbnails(v)}))
}

fn new_album(v: &Value) -> Option<Value> {
    if let Some(kind) = page_type(v).or_else(|| page_type(title_link(v)))
        && kind != "MUSIC_PAGE_TYPE_ALBUM"
    {
        return None;
    }
    let mut item = album(v);
    if item["browseId"].is_null() {
        item["browseId"] = browse_id(v).clone();
    }
    // A release can mix linked artists and plain text credits.
    let credits = list(&v["subtitle"]["runs"])
        .iter()
        .skip(2)
        .take_while(|run| run["text"] != " • ")
        .step_by(2)
        .filter(|run| run["text"].is_string() && run["text"] != item["year"]);
    if credits
        .clone()
        .any(|run| run.get("navigationEndpoint").is_none())
    {
        item["artists"] = credits.map(name_id).collect();
    }
    Some(item)
}

fn new_video(v: &Value) -> Option<Value> {
    let overlay = play(&v["thumbnailOverlay"]);
    let is_podcast = |row: &Value| {
        matches!(
            page_type(row),
            Some(
                "MUSIC_PAGE_TYPE_NON_MUSIC_AUDIO_TRACK_PAGE"
                    | "MUSIC_PAGE_TYPE_PODCAST_SHOW_DETAIL_PAGE"
            )
        ) || browse_id(row)
            .as_str()
            .is_some_and(|id| id.starts_with("MPED") || id.starts_with("MPSP"))
            || video_type(&row["navigationEndpoint"]) == "MUSIC_VIDEO_TYPE_PODCAST_EPISODE"
    };
    if is_podcast(v)
        || is_podcast(title_link(v))
        || video_type(overlay) == "MUSIC_VIDEO_TYPE_PODCAST_EPISODE"
    {
        return None;
    }
    let mut item = video(v);
    if item["videoId"].is_null() {
        item["videoId"] = overlay["watchEndpoint"]
            .get("videoId")
            .unwrap_or(&title_link(v)["navigationEndpoint"]["watchEndpoint"]["videoId"])
            .clone();
    }
    item["isAvailable"] = (item["videoId"].as_str().is_some_and(|id| !id.is_empty())
        && v["musicItemRendererDisplayPolicy"] != "MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT"
        && v["isPlayable"] != false
        && v["unplayableText"].is_null())
    .into();
    let metadata = list(&v["subtitle"]["runs"])
        .iter()
        .skip_while(|r| r["text"] != " • ")
        .skip(1)
        .filter_map(|r| r["text"].as_str());
    item["views"] = metadata.clone().find_map(views).into();
    let length = text(&v["lengthText"]);
    if let Some((label, seconds)) = length
        .as_deref()
        .into_iter()
        .chain(metadata)
        .find_map(|s| duration(s).map(|seconds| (s, seconds)))
    {
        item["duration"] = label.into();
        item["duration_seconds"] = seconds.into();
    }
    Some(item)
}

fn categories(items: &Value) -> Result<Vec<Mood>> {
    let mut buttons = Vec::new();
    for item in items.as_array().ok_or(Error::Format("moods.items"))? {
        let button = &item["musicNavigationButtonRenderer"];
        let title = text(&button["buttonText"]).ok_or(Error::Format("mood.title"))?;
        let params = button["clickCommand"]["browseEndpoint"]["params"]
            .as_str()
            .ok_or(Error::Format("mood.params"))?;
        buttons.push(Mood {
            title,
            params: params.into(),
        });
    }
    Ok(buttons)
}

fn rank(data: &Value) -> (Option<String>, Option<String>) {
    let index = &data["customIndexColumn"]["musicCustomIndexColumnRenderer"];
    let trend = match index["icon"]["iconType"].as_str() {
        Some("ARROW_DROP_UP") => Some("up"),
        Some("ARROW_DROP_DOWN") => Some("down"),
        Some("ARROW_CHART_NEUTRAL") => Some("neutral"),
        other => other,
    };
    (text(&index["text"]), trend.map(str::to_owned))
}

fn explore(response: &Value) -> Result<Explore> {
    let mut result = Explore::default();
    for row in contents(section_list(response)?)? {
        let shelf = &row["musicCarouselShelfRenderer"];
        let heading = &shelf["header"]["musicCarouselShelfBasicHeaderRenderer"];
        let Some(id) = browse_id(title_link(heading)).as_str() else {
            continue;
        };
        let tiles = || -> Result<_> { Ok(contents(shelf)?.iter().filter_map(|r| r.get(TILE))) };
        match id {
            NEW_ALBUMS => {
                result.new_releases = tiles()?
                    .map(|v| parse(album(v), "explore.album"))
                    .collect::<Result<_>>()?
            }
            NEW_VIDEOS => {
                result.new_videos = tiles()?
                    .map(|v| parse(video(v), "explore.video"))
                    .collect::<Result<_>>()?
            }
            "FEmusic_moods_and_genres" => result.moods_and_genres = categories(&shelf["contents"])?,
            "FEmusic_top_non_music_audio_episodes" => {
                result.top_episodes = contents(shelf)?
                    .iter()
                    .filter_map(|r| r.get(EPISODE))
                    .map(|v| {
                        let mut entry: EpisodeSummary = parse(episode(v)?, "explore.episode")?;
                        entry.podcast = v["secondTitle"]["runs"].get(0).map(credit);
                        Ok(entry)
                    })
                    .collect::<Result<_>>()?;
            }
            _ if id.starts_with("VLPL") || id.starts_with("VLOLA") => {
                let top = id.starts_with("VLPL");
                let mut items = Vec::new();
                for data in contents(shelf)?.iter().filter_map(|r| r.get(ROW)) {
                    let mut item = flat(data)?;
                    if top {
                        (item.rank, item.trend) = rank(data);
                    }
                    items.push(item);
                }
                let shelf = Some(RankedTracks {
                    playlist: id.to_owned(),
                    items,
                });
                if top {
                    result.top_songs = shelf;
                } else {
                    result.trending = shelf;
                }
            }
            _ => {}
        }
    }
    Ok(result)
}

fn chart_artist(data: &Value) -> Artist {
    let (rank, trend) = rank(data);
    Artist {
        name: text(column_text(data, 0)),
        browse_id: string(browse_id(data)),
        subscribers: subscriber_count(column_text(data, 1)),
        thumbnails: images(thumbnails(data)),
        rank,
        trend,
        ..Default::default()
    }
}

fn chart_group<'a>(shelf: &Value, charts: &'a mut Charts) -> Option<&'a mut Vec<crate::Playlist>> {
    let title = text(&shelf["header"]["musicCarouselShelfBasicHeaderRenderer"]["title"])?;
    let mut videos = false;
    for word in title.to_lowercase().split(|c: char| !c.is_alphabetic()) {
        match word {
            "genre" | "genres" | "жанры" | "жанрам" | "жанрами" | "género" | "géneros"
            | "gêneros" | "generi" | "ジャンル別" => return Some(&mut charts.genres),
            "language" | "languages" | "языки" | "языкам" | "мовами" | "langue" | "langues"
            | "sprachen" | "sprache" | "idioma" | "idiomas" | "lingue" | "言語別" => {
                return Some(&mut charts.languages);
            }
            "daily"
            | "ежедневно"
            | "ежедневные"
            | "день"
            | "щодня"
            | "щоденні"
            | "diario"
            | "diarios"
            | "diárias"
            | "diários"
            | "quotidien"
            | "quotidiens"
            | "täglich"
            | "tägliche"
            | "giornaliere"
            | "デイリー" => {
                return Some(&mut charts.daily);
            }
            "weekly"
            | "еженедельно"
            | "еженедельные"
            | "неделю"
            | "щотижня"
            | "щотижневі"
            | "тиждень"
            | "semanal"
            | "semanales"
            | "semanais"
            | "hebdomadaire"
            | "hebdomadaires"
            | "wöchentlich"
            | "wöchentliche"
            | "settimanali"
            | "ウィークリー" => {
                return Some(&mut charts.weekly);
            }
            "videos"
            | "клипы"
            | "видео"
            | "відео"
            | "кліпи"
            | "vidéos"
            | "vídeos"
            | "video"
            | "musikvideos"
            | "ミュージックビデオ" => videos = true,
            _ => {}
        }
    }
    videos.then_some(&mut charts.videos)
}

fn chart_playlists(rows: &[Value]) -> Result<Vec<crate::Playlist>> {
    rows.iter()
        .filter_map(|r| r.get(TILE))
        .map(|v| parse(playlist(v, true)?, "chart.playlist"))
        .collect()
}

fn charts(response: &Value, country: &str) -> Result<Charts> {
    let rows = contents(section_list(response)?)?;
    let menu = rows
        .iter()
        .find_map(|row| {
            find_object(
                &row["musicShelfRenderer"]["subheaders"],
                "musicSortFilterButtonRenderer",
            )
        })
        .ok_or(Error::Format("charts.menu"))?;
    let title = &menu["title"];
    let country_name = text(title).ok_or(Error::Format("charts.country"))?;
    let mut selected: crate::TextRun = match title["runs"].get(0) {
        Some(run) => parse(run.clone(), "charts.country")?,
        None => Default::default(),
    };
    selected.text = Some(country_name);
    let options: Vec<_> = list(&response["frameworkUpdates"]["entityBatchUpdate"]["mutations"])
        .iter()
        .filter_map(|m| m["payload"]["musicFormBooleanChoice"]["opaqueToken"].as_str())
        .collect();
    let mut result = Charts {
        countries: Countries {
            selected,
            options: options.into_iter().map(str::to_owned).collect(),
        },
        ..Default::default()
    };
    let mut playlists = Vec::new();
    for row in rows {
        let shelf = &row["musicCarouselShelfRenderer"];
        let items = list(&shelf["contents"]);
        let Some(first) = items
            .iter()
            .find(|item| item.get(TILE).is_some() || item.get(ROW).is_some())
        else {
            continue;
        };
        if tile_browse_id(&first[TILE]).is_some_and(|s| s.starts_with("VL")) {
            if let Some(group) = chart_group(shelf, &mut result) {
                group.extend(chart_playlists(items)?);
            } else {
                playlists.push(items);
            }
        } else if first.get(ROW).is_some() && result.artists.is_empty() {
            result.artists = items
                .iter()
                .filter_map(|r| r.get(ROW))
                .map(chart_artist)
                .collect();
        }
    }
    // Some regions have an extra category, and daily + weekly replace videos for premium sessions.
    // Older and untranslated shelves may only expose their regional order.
    let extra = match country {
        "US" if result.genres.is_empty() => Some(&mut result.genres),
        "IN" if result.languages.is_empty() => Some(&mut result.languages),
        _ => None,
    };
    let mut groups = if !result.daily.is_empty()
        || !result.weekly.is_empty()
        || playlists.len() > 1 + usize::from(extra.is_some())
    {
        vec![&mut result.daily, &mut result.weekly]
    } else {
        vec![&mut result.videos]
    };
    groups.extend(extra);
    for (group, rows) in groups.into_iter().filter(|g| g.is_empty()).zip(playlists) {
        *group = chart_playlists(rows)?;
    }
    Ok(result)
}
