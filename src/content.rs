//! Shared parsers for YouTube Music cards, tracks, and sections.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// The `mixed` parser groups cards into sections. The `track_list` parser accounts
// for layout differences such as the extra column in collaborative playlists.

use crate::{
    Album, Artist, Card, LibraryTokens, MusicRef, PinTokens, Playlist, Thumbnail, Track, Vote,
    cards::parse,
};
use crate::{Error, Result};
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Clone, Debug, Serialize, PartialEq)]
/// A section on the home page, in recommendations or on a genre page.
pub struct Section {
    /// Optional section heading.
    pub title: Option<String>,
    /// Contents in display order.
    pub contents: SectionContents,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(untagged)]
/// The cards or text displayed in a section.
pub enum SectionContents {
    /// Cards in service order. Fields depend on the card type.
    Items(Vec<Card>),
    /// A block of text, such as a description.
    Text(String),
}

pub(crate) const TILE: &str = "musicTwoRowItemRenderer";
pub(crate) const ROW: &str = "musicResponsiveListItemRenderer";
pub(crate) const EPISODE: &str = "musicMultiRowListItemRenderer";

// A successful empty response can still include service metadata.
pub(crate) fn metadata_only(data: &Value) -> bool {
    data.as_object().is_some_and(|obj| {
        obj.keys()
            .all(|key| matches!(key.as_str(), "trackingParams" | "responseContext"))
    })
}

pub(crate) fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

// YouTube nests the same renderer in popup, page and command wrappers.
pub(crate) fn find_object<'a>(node: &'a Value, key: &str) -> Option<&'a Value> {
    match node {
        Value::Object(map) => map
            .get(key)
            .filter(|value| value.is_object())
            .or_else(|| map.values().find_map(|child| find_object(child, key))),
        Value::Array(rows) => rows.iter().find_map(|row| find_object(row, key)),
        _ => None,
    }
}

pub(crate) fn text(value: &Value) -> Option<String> {
    let text = match value["simpleText"].as_str() {
        Some(s) => s.to_owned(),
        None => list(&value["runs"])
            .iter()
            .filter_map(|r| r["text"].as_str())
            .collect(),
    };
    (!text.trim().is_empty()).then_some(text)
}

// Opaque IDs can contain punctuation; only reject missing or whitespace-separated values.
pub(crate) fn check_id(id: &str, field: &'static str) -> Result<()> {
    if id.is_empty() || id.contains(char::is_whitespace) {
        return Err(Error::Invalid(field));
    }
    Ok(())
}

pub(crate) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

// A heading can have several text runs but only one of them carries the link.
pub(crate) fn linked_run(runs: &Value) -> &Value {
    list(runs)
        .iter()
        .find(|r| r["navigationEndpoint"].is_object())
        .unwrap_or(&runs[0])
}

pub(crate) fn title_link(v: &Value) -> &Value {
    linked_run(&v["title"]["runs"])
}

pub(crate) fn browse(v: &Value) -> &Value {
    &v["navigationEndpoint"]["browseEndpoint"]
}

pub(crate) fn browse_id(v: &Value) -> &Value {
    &browse(v)["browseId"]
}

pub(crate) fn page_type(v: &Value) -> Option<&str> {
    browse(v)["browseEndpointContextSupportedConfigs"]["browseEndpointContextMusicConfig"]["pageType"].as_str()
}

pub(crate) fn name_id(v: &Value) -> Value {
    json!({"name":v["text"],"id":browse_id(v)})
}

pub(crate) fn column_text(v: &Value, i: usize) -> &Value {
    &v["flexColumns"][i]["musicResponsiveListItemFlexColumnRenderer"]["text"]
}

pub(crate) fn column(v: &Value, i: usize) -> &Value {
    &column_text(v, i)["runs"]
}

pub(crate) fn thumbnails(v: &Value) -> &Value {
    let container = v.get("thumbnail").unwrap_or(&v["thumbnailRenderer"]);
    &container["musicThumbnailRenderer"]["thumbnail"]["thumbnails"]
}

pub(crate) fn explicit(badges: &Value) -> bool {
    list(badges).iter().any(|badge| {
        badge["musicInlineBadgeRenderer"]["icon"]["iconType"] == "MUSIC_EXPLICIT_BADGE"
    })
}

pub(crate) fn play(v: &Value) -> &Value {
    &v["musicItemThumbnailOverlayRenderer"]["content"]["musicPlayButtonRenderer"]["playNavigationEndpoint"]
}

// A toggle describes the next action. An unfamiliar action cannot establish the current rating.
pub(crate) fn rating_before_toggle(action: &Value) -> Option<&'static str> {
    match action["likeEndpoint"]["status"].as_str()? {
        "LIKE" => Some("INDIFFERENT"),
        "INDIFFERENT" => Some("LIKE"),
        _ => None,
    }
}

pub(crate) fn video_type(endpoint: &Value) -> &Value {
    &endpoint["watchEndpoint"]["watchEndpointMusicSupportedConfigs"]["watchEndpointMusicConfig"]["musicVideoType"]
}

pub(crate) fn playlist_id(endpoint: &Value) -> Option<&str> {
    endpoint["watchPlaylistEndpoint"]["playlistId"]
        .as_str()
        .or_else(|| endpoint["watchEndpoint"]["playlistId"].as_str())
}

pub(crate) fn menu(v: &Value) -> &[Value] {
    list(&v["menu"]["menuRenderer"]["items"])
}

pub(crate) fn menu_playlist_id(v: &Value) -> &Value {
    menu(v)
        .iter()
        .find_map(|item| {
            item["menuNavigationItemRenderer"]["navigationEndpoint"]["watchPlaylistEndpoint"]
                .get("playlistId")
        })
        .unwrap_or(&Value::Null)
}

pub(crate) fn queue_id(v: &Value) -> Option<&str> {
    menu(v).iter().find_map(|item| {
        let endpoint = &item["menuServiceItemRenderer"]["serviceEndpoint"];
        endpoint["queueAddEndpoint"]["queueTarget"]["videoId"].as_str()
    })
}

fn display_count(label: &str) -> Option<&str> {
    let text = &label[label.find(char::is_numeric)?..];
    if text.contains(':') {
        return None;
    }
    let mut end = text.find(char::is_whitespace).unwrap_or(text.len());
    while let Some(word) = text[end..].split_whitespace().next() {
        if !word.chars().all(char::is_numeric)
            && !matches!(
                word.trim_end_matches('.').to_lowercase().as_str(),
                "тыс"
                    | "млн"
                    | "млрд"
                    | "k"
                    | "m"
                    | "b"
                    | "mil"
                    | "mio"
                    | "mrd"
                    | "万"
                    | "億"
                    | "만"
                    | "억"
            )
        {
            break;
        }
        end = text.len() - text[end..].trim_start().len() + word.len();
    }
    Some(&text[..end])
}

pub(crate) fn subscriber_count(value: &Value) -> Option<String> {
    text(value)
        .as_deref()
        .and_then(display_count)
        .map(str::to_owned)
}

pub(crate) fn count_label(value: &Value) -> Option<&str> {
    display_count(value.as_str()?)
}

pub(crate) fn views(text: &str) -> Option<&str> {
    let count = display_count(text)?;
    // Unlinked artist names can also contain numbers, including "50 Cent" and "Maroon 5".
    let label = text.to_lowercase();
    [
        "view",
        "plays",
        "просмотр",
        "прослуш",
        "zhlédnutí",
        "aufruf",
        "vistas",
        "visuali",
        "reprodu",
        "vue",
        "بار",
        "مشاهد",
        "مرات",
        "دیکھ",
        "बार",
        "व्यू",
        "回視聴",
        "再生",
        "조회",
        "회",
        "weergaven",
        "görüntülen",
        "次",
        "观看",
        "觀看",
    ]
    .iter()
    .any(|word| {
        label.match_indices(word).any(|(i, _)| {
            let before = &label[..i];
            // A count can precede its label or follow a localized prefix (e.g. 조회수 123회).
            before.is_empty()
                || (before.contains(char::is_numeric)
                    && (before.ends_with(char::is_whitespace) || !word.is_ascii()))
        })
    })
    .then_some(count)
}

fn is_album(run: &Value) -> bool {
    browse_id(run)
        .as_str()
        .is_some_and(|id| id.starts_with("MPRE") || id.contains("release_detail"))
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit())
}

pub(crate) fn year(label: &str) -> Option<&str> {
    let label = label.trim();
    let value = label.strip_suffix(['年', '년']).unwrap_or(label).trim_end();
    (value.len() == 4 && digits(value)).then_some(value)
}

pub(crate) fn duration(text: &str) -> Option<u64> {
    if !matches!(text.split(':').count(), 2 | 3) || !text.split(':').all(digits) {
        return None;
    }
    text.rsplit(':')
        .zip([1, 60, 3600])
        .try_fold(0u64, |sum, (n, k)| {
            sum.checked_add(n.parse::<u64>().ok()?.checked_mul(k)?)
        })
}

// Runs alternate between data and separators. An unlinked leading label can be a media type.
pub(crate) fn song_runs(out: &mut Track, runs: &[Value], skip_type: bool) {
    metadata_runs(out, runs, skip_type, true);
}

pub(crate) fn metadata_runs(out: &mut Track, runs: &[Value], skip_type: bool, song: bool) {
    for (i, run) in runs.iter().enumerate().step_by(2) {
        let Some(text) = run["text"].as_str() else {
            continue;
        };
        if is_album(run) {
            out.album = Some(credit(run));
            continue;
        }
        if run.get("navigationEndpoint").is_none() {
            if let Some(seconds) = duration(text) {
                out.duration = Some(text.into());
                out.duration_seconds = Some(seconds);
                continue;
            }
            // An unlinked first artist can have a four-digit name.
            if song && out.artists.is_empty() && text.len() == 4 && digits(text) {
                out.artists.push(credit(run));
                continue;
            }
            if let Some(y) = year(text) {
                out.year = Some(y.into());
                continue;
            }
            if let Some(n) = views(text) {
                out.views = Some(n.into());
                continue;
            }
            if i == 0
                && skip_type
                && runs.len() > 2
                && runs[1]["text"] == " • "
                && !text.contains(char::is_numeric)
                && !is_album(&runs[2])
            {
                continue;
            }
        }
        out.artists.push(credit(run));
    }
}

pub(crate) fn album_runs(album: &mut Album, runs: &[Value], skip_type: bool) {
    let mut meta = Track::default();
    metadata_runs(&mut meta, runs, skip_type, false);
    album.artists.extend(meta.artists);
    if meta.year.is_some() {
        album.year = meta.year;
    }
    if meta.duration.is_some() {
        album.duration = meta.duration;
        album.duration_seconds = meta.duration_seconds;
    }
}

pub(crate) fn flat(v: &Value) -> Result<Track> {
    let first = linked_run(column(v, 0));
    let endpoint = play(&v["overlay"]);
    let watch = &endpoint["watchEndpoint"];
    let name = text(column_text(v, 0)).ok_or(Error::Format("track.title"))?;
    let mut track = Track {
        title: Some(name),
        video_id: string(&first["navigationEndpoint"]["watchEndpoint"]["videoId"])
            .or_else(|| string(&watch["videoId"])),
        video_type: string(video_type(endpoint)),
        thumbnails: images(thumbnails(v)),
        is_explicit: Some(explicit(&v["badges"])),
        playlist_id: string(&watch["playlistId"]),
        ..Default::default()
    };
    if track.video_type.as_deref() == Some("MUSIC_VIDEO_TYPE_PODCAST_EPISODE") {
        track.podcast = column(v, 1).get(0).map(credit);
        if let Some(id) = string(&v["playlistItemData"]["videoId"]) {
            track.video_id = Some(id);
        }
        track.browse_id = string(browse_id(first));
        track.date = episode_date(column_text(v, 2));
    } else {
        song_runs(&mut track, list(column(v, 1)), true);
        let album = &column(v, 2)[0];
        if album.get("navigationEndpoint").is_some() {
            track.album = Some(credit(album));
        }
    }
    Ok(track)
}

pub(crate) fn episode_date(subtitle: &Value) -> Option<String> {
    let label = text(subtitle)?;
    label
        .split('•')
        .map(str::trim)
        .find(|part| !part.is_empty() && views(part).is_none())
        .map(str::to_owned)
}

pub(crate) fn episode_duration(field: &Value) -> Option<String> {
    let label = text(field)?;
    // Some players prefix the duration with a playback status.
    if let Some((_, time)) = label.rsplit_once('•') {
        let time = time.trim();
        return (!time.is_empty()).then(|| time.to_owned());
    }
    if duration(&label).is_none()
        && let Some(time) = field["runs"][1]["text"].as_str()
        && duration(time).is_some()
    {
        return Some(time.to_owned());
    }
    Some(label)
}

pub(crate) fn episode(v: &Value) -> Result<Value> {
    let tap = &v["onTap"];
    let name = text(&v["title"]).ok_or(Error::Format("episode.title"))?;
    Ok(json!({"index":tap["watchEndpoint"]["index"],"title":name,
        "description":text(&v["description"]),
        "duration":episode_duration(&v["playbackProgress"]["musicPlaybackProgressRenderer"]["durationText"]),
        "videoId":tap["watchEndpoint"]["videoId"],"browseId":tile_browse_id(v),
        "videoType":video_type(tap),"date":episode_date(&v["subtitle"]),"thumbnails":thumbnails(v)}))
}

pub(crate) fn album(v: &Value) -> Value {
    let runs = &v["subtitle"]["runs"];
    let artists: Vec<_> = list(runs)
        .iter()
        .filter(|r| r.get("navigationEndpoint").is_some())
        .map(name_id)
        .collect();
    let mut item = json!({"title":text(&v["title"]),"artists":artists,"browseId":tile_browse_id(v),
        "audioPlaylistId":playlist_id(play(&v["thumbnailOverlay"])),"thumbnails":thumbnails(v),
        "isExplicit":explicit(&v["subtitleBadges"])});
    if let Some(label) = runs[0]["text"].as_str().filter(|s| !s.is_empty()) {
        if let Some(y) = year(label) {
            item["year"] = y.into();
        } else {
            item["type"] = label.into();
            if let Some(year) = runs[2]["text"].as_str().and_then(year) {
                item["year"] = year.into();
            }
        }
    }
    item
}

pub(crate) fn video(v: &Value) -> Value {
    let runs = list(&v["subtitle"]["runs"]);
    let artists: Vec<_> = runs
        .iter()
        .take_while(|r| r["text"] != " • ")
        .step_by(2)
        .map(name_id)
        .collect();
    let watch = &v["navigationEndpoint"]["watchEndpoint"];
    json!({"title":text(&v["title"]),"artists":artists,"playlistId":watch["playlistId"],
        "videoId":watch["videoId"].as_str().or_else(|| queue_id(v)),
        "thumbnails":thumbnails(v),"views":runs.iter().skip_while(|r| r["text"] != " • ").skip(1).find_map(|r| views(r["text"].as_str()?))})
}

pub(crate) fn tile_browse_id(tile: &Value) -> Option<&str> {
    [title_link(tile), tile]
        .into_iter()
        .find_map(|source| browse_id(source).as_str().filter(|id| !id.is_empty()))
}

pub(crate) fn tile_playlist_id(tile: &Value) -> Option<&str> {
    let links = [title_link(tile), tile];
    links
        .into_iter()
        .find_map(|v| {
            browse_id(v)
                .as_str()?
                .strip_prefix("VL")
                .filter(|id| !id.is_empty())
        })
        .or_else(|| {
            links
                .into_iter()
                .find_map(|v| playlist_id(&v["navigationEndpoint"]).filter(|id| valid_id(id)))
        })
        .or_else(|| playlist_id(play(&tile["thumbnailOverlay"])).filter(|id| valid_id(id)))
}

pub(crate) fn playlist(v: &Value, chart: bool) -> Result<Value> {
    let id = tile_playlist_id(v).ok_or(Error::Format("playlist.browseId"))?;
    let mut item = json!({"title":text(&v["title"]),"playlistId":id,"thumbnails":thumbnails(v)});
    if chart {
        return Ok(item);
    }
    item["owned"] = menu(v).iter().any(|m| m["menuNavigationItemRenderer"]["navigationEndpoint"]["playlistEditorEndpoint"]["playlistId"] == id).into();
    if let Some(runs) = v["subtitle"]["runs"].as_array() {
        item["description"] = runs
            .iter()
            .filter_map(|r| r["text"].as_str())
            .collect::<String>()
            .into();
        if runs.len() == 3
            && let Some((count, _)) = runs[2]["text"].as_str().and_then(|s| s.split_once(' '))
            && count.ends_with(char::is_numeric)
        {
            item["trackCount"] = number(&runs[2]["text"]).into();
            item["author"] = json!([name_id(&runs[0])]);
        }
    }
    Ok(item)
}

pub(crate) fn tile(v: &Value) -> Result<Card> {
    let run = title_link(v);
    let endpoint = &v["navigationEndpoint"];
    let watch = &endpoint["watchEndpoint"];
    let kind = page_type(run).or_else(|| page_type(v));
    Ok(match kind {
        Some("MUSIC_PAGE_TYPE_ALBUM" | "MUSIC_PAGE_TYPE_AUDIOBOOK") => {
            Card::Album(parse(album(v), "home.album")?)
        }
        Some("MUSIC_PAGE_TYPE_ARTIST" | "MUSIC_PAGE_TYPE_USER_CHANNEL") => {
            Card::Artist(parse(artist_card(v), "home.artist")?)
        }
        Some("MUSIC_PAGE_TYPE_PLAYLIST") => {
            Card::Playlist(parse(playlist(v, false)?, "home.playlist")?)
        }
        Some("MUSIC_PAGE_TYPE_PODCAST_SHOW_DETAIL_PAGE") => {
            Card::Podcast(parse(podcast_card(v), "home.podcast")?)
        }
        Some("MUSIC_PAGE_TYPE_NON_MUSIC_AUDIO_TRACK_PAGE") => {
            let runs = list(&v["subtitle"]["runs"]);
            let seconds = |s: &str| duration(s.trim()).or_else(|| crate::locale::seconds_label(s));
            let (duration, duration_seconds) = if let Some(label) = text(&v["lengthText"]) {
                let value = seconds(&label);
                (Some(label), value)
            } else {
                runs.iter()
                    .filter(|r| r.get("navigationEndpoint").is_none())
                    .filter_map(|r| r["text"].as_str())
                    .find_map(|s| seconds(s).map(|n| (s.to_owned(), n)))
                    .unzip()
            };
            Card::Track(Track {
                title: text(&v["title"]),
                video_id: string(&play(&v["thumbnailOverlay"])["watchEndpoint"]["videoId"])
                    .or_else(|| queue_id(v).map(str::to_owned)),
                artists: runs
                    .iter()
                    .filter(|r| {
                        matches!(
                            page_type(r),
                            Some("MUSIC_PAGE_TYPE_ARTIST" | "MUSIC_PAGE_TYPE_USER_CHANNEL")
                        )
                    })
                    .map(credit)
                    .collect(),
                browse_id: tile_browse_id(v).map(str::to_owned),
                thumbnails: images(thumbnails(v)),
                duration,
                duration_seconds,
                ..Default::default()
            })
        }
        None if endpoint["watchPlaylistEndpoint"]["playlistId"].is_string() => {
            Card::Playlist(Playlist {
                title: text(&v["title"]),
                playlist_id: playlist_id(endpoint).map(str::to_owned),
                thumbnails: images(thumbnails(v)),
                ..Default::default()
            })
        }
        None if watch["videoId"].is_string() => {
            let mut track = Track {
                title: text(&v["title"]),
                video_id: string(&watch["videoId"]),
                playlist_id: string(&watch["playlistId"]),
                video_type: string(video_type(endpoint)),
                thumbnails: images(thumbnails(v)),
                ..Default::default()
            };
            song_runs(&mut track, list(&v["subtitle"]["runs"]), true);
            Card::media(track, v)
        }
        None if tile_browse_id(v).is_some_and(|id| id.starts_with("VL")) => {
            Card::Playlist(parse(playlist(v, false)?, "home.playlist")?)
        }
        _ => Card::Unknown(v.clone()),
    })
}

pub(crate) fn mixed(rows: &[Value]) -> Result<Vec<Section>> {
    let mut sections = Vec::new();
    for row in rows {
        let (heading, contents) = if let Some(v) = row.get("musicDescriptionShelfRenderer") {
            let description = text(&v["description"]).ok_or(Error::Format("description.text"))?;
            (text(&v["header"]), SectionContents::Text(description))
        } else if let Some(grid) = row.get("gridRenderer") {
            let items = grid["items"]
                .as_array()
                .ok_or(Error::Format("grid.items"))?
                .iter()
                .filter_map(|r| r.get(TILE))
                .map(tile)
                .collect::<Result<_>>()?;
            (
                text(&grid["header"]["gridHeaderRenderer"]["title"]),
                SectionContents::Items(items),
            )
        } else {
            let Some(shelf) = row
                .get("musicCarouselShelfRenderer")
                .or_else(|| row.get("musicShelfRenderer"))
                .or_else(|| {
                    row.as_object()?
                        .values()
                        .find(|v| v.get("contents").is_some())
                })
            else {
                continue;
            };
            let header = &shelf["header"]["musicCarouselShelfBasicHeaderRenderer"];
            let heading = text(&header["title"]).or_else(|| text(&header["strapline"]));
            let mut items = Vec::new();
            for entry in crate::page::contents(shelf)? {
                if let Some(v) = entry.get(TILE) {
                    items.push(tile(v)?);
                } else if let Some(v) = entry.get(ROW) {
                    items.push(Card::media(flat(v)?, v));
                } else if let Some(v) = entry.get(EPISODE) {
                    items.push(Card::Episode(parse(episode(v)?, "home.episode")?));
                }
            }
            (heading, SectionContents::Items(items))
        };
        sections.push(Section {
            title: heading,
            contents,
        });
    }
    Ok(sections)
}

pub(crate) fn string(v: &Value) -> Option<String> {
    v.as_str().map(str::to_owned)
}

pub(crate) fn images(data: &Value) -> Vec<Thumbnail> {
    list(data).iter().map(image).collect()
}

fn image(v: &Value) -> Thumbnail {
    Thumbnail {
        url: string(&v["url"]),
        width: v["width"].as_u64(),
        height: v["height"].as_u64(),
        extra: v
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, _)| !matches!(k.as_str(), "url" | "width" | "height"))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    }
}

pub(crate) fn credit(v: &Value) -> MusicRef {
    MusicRef {
        name: string(&v["text"]),
        id: string(browse_id(v)),
    }
}

pub(crate) fn song_menu(item: &mut Track, v: &Value) {
    for row in menu(v) {
        let Some(action) = row
            .get("toggleMenuServiceItemRenderer")
            .or_else(|| row.get("menuServiceItemRenderer"))
        else {
            continue;
        };
        if item.in_library.is_none() {
            item.in_library = Some(false);
            item.pinned_to_listen_again = Some(false);
        }
        let token = |key: &str| &action[key]["feedbackEndpoint"]["feedbackToken"];
        let icon = action.get("defaultIcon").unwrap_or(&action["icon"])["iconType"].as_str();
        let mut a = token("defaultServiceEndpoint");
        let mut b = token("toggledServiceEndpoint");
        let reversed = matches!(icon, Some("KEEP_OFF" | "BOOKMARK"));
        if reversed {
            std::mem::swap(&mut a, &mut b);
        }
        let active = reversed || action["isToggled"] == true;
        match icon {
            Some("KEEP" | "KEEP_OFF") => {
                item.pinned_to_listen_again = Some(active);
                item.listen_again_feedback_tokens = Some(PinTokens {
                    pin: string(a),
                    unpin: string(b),
                });
            }
            Some("BOOKMARK" | "BOOKMARK_BORDER") => {
                item.in_library = Some(active);
                item.feedback_tokens = Some(LibraryTokens {
                    add: string(a),
                    remove: string(b),
                });
            }
            Some("REMOVE_FROM_HISTORY") => item.feedback_token = string(token("serviceEndpoint")),
            _ => {}
        }
    }
}

pub(crate) fn description(out: &mut Value, runs: &Value) {
    let mut text = String::new();
    let mut parts = Vec::new();
    for run in list(runs) {
        let Some(s) = run["text"].as_str() else {
            continue;
        };
        text.push_str(s);
        let mut part = json!({"text":s});
        if let Some(url) = run["navigationEndpoint"]["urlEndpoint"].get("url") {
            part["url"] = url.clone();
        }
        parts.push(part);
    }
    out["description"] = text.into();
    out["descriptionRuns"] = Value::Array(parts);
}

pub(crate) fn number(text: &Value) -> Option<u64> {
    text.as_str()?
        .chars()
        .filter(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .ok()
}

pub(crate) fn channel_sections(
    labels: &crate::locale::Labels,
    out: &mut Value,
    rows: &[Value],
) -> Result<()> {
    for row in rows {
        let shelf = &row["musicCarouselShelfRenderer"];
        let heading = &shelf["header"]["musicCarouselShelfBasicHeaderRenderer"];
        let header = title_link(heading);
        let tile = &shelf["contents"][0][TILE];
        let label = tile["subtitle"]["runs"][0]["text"]
            .as_str()
            .unwrap_or_default();
        let link = browse_id(header).as_str().filter(|id| !id.is_empty());
        // A playlist carousel without a link can be "Featured on", not the artist's own lists.
        let key = match page_type(title_link(tile)).or_else(|| page_type(tile)) {
            Some("MUSIC_PAGE_TYPE_ARTIST") => "related",
            Some("MUSIC_PAGE_TYPE_PLAYLIST") if link.is_some() => "playlists",
            Some("MUSIC_PAGE_TYPE_ALBUM") if year(label).is_some() => "albums",
            Some("MUSIC_PAGE_TYPE_ALBUM")
                if matches!(
                    crate::locale::album_kind(label),
                    crate::AlbumKind::Single | crate::AlbumKind::Ep
                ) =>
            {
                "singles"
            }
            None if link.is_some_and(|id| id.starts_with("VL"))
                && tile["navigationEndpoint"]["watchEndpoint"]["videoId"].is_string() =>
            {
                "videos"
            }
            _ => {
                let Some(key) = text(&heading["title"])
                    .as_deref()
                    .and_then(|text| labels.channel(text))
                else {
                    continue;
                };
                key
            }
        };
        if out.get(key).is_some()
            && !(key == "playlists" && link.is_some() && out[key]["browseId"].is_null())
        {
            continue;
        }
        let renderer = if key == "episodes" { EPISODE } else { TILE };
        let mut items = Vec::new();
        for v in crate::page::contents(shelf)?
            .iter()
            .filter_map(|r| r.get(renderer))
        {
            let item = match key {
                "episodes" => episode(v)?,
                "albums" | "shows" => album(v),
                "singles" => {
                    let mut single = album(v);
                    if let Some(map) = single.as_object_mut() {
                        map.retain(|k, _| {
                            !matches!(k.as_str(), "artists" | "audioPlaylistId" | "isExplicit")
                        });
                    }
                    single
                }
                "videos" => video(v),
                "playlists" => playlist(v, false)?,
                "related" => artist_card(v),
                "podcasts" => podcast_card(v),
                _ => continue,
            };
            items.push(item);
        }
        let mut section = json!({"browseId":browse_id(header)});
        if header.get("navigationEndpoint").is_some() {
            section["params"] = browse(header)["params"].clone();
        }
        section["results"] = Value::Array(items);
        out[key] = section;
    }
    Ok(())
}

fn artist_card(v: &Value) -> Value {
    json!({"title":text(&v["title"]),"browseId":tile_browse_id(v),
        "subscribers":count_label(&v["subtitle"]["runs"][0]["text"]),"thumbnails":thumbnails(v)})
}

pub(crate) fn podcast_card(v: &Value) -> Value {
    json!({"title":text(&v["title"]),"channel":name_id(&v["subtitle"]["runs"][0]),
        "browseId":tile_browse_id(v),"podcastId":play(&v["thumbnailOverlay"])["watchPlaylistEndpoint"]["playlistId"],
        "thumbnails":thumbnails(v)})
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum TrackList {
    Regular,
    Album,
    Collaborative,
}

pub(crate) fn track_list(rows: &[Value], format: TrackList) -> Result<Vec<Track>> {
    let mut tracks = Vec::new();
    for row in rows.iter().filter_map(|r| r.get(ROW)) {
        let available =
            row["musicItemRendererDisplayPolicy"] != "MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT";
        let album = format == TrackList::Album;
        let preset = album || !available;
        let mut name = preset.then_some(0);
        let mut artist = preset.then_some(1);
        let mut release = if format == TrackList::Collaborative {
            Some(3)
        } else {
            preset.then_some(2)
        };
        let (mut unknown, mut channel, mut length) = (None, None, None);
        let cols = row["flexColumns"]
            .as_array()
            .filter(|cols| !cols.is_empty())
            .ok_or(Error::Format("track.flexColumns"))?;
        // Disabled placeholders have only a label. A real track can have the same title.
        if !available
            && cols.len() == 1
            && linked_run(column(row, 0))["navigationEndpoint"].is_null()
            && [
                "playlistItemData",
                "fixedColumns",
                "overlay",
                "menu",
                "thumbnail",
            ]
            .iter()
            .all(|key| row[*key].is_null())
        {
            continue;
        }
        for i in 0..cols.len() {
            let run = linked_run(column(row, i));
            if run["navigationEndpoint"].get("watchEndpoint").is_some() {
                name = Some(i);
                continue;
            }
            match page_type(run) {
                Some("MUSIC_PAGE_TYPE_ARTIST" | "MUSIC_PAGE_TYPE_UNKNOWN") => artist = Some(i),
                Some("MUSIC_PAGE_TYPE_ALBUM" | "MUSIC_PAGE_TYPE_AUDIOBOOK") => release = Some(i),
                Some("MUSIC_PAGE_TYPE_USER_CHANNEL") => channel = Some(i),
                Some("MUSIC_PAGE_TYPE_NON_MUSIC_AUDIO_TRACK_PAGE") => name = Some(i),
                None if is_album(run) => {
                    release.get_or_insert(i);
                }
                None if browse_id(run)
                    .as_str()
                    .is_some_and(|id| id.starts_with("UC") || id.starts_with("MPLA"))
                    && !(format == TrackList::Collaborative && i == 2) =>
                {
                    artist.get_or_insert(i);
                }
                None if run.get("navigationEndpoint").is_none() => {
                    if let Some(s) = run["text"].as_str() {
                        if let Some(seconds) = duration(s) {
                            length = Some((s, Some(seconds)));
                        } else {
                            unknown.get_or_insert(i);
                        }
                    }
                }
                _ => {}
            }
        }
        let name_run = name.map(|i| linked_run(column(row, i)));
        let name = name.and_then(|i| text(column_text(row, i)));
        let artists = artist
            .or(unknown)
            .or(channel)
            .map(|i| list(column(row, i)).iter().step_by(2).map(credit).collect())
            .unwrap_or_default();
        let release = release.and_then(|i| column(row, i).get(0)).map(credit);
        let fixed_length;
        if let Some(fixed) = row.get("fixedColumns") {
            fixed_length = text(&fixed[0]["musicResponsiveListItemFixedColumnRenderer"]["text"]);
            length = fixed_length.as_deref().map(|s| (s, duration(s.trim())));
        }
        let tap = play(&row["overlay"]);
        let votes = &row["engagementBar"]["engagementBarViewModel"]["actions"][0]["votingViewModel"]
            ["initialState"];
        let mut track = Track {
            title: name,
            video_id: string(&tap["watchEndpoint"]["videoId"]),
            artists,
            album: release,
            thumbnails: images(thumbnails(row)),
            is_available: Some(available),
            is_explicit: Some(explicit(&row["badges"])),
            video_type: string(video_type(
                &row["menu"]["menuRenderer"]["items"][0]["menuNavigationItemRenderer"]["navigationEndpoint"],
            )),
            ..Default::default()
        };
        if !votes.is_null() {
            track.community_vote_status = Some(Vote {
                net_vote_value: votes["votes"].as_i64(),
                status: string(&votes["status"]),
            });
        }
        if !tap.is_null() {
            track.like_status = string(
                &row["menu"]["menuRenderer"]["topLevelButtons"][0]["likeButtonRenderer"]["likeStatus"],
            );
        }
        song_menu(&mut track, row);
        for entry in menu(row) {
            let edit = &entry["menuServiceItemRenderer"]["serviceEndpoint"]["playlistEditEndpoint"]
                ["actions"][0];
            if let Some(id) = string(&edit["setVideoId"]) {
                track.set_video_id = Some(id);
            }
            if track.video_id.is_none() {
                track.video_id = string(&edit["removedVideoId"]);
            }
            if let Some(id) = browse_id(&entry["menuNavigationItemRenderer"])
                .as_str()
                .filter(|s| s.starts_with("MPTC"))
            {
                track.credits_browse_id = Some(id.to_owned());
            }
        }
        if available && track.video_id.is_none() {
            track.video_id = row["playlistItemData"]["videoId"]
                .as_str()
                .or_else(|| name_run?["navigationEndpoint"]["watchEndpoint"]["videoId"].as_str())
                .map(str::to_owned);
        }
        if album {
            track.views = text(column_text(row, 2));
            if available {
                track.track_number = number(&text(&row["index"]).into());
            }
        }
        if let Some((s, seconds)) = length.filter(|(s, _)| !s.is_empty()) {
            track.duration = Some(s.to_owned());
            track.duration_seconds = seconds;
        }
        tracks.push(track);
    }
    Ok(tracks)
}

pub(crate) fn total_duration(tracks: &[Track]) -> u64 {
    tracks
        .iter()
        .filter_map(|t| t.duration_seconds)
        .fold(0, u64::saturating_add)
}

pub(crate) fn menu_playlists(item: &mut Artist, v: &Value) {
    for row in menu(v) {
        let entry = &row["menuNavigationItemRenderer"];
        let key = match entry["icon"]["iconType"].as_str() {
            Some("MUSIC_SHUFFLE") => &mut item.shuffle_id,
            Some("MIX") => &mut item.radio_id,
            _ => continue,
        };
        if let Some(id) = playlist_id(&entry["navigationEndpoint"]) {
            *key = Some(id.to_owned());
        }
    }
}

pub(crate) fn album_summary(out: &mut Value, header: &Value) {
    let summary = &header["secondSubtitle"]["runs"];
    if list(summary).len() > 1 {
        out["trackCount"] = json!(number(&summary[0]["text"]));
        out["duration"] = summary[2]["text"].clone();
    } else {
        out["duration"] = summary[0]["text"].clone();
    }
}
