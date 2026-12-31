//! Personal YouTube Music uploads.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// `upload_song` checks the file type and size before streaming it in chunks.
// The library queries expose entity IDs for deleting individual uploads.

use super::library::{Collection, LibraryOrder};
use crate::{Album, Artist, ChangeStatus, Track, WriteStatus, cards::parse};
use crate::{
    Error, Result, YTMusic,
    content::*,
    page::{contents, section_list},
};
use serde_json::{Value, json};
use std::path::Path;
use tokio::{fs::File, io::AsyncReadExt};
use tokio_util::io::ReaderStream;

const MAX_BYTES: u64 = 300 * 1024 * 1024;

/// Итог отправки файла. Проверяй этот результат даже при успешном завершении HTTP-запроса.
pub enum UploadResult {
    /// Сервер принял файл. На обработку может потребоваться время.
    Succeeded,
    /// Сервер отклонил запрос. Посмотри HTTP-статус через `response.status()`.
    Rejected(reqwest::Response),
}

impl YTMusic {
    /// Показывает треки, загруженные с устройства в личную коллекцию.
    ///
    /// Сохрани `entity_id` для удаления файла из аккаунта. Для сведений о воспроизведении
    /// используй `video_id`. Это разные идентификаторы.
    pub async fn get_library_upload_songs(
        &self,
        limit: Option<usize>,
        order: Option<LibraryOrder>,
    ) -> Result<Vec<Track>> {
        self.library(
            "FEmusic_library_privately_owned_tracks",
            Collection::Uploads,
            limit,
            order,
            false,
            uploaded_tracks,
        )
        .await
    }
    /// Загружает список альбомов из личных файлов.
    ///
    /// Передай `browse_id` альбома в `get_library_upload_album`. Параметр `order` задает
    /// сортировку.
    pub async fn get_library_upload_albums(
        &self,
        limit: Option<usize>,
        order: Option<LibraryOrder>,
    ) -> Result<Vec<Album>> {
        self.library(
            "FEmusic_library_privately_owned_releases",
            Collection::Albums,
            limit,
            order,
            false,
            super::artists::artist_albums,
        )
        .await
    }
    /// Показывает исполнителей из личных загрузок.
    ///
    /// Для списка треков исполнителя возьми `browse_id` выбранной карточки и вызови
    /// `get_library_upload_artist`.
    pub async fn get_library_upload_artists(
        &self,
        limit: Option<usize>,
        order: Option<LibraryOrder>,
    ) -> Result<Vec<Artist>> {
        self.library(
            "FEmusic_library_privately_owned_artists",
            Collection::Artists,
            limit,
            order,
            false,
            super::library::artists,
        )
        .await
    }
    /// Загружает личные записи одного исполнителя.
    ///
    /// Используй ID из `get_library_upload_artists`. Если нужен весь список треков, передай
    /// `None` вместо лимита.
    pub async fn get_library_upload_artist(
        &self,
        id: &str,
        limit: Option<usize>,
    ) -> Result<Vec<Track>> {
        self.library(id, Collection::Uploads, limit, None, false, uploaded_tracks)
            .await
    }
    /// Открывает альбом из личных загрузок.
    ///
    /// Метод принимает `browse_id` из `get_library_upload_albums`. Ответ содержит `tracks`,
    /// `track_count` и суммарную длительность в `duration_seconds`.
    pub async fn get_library_upload_album(&self, id: &str) -> Result<Album> {
        self.require_auth()?;
        let data = self.browse(id).await?;
        let h = &data["header"]["musicDetailHeaderRenderer"];
        let name = title(h)["text"]
            .as_str()
            .ok_or(Error::Format("upload.album.title"))?;
        let subtitle = &h["subtitle"]["runs"];
        let buttons = &h["menu"]["menuRenderer"]["topLevelButtons"];
        let mut out = json!({"title":name,"type":subtitle[0]["text"], "thumbnails":h["thumbnail"]["croppedSquareThumbnailRenderer"]["thumbnail"]["thumbnails"],
            "isExplicit":explicit(&h["subtitleBadges"]),"audioPlaylistId":playlist_id(&buttons[0]["buttonRenderer"]["navigationEndpoint"])});
        if let Some(desc) = h.get("description") {
            out["description"] = text(desc).into();
        }
        album_summary(&mut out, h);
        if let Some(action) = buttons[1]["buttonRenderer"].get("defaultServiceEndpoint") {
            out["likeStatus"] = rating_before_toggle(action).into();
        }
        let tracks = uploaded_tracks(contents(
            &section_list(&data)?["contents"][0]["musicShelfRenderer"],
        )?)?;
        let mut album: Album = parse(out, "upload.album")?;
        album_runs(
            &mut album,
            list(subtitle).get(2..).unwrap_or_default(),
            false,
        );
        album.browse_id = Some(id.into());
        album.duration_seconds = Some(total_duration(&tracks));
        album.tracks = tracks;
        Ok(album)
    }

    /// Удаляет загруженный трек или альбом из аккаунта.
    ///
    /// Для трека передай `entity_id`, для альбома его полный `browse_id`. Удаление альбома
    /// затрагивает все его треки. Проверь результат повторным чтением списка загрузок.
    /// Локальные файлы останутся на диске.
    pub async fn delete_upload_entity(&self, id: &str) -> Result<()> {
        let entity = id
            .strip_prefix("FEmusic_library_privately_owned_release_detail")
            .unwrap_or(id);
        if entity.is_empty() {
            return Err(Error::Invalid("entity ID"));
        }
        let result = self
            .change(
                "music/delete_privately_owned_entity",
                &json!({"entityId":entity}),
            )
            .await?;
        match result["status"].as_str().map(ChangeStatus::from) {
            Some(ChangeStatus::Succeeded) => {}
            Some(ChangeStatus::Failed | ChangeStatus::Rejected | ChangeStatus::Denied) => {
                return Err(Error::Rejected);
            }
            // This endpoint also acknowledges deletion with an empty payload.
            None if metadata_only(&result) => {}
            _ => return Err(Error::UnknownOutcome),
        }
        Ok(())
    }

    /// Загружает файл и возвращает итог с кодом HTTP без объекта ответа.
    pub async fn upload_song_status(&self, path: impl AsRef<Path>) -> Result<WriteStatus> {
        Ok(match self.upload_song(path).await? {
            UploadResult::Succeeded => WriteStatus::Accepted(200),
            UploadResult::Rejected(response) => WriteStatus::failure(response.status()),
        })
    }

    /// Отправляет локальный файл в личную коллекцию через браузерную сессию.
    ///
    /// Допустимы расширения `mp3`, `m4a`, `wma`, `flac`, `ogg` в нижнем регистре. Размер
    /// строго меньше 300 МиБ. При HTTP 200 вернется `UploadResult::Succeeded`, при другом
    /// статусе проверь ответ внутри `UploadResult::Rejected`. Если отправка файла прервалась
    /// или завершилась HTTP 5xx, при [`Error::UnknownOutcome`] проверь список загрузок перед повтором.
    pub async fn upload_song(&self, path: impl AsRef<Path>) -> Result<UploadResult> {
        self.require_auth()?;
        if !self.browser_session() {
            return Err(Error::Invalid("browser session required"));
        }
        let path = path.as_ref();
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(Error::Invalid("filename"))?;
        if !matches!(
            path.extension().and_then(|s| s.to_str()),
            Some("mp3" | "m4a" | "wma" | "flac" | "ogg")
        ) {
            return Err(Error::Invalid("file type"));
        }
        if !tokio::fs::metadata(path).await?.is_file() {
            return Err(Error::Invalid("regular file required"));
        }
        let file = File::open(path).await?;
        let size = file.metadata().await?.len();
        if size >= MAX_BYTES {
            return Err(Error::Invalid("file must be smaller than 300 MiB"));
        }
        let stream = ReaderStream::with_capacity(file.take(size), 64 * 1024);
        let response = self
            .send_upload(name, size, reqwest::Body::wrap_stream(stream))
            .await?;
        Ok(if response.status() == 200 {
            UploadResult::Succeeded
        } else {
            UploadResult::Rejected(response)
        })
    }
}

pub(super) fn uploaded_tracks(rows: &[Value]) -> Result<Vec<Track>> {
    rows.iter()
        .filter_map(|r| r.get(ROW))
        .filter(|v| v.get("menu").is_some())
        .map(uploaded_track)
        .collect()
}

fn uploaded_track(v: &Value) -> Result<Track> {
    let action = menu(v).last().ok_or(Error::Format("upload.menu"))?;
    let dialog = &action["menuNavigationItemRenderer"]["navigationEndpoint"]["confirmDialogEndpoint"]
        ["content"]["confirmDialogRenderer"];
    let entity = dialog["confirmButton"]["buttonRenderer"]["command"]["musicDeletePrivatelyOwnedEntityCommand"]["entityId"]
        .as_str().ok_or(Error::Format("upload.entityId"))?;
    let id = queue_id(v).ok_or(Error::Format("upload.videoId"))?;
    let duration_text = &v["fixedColumns"][0]["musicResponsiveListItemFixedColumnRenderer"]["text"];
    let length = duration_text["runs"][0]["text"].as_str();
    let like = &v["menu"]["menuRenderer"]["topLevelButtons"][0]["likeButtonRenderer"]["likeStatus"];
    Ok(Track {
        entity_id: Some(entity.to_owned()),
        video_id: Some(id.to_owned()),
        title: string(&column(v, 0)[0]["text"]),
        duration: length.map(str::to_owned),
        duration_seconds: length.and_then(duration),
        artists: list(column(v, 1)).iter().step_by(2).map(credit).collect(),
        album: column(v, 2).get(0).map(credit),
        like_status: string(like),
        thumbnails: images(thumbnails(v)),
        ..Default::default()
    })
}
