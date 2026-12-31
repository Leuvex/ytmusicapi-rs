//! Коды из ответов сервиса. Варианты `Unknown` сохраняют исходные значения.
// SPDX-License-Identifier: MIT

use crate::{
    Album, Artist, Change, EpisodeList, EpisodeSummary, Playlist, PlaylistEdit, SongDetails, Track,
    Vote,
};

/// Статус воспроизведения, включая недоступность и требование входа.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Playability {
    Ok,
    Unplayable,
    LoginRequired,
    AgeCheckRequired,
    ContentCheckRequired,
    LiveStreamOffline,
    Error,
    Unknown(String),
}

impl From<&str> for Playability {
    fn from(code: &str) -> Self {
        match code {
            "OK" => Self::Ok,
            "UNPLAYABLE" => Self::Unplayable,
            "LOGIN_REQUIRED" => Self::LoginRequired,
            "AGE_CHECK_REQUIRED" => Self::AgeCheckRequired,
            "CONTENT_CHECK_REQUIRED" => Self::ContentCheckRequired,
            "LIVE_STREAM_OFFLINE" => Self::LiveStreamOffline,
            "ERROR" => Self::Error,
            other => Self::Unknown(other.to_owned()),
        }
    }
}

/// Результат изменения на стороне сервиса. Неизвестный статус не подтверждает запись.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum ChangeStatus {
    Succeeded,
    Failed,
    Rejected,
    Denied,
    Unknown(String),
}

impl From<&str> for ChangeStatus {
    fn from(code: &str) -> Self {
        match code {
            "STATUS_SUCCEEDED" => Self::Succeeded,
            "STATUS_FAILED" => Self::Failed,
            "STATUS_REJECTED" => Self::Rejected,
            "DENIED" => Self::Denied,
            other => Self::Unknown(other.to_owned()),
        }
    }
}

/// Голос пользователя за запись плейлиста.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum VoteStatus {
    Upvoted,
    Downvoted,
    Neutral,
    Unknown(String),
}

impl From<&str> for VoteStatus {
    fn from(code: &str) -> Self {
        match code {
            "UPVOTED" => Self::Upvoted,
            "DOWNVOTED" => Self::Downvoted,
            "NEUTRAL" => Self::Neutral,
            other => Self::Unknown(other.to_owned()),
        }
    }
}

/// Оценка из ответа. Для изменения оценки используй [`crate::LikeStatus`].
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Rating {
    Like,
    Dislike,
    Indifferent,
    Unknown(String),
}

impl From<&str> for Rating {
    fn from(code: &str) -> Self {
        match code {
            "LIKE" => Self::Like,
            "DISLIKE" => Self::Dislike,
            "INDIFFERENT" => Self::Indifferent,
            other => Self::Unknown(other.to_owned()),
        }
    }
}

/// Доступ из ответа. Для изменения доступа используй [`crate::PrivacyStatus`].
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Visibility {
    Public,
    Private,
    Unlisted,
    Unknown(String),
}

impl From<&str> for Visibility {
    fn from(code: &str) -> Self {
        match code {
            "PUBLIC" => Self::Public,
            "PRIVATE" => Self::Private,
            "UNLISTED" => Self::Unlisted,
            other => Self::Unknown(other.to_owned()),
        }
    }
}

/// Тип записи из настроек воспроизведения.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum VideoType {
    Audio,
    OfficialVideo,
    UserVideo,
    PodcastEpisode,
    Unknown(String),
}

impl From<&str> for VideoType {
    fn from(code: &str) -> Self {
        match code {
            "MUSIC_VIDEO_TYPE_ATV" => Self::Audio,
            "MUSIC_VIDEO_TYPE_OMV" => Self::OfficialVideo,
            "MUSIC_VIDEO_TYPE_UGC" => Self::UserVideo,
            "MUSIC_VIDEO_TYPE_PODCAST_EPISODE" => Self::PodcastEpisode,
            other => Self::Unknown(other.to_owned()),
        }
    }
}

/// Изменение позиции в чарте.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum ChartTrend {
    Up,
    Down,
    Neutral,
    Unknown(String),
}

impl From<&str> for ChartTrend {
    fn from(code: &str) -> Self {
        match code {
            "up" => Self::Up,
            "down" => Self::Down,
            "neutral" => Self::Neutral,
            other => Self::Unknown(other.to_owned()),
        }
    }
}

/// Тип страницы в медиатеке.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum ArtistKind {
    Artist,
    Channel,
    Unknown(String),
}

impl From<&str> for ArtistKind {
    fn from(code: &str) -> Self {
        match code {
            "artist" => Self::Artist,
            "channel" => Self::Channel,
            other => Self::Unknown(other.to_owned()),
        }
    }
}

/// Вид релиза. Неизвестная локализованная подпись остаётся без изменений.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum AlbumKind {
    Album,
    Single,
    Ep,
    Compilation,
    Unknown(String),
}

impl SongDetails {
    pub fn status(&self) -> Playability {
        self.status.as_str().into()
    }
}

impl Change {
    pub fn status(&self) -> Option<ChangeStatus> {
        self.status.as_deref().map(Into::into)
    }
}

impl PlaylistEdit {
    pub fn status(&self) -> Option<ChangeStatus> {
        self.status.as_deref().map(Into::into)
    }
}

impl Vote {
    pub fn status(&self) -> Option<VoteStatus> {
        self.status.as_deref().map(Into::into)
    }
}

impl Track {
    pub fn like_status(&self) -> Option<Rating> {
        self.like_status.as_deref().map(Into::into)
    }

    pub fn video_type(&self) -> Option<VideoType> {
        self.video_type.as_deref().map(Into::into)
    }

    pub fn trend(&self) -> Option<ChartTrend> {
        self.trend.as_deref().map(Into::into)
    }
}

impl Album {
    pub fn kind(&self) -> Option<AlbumKind> {
        let label = self.kind.as_deref()?;
        Some(match label.trim().to_lowercase().as_str() {
            "album" | "альбом" => AlbumKind::Album,
            "single" | "сингл" => AlbumKind::Single,
            "ep" | "мини-альбом" => AlbumKind::Ep,
            "compilation" | "сборник" => AlbumKind::Compilation,
            _ => AlbumKind::Unknown(label.to_owned()),
        })
    }

    pub fn like_status(&self) -> Option<Rating> {
        self.like_status.as_deref().map(Into::into)
    }
}

impl Playlist {
    pub fn privacy(&self) -> Option<Visibility> {
        self.privacy.as_deref().map(Into::into)
    }
}

impl EpisodeList {
    pub fn privacy(&self) -> Option<Visibility> {
        self.privacy.as_deref().map(Into::into)
    }
}

impl EpisodeSummary {
    pub fn video_type(&self) -> Option<VideoType> {
        self.video_type.as_deref().map(Into::into)
    }
}

impl Artist {
    pub fn trend(&self) -> Option<ChartTrend> {
        self.trend.as_deref().map(Into::into)
    }

    pub fn kind(&self) -> Option<ArtistKind> {
        self.kind.as_deref().map(Into::into)
    }
}

/// Итог HTTP-запроса с кодом ответа. После приёма файла обработка может продолжаться.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
#[must_use = "проверь итог записи перед повтором"]
pub enum WriteStatus {
    /// Запрос принят: для истории 2xx, для загрузки 200 после отправки файла.
    Accepted(u16),
    /// Сервер ответил кодом 4xx.
    Rejected(u16),
    /// Код не подтверждает итог операции. Перед повтором проверь данные аккаунта.
    Unconfirmed(u16),
}

impl WriteStatus {
    pub(crate) fn failure(code: reqwest::StatusCode) -> Self {
        if code.is_client_error() {
            Self::Rejected(code.as_u16())
        } else {
            Self::Unconfirmed(code.as_u16())
        }
    }
}
