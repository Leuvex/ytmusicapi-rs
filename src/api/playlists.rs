//! YouTube Music playlist management.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// Create, edit, rate, join, and delete playlists. Moves and removals use
// `setVideoId` to distinguish repeated occurrences of the same video.

mod sync;
use super::{ReadReport, Reading};
use crate::{
    Change, ChangeStatus, Playlist, PlaylistChoice, PlaylistEdit, PlaylistEntry, Track,
    cards::parse,
};
use crate::{
    Error, Pager, Result, YTMusic,
    content::*,
    page::{Page, contents},
};
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path};
pub use sync::{PlaylistDiff, PlaylistStats, PlaylistSync};
use tokio::io::AsyncReadExt;

#[derive(Clone, Copy, Debug)]
/// Page limits and optional recommendations for [`YTMusic::get_playlist`].
pub struct PlaylistOptions {
    /// Additional tracks after the first page. Defaults to `Some(100)`. Use `Some(0)` for just the
    /// first page or `None` for all pages.
    pub limit: Option<usize>,
    /// Request related playlists. Defaults to `false`.
    pub related: bool,
    /// Number of suggestions for a playlist you own. Defaults to `0`.
    pub suggestions_limit: usize,
}

impl Default for PlaylistOptions {
    fn default() -> Self {
        Self {
            limit: Some(100),
            related: false,
            suggestions_limit: 0,
        }
    }
}

fn choice_editable(option: &Value, id: &str, video_id: &str) -> Option<bool> {
    let flags = [option.get("isEditable"), option.get("canEdit")];
    if flags
        .iter()
        .flatten()
        .any(|flag| flag.as_bool() == Some(false))
    {
        return Some(false);
    }
    if option["isDisabled"] == true || option["disabled"] == true {
        return None;
    }
    if flags.iter().any(Option::is_some) {
        return flags
            .iter()
            .flatten()
            .all(|flag| flag.as_bool() == Some(true))
            .then_some(true);
    }
    // Some menus offer both track-specific edits without a separate permission flag.
    let offers = |key: &str, action: &str, video_key: &str| {
        let edit = &option[key]["playlistEditEndpoint"];
        let [item] = list(&edit["actions"]) else {
            return false;
        };
        edit["playlistId"].as_str() == Some(id)
            && item["action"].as_str() == Some(action)
            && item[video_key].as_str() == Some(video_id)
    };
    (offers(
        "addToPlaylistServiceEndpoint",
        "ACTION_ADD_VIDEO",
        "addedVideoId",
    ) && offers(
        "removeFromPlaylistServiceEndpoint",
        "ACTION_REMOVE_VIDEO_BY_VIDEO_ID",
        "removedVideoId",
    ))
    .then_some(true)
}

impl YTMusic {
    /// Lists destinations offered for a video without adding it. Without an explicit edit flag,
    /// both edit commands must match the requested video and playlist. Unknowns remain `None`.
    /// A verified first-playlist prompt also returns an empty list.
    /// Use [`Self::add_playlist_items`] to add a video.
    pub async fn get_playlist_choices(&self, video_id: &str) -> Result<Vec<PlaylistChoice>> {
        self.require_auth()?;
        if !valid_id(video_id) {
            return Err(Error::Invalid("video_id"));
        }
        let data = self
            .post(
                "playlist/get_add_to_playlist",
                &json!({"videoIds":[video_id]}),
                None,
            )
            .await?;
        let menu =
            find_object(&data, "addToPlaylistRenderer").ok_or(Error::Format("playlist.choices"))?;
        // With no playlists the English menu can offer only creation for this video.
        if menu.get("playlists").is_none()
            && find_object(menu, "messageRenderer")
                .and_then(|m| text(&m["text"]))
                .as_deref()
                == Some("You haven't created any playlists")
            && find_object(menu, "createPlaylistEndpoint")
                .is_some_and(|ep| ep["videoIds"] == json!([video_id]))
            && find_object(menu, "playlistAddToOptionRenderer").is_none()
            && find_object(&data, "alertRenderer").is_none()
        {
            return Ok(Vec::new());
        }
        let choices = menu["playlists"]
            .as_array()
            .ok_or(Error::Format("playlist.choices"))?;
        Ok(choices
            .iter()
            .filter_map(|row| {
                let option = row.get("playlistAddToOptionRenderer")?;
                let id = option["playlistId"].as_str().filter(|id| !id.is_empty())?;
                let contains = match option["containsSelectedVideos"].as_str() {
                    Some("ALL") => Some(true),
                    Some("NONE") => Some(false),
                    _ => option["containsSelectedVideos"].as_bool(),
                };
                let editable = choice_editable(option, id, video_id);
                Some(PlaylistChoice {
                    playlist_id: id.to_owned(),
                    title: text(&option["title"])?,
                    contains_video: contains,
                    is_editable: editable,
                })
            })
            .collect())
    }

    /// Loads a playlist in order, including repeated tracks. The first page does not count against
    /// `limit`. Keep each occurrence's `set_video_id` to edit it later. Missing track rows with a
    /// positive track count return [`Error::Format`]. Read-only access does not imply public visibility.
    pub async fn get_playlist(&self, id: &str, options: PlaylistOptions) -> Result<Playlist> {
        self.read_playlist(id, options, Reading::Normal).await
    }

    /// Displays usable tracks and reports discarded rows and optional recommendation errors.
    /// A failed main page is still an error. Never use this view to authorize edits.
    pub async fn get_playlist_with_report(
        &self,
        id: &str,
        options: PlaylistOptions,
    ) -> Result<ReadReport<Playlist>> {
        let mode = Reading::report();
        let data = self.read_playlist(id, options, mode.clone()).await?;
        mode.finish(data)
    }

    async fn read_playlist(
        &self,
        id: &str,
        options: PlaylistOptions,
        reading: Reading,
    ) -> Result<Playlist> {
        let (mut header, tracks) = self.playlist_pages(id, options, reading).await?;
        header.duration_seconds = Some(total_duration(&tracks.items));
        header.tracks = tracks.items;
        Ok(header)
    }

    /// Loads the first page of playlist tracks. Use [`Pager::next_page`] to continue or
    /// [`Self::get_playlist`] for the header, duration and recommendations.
    pub async fn get_playlist_page(&self, id: &str) -> Result<Pager<'_, Track>> {
        let options = PlaylistOptions {
            limit: Some(0),
            ..Default::default()
        };
        let (_, tracks) = self.playlist_pages(id, options, Reading::Normal).await?;
        Ok(tracks)
    }

    async fn playlist_pages(
        &self,
        id: &str,
        options: PlaylistOptions,
        reading: Reading,
    ) -> Result<(Playlist, Pager<'_, Track>)> {
        let strict = matches!(reading, Reading::Snapshot);
        let id = self.readable_playlist(id)?;
        let body = json!({"browseId":format!("VL{id}")});
        let response = self.browse_page(&body, crate::decode::Read::Tracks).await?;
        let columns = &playlist_contents(&response)?["twoColumnBrowseResultsRenderer"];
        let section = &columns["secondaryContents"]["sectionListRenderer"];
        let shelf = contents(section)?
            .iter()
            .find_map(|r| r.get("musicPlaylistShelfRenderer"))
            .ok_or(Error::Format("playlist.shelf"))?;
        let first =
            &crate::page::tab_content(&columns["tabs"], 0)["sectionListRenderer"]["contents"][0];
        let audio = id.starts_with("OLA") && first.is_null();
        let mut result = if audio {
            Playlist {
                owned: Some(false),
                playlist_id: string(&shelf["targetId"]),
                ..Default::default()
            }
        } else {
            header(first)?
        };
        // A shared list may omit the play button. Never infer identity from the request alone.
        if !strict && result.playlist_id.is_none() && shelf["targetId"].as_str() == Some(id) {
            result.playlist_id = Some(id.to_owned());
        }
        let mode = if result.collaborators.is_some() {
            TrackList::Collaborative
        } else {
            TrackList::Regular
        };
        if strict && result.playlist_id.as_deref() != Some(id) {
            return Err(Error::Format("playlist.incomplete"));
        }
        let rows = if shelf.is_object()
            && shelf.get("contents").is_none()
            && (result.track_count == Some(0)
                || (result.track_count.is_none() && matches!(reading, Reading::Normal)))
        {
            &[][..]
        } else {
            contents(shelf)?
        };
        let (rows, token) = crate::page::checked_rows(shelf, rows)?;
        if !audio && (options.related || options.suggestions_limit > 0) {
            let extras = match crate::page::checked_next_token(section) {
                Ok(Some(token)) => self.extras(&mut result, &body, options, token).await,
                Ok(None) => Ok(()),
                Err(e) => Err(e),
            };
            if let Err(error) = extras {
                reading.extras_failed(error)?;
            }
        }
        let parse = move |rows: &[Value]| {
            let tracks = reading.rows(rows, |rows| track_list(rows, mode))?;
            if strict && rows.len() != tracks.len() {
                return Err(Error::Format("playlist.incomplete"));
            }
            Ok(tracks)
        };
        let mut tracks = Pager::new(self, body, parse(rows)?);
        tracks.follow(Page::PlaylistShelf, token, parse);
        drop(response);
        // The first page does not count toward the track limit.
        let limit = tracks
            .items
            .len()
            .saturating_add(options.limit.unwrap_or(usize::MAX));
        tracks.fill(limit).await?;
        if audio {
            result.title = tracks
                .items
                .first()
                .and_then(|r| r.album.as_ref()?.name.clone());
            if !strict {
                result.track_count = Some(tracks.items.len() as u64);
            }
        }
        Ok((result, tracks))
    }

    async fn extras(
        &self,
        result: &mut Playlist,
        body: &Value,
        options: PlaylistOptions,
        token: &str,
    ) -> Result<()> {
        let mut related = Some(token);
        let response;
        if result.owned == Some(true) && (options.related || options.suggestions_limit > 0) {
            response = self.post("browse", body, Some(token)).await?;
            let section = response["continuationContents"]
                .get("sectionListContinuation")
                .filter(|value| value.is_object())
                .ok_or(Error::Format("playlist.sectionListContinuation"))?;
            if options.suggestions_limit > 0
                && let Some(row) = contents(section)?.first()
            {
                let shelf = &row["musicShelfRenderer"];
                let parse = |rows: &[Value]| track_list(rows, TrackList::Regular);
                result.suggestions = parse(contents(shelf)?)?;
                self.extend(
                    Page::Suggestions,
                    body,
                    crate::page::suggestion_token(shelf),
                    &mut result.suggestions,
                    options.suggestions_limit,
                    parse,
                )
                .await?;
            }
            related = if options.related {
                crate::page::checked_next_token(section)?
            } else {
                None
            };
        }
        if options.related
            && let Some(t) = related
        {
            let data = self.post("browse", body, Some(t)).await?;
            let shelf = &data["continuationContents"]["sectionListContinuation"]["contents"][0]["musicCarouselShelfRenderer"];
            let rows = contents(shelf)?.iter().filter_map(|r| r.get(TILE));
            result.related = rows
                .map(|v| parse(playlist(v, false)?, "playlist.related"))
                .collect::<Result<_>>()?;
        }
        Ok(())
    }
}

pub(super) fn playlist_contents(data: &Value) -> Result<&Value> {
    match data.get("contents") {
        Some(contents) => Ok(contents),
        // A private playlist can carry noindex even when it is readable.
        None if data.get("header").is_none()
            && data["microformat"]["microformatDataRenderer"]["noindex"] == true =>
        {
            Err(Error::PlaylistUnavailable)
        }
        None => Err(Error::Format("playlist.contents")),
    }
}

fn header(first: &Value) -> Result<Playlist> {
    let edit = &first["musicEditablePlaylistDetailHeaderRenderer"];
    let owned = !edit.is_null();
    let header = if owned {
        &edit["header"]["musicResponsiveHeaderRenderer"]
    } else {
        &first["musicResponsiveHeaderRenderer"]
    };
    let desc = header["description"]["musicDescriptionShelfRenderer"]["description"]["runs"]
        .as_array()
        .map(|runs| {
            runs.iter()
                .filter_map(|r| r["text"].as_str())
                .collect::<String>()
        });
    let mut result = header_meta(header)?;
    result["owned"] = owned.into();
    result["description"] = desc.into();
    if owned {
        result["id"] = edit["playlistId"].clone();
        result["privacy"] =
            edit["editHeader"]["musicPlaylistEditHeaderRenderer"]["privacy"].clone();
    } else {
        let buttons = list(&header["buttons"]);
        result["id"] =
            json!(buttons.iter().find_map(|b| playlist_id(
                &b["musicPlayButtonRenderer"]["playNavigationEndpoint"]
            )));
        result["privacy"] = string(&header["privacy"]).into();
    }
    let skip = if owned { 4 } else { 2 };
    let mut meta = Track::default();
    metadata_runs(
        &mut meta,
        list(&header["subtitle"]["runs"])
            .get(skip..)
            .unwrap_or_default(),
        false,
        false,
    );
    let mut playlist: Playlist = parse(result, "playlist.header")?;
    playlist.year = meta.year;
    if playlist.authors.is_empty() {
        playlist.authors = meta.artists;
    }
    Ok(playlist)
}

pub(super) fn header_meta(header: &Value) -> Result<Value> {
    let runs = header["title"]["runs"]
        .as_array()
        .ok_or(Error::Format("playlist.title"))?;
    let name: String = runs.iter().filter_map(|v| v["text"].as_str()).collect();
    let mut result = json!({"title":name,"thumbnails":thumbnails(header),
        "views":null,"duration":null,"trackCount":null});
    if let Some(stack) = header["facepile"].get("avatarStackViewModel") {
        let ctx = &stack["rendererContext"];
        let command = &ctx["commandContext"]["onTap"]["innertubeCommand"];
        if command["showEngagementPanelEndpoint"]["identifier"]["tag"] == "PAplaylist_collaborate" {
            let avatars: Vec<_> = list(&stack["avatars"])
                .iter()
                .map(|a| &a["avatarViewModel"]["image"]["sources"][0])
                .collect();
            result["collaborators"] =
                json!({"text":ctx["accessibilityContext"]["label"],"avatars":avatars});
        } else {
            result["author"] =
                json!({"name":stack["text"]["content"],"id":command["browseEndpoint"]["browseId"]});
        }
    }
    let meta = &header["secondSubtitle"]["runs"];
    let n = list(meta).len();
    let i = if n > 3 { 2 } else { 0 };
    if n > 3 {
        result["views"] = json!(number(&meta[0]["text"]));
    }
    if n > 1 {
        result["duration"] = meta[i + 2]["text"].clone();
    }
    result["trackCount"] = json!(number(&meta[i]["text"]));
    Ok(result)
}

#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
#[serde(rename_all = "UPPERCASE")]
/// Who can access a playlist.
pub enum PrivacyStatus {
    /// Anyone can find and open it.
    Public,
    #[default]
    /// Only the owner can open it.
    Private,
    /// Anyone with the link can open it.
    Unlisted,
}

#[derive(Clone, Copy, Debug)]
/// Playlist track ordering.
pub enum PlaylistSortOrder {
    /// Manual ordering.
    Manual,
    /// Newest additions first.
    NewestFirst,
    /// Oldest additions first.
    NewestLast,
    /// Highest vote totals first.
    TopVoted,
    /// Sort by track title.
    Title,
    /// Sort by artist.
    Artist,
    /// Sort by album.
    Album,
}

impl PlaylistSortOrder {
    fn action(self) -> Value {
        use PlaylistSortOrder::*;
        // WEB_REMIX edit commands use separate number spaces for dynamic and fixed ordering.
        let dynamic = |order: i32| json!({"action":"ACTION_SET_PLAYLIST_DYNAMIC_SORT_PREFERENCE","playlistDynamicSortPreference":order});
        let fixed = |order: i32| json!({"action":"ACTION_SET_PLAYLIST_VIDEO_ORDER","playlistVideoOrder":order});
        match self {
            Manual => fixed(0),
            NewestFirst => fixed(1),
            NewestLast => fixed(2),
            TopVoted => fixed(6),
            Title => dynamic(1),
            Artist => dynamic(2),
            Album => dynamic(3),
        }
    }
}

#[derive(Clone, Copy, Debug)]
// Wire values for itemVotePermission in ACTION_SET_ALLOW_ITEM_VOTE.
/// Who can vote on playlist entries.
pub enum PlaylistVoteEditOptions {
    /// Everyone can vote.
    EveryoneCanVote = 1,
    /// Only collaborators can vote.
    CollaboratorsOnly = 2,
    /// Voting is disabled.
    Off = 3,
}

#[derive(Default)]
/// Initial tracks and visibility for a new playlist.
pub struct CreatePlaylist<'a> {
    /// Visibility of the new playlist. Defaults to private.
    pub privacy: PrivacyStatus,
    /// Initial video IDs in insertion order.
    pub video_ids: Option<&'a [&'a str]>,
    /// Playlist to copy into the new list.
    pub source_playlist: Option<&'a str>,
}

#[derive(Default)]
/// Changes to a playlist. Leave fields at `None` to keep their current values.
pub struct EditPlaylist<'a> {
    /// New nonblank title without angle brackets.
    pub title: Option<&'a str>,
    /// New description. Use `Some("")` to clear it.
    pub description: Option<&'a str>,
    /// New visibility setting.
    pub privacy: Option<PrivacyStatus>,
    /// Use `Some(true)` to enable collaboration and request an invitation link.
    pub collaboration: Option<bool>,
    /// The entry's `set_video_id` and that of its new successor. Use `None` as the successor to
    /// move it to the end.
    pub move_item: Option<(&'a str, Option<&'a str>)>,
    /// ID of a playlist whose tracks should be added.
    pub add_playlist_id: Option<&'a str>,
    /// New track ordering.
    pub sort_order: Option<PlaylistSortOrder>,
    /// Whether to insert new tracks at the top.
    pub add_to_top: Option<bool>,
    /// Voting permissions.
    pub vote_option: Option<PlaylistVoteEditOptions>,
}

/// Outcome after all destination entries have been confirmed. A move is not atomic.
#[derive(Debug)]
#[must_use = "check whether removal from the source was confirmed"]
#[non_exhaustive]
pub enum PlaylistMove {
    /// Both writes succeeded. `added` contains the new destination entries in request order.
    Moved { added: Vec<PlaylistEntry> },
    /// Copying succeeded, but removal failed or could not be confirmed. Do not repeat the copy.
    RemovalFailed {
        added: Vec<PlaylistEntry>,
        error: Error,
    },
}

fn confirm_edit(edit: &PlaylistEdit) -> Result<()> {
    confirm_status(edit.status())
}

pub(super) fn confirm_status(status: Option<ChangeStatus>) -> Result<()> {
    match status {
        Some(ChangeStatus::Succeeded) => Ok(()),
        Some(ChangeStatus::Failed | ChangeStatus::Rejected | ChangeStatus::Denied) => {
            Err(Error::Rejected)
        }
        _ => Err(Error::UnknownOutcome),
    }
}

fn edit_result(result: Value) -> PlaylistEdit {
    let status = string(&result["status"]);
    let mut edit = PlaylistEdit {
        status,
        raw: result,
        ..Default::default()
    };
    if edit.status() == Some(ChangeStatus::Succeeded) {
        edit.join_collaboration_token = edit.raw["collaborationInviteLink"]
            .as_str()
            .and_then(|s| reqwest::Url::parse(s).ok())
            .and_then(|u| {
                u.query_pairs()
                    .find(|(k, v)| k == "jct" && !v.trim().is_empty())
                    .map(|(_, v)| v.into_owned())
            });
        edit.added = list(&edit.raw["playlistEditResults"])
            .iter()
            .map(|row| {
                let data = &row["playlistEditVideoAddedResultData"];
                let entry = PlaylistEntry {
                    video_id: string(&data["videoId"])?,
                    set_video_id: string(&data["setVideoId"])?,
                };
                entry.validate().ok()?;
                Some(entry)
            })
            .collect();
    }
    edit
}

fn check_title(title: &str) -> Result<()> {
    if title.trim().is_empty() || title.contains(['<', '>']) {
        return Err(Error::Invalid("playlist title"));
    }
    Ok(())
}

fn playlist_key(id: &str) -> Result<&str> {
    let key = id.strip_prefix("VL").unwrap_or(id);
    if key.trim().is_empty() {
        return Err(Error::Invalid("empty playlist ID"));
    }
    check_id(key, "playlist ID")?;
    Ok(key)
}

fn cover_image_key() -> Value {
    json!({"type":"PLAYLIST_IMAGE_TYPE_CUSTOM_THUMBNAIL","name":"studio_square_thumbnail"})
}

fn check_cover_id(id: &str) -> Result<()> {
    if !valid_id(playlist_key(id)?) {
        return Err(Error::Invalid("playlist ID"));
    }
    Ok(())
}

async fn cover_bytes(path: &Path) -> Result<Vec<u8>> {
    // Local safety limit. The service can impose a smaller limit.
    const MAX: u64 = 16 * 1024 * 1024;
    let (mut file, size) = super::uploads::open_upload(path).await?;
    if !(1..=MAX).contains(&size) {
        return Err(Error::Invalid("cover size"));
    }
    let mut image = vec![0; size as usize];
    file.read_exact(&mut image).await?;
    let png = image.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
        && image.ends_with(b"\0\0\0\0IEND\xaeB`\x82")
        && image.windows(4).any(|w| w == b"IDAT");
    let jpeg = image.starts_with(b"\xff\xd8\xff")
        && image.ends_with(b"\xff\xd9")
        && image.windows(2).any(|w| w == b"\xff\xda");
    if !png && !jpeg {
        return Err(Error::Invalid("JPEG or PNG cover required"));
    }
    Ok(image)
}

fn plain_text(mut html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    while let Some((before, tail)) = html.split_once('<') {
        out.push_str(before);
        let name = tail.strip_prefix('/').unwrap_or(tail);
        if !name.starts_with(|ch: char| ch.is_ascii_alphabetic()) && !tail.starts_with('!') {
            out.push('<');
            html = tail;
            continue;
        }
        // An attribute may contain '>' inside quotes.
        let mut quote = None;
        let end = tail.find(|ch| match quote {
            Some(q) if ch == q => {
                quote = None;
                false
            }
            Some(_) => false,
            None if ch == '"' || ch == '\'' => {
                quote = Some(ch);
                false
            }
            None => ch == '>',
        });
        let Some(end) = end else {
            out.push('<');
            out.push_str(tail);
            return out;
        };
        html = &tail[end + 1..];
    }
    out.push_str(html);
    out
}

impl YTMusic {
    pub(super) fn readable_playlist<'a>(&self, id: &'a str) -> Result<&'a str> {
        let id = playlist_key(id)?;
        if matches!(id, "LM" | "SE" | "RDPN") {
            self.require_auth()?;
        }
        Ok(id)
    }

    /// Opens the signed-in user's liked songs. The limit applies after the first page.
    pub async fn get_liked_songs(&self, limit: Option<usize>) -> Result<Playlist> {
        self.get_playlist(
            "LM",
            PlaylistOptions {
                limit,
                ..Default::default()
            },
        )
        .await
    }

    /// Opens the signed-in user's saved podcast episodes. The limit applies after the first page.
    pub async fn get_saved_episodes(&self, limit: Option<usize>) -> Result<Playlist> {
        self.get_playlist(
            "SE",
            PlaylistOptions {
                limit,
                ..Default::default()
            },
        )
        .await
    }

    /// Rates a playlist. Use `LikeStatus::Indifferent` to remove the rating.
    pub async fn rate_playlist(&self, id: &str, rating: super::LikeStatus) -> Result<Change> {
        self.change(
            rating.endpoint(),
            &json!({"target":{"playlistId":playlist_key(id)?}}),
        )
        .await
        .map(Change::from)
    }

    /// Creates a private playlist by default. The title must be nonblank and contain no angle
    /// brackets. HTML tags are stripped from the description. An explicit refusal overrides any
    /// returned ID. If confirmation is ambiguous, check
    /// your playlists before retrying [`Error::UnknownOutcome`].
    pub async fn create_playlist(
        &self,
        title: &str,
        description: &str,
        options: CreatePlaylist<'_>,
    ) -> Result<String> {
        check_title(title)?;
        let mut body = json!({"title":title,"description":plain_text(description),"privacyStatus":options.privacy});
        if let Some(ids) = options.video_ids {
            for id in ids {
                check_id(id, "videoId")?;
            }
            body["videoIds"] = json!(ids);
        }
        if let Some(id) = options.source_playlist {
            body["sourcePlaylistId"] = playlist_key(id)?.into();
        }
        let result = self.change("playlist/create", &body).await?;
        if let Some(status) = result.get("status") {
            confirm_status(status.as_str().map(ChangeStatus::from))?;
        }
        string(&result["playlistId"])
            .filter(|id| valid_id(id))
            .ok_or(Error::UnknownOutcome)
    }

    async fn update_playlist(&self, id: &str, actions: Vec<Value>) -> Result<Value> {
        if actions.is_empty() {
            return Err(Error::Invalid("empty playlist update"));
        }
        let mut body = json!({"playlistId":playlist_key(id)?});
        body["actions"] = Value::Array(actions);
        self.change("browse/edit_playlist", &body).await
    }

    /// Sets a custom cover using a browser session. Supply a JPEG or PNG up to 16 MiB. File
    /// metadata is sent unchanged. On [`Error::UnknownOutcome`], check the playlist before
    /// retrying.
    pub async fn set_playlist_thumbnail(&self, id: &str, path: impl AsRef<Path>) -> Result<()> {
        self.require_auth()?;
        if !self.browser_session() {
            return Err(Error::Invalid("browser session required"));
        }
        check_cover_id(id)?;
        let image = cover_bytes(path.as_ref()).await?;
        let blob = self.upload_cover(image).await?;
        let result = self
            .update_playlist(
                id,
                vec![json!({
                    "action":"ACTION_SET_CUSTOM_THUMBNAIL",
                    "addedCustomThumbnail":{
                        "playlistScottyEncryptedBlobId":blob,
                        "imageKey":cover_image_key()
                    }
                })],
            )
            .await?;
        if result.get("status").is_some() {
            return confirm_status(result["status"].as_str().map(ChangeStatus::from));
        }
        // Some uploads return just the updated header.
        let thumbnail =
            find_object(&result["newHeader"], "thumbnail").ok_or(Error::UnknownOutcome)?;
        for key in ["musicThumbnailRenderer", "croppedSquareThumbnailRenderer"] {
            if thumbnail[key]["thumbnail"]["thumbnails"][0]["url"]
                .as_str()
                .is_some_and(|s| !s.is_empty())
            {
                return Ok(());
            }
        }
        Err(Error::UnknownOutcome)
    }

    /// Restores the default cover. Keep a copy of the original. A header alone does not confirm removal. On
    /// [`Error::UnknownOutcome`], check the remote state before retrying.
    pub async fn remove_playlist_thumbnail(&self, id: &str) -> Result<()> {
        self.require_auth()?;
        check_cover_id(id)?;
        let result = self
            .update_playlist(
                id,
                vec![json!({
                    "action":"ACTION_REMOVE_CUSTOM_THUMBNAIL",
                    "deletedCustomThumbnail":cover_image_key()
                })],
            )
            .await?;
        confirm_status(result["status"].as_str().map(ChangeStatus::from))
    }

    /// Accepts an invitation. Pass `list` from the invitation URL as `id` and `jct` as `token`.
    /// Keep the token private and check the returned status.
    pub async fn join_collaborative_playlist(&self, id: &str, token: &str) -> Result<PlaylistEdit> {
        check_id(token, "collaboration token")?;
        let action = json!({"action":"ACTION_JOIN_COLLABORATION","joinCollaborationToken":token});
        self.update_playlist(id, vec![action])
            .await
            .map(edit_result)
    }

    /// Removes HTML tags from descriptions as on creation. Use `Some("")` to clear the description.
    /// Collaboration requires an unlisted or public playlist. Verify its visibility before
    /// requesting an invite, then check `status` and `join_collaboration_token`. A missing
    /// invitation link leaves the token unset.
    pub async fn edit_playlist(&self, id: &str, edit: EditPlaylist<'_>) -> Result<PlaylistEdit> {
        let mut actions = Vec::new();
        if let Some(name) = edit.title {
            check_title(name)?;
            actions.push(json!({"action":"ACTION_SET_PLAYLIST_NAME","playlistName":name}));
        }
        if let Some(text) = edit.description {
            actions.push(
                json!({"action":"ACTION_SET_PLAYLIST_DESCRIPTION","playlistDescription":plain_text(text)}),
            );
        }
        if let Some(privacy) = edit.privacy {
            actions.push(json!({"action":"ACTION_SET_PLAYLIST_PRIVACY","playlistPrivacy":privacy}));
        }
        if let Some(open) = edit.collaboration {
            actions.push(if open {
                json!({"action":"ACTION_CREATE_COLLABORATION_INVITE_LINK"})
            } else {
                json!({"action":"ACTION_SET_CLOSED_TO_CONTRIBUTIONS","closedToContributions":true})
            });
        }
        if let Some((entry, next)) = edit.move_item {
            check_id(entry, "setVideoId")?;
            let mut action = json!({"action":"ACTION_MOVE_VIDEO_BEFORE","setVideoId":entry});
            if let Some(next) = next {
                check_id(next, "setVideoId")?;
                action["movedSetVideoIdSuccessor"] = next.into();
            }
            actions.push(action);
        }
        if let Some(id) = edit.add_playlist_id {
            actions
                .push(json!({"action":"ACTION_ADD_PLAYLIST","addedFullListId":playlist_key(id)?}));
        }
        if let Some(sort) = edit.sort_order {
            actions.push(sort.action());
        }
        if let Some(top) = edit.add_to_top {
            actions.push(json!({"action":"ACTION_SET_ADD_TO_TOP","addToTop":top.to_string()}));
        }
        if let Some(vote) = edit.vote_option {
            actions.push(
                json!({"action":"ACTION_SET_ALLOW_ITEM_VOTE","itemVotePermission":vote as u8}),
            );
        }
        self.update_playlist(id, actions).await.map(edit_result)
    }

    /// Adds video IDs or copies a playlist with `&[]` and `Some(source_id)`. Repeated IDs require
    /// `duplicates: true`. Inspect `status` and the per-entry results in `added`.
    pub async fn add_playlist_items(
        &self,
        id: &str,
        video_ids: &[&str],
        source_playlist: Option<&str>,
        duplicates: bool,
    ) -> Result<PlaylistEdit> {
        let mut seen = HashSet::new();
        let mut actions = Vec::new();
        for &video in video_ids {
            check_id(video, "videoId")?;
            if !duplicates && !seen.insert(video) {
                return Err(Error::Invalid("duplicate video ID"));
            }
            let mut item = json!({"action":"ACTION_ADD_VIDEO","addedVideoId":video});
            if duplicates {
                item["dedupeOption"] = "DEDUPE_OPTION_SKIP".into();
            }
            actions.push(item);
        }
        if let Some(source) = source_playlist {
            actions.push(
                json!({"action":"ACTION_ADD_PLAYLIST","addedFullListId":playlist_key(source)?}),
            );
            if video_ids.is_empty() {
                actions.push(json!({"action":"ACTION_ADD_VIDEO","addedVideoId":null}));
            }
        }
        self.update_playlist(id, actions).await.map(edit_result)
    }

    /// Copies specific occurrences, then removes them only after confirming every destination ID.
    ///
    /// The playlists must be distinct. Repeated songs require distinct source `set_video_id`s.
    /// An error before removal leaves the source untouched. The destination may already contain
    /// some copies. After interruption or an unconfirmed write, inspect both lists before retrying.
    /// [`PlaylistMove::RemovalFailed`] retains the destination entries and the removal error.
    pub async fn move_playlist_items(
        &self,
        source: &str,
        destination: &str,
        entries: &[PlaylistEntry],
    ) -> Result<PlaylistMove> {
        if playlist_key(source)? == playlist_key(destination)? {
            return Err(Error::Invalid("identical playlists"));
        }
        if entries.is_empty() {
            return Err(Error::Invalid("empty playlist move"));
        }
        let mut seen = HashSet::new();
        let mut ids = Vec::with_capacity(entries.len());
        for entry in entries {
            entry.validate()?;
            if !seen.insert(entry.set_video_id.as_str()) {
                return Err(Error::Invalid("duplicate playlist entry"));
            }
            ids.push(entry.video_id.as_str());
        }

        let copy = self
            .add_playlist_items(destination, &ids, None, true)
            .await?;
        confirm_edit(&copy)?;
        let added = copy
            .added
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or(Error::UnknownOutcome)?;
        seen.clear();
        if added.len() != entries.len()
            || !added
                .iter()
                .zip(&ids)
                .all(|(item, id)| item.video_id == *id && seen.insert(item.set_video_id.as_str()))
        {
            return Err(Error::UnknownOutcome);
        }
        match self
            .remove_playlist_items(source, entries)
            .await
            .and_then(|edit| confirm_edit(&edit))
        {
            Ok(()) => Ok(PlaylistMove::Moved { added }),
            Err(error) => Ok(PlaylistMove::RemovalFailed { added, error }),
        }
    }

    /// Removes specific occurrences. Convert each track with `PlaylistEntry::try_from(track)?`. An
    /// incomplete ID pair rejects the entire request before transmission.
    pub async fn remove_playlist_items(
        &self,
        id: &str,
        videos: &[PlaylistEntry],
    ) -> Result<PlaylistEdit> {
        let mut actions = Vec::with_capacity(videos.len());
        for item in videos {
            item.validate()?;
            actions.push(json!({
                "action":"ACTION_REMOVE_VIDEO",
                "removedVideoId":item.video_id, "setVideoId":item.set_video_id
            }));
        }
        self.update_playlist(id, actions).await.map(edit_result)
    }

    /// Deletes a playlist you own. Check the title and ID first. To remove another user's playlist
    /// from your library, clear its rating instead. Check for `STATUS_SUCCEEDED`.
    pub async fn delete_playlist(&self, id: &str) -> Result<Change> {
        self.change("playlist/delete", &json!({"playlistId":playlist_key(id)?}))
            .await
            .map(Change::from)
    }
}
