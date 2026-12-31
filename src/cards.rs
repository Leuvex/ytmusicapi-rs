//! Owned items returned by search, feeds, albums, playlists and playback.
// SPDX-License-Identifier: MIT

use crate::{Error, Result};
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

/// Одна позиция смешанной выдачи. `Track` означает, что формат записи неизвестен.
/// Для неизвестного вида сохраняется исходная карточка сервиса. Не записывай ее в журнал.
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
    /// Возвращает общие поля песни, клипа или трека без уточнения формата.
    pub fn track(&self) -> Option<&Track> {
        match self {
            Self::Song(t) | Self::Video(t) | Self::Track(t) => Some(t),
            _ => None,
        }
    }

    pub(crate) fn media(track: Track, raw: &Value) -> Self {
        match track.video_type.as_deref() {
            Some("MUSIC_VIDEO_TYPE_ATV") => Self::Song(track),
            Some("MUSIC_VIDEO_TYPE_OMV" | "MUSIC_VIDEO_TYPE_UGC") => Self::Video(track),
            Some("MUSIC_VIDEO_TYPE_PODCAST_EPISODE") => Self::Episode(EpisodeSummary {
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

/// Ссылка на исполнителя или альбом. ID может отсутствовать.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MusicRef {
    pub name: Option<String>,
    pub id: Option<String>,
}

/// Обложка в одном из доступных размеров.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Thumbnail {
    pub url: Option<String>,
    pub width: Option<u64>,
    pub height: Option<u64>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// Фрагмент описания со ссылкой или меткой времени.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TextRun {
    pub text: Option<String>,
    pub url: Option<String>,
    pub seconds: Option<u64>,
}

/// Токены добавления и удаления из медиатеки.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LibraryTokens {
    pub add: Option<String>,
    pub remove: Option<String>,
}

/// Токены закрепления и открепления записи.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PinTokens {
    pub pin: Option<String>,
    pub unpin: Option<String>,
}

/// Голосование за позицию совместного плейлиста.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Vote {
    pub net_vote_value: Option<i64>,
    pub status: Option<String>,
}

/// Песня или клип. У недоступной позиции может отсутствовать даже `video_id`. `set_video_id` различает повторы в плейлисте.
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

/// Карточка исполнителя или профиля. Для открытия страницы нужен `browse_id`.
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

/// Альбом. Поле `tracks` заполняется при открытии альбома, включая личные загрузки.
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

/// Участники совместного плейлиста.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Collaborators {
    pub text: Option<String>,
    #[serde(deserialize_with = "list")]
    pub avatars: Vec<Thumbnail>,
}

/// Плейлист. В списках доступны краткие сведения, `get_playlist` загружает также треки.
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

/// Годовая или сезонная подборка YouTube Music из персональных итогов.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RecapPlaylist {
    /// Название и период в том виде, в котором их показывает YouTube.
    pub title: String,
    /// Идентификатор для [`crate::YTMusic::get_playlist`].
    pub playlist_id: String,
    /// Прямая ссылка на плейлист в YouTube Music.
    pub url: String,
}

/// Плейлист, предложенный для добавления трека.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PlaylistChoice {
    pub playlist_id: String,
    pub title: String,
    pub contains_video: Option<bool>,
    pub is_editable: Option<bool>,
}

/// Очередь с возможными ссылками на текст и рекомендации. Вторая версия хранится в `Track::counterpart`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Queue {
    pub playlist_id: Option<String>,
    pub lyrics: Option<String>,
    pub related: Option<String>,
    #[serde(deserialize_with = "list")]
    pub tracks: Vec<Track>,
}

/// Краткая карточка подкаста.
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

/// Выпуск в списке или выдаче поиска.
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

/// Страница шоу со списком выпусков.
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

/// Выпуск подкаста с описанием и прогрессом.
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

/// Плейлист с выпусками подкастов.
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

/// Страница исполнителя. Список `songs.results` содержит первые треки, `get_artist_songs` открывает продолжение.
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

/// Открытая страница пользователя или канала.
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

/// Предложенный запрос и признак автоматической замены.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SearchCorrection {
    pub query: String,
    pub applied: bool,
}

/// Подсказка поиска. Для удаления передай список в `remove_search_suggestions`.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Suggestion {
    pub text: String,
    #[serde(deserialize_with = "list")]
    pub runs: Vec<TextRun>,
    pub from_history: bool,
    pub feedback_token: Option<String>,
}

/// Кнопка жанра или настроения.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Mood {
    pub title: String,
    pub params: String,
}

/// Подборка треков с ID плейлиста.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RankedTracks {
    pub playlist: String,
    #[serde(deserialize_with = "list")]
    pub items: Vec<Track>,
}

/// Доступные разделы обзора музыки.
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

/// Выбранная страна и доступные коды регионов.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Countries {
    pub selected: TextRun,
    #[serde(deserialize_with = "list")]
    pub options: Vec<String>,
}

/// Чарты страны. Набор подборок зависит от региона и сессии.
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

/// Сведения о текущем аккаунте.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AccountInfo {
    pub account_name: String,
    pub channel_handle: Option<String>,
    pub account_photo_url: String,
}

/// Профиль из списка переключения аккаунтов.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Account {
    pub account_name: String,
    pub channel_handle: Option<String>,
    pub user: Option<String>,
    pub is_brand: Option<bool>,
    pub is_selected: Option<bool>,
}

/// Раздел с участниками записи.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Credit {
    pub localized_title: String,
    #[serde(deserialize_with = "list")]
    pub data: Vec<String>,
}

/// Участники записи по роли.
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

/// Список на странице пользователя или исполнителя и параметры для продолжения.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Shelf<T> {
    pub browse_id: Option<String>,
    pub params: Option<String>,
    pub results: Vec<T>,
}

/// Результаты поиска с проверкой исправлений.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SearchResults {
    pub query: String,
    pub correction: Option<SearchCorrection>,
    pub results: Vec<Card>,
}

/// Данные плеера. `status` может отличаться от `OK`, даже если HTTP-запрос успешен.
/// `raw` сохраняет данные потоков и воспроизведения. Не записывай их в журнал.
#[derive(Clone)]
pub struct SongDetails {
    pub status: String,
    pub video_id: Option<String>,
    pub title: Option<String>,
    pub author: MusicRef,
    pub duration_seconds: Option<u64>,
    pub raw: Value,
}

/// Строка текста с началом и концом в миллисекундах.
#[derive(Clone, Debug, PartialEq)]
pub struct LyricLine {
    pub text: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub id: i64,
}

/// Текст песни. Если у любой строки нет меток, клиент возвращает обычный текст.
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

/// Результат разбора ссылки.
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

/// Параметры для изменения рекомендаций. Читай через `get_tasteprofile`.
#[derive(Clone, Default)]
pub struct TasteProfile {
    pub artists: Vec<TasteArtist>,
}

/// Исполнитель в предложениях. Значения формы остаются внутри клиента.
#[derive(Clone)]
pub struct TasteArtist {
    pub name: String,
    pub(crate) selection: Option<String>,
    pub(crate) impression: Option<String>,
}

/// Ответ на изменение данных. Отсутствие статуса не подтверждает выполнение.
/// `raw` содержит дополнительные поля сервиса. Не записывай ответ в журнал.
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

/// Итог изменения плейлиста. У каждой добавленной позиции своя пара ID.
#[derive(Clone, Default)]
pub struct PlaylistEdit {
    pub status: Option<String>,
    pub join_collaboration_token: Option<String>,
    pub added: Vec<Option<PlaylistEntry>>,
    pub raw: Value,
}

/// Позиция плейлиста. Оба ID обязательны для удаления.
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
            if id.is_empty() || id.contains(char::is_whitespace) {
                return Err(Error::Invalid(name));
            }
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

/// Ответ на каждую отправленную команду истории или медиатеки.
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
