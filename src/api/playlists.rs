//! YouTube Music playlist management.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// Create, edit, rate, join, and delete playlists. Moves and removals use
// `setVideoId` to distinguish repeated occurrences of the same video.

use crate::{
    Change, ChangeStatus, Playlist, PlaylistChoice, PlaylistEdit, PlaylistEntry, Track,
    cards::parse,
};
use crate::{
    Error, Pager, Result, YTMusic,
    content::*,
    page::{Page, contents, next_token},
};
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path};
use tokio::io::AsyncReadExt;

#[derive(Clone, Copy, Debug)]
/// Сколько страниц и дополнительных подборок запросить в `YTMusic::get_playlist`.
pub struct PlaylistOptions {
    /// Сколько треков загрузить после первой страницы. По умолчанию `Some(100)`.
    pub limit: Option<usize>,
    /// Запросить похожие плейлисты. По умолчанию `false`.
    pub related: bool,
    /// Сколько треков предложить для добавления в свой плейлист. По умолчанию `0`.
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

impl YTMusic {
    /// Показывает варианты из меню добавления песни за один запрос. Нужна сессия.
    ///
    /// Передай `video_id` из поиска. Если сервис не сообщил, есть ли трек в плейлисте
    /// или можно ли его менять, `contains_video` или `is_editable` будет `None`.
    /// Для добавления отдельно вызови [`Self::add_playlist_items`].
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
        let choices = find_object(&data, "addToPlaylistRenderer")
            .and_then(|menu| menu["playlists"].as_array())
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
                let editable = option["isEditable"]
                    .as_bool()
                    .or_else(|| option["canEdit"].as_bool());
                Some(PlaylistChoice {
                    playlist_id: id.to_owned(),
                    title: text(&option["title"])?,
                    contains_video: contains,
                    is_editable: editable,
                })
            })
            .collect())
    }

    /// Загружает плейлист по `playlist_id` с префиксом `VL` или без него.
    ///
    /// Первая страница всегда входит в `tracks`. `limit` применяется к следующим страницам.
    /// `Some(0)` оставляет первую, `None` запрашивает все. Сохрани `set_video_id` у каждого
    /// вхождения, если планируешь редактировать список.
    pub async fn get_playlist(&self, id: &str, options: PlaylistOptions) -> Result<Playlist> {
        let (mut header, tracks) = self.playlist_pages(id, options).await?;
        header.duration_seconds = Some(total_duration(&tracks.items));
        header.tracks = tracks.items;
        Ok(header)
    }

    /// Загружает первую страницу треков плейлиста по ID с префиксом `VL` или без него.
    /// Сохраняет повторы и `set_video_id`. Для продолжения вызови [`Pager::next_page`].
    /// Для заголовка, общей длительности и рекомендаций используй [`Self::get_playlist`].
    pub async fn get_playlist_page(&self, id: &str) -> Result<Pager<'_, Track>> {
        let options = PlaylistOptions {
            limit: Some(0),
            ..Default::default()
        };
        let (_, tracks) = self.playlist_pages(id, options).await?;
        Ok(tracks)
    }

    async fn playlist_pages(
        &self,
        id: &str,
        options: PlaylistOptions,
    ) -> Result<(Playlist, Pager<'_, Track>)> {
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
            &columns["tabs"][0]["tabRenderer"]["content"]["sectionListRenderer"]["contents"][0];
        let audio = id.starts_with("OLA") && first.is_null();
        let mut result = if audio {
            Playlist {
                owned: Some(false),
                privacy: Some("PUBLIC".into()),
                playlist_id: string(&shelf["targetId"]),
                ..Default::default()
            }
        } else {
            header(first)?
        };
        let mode = if result.collaborators.is_some() {
            TrackList::Collaborative
        } else {
            TrackList::Regular
        };
        result.playlist_id.get_or_insert_with(|| id.to_owned());
        if !audio && let Some(token) = next_token(section) {
            self.extras(&mut result, &body, options, token).await?;
        }
        let rows = if shelf.is_object() && shelf.get("contents").is_none() {
            &[][..]
        } else {
            contents(shelf)?
        };
        let mut tracks = Pager::new(self, body, track_list(rows, mode)?);
        let (kind, token) = Page::PlaylistShelf.with_inline_token(shelf, rows);
        tracks.follow(kind, token, move |rows| track_list(rows, mode));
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
            result.track_count = Some(tracks.items.len() as u64);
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
                    Page::Suggestions.token(shelf),
                    &mut result.suggestions,
                    options.suggestions_limit,
                    parse,
                )
                .await?;
            }
            related = next_token(section);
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
        result["privacy"] = "PUBLIC".into();
    }
    let skip = if owned { 4 } else { 2 };
    let mut meta = Track::default();
    song_runs(
        &mut meta,
        list(&header["subtitle"]["runs"])
            .get(skip..)
            .unwrap_or_default(),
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
/// Кому доступен плейлист. При создании по умолчанию выбран `Private`.
pub enum PrivacyStatus {
    /// Доступен всем и виден в поиске.
    Public,
    #[default]
    /// Доступен только владельцу.
    Private,
    /// Доступен по ссылке.
    Unlisted,
}

#[derive(Clone, Copy, Debug)]
/// Порядок треков в плейлисте. Для перемещения отдельных записей выбери `Manual`.
pub enum PlaylistSortOrder {
    /// Ручной порядок.
    Manual,
    /// Новые записи в начале.
    NewestFirst,
    /// Новые записи в конце.
    NewestLast,
    /// Сначала треки с большим числом голосов.
    TopVoted,
    /// По названию трека.
    Title,
    /// По исполнителю.
    Artist,
    /// По альбому.
    Album,
}

impl PlaylistSortOrder {
    fn action(self) -> Value {
        use PlaylistSortOrder::*;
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
/// Кто может голосовать за треки в совместном плейлисте.
pub enum PlaylistVoteEditOptions {
    /// Голосовать могут все.
    EveryoneCanVote = 1,
    /// Голосовать могут только соавторы.
    CollaboratorsOnly = 2,
    /// Голосование выключено.
    Off = 3,
}

#[derive(Default)]
/// Начальный состав и доступ к новому плейлисту. По умолчанию он пустой и закрытый.
pub struct CreatePlaylist<'a> {
    /// Доступ к плейлисту.
    pub privacy: PrivacyStatus,
    /// ID треков для добавления при создании.
    pub video_ids: Option<&'a [&'a str]>,
    /// ID плейлиста, из которого нужно скопировать треки.
    pub source_playlist: Option<&'a str>,
}

#[derive(Default)]
/// Изменения плейлиста. Заполни только нужные поля. У всех полей по умолчанию стоит
/// `None`.
pub struct EditPlaylist<'a> {
    /// Новое название. Строка из одних пробелов недопустима.
    pub title: Option<&'a str>,
    /// Новое описание. `Some("")` удалит старый текст.
    pub description: Option<&'a str>,
    /// Кто может открыть плейлист.
    pub privacy: Option<PrivacyStatus>,
    /// `Some(true)` создает приглашение. `Some(false)` закрывает доступ к редактированию для
    /// соавторов.
    pub collaboration: Option<bool>,
    /// Пара из `set_video_id` перемещаемой записи и `set_video_id` следующей. `None` на второй
    /// позиции переносит запись в конец.
    pub move_item: Option<(&'a str, Option<&'a str>)>,
    /// ID плейлиста, треки которого нужно добавить.
    pub add_playlist_id: Option<&'a str>,
    /// Порядок треков после изменения.
    pub sort_order: Option<PlaylistSortOrder>,
    /// Добавлять новые треки в начало списка.
    pub add_to_top: Option<bool>,
    /// Кто может голосовать за треки.
    pub vote_option: Option<PlaylistVoteEditOptions>,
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
    if !tokio::fs::metadata(path).await?.is_file() {
        return Err(Error::Invalid("regular file required"));
    }
    let mut file = tokio::fs::File::open(path).await?;
    let size = file.metadata().await?.len();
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

    /// Открывает личный плейлист понравившихся треков `LM`.
    ///
    /// Список лежит в `tracks`. Для `limit` действуют правила `get_playlist`: первая страница
    /// не входит в лимит.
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

    /// Открывает личный плейлист сохраненных выпусков `SE`.
    ///
    /// Смотри массив `tracks`. Передай `Some(0)` для первой страницы или `None` для всей
    /// подборки.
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

    /// Ставит или снимает оценку плейлиста.
    ///
    /// Передай `playlist_id` без префикса `VL`. Для сохранения выбери `LikeStatus::Like`, для
    /// снятия оценки `LikeStatus::Indifferent`.
    pub async fn rate_playlist(&self, id: &str, rating: super::LikeStatus) -> Result<Change> {
        self.change(
            rating.endpoint(),
            &json!({"target":{"playlistId":playlist_key(id)?}}),
        )
        .await
        .map(Change::from)
    }

    /// Создает плейлист и возвращает его ID.
    ///
    /// По умолчанию плейлист закрытый. Название не должно содержать `<` и `>`. Из описания
    /// удаляются HTML-теги. Если сервис не прислал ID, вернется [`Error::UnknownOutcome`].
    /// Проверь список своих плейлистов перед повтором.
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

    /// Ставит собственную обложку на плейлист. Нужна браузерная сессия.
    ///
    /// Передай ID плейлиста и путь к JPEG или PNG до 16 МиБ включительно.
    /// Файл передается без обработки, включая метаданные. При [`Error::UnknownOutcome`]
    /// проверь плейлист через [`Self::get_playlist`] перед повтором.
    pub async fn set_playlist_thumbnail(&self, id: &str, path: impl AsRef<Path>) -> Result<()> {
        self.require_auth()?;
        if !self.browser_session() {
            return Err(Error::Invalid("browser session required"));
        }
        check_cover_id(id)?;
        let image = cover_bytes(path.as_ref()).await?;
        let blob = self.upload_cover(image).await?;
        self.apply_cover(
            id,
            json!({
                "action":"ACTION_SET_CUSTOM_THUMBNAIL",
                "addedCustomThumbnail":{
                    "playlistScottyEncryptedBlobId":blob,
                    "imageKey":cover_image_key()
                }
            }),
        )
        .await
    }

    /// Снимает собственную обложку плейлиста и возвращает стандартную. Нужна сессия.
    ///
    /// Сохрани оригинал отдельно, если захочешь вернуть картинку. После
    /// [`Error::UnknownOutcome`] проверь плейлист перед повторной записью.
    pub async fn remove_playlist_thumbnail(&self, id: &str) -> Result<()> {
        self.require_auth()?;
        check_cover_id(id)?;
        self.apply_cover(
            id,
            json!({
                "action":"ACTION_REMOVE_CUSTOM_THUMBNAIL",
                "deletedCustomThumbnail":cover_image_key()
            }),
        )
        .await
    }

    async fn apply_cover(&self, id: &str, action: Value) -> Result<()> {
        let result = self.update_playlist(id, vec![action]).await?;
        match result["status"].as_str().map(ChangeStatus::from) {
            Some(ChangeStatus::Succeeded) => return Ok(()),
            Some(ChangeStatus::Failed | ChangeStatus::Rejected | ChangeStatus::Denied) => {
                return Err(Error::Rejected);
            }
            Some(_) => return Err(Error::UnknownOutcome),
            None => {}
        }
        // Some edits return just the updated header.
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

    /// Принимает приглашение в совместный плейлист.
    ///
    /// Из ссылки приглашения возьми `list` для `id` и `jct` для `token`. Держи токен в
    /// секрете. Проверь `status` в результате.
    pub async fn join_collaborative_playlist(&self, id: &str, token: &str) -> Result<PlaylistEdit> {
        check_id(token, "collaboration token")?;
        let action = json!({"action":"ACTION_JOIN_COLLABORATION","joinCollaborationToken":token});
        self.update_playlist(id, vec![action])
            .await
            .map(edit_result)
    }

    /// Меняет указанные свойства своего плейлиста одним запросом.
    ///
    /// Передай хотя бы одно изменение. Для очистки описания задай `Some("")`. При включении
    /// совместной работы проверь `status` и `join_collaboration_token`. Если сервис не
    /// прислал ссылку, токен равен `None`.
    pub async fn edit_playlist(&self, id: &str, edit: EditPlaylist<'_>) -> Result<PlaylistEdit> {
        let mut actions = Vec::new();
        if let Some(name) = edit.title {
            check_title(name)?;
            actions.push(json!({"action":"ACTION_SET_PLAYLIST_NAME","playlistName":name}));
        }
        if let Some(text) = edit.description {
            actions.push(
                json!({"action":"ACTION_SET_PLAYLIST_DESCRIPTION","playlistDescription":text}),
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

    /// Добавляет треки или содержимое другого плейлиста.
    ///
    /// Для копирования списка передай `&[]` и `Some(source_id)`. При `duplicates: false`
    /// повтор ID внутри запроса вызовет `Error::Invalid`. При успехе смотри `status` и
    /// `added` с парами ID новых записей.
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

    /// Удаляет указанные вхождения треков из плейлиста.
    ///
    /// Преобразуй каждый трек через `PlaylistEntry::try_from(track)?`. Если хотя бы одна пара
    /// неполная, клиент отклонит всю операцию до отправки.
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

    /// Удаляет весь плейлист из аккаунта владельца.
    ///
    /// Перед вызовом проверь название и ID. Чтобы только убрать чужой список из медиатеки,
    /// сними оценку через `rate_playlist`. При успешном удалении ожидай `STATUS_SUCCEEDED`.
    pub async fn delete_playlist(&self, id: &str) -> Result<Change> {
        self.change("playlist/delete", &json!({"playlistId":playlist_key(id)?}))
            .await
            .map(Change::from)
    }
}
