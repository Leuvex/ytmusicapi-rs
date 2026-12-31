//! Owned items returned by search, feeds, albums, playlists and playback.
// SPDX-License-Identifier: MIT

use crate::{Error, Result, VideoType};
use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use serde_json::Value;

pub(crate) fn parse<T: DeserializeOwned>(value: Value, field: &'static str) -> Result<T> {
    serde_json::from_value(value).map_err(|_| Error::Format(field))
}

pub(crate) fn rows<T: DeserializeOwned>(items: Vec<Value>, field: &'static str) -> Result<Vec<T>> {
    items.into_iter().map(|item| parse(item, field)).collect()
}

// Optional shelves and image lists may be absent or explicitly null.
fn list<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> std::result::Result<Vec<T>, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

fn authors<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Vec<MusicRef>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Authors {
        Name(String),
        One(MusicRef),
        Many(Vec<MusicRef>),
    }
    Ok(match Option::deserialize(d)? {
        Some(Authors::Name(name)) => vec![MusicRef {
            name: Some(name),
            id: None,
        }],
        Some(Authors::One(item)) => vec![item],
        Some(Authors::Many(items)) => items,
        None => Vec::new(),
    })
}

/// One mixed result. `Track` has an unspecified media type. `Unknown` retains the original card,
/// which may contain private data.
#[derive(Clone, PartialEq, Serialize)]
#[serde(tag = "resultType", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Card {
    Song(Track),
    Video(Track),
    Track(Track),
    Artist(Artist),
    Album(Album),
    Playlist(Playlist),
    Podcast(PodcastSummary),
    Episode(EpisodeSummary),
    Profile(Artist),
    #[serde(untagged)]
    Unknown(Value),
}

impl Card {
    /// Borrows the common track fields of a song, video or unclassified track.
    pub fn track(&self) -> Option<&Track> {
        match self {
            Self::Song(t) | Self::Video(t) | Self::Track(t) => Some(t),
            _ => None,
        }
    }

    pub(crate) fn media(track: Track, raw: &Value) -> Self {
        match track.video_type() {
            Some(VideoType::Audio) => Self::Song(track),
            Some(VideoType::OfficialVideo | VideoType::UserVideo) => Self::Video(track),
            Some(VideoType::PodcastEpisode) => Self::Episode(EpisodeSummary {
                title: track.title,
                video_id: track.video_id,
                browse_id: track.browse_id,
                playlist_id: track.playlist_id,
                date: track.date,
                video_type: track.video_type,
                thumbnails: track.thumbnails,
                podcast: track.podcast,
                duration: track.duration,
                is_available: track.is_available,
                ..Default::default()
            }),
            None => Self::Track(track),
            _ => Self::Unknown(raw.clone()),
        }
    }
}

/// A reference to an artist, album or channel.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MusicRef {
    pub name: Option<String>,
    pub id: Option<String>,
}

/// One image size and any additional fields supplied by the service.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Thumbnail {
    pub url: Option<String>,
    pub width: Option<u64>,
    pub height: Option<u64>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// A fragment of a description with an optional link.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TextRun {
    pub text: Option<String>,
    pub url: Option<String>,
    pub seconds: Option<u64>,
}

/// Tokens for adding an item to the library or removing it.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LibraryTokens {
    pub add: Option<String>,
    pub remove: Option<String>,
}

/// Tokens for pinning or unpinning an item.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PinTokens {
    pub pin: Option<String>,
    pub unpin: Option<String>,
}

/// A user's vote and the net score of a playlist entry.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Vote {
    pub net_vote_value: Option<i64>,
    pub status: Option<String>,
}

/// A song or video. Unavailable entries may lack a `video_id`. The `set_video_id` distinguishes
/// repeated occurrences in a playlist.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Track {
    pub video_id: Option<String>,
    pub title: Option<String>,
    #[serde(deserialize_with = "list")]
    pub artists: Vec<MusicRef>,
    pub album: Option<MusicRef>,
    pub duration: Option<String>,
    #[serde(rename = "duration_seconds")]
    pub duration_seconds: Option<u64>,
    #[serde(deserialize_with = "list")]
    pub thumbnails: Vec<Thumbnail>,
    pub is_available: Option<bool>,
    pub is_explicit: Option<bool>,
    pub video_type: Option<String>,
    pub playlist_id: Option<String>,
    pub set_video_id: Option<String>,
    pub track_number: Option<u64>,
    pub year: Option<String>,
    pub views: Option<String>,
    pub like_status: Option<String>,
    pub in_library: Option<bool>,
    pub pinned_to_listen_again: Option<bool>,
    pub feedback_tokens: Option<LibraryTokens>,
    pub listen_again_feedback_tokens: Option<PinTokens>,
    pub feedback_token: Option<String>,
    pub credits_browse_id: Option<String>,
    pub community_vote_status: Option<Vote>,
    pub counterpart: Option<Box<Track>>,
    pub played: Option<String>,
    pub entity_id: Option<String>,
    pub category: Option<String>,
    pub rank: Option<String>,
    pub trend: Option<String>,
    pub podcast: Option<MusicRef>,
    pub date: Option<String>,
    pub browse_id: Option<String>,
}

/// An artist or channel card.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Artist {
    #[serde(alias = "artist", alias = "title")]
    pub name: Option<String>,
    pub browse_id: Option<String>,
    pub subscribers: Option<String>,
    #[serde(deserialize_with = "list")]
    pub thumbnails: Vec<Thumbnail>,
    pub shuffle_id: Option<String>,
    pub radio_id: Option<String>,
    pub category: Option<String>,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub handle: Option<String>,
    pub rank: Option<String>,
    pub trend: Option<String>,
}

/// An album or release. A summary may omit the track list.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Album {
    pub title: Option<String>,
    pub browse_id: Option<String>,
    #[serde(alias = "playlistId")]
    pub audio_playlist_id: Option<String>,
    pub year: Option<String>,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    #[serde(deserialize_with = "list")]
    pub artists: Vec<MusicRef>,
    #[serde(deserialize_with = "list")]
    pub thumbnails: Vec<Thumbnail>,
    pub is_explicit: Option<bool>,
    pub description: Option<String>,
    #[serde(deserialize_with = "list")]
    pub description_runs: Vec<TextRun>,
    pub like_status: Option<String>,
    pub track_count: Option<u64>,
    pub duration: Option<String>,
    #[serde(rename = "duration_seconds")]
    pub duration_seconds: Option<u64>,
    #[serde(deserialize_with = "list")]
    pub tracks: Vec<Track>,
    #[serde(deserialize_with = "list", rename = "other_versions")]
    pub other_versions: Vec<Album>,
    #[serde(deserialize_with = "list", rename = "related_recommendations")]
    pub related_recommendations: Vec<Album>,
    pub category: Option<String>,
    pub artist: Option<String>,
    pub release_date: Option<String>,
}

/// People contributing to a shared playlist.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Collaborators {
    pub text: Option<String>,
    #[serde(deserialize_with = "list")]
    pub avatars: Vec<Thumbnail>,
}

/// A playlist. The number of loaded tracks can differ from the service's total.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Playlist {
    #[serde(alias = "id")]
    pub playlist_id: Option<String>,
    pub browse_id: Option<String>,
    pub title: Option<String>,
    #[serde(deserialize_with = "list")]
    pub thumbnails: Vec<Thumbnail>,
    pub owned: Option<bool>,
    pub privacy: Option<String>,
    pub description: Option<String>,
    #[serde(deserialize_with = "authors", rename = "author")]
    pub authors: Vec<MusicRef>,
    pub collaborators: Option<Collaborators>,
    pub views: Option<u64>,
    pub duration: Option<String>,
    #[serde(rename = "duration_seconds")]
    pub duration_seconds: Option<u64>,
    pub track_count: Option<u64>,
    #[serde(deserialize_with = "list")]
    pub tracks: Vec<Track>,
    #[serde(deserialize_with = "list")]
    pub suggestions: Vec<Track>,
    #[serde(deserialize_with = "list")]
    pub related: Vec<Playlist>,
    pub category: Option<String>,
    pub year: Option<String>,
}

/// Music playlists and localized notices from a single Recap page.
#[derive(Clone, Default, PartialEq, Serialize)]
pub struct Recap {
    /// Confirmed music playlists in display order.
    pub playlists: Vec<RecapPlaylist>,
    /// Service notices and summary paragraphs. Keep personal information out of logs.
    pub messages: Vec<String>,
}

/// An annual or seasonal Recap playlist.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RecapPlaylist {
    /// Display title, including the period when provided.
    pub title: String,
    /// Identifier accepted by [`crate::YTMusic::get_playlist`].
    pub playlist_id: String,
    /// Direct YouTube Music playlist URL.
    pub url: String,
}

/// One destination offered by the add-to-playlist menu.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PlaylistChoice {
    pub playlist_id: String,
    pub title: String,
    pub contains_video: Option<bool>,
    pub is_editable: Option<bool>,
}

/// A playback queue with optional lyrics and related-page IDs. An alternate version may be
/// available in [`Track::counterpart`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Queue {
    pub playlist_id: Option<String>,
    pub lyrics: Option<String>,
    pub related: Option<String>,
    #[serde(deserialize_with = "list")]
    pub tracks: Vec<Track>,
}

/// A podcast card.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PodcastSummary {
    pub title: Option<String>,
    pub channel: Option<MusicRef>,
    pub browse_id: Option<String>,
    pub podcast_id: Option<String>,
    #[serde(deserialize_with = "list")]
    pub thumbnails: Vec<Thumbnail>,
    pub category: Option<String>,
}

/// An episode in a list or search result.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EpisodeSummary {
    pub title: Option<String>,
    pub index: Option<u64>,
    pub description: Option<String>,
    pub duration: Option<String>,
    pub video_id: Option<String>,
    pub browse_id: Option<String>,
    pub video_type: Option<String>,
    pub date: Option<String>,
    #[serde(deserialize_with = "list")]
    pub thumbnails: Vec<Thumbnail>,
    pub podcast: Option<MusicRef>,
    pub playlist_id: Option<String>,
    pub live: Option<bool>,
    pub is_available: Option<bool>,
    pub category: Option<String>,
}

/// A show page and its loaded episodes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Podcast {
    pub title: String,
    pub author: Option<MusicRef>,
    #[serde(deserialize_with = "list")]
    pub thumbnails: Vec<Thumbnail>,
    pub description: Option<String>,
    pub saved: Option<bool>,
    #[serde(deserialize_with = "list")]
    pub episodes: Vec<EpisodeSummary>,
}

/// An episode page with playback details.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Episode {
    pub title: String,
    pub author: Option<MusicRef>,
    #[serde(deserialize_with = "list")]
    pub thumbnails: Vec<Thumbnail>,
    pub date: Option<String>,
    pub duration: Option<String>,
    pub progress_percentage: Option<f64>,
    pub saved: Option<bool>,
    pub playlist_id: Option<String>,
    #[serde(deserialize_with = "list")]
    pub description: Vec<TextRun>,
}

/// A playlist containing podcast episodes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EpisodeList {
    pub title: String,
    pub author: Option<MusicRef>,
    #[serde(deserialize_with = "list")]
    pub thumbnails: Vec<Thumbnail>,
    pub description: Option<String>,
    pub year: Option<String>,
    pub owned: Option<bool>,
    pub privacy: Option<String>,
    pub views: Option<u64>,
    pub duration: Option<String>,
    pub track_count: Option<u64>,
    #[serde(deserialize_with = "list")]
    pub episodes: Vec<EpisodeSummary>,
    pub collaborators: Option<Collaborators>,
}

/// An artist page. Load more than the initial `songs.results` with
/// [`crate::YTMusic::get_artist_songs`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ArtistPage {
    pub name: String,
    pub channel_id: Option<String>,
    pub subscribers: Option<String>,
    pub subscribed: Option<bool>,
    pub monthly_listeners: Option<String>,
    #[serde(deserialize_with = "list")]
    pub thumbnails: Vec<Thumbnail>,
    pub description: Option<String>,
    #[serde(deserialize_with = "list")]
    pub description_runs: Vec<TextRun>,
    pub views: Option<String>,
    pub shuffle_id: Option<String>,
    pub radio_id: Option<String>,
    pub songs: Shelf<Track>,
    pub albums: Shelf<Album>,
    pub singles: Shelf<Album>,
    pub videos: Shelf<Track>,
    pub playlists: Shelf<Playlist>,
    pub related: Shelf<Artist>,
    pub podcasts: Shelf<PodcastSummary>,
    pub shows: Shelf<Album>,
    pub episodes: Shelf<EpisodeSummary>,
}

/// A public profile and its visible sections.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Profile {
    #[serde(alias = "title")]
    pub name: String,
    #[serde(deserialize_with = "list")]
    pub thumbnails: Vec<Thumbnail>,
    pub playlists: Shelf<Playlist>,
    pub videos: Shelf<Track>,
    pub episodes: Shelf<EpisodeSummary>,
    pub podcasts: Shelf<PodcastSummary>,
    pub shows: Shelf<Album>,
    pub related: Shelf<Artist>,
    pub albums: Shelf<Album>,
    pub singles: Shelf<Album>,
}

/// A proposed or applied correction to the original query.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SearchCorrection {
    pub query: String,
    pub applied: bool,
}

/// A search suggestion, optionally drawn from the user's history.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Suggestion {
    pub text: String,
    #[serde(deserialize_with = "list")]
    pub runs: Vec<TextRun>,
    pub from_history: bool,
    pub feedback_token: Option<String>,
}

/// A mood or genre button and its request parameters.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Mood {
    pub title: String,
    pub params: String,
}

/// A ranked collection of tracks.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RankedTracks {
    pub playlist: String,
    #[serde(deserialize_with = "list")]
    pub items: Vec<Track>,
}

/// Sections available on the Explore page.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Explore {
    #[serde(deserialize_with = "list")]
    pub new_releases: Vec<Album>,
    #[serde(deserialize_with = "list")]
    pub new_videos: Vec<Track>,
    #[serde(deserialize_with = "list")]
    pub moods_and_genres: Vec<Mood>,
    #[serde(deserialize_with = "list")]
    pub top_episodes: Vec<EpisodeSummary>,
    pub top_songs: Option<RankedTracks>,
    pub trending: Option<RankedTracks>,
}

/// Selected chart region and available alternatives.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Countries {
    pub selected: TextRun,
    #[serde(deserialize_with = "list")]
    pub options: Vec<String>,
}

/// Regional charts. Available sections vary by region.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Charts {
    pub countries: Countries,
    #[serde(deserialize_with = "list")]
    pub artists: Vec<Artist>,
    #[serde(deserialize_with = "list")]
    pub daily: Vec<Playlist>,
    #[serde(deserialize_with = "list")]
    pub weekly: Vec<Playlist>,
    #[serde(deserialize_with = "list")]
    pub videos: Vec<Playlist>,
    #[serde(deserialize_with = "list")]
    pub genres: Vec<Playlist>,
    #[serde(deserialize_with = "list")]
    pub languages: Vec<Playlist>,
}

/// Details of the active account.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AccountInfo {
    pub account_name: String,
    pub channel_handle: Option<String>,
    pub account_photo_url: String,
}

/// A profile offered by the account switcher.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Account {
    pub account_name: String,
    pub channel_handle: Option<String>,
    pub user: Option<String>,
    pub is_brand: Option<bool>,
    pub is_selected: Option<bool>,
}

/// One credit section for a recording.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Credit {
    pub localized_title: String,
    #[serde(deserialize_with = "list")]
    pub data: Vec<String>,
}

/// Contributors and metadata sources for a recording.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Credits {
    pub performed_by: Option<Credit>,
    pub written_by: Option<Credit>,
    pub produced_by: Option<Credit>,
    pub music_metadata_provided_by: Option<Credit>,
    #[serde(deserialize_with = "list")]
    pub other_sections: Vec<Credit>,
}

/// A section with initial results and optional parameters for loading more.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Shelf<T> {
    pub browse_id: Option<String>,
    pub params: Option<String>,
    pub results: Vec<T>,
}

/// Search results with the original query and optional correction.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SearchResults {
    pub query: String,
    pub correction: Option<SearchCorrection>,
    pub results: Vec<Card>,
}

/// Player response. HTTP success does not guarantee playable media. Keep `raw` private because it
/// can contain stream and playback data.
#[derive(Clone)]
pub struct SongDetails {
    pub status: String,
    pub video_id: Option<String>,
    pub title: Option<String>,
    pub author: MusicRef,
    pub duration_seconds: Option<u64>,
    pub raw: Value,
}

/// One line with start and end times in milliseconds.
#[derive(Clone, Debug, PartialEq)]
pub struct LyricLine {
    pub text: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub id: i64,
}

/// Plain or time-synchronized lyrics with an optional source.
#[derive(Clone, Debug, PartialEq)]
pub enum Lyrics {
    Plain {
        text: String,
        source: Option<String>,
    },
    Timed {
        lines: Vec<LyricLine>,
        source: Option<String>,
    },
}

/// A YouTube or YouTube Music link resolved to its target.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(
    tag = "resultType",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub enum Link {
    Video {
        video_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        playlist_id: Option<String>,
    },
    Playlist {
        playlist_id: String,
    },
    Album {
        browse_id: String,
    },
    Channel {
        browse_id: String,
    },
}

/// Target returned by [`crate::YTMusic::resolve_url_detailed`]. Standard links serialize
/// exactly like [`Link`]. Podcast and episode IDs retain their `MPSP` and `MPED` prefixes.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(
    tag = "resultType",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
#[non_exhaustive]
pub enum ResolvedLink {
    Podcast {
        browse_id: String,
    },
    Episode {
        browse_id: String,
    },
    #[serde(untagged)]
    Standard(Link),
}

impl From<Link> for ResolvedLink {
    fn from(link: Link) -> Self {
        Self::Standard(link)
    }
}

/// Artist preferences and the values needed to update them.
#[derive(Clone, Default)]
pub struct TasteProfile {
    pub artists: Vec<TasteArtist>,
}

/// An artist offered by the preferences page.
#[derive(Clone)]
pub struct TasteArtist {
    pub name: String,
    pub(crate) selection: Option<String>,
    pub(crate) impression: Option<String>,
}

/// Result of an account change. A missing status does not confirm success. Keep `raw` out of logs.
#[derive(Clone)]
pub struct Change {
    pub status: Option<String>,
    pub raw: Value,
}

impl From<Value> for Change {
    fn from(raw: Value) -> Self {
        Self {
            status: raw["status"].as_str().map(str::to_owned),
            raw,
        }
    }
}

/// Playlist edit response. Inspect `status` and the optional per-entry confirmations in `added`.
/// Keep invitation tokens private.
#[derive(Clone, Default)]
pub struct PlaylistEdit {
    pub status: Option<String>,
    pub join_collaboration_token: Option<String>,
    pub added: Vec<Option<PlaylistEntry>>,
    pub raw: Value,
}

/// One playlist occurrence, identified by both the video and its position-specific ID.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistEntry {
    pub video_id: String,
    pub set_video_id: String,
}

impl PlaylistEntry {
    pub(crate) fn validate(&self) -> Result<()> {
        for (name, id) in [
            ("videoId", &self.video_id),
            ("setVideoId", &self.set_video_id),
        ] {
            crate::content::check_id(id, name)?;
        }
        Ok(())
    }
}

impl TryFrom<&Track> for PlaylistEntry {
    type Error = Error;
    fn try_from(track: &Track) -> Result<Self> {
        let entry = Self {
            video_id: track.video_id.clone().ok_or(Error::Invalid("videoId"))?,
            set_video_id: track
                .set_video_id
                .clone()
                .ok_or(Error::Invalid("setVideoId"))?,
        };
        entry.validate()?;
        Ok(entry)
    }
}

/// Result for an individual feedback action.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Feedback {
    pub is_processed: Option<bool>,
}
// Avoid logging raw renderers and the feedback tokens they can contain.
impl std::fmt::Debug for Card {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Song(t) => f.debug_tuple("Song").field(t).finish(),
            Self::Video(t) => f.debug_tuple("Video").field(t).finish(),
            Self::Track(t) => t.fmt(f),
            Self::Artist(a) => a.fmt(f),
            Self::Album(a) => a.fmt(f),
            Self::Playlist(p) => p.fmt(f),
            Self::Podcast(p) => p.fmt(f),
            Self::Episode(e) => e.fmt(f),
            Self::Profile(p) => f.debug_tuple("Profile").field(p).finish(),
            Self::Unknown(_) => f.write_str("Unknown(..)"),
        }
    }
}

impl std::fmt::Debug for Track {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Track")
            .field("video_id", &self.video_id)
            .field("title", &self.title)
            .field("is_available", &self.is_available)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for Suggestion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Suggestion")
            .field("from_history", &self.from_history)
            .finish_non_exhaustive()
    }
}
