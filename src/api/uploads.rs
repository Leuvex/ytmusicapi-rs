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

// Client-side upload policy: reject files at or above 300 MiB before opening a slot.
const MAX_BYTES: u64 = 300 * 1024 * 1024;
const TRACKS: &str = "FEmusic_library_privately_owned_tracks";
const RELEASES: &str = "FEmusic_library_privately_owned_releases";

/// Result of sending a local audio file.
pub enum UploadResult {
    /// The upload endpoint accepted the file.
    Succeeded,
    /// The server rejected the upload. Inspect the HTTP response privately.
    Rejected(reqwest::Response),
}

fn unconfirmed(issue: &'static str) -> Error {
    #[cfg(feature = "diagnostics")]
    let _ = crate::HTTP_EVENTS
        .try_with(|emit| emit(crate::HttpEvent::UploadVerificationFailed { issue }));
    #[cfg(not(feature = "diagnostics"))]
    let _ = issue;
    Error::UnknownOutcome
}
fn deletion_notice(response: &Value) -> bool {
    let actions = list(&response["actions"]);
    response.get("status").is_none()
        && response.get("error").is_none()
        && actions.len() == 2
        && actions.iter().any(|a| a["hideEnclosingAction"].is_object())
        && actions.iter().any(|a| {
            a["addToToastAction"]["item"]["notificationActionRenderer"]["responseText"]["runs"][0]["text"]
                .as_str().is_some_and(|text|!text.is_empty())
        })
}

impl YTMusic {
    /// Lists tracks uploaded by the signed-in user.
    pub async fn get_library_upload_songs(
        &self,
        limit: Option<usize>,
        order: Option<LibraryOrder>,
    ) -> Result<Vec<Track>> {
        self.library(
            TRACKS,
            Collection::Uploads,
            limit,
            order,
            false,
            uploaded_tracks,
        )
        .await
    }
    /// Lists albums in the user's uploaded collection.
    pub async fn get_library_upload_albums(
        &self,
        limit: Option<usize>,
        order: Option<LibraryOrder>,
    ) -> Result<Vec<Album>> {
        self.library(
            RELEASES,
            Collection::Albums,
            limit,
            order,
            false,
            super::artists::artist_albums,
        )
        .await
    }
    /// Lists artists from personal uploads. Use their IDs with
    /// [`Self::get_library_upload_artist`].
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
    /// Lists uploaded tracks for a library artist. Pass `None` for all pages.
    pub async fn get_library_upload_artist(
        &self,
        id: &str,
        limit: Option<usize>,
    ) -> Result<Vec<Track>> {
        check_id(id, "artist ID")?;
        self.library(id, Collection::Uploads, limit, None, false, uploaded_tracks)
            .await
    }
    /// Loads an uploaded album and all its track pages using its full browse ID.
    pub async fn get_library_upload_album(&self, id: &str) -> Result<Album> {
        self.require_auth()?;
        let data = self.browse(id).await?;
        let h = &data["header"]["musicDetailHeaderRenderer"];
        let name = text(&h["title"]).ok_or(Error::Format("upload.album.title"))?;
        let subtitle = &h["subtitle"]["runs"];
        let buttons = &h["menu"]["menuRenderer"]["topLevelButtons"];
        let mut out = json!({"title":name,"type":subtitle[0]["text"], "thumbnails":h["thumbnail"]["croppedSquareThumbnailRenderer"]["thumbnail"]["thumbnails"],
            "isExplicit":explicit(&h["subtitleBadges"]),"audioPlaylistId":list(buttons).iter().find_map(|b| playlist_id(&b["buttonRenderer"]["navigationEndpoint"]))});
        if let Some(desc) = h.get("description") {
            out["description"] = text(desc).into();
        }
        album_summary(&mut out, h);
        out["likeStatus"] = list(buttons)
            .iter()
            .find_map(|b| rating_before_toggle(&b["buttonRenderer"]["defaultServiceEndpoint"]))
            .into();
        let shelf = &section_list(&data)?["contents"][0]["musicShelfRenderer"];
        let (rows, token) = crate::page::checked_rows(shelf, contents(shelf)?)?;
        let mut tracks = uploaded_tracks(rows)?;
        let mut album: Album = parse(out, "upload.album")?;
        album_runs(
            &mut album,
            list(subtitle).get(2..).unwrap_or_default(),
            false,
        );
        drop(data);
        self.extend(
            crate::page::Page::Shelf,
            &json!({"browseId":id}),
            token,
            &mut tracks,
            usize::MAX,
            uploaded_tracks,
        )
        .await?;
        album.browse_id = Some(id.into());
        album.duration_seconds = Some(total_duration(&tracks));
        album.tracks = tracks;
        Ok(album)
    }

    /// Deletes an uploaded track by entity ID or an album by browse ID. Deleting an album removes
    /// all its tracks from the account. Local files are unaffected. Check the collection
    /// afterwards. A notification without a status may require reading the upload collection.
    /// A track collection replaced by a notifier requires an independently verified empty
    /// releases view. A complete listing still containing the ID is rechecked up to the read policy's
    /// attempt limit (one by default). The deletion is sent once.
    /// If removal cannot be verified, the method returns [`Error::UnknownOutcome`].
    pub async fn delete_upload_entity(&self, id: &str) -> Result<()> {
        let entity = id
            .strip_prefix("FEmusic_library_privately_owned_release_detail")
            .unwrap_or(id);
        check_id(entity, "entity ID")?;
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
            // Neither an empty acknowledgement nor a toast proves the item is gone.
            None if metadata_only(&result) || deletion_notice(&result) => {
                // Retry only a complete listing which still contains the ID. Never resend deletion.
                for attempt in 1..=self.verification_attempts() {
                    tokio::time::sleep(std::time::Duration::from_secs(attempt.into())).await;
                    let keys = match self.upload_keys(entity == id).await {
                        Ok(keys) => keys,
                        // Check the independent releases view. Two generic notices prove nothing.
                        Err(Error::Format(reason @ ("upload.notice" | "upload.emptyNotice")))
                            if entity == id =>
                        {
                            return match self.upload_keys(false).await {
                                Ok(albums) if albums.is_empty() => Ok(()),
                                Err(Error::Format("upload.emptyNotice"))
                                    if reason == "upload.emptyNotice" =>
                                {
                                    Ok(())
                                }
                                Ok(_) => Err(unconfirmed("upload.albumsPresent")),
                                Err(Error::Format(field)) => Err(unconfirmed(field)),
                                Err(_) => Err(unconfirmed("upload.albumsRead")),
                            };
                        }
                        Err(Error::Format(field)) => return Err(unconfirmed(field)),
                        Err(_) => return Err(unconfirmed("upload.read")),
                    };
                    if keys.iter().all(|key| key != id && key != entity) {
                        return Ok(());
                    }
                }
                return Err(unconfirmed("upload.stillPresent"));
            }
            _ => return Err(unconfirmed("upload.acknowledgement")),
        }
        Ok(())
    }

    async fn upload_keys(&self, tracks: bool) -> Result<Vec<String>> {
        // Normal listing skips placeholders. For verification every row must have an ID.
        if tracks {
            self.library(
                TRACKS,
                Collection::VerifyUploadTracks,
                None,
                None,
                false,
                |rows| {
                    rows.iter()
                        .map(|row| upload_id(&row[ROW]).map(str::to_owned))
                        .collect()
                },
            )
            .await
        } else {
            self.library(
                RELEASES,
                Collection::VerifyUploadAlbums,
                None,
                None,
                false,
                |rows| {
                    rows.iter()
                        .map(|row| {
                            tile_browse_id(&row[TILE])
                                .filter(|id| !id.chars().any(char::is_whitespace))
                                .map(str::to_owned)
                                .ok_or(Error::Format("artist.album.browseId"))
                        })
                        .collect()
                },
            )
            .await
        }
    }

    /// Uploads a file and returns its HTTP outcome without the response object.
    pub async fn upload_song_status(&self, path: impl AsRef<Path>) -> Result<WriteStatus> {
        Ok(match self.upload_song(path).await? {
            UploadResult::Succeeded => WriteStatus::Accepted(200),
            UploadResult::Rejected(response) => WriteStatus::failure(response.status()),
        })
    }

    /// Uploads a nonempty file smaller than 300 MiB using a browser session. File extensions
    /// are case-insensitive: `mp3`, `m4a`, `wma`, `flac`, `ogg`. HTTP 200 means acceptance. Check the library
    /// before retrying an interrupted or unconfirmed upload.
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
            path.extension()
                .and_then(|s| s.to_str())
                .map(str::to_ascii_lowercase)
                .as_deref(),
            Some("mp3" | "m4a" | "wma" | "flac" | "ogg")
        ) {
            return Err(Error::Invalid("file type"));
        }
        let (file, size) = open_upload(path).await?;
        if size == 0 {
            return Err(Error::Invalid("empty upload"));
        }
        if size >= MAX_BYTES {
            return Err(Error::Invalid("file must be smaller than 300 MiB"));
        }
        // A 64 KiB read buffer bounds memory usage independently of upload size.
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

pub(super) async fn open_upload(path: &Path) -> Result<(File, u64)> {
    // Reject FIFOs before opening, then validate the actual descriptor too.
    if !tokio::fs::metadata(path).await?.is_file() {
        return Err(Error::Invalid("regular file required"));
    }
    let file = File::open(path).await?;
    let metadata = file.metadata().await?;
    if !metadata.is_file() {
        return Err(Error::Invalid("regular file required"));
    }
    Ok((file, metadata.len()))
}

pub(super) fn uploaded_tracks(rows: &[Value]) -> Result<Vec<Track>> {
    rows.iter()
        .filter_map(|r| r.get(ROW))
        .filter(|v| v.get("menu").is_some())
        .map(uploaded_track)
        .collect()
}

fn upload_id(v: &Value) -> Result<&str> {
    menu(v).iter().find_map(|action| {
        let dialog = &action["menuNavigationItemRenderer"]["navigationEndpoint"]["confirmDialogEndpoint"]
            ["content"]["confirmDialogRenderer"];
        dialog["confirmButton"]["buttonRenderer"]["command"]["musicDeletePrivatelyOwnedEntityCommand"]["entityId"].as_str()
    }).filter(|id|!id.is_empty() && !id.chars().any(char::is_whitespace)).ok_or(Error::Format("upload.entityId"))
}

fn uploaded_track(v: &Value) -> Result<Track> {
    let entity = upload_id(v)?;
    let id = queue_id(v).ok_or(Error::Format("upload.videoId"))?;
    let duration_text = &v["fixedColumns"][0]["musicResponsiveListItemFixedColumnRenderer"]["text"];
    let length = text(duration_text);
    let like = list(&v["menu"]["menuRenderer"]["topLevelButtons"])
        .iter()
        .find_map(|b| string(&b["likeButtonRenderer"]["likeStatus"]));
    Ok(Track {
        entity_id: Some(entity.to_owned()),
        video_id: Some(id.to_owned()),
        title: text(column_text(v, 0)),
        duration_seconds: length.as_deref().and_then(duration),
        duration: length,
        artists: list(column(v, 1)).iter().step_by(2).map(credit).collect(),
        album: column(v, 2).get(0).map(credit),
        like_status: like,
        thumbnails: images(thumbnails(v)),
        ..Default::default()
    })
}
