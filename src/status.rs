//! Typed service codes. Each `Unknown` variant preserves the original value.
// SPDX-License-Identifier: MIT

use crate::{
    Album, Artist, Change, EpisodeList, EpisodeSummary, Playlist, PlaylistEdit, SongDetails, Track,
    Vote,
};

/// Playback availability reported by the player.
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

/// Outcome of an account or playlist change.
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

/// The current user's vote on a playlist entry.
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

/// Rating returned by the service. Use [`crate::LikeStatus`] to change it.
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

/// Visibility returned by the service. Use [`crate::PrivacyStatus`] when editing a playlist.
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

/// Media type reported by a playback endpoint.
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

/// Movement in a chart.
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

/// Kind of artist or channel in the library.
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

/// Release type derived from a localized label. Unknown labels are preserved.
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
    /// Returns the playback status, preserving unfamiliar status codes.
    pub fn status(&self) -> Playability {
        self.status.as_str().into()
    }
}

impl Change {
    /// Returns the write status when supplied. Only `Succeeded` confirms success.
    pub fn status(&self) -> Option<ChangeStatus> {
        self.status.as_deref().map(Into::into)
    }
}

impl PlaylistEdit {
    /// Returns the write status when supplied. Only `Succeeded` confirms success.
    pub fn status(&self) -> Option<ChangeStatus> {
        self.status.as_deref().map(Into::into)
    }
}

impl Vote {
    /// Returns the current user's vote when supplied.
    pub fn status(&self) -> Option<VoteStatus> {
        self.status.as_deref().map(Into::into)
    }
}

impl Track {
    /// Returns the rating reported by the service, if present.
    pub fn like_status(&self) -> Option<Rating> {
        self.like_status.as_deref().map(Into::into)
    }

    /// Returns the media type reported by the playback endpoint, if present.
    pub fn video_type(&self) -> Option<VideoType> {
        self.video_type.as_deref().map(Into::into)
    }

    /// Returns chart movement, if this entry has a ranking.
    pub fn trend(&self) -> Option<ChartTrend> {
        self.trend.as_deref().map(Into::into)
    }
}

impl Album {
    /// Interprets the localized release type and preserves unknown labels.
    pub fn kind(&self) -> Option<AlbumKind> {
        self.kind.as_deref().map(crate::locale::album_kind)
    }

    /// Returns the rating reported by the service, if present.
    pub fn like_status(&self) -> Option<Rating> {
        self.like_status.as_deref().map(Into::into)
    }
}

impl Playlist {
    /// Returns the visibility reported by the service, if present.
    pub fn privacy(&self) -> Option<Visibility> {
        self.privacy.as_deref().map(Into::into)
    }
}

impl EpisodeList {
    /// Returns the visibility reported by the service, if present.
    pub fn privacy(&self) -> Option<Visibility> {
        self.privacy.as_deref().map(Into::into)
    }
}

impl EpisodeSummary {
    /// Returns the media type reported by the playback endpoint, if present.
    pub fn video_type(&self) -> Option<VideoType> {
        self.video_type.as_deref().map(Into::into)
    }
}

impl Artist {
    /// Returns chart movement, if this entry has a ranking.
    pub fn trend(&self) -> Option<ChartTrend> {
        self.trend.as_deref().map(Into::into)
    }

    /// Returns the kind of channel represented by this card.
    pub fn kind(&self) -> Option<ArtistKind> {
        self.kind.as_deref().map(Into::into)
    }
}

/// HTTP outcome of a history or upload request. Processing may continue after acceptance.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
#[must_use = "check the write outcome before retrying"]
pub enum WriteStatus {
    /// The history endpoint returned 2xx or the final upload returned 200.
    Accepted(u16),
    /// The server returned a 4xx status.
    Rejected(u16),
    /// The response did not confirm success or rejection. Check the account before retrying.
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
