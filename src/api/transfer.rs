//! Offline playlist exchange. Keep the file format independent of account and service state.

mod csv;
mod lines;

use crate::{Error, MusicRef, Result, Track, YTMusic, content::valid_id};
use serde::{Deserialize, Serialize};

/// Local import preview. Review skipped rows and ambiguous matches before editing a playlist.
#[derive(Debug, Default)]
pub struct PlaylistPreview {
    /// Usable rows in source order, including repeated recordings.
    pub tracks: Vec<Track>,
    /// Zero-based skipped entry positions, excluding headers, comments and metadata.
    pub skipped: Vec<usize>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlaylistFile {
    version: u32,
    tracks: Vec<Recording>,
}

// Explicitly allow only recording metadata. Track also contains private feedback tokens.
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Recording {
    video_id: Option<String>,
    title: Option<String>,
    #[serde(default)]
    artists: Vec<String>,
    album: Option<String>,
    duration_seconds: Option<u64>,
    is_explicit: Option<bool>,
    video_type: Option<String>,
}

/// Text formats supported by the offline playlist importer and exporter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PlaylistFormat {
    /// Versioned recording metadata.
    Json,
    /// Comma-separated records with a header.
    Csv,
    /// One title, artist - title, or YouTube URL per line.
    Txt,
    /// Extended M3U in UTF-8.
    M3u,
    /// UTF-8 M3U playlist, not an HLS stream.
    M3u8,
    /// Numbered PLS version 2 entries.
    Pls,
}

impl From<&Track> for Recording {
    fn from(t: &Track) -> Self {
        Self {
            video_id: t.video_id.clone(),
            title: t.title.clone(),
            artists: t.artists.iter().filter_map(|a| a.name.clone()).collect(),
            album: t.album.as_ref().and_then(|a| a.name.clone()),
            duration_seconds: t.duration_seconds,
            is_explicit: t.is_explicit,
            video_type: t.video_type.clone(),
        }
    }
}

impl Recording {
    fn valid(&self) -> bool {
        match &self.video_id {
            Some(id) => valid_id(id),
            None => self
                .title
                .as_ref()
                .is_some_and(|title| !title.trim().is_empty()),
        }
    }
}

impl PlaylistPreview {
    fn push(&mut self, row: Option<Recording>) {
        let Some(row) = row.filter(Recording::valid) else {
            self.skipped.push(self.tracks.len() + self.skipped.len());
            return;
        };
        let by_name = |name| MusicRef {
            name: Some(name),
            id: None,
        };
        self.tracks.push(Track {
            video_id: row.video_id,
            title: row.title,
            artists: row.artists.into_iter().map(by_name).collect(),
            album: row.album.map(by_name),
            duration_seconds: row.duration_seconds,
            is_explicit: row.is_explicit,
            video_type: row.video_type,
            ..Default::default()
        });
    }
}

fn video_id(url: &str) -> Option<String> {
    match super::links::direct_link(url).ok()?.1? {
        crate::Link::Video { video_id, .. } => Some(video_id),
        _ => None,
    }
}

impl YTMusic {
    /// Exports the ordered tracks to UTF-8 text, including duplicates. Never writes a file.
    /// Extra metadata in line formats is preserved with optional application-specific tags.
    pub fn export_playlist(tracks: &[Track], format: PlaylistFormat) -> Result<String> {
        match format {
            PlaylistFormat::Json => Self::export_playlist_json(tracks),
            PlaylistFormat::Csv => csv::export(tracks),
            _ => lines::export(tracks, format),
        }
    }

    /// Previews UTF-8 text with an optional BOM. Never opens paths, follows URLs or edits lists.
    /// Check skipped positions and match title-only rows manually before applying changes.
    ///
    /// ```
    /// use ytmusicapi::{PlaylistFormat, YTMusic};
    /// let preview = YTMusic::import_playlist("Artist - Title\nhttps://youtu.be/abc", PlaylistFormat::Txt)?;
    /// assert!(preview.skipped.is_empty());
    /// let csv = YTMusic::export_playlist(&preview.tracks, PlaylistFormat::Csv)?;
    /// let restored = YTMusic::import_playlist(&csv, PlaylistFormat::Csv)?;
    /// assert_eq!(restored.tracks, preview.tracks);
    /// # Ok::<(), ytmusicapi::Error>(())
    /// ```
    pub fn import_playlist(input: &str, format: PlaylistFormat) -> Result<PlaylistPreview> {
        let input = input.strip_prefix('\u{feff}').unwrap_or(input);
        if input.contains('\0') {
            return Err(Error::Format("playlist encoding"));
        }
        match format {
            PlaylistFormat::Json => Self::import_playlist_json(input),
            PlaylistFormat::Csv => csv::import(input),
            PlaylistFormat::Pls => lines::pls(input),
            _ => lines::import(input, format),
        }
    }

    /// Export ordered recording metadata as UTF-8 JSON. No network or filesystem access.
    pub fn export_playlist_json(tracks: &[Track]) -> Result<String> {
        let tracks = tracks.iter().map(Recording::from).collect();
        Ok(serde_json::to_string(&PlaylistFile { version: 1, tracks })?)
    }

    /// Preview an exported JSON document without sign-in, URL resolution or writes.
    /// A missing video ID is allowed for a titled row that still needs matching.
    pub fn import_playlist_json(input: &str) -> Result<PlaylistPreview> {
        let file: PlaylistFile =
            serde_json::from_str(input.strip_prefix('\u{feff}').unwrap_or(input))
                .map_err(|_| Error::Format("playlist JSON"))?;
        if file.version != 1 {
            return Err(Error::Invalid("playlist JSON version"));
        }
        let mut preview = PlaylistPreview::default();
        for row in file.tracks {
            preview.push(Some(row));
        }
        Ok(preview)
    }
}
