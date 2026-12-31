//! Offline playlist exchange. Keep the file format independent of account and service state.

use crate::{Error, MusicRef, Result, Track, YTMusic, content::valid_id};
use serde::{Deserialize, Serialize};

/// Local import preview. Review skipped rows and ambiguous matches before editing a playlist.
#[derive(Debug)]
pub struct PlaylistPreview {
    /// Usable rows in source order, including repeated recordings.
    pub tracks: Vec<Track>,
    /// Zero-based input positions with an invalid ID or neither an ID nor a title.
    pub skipped: Vec<usize>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlaylistFile {
    version: u32,
    tracks: Vec<Recording>,
}

// Explicitly allow only recording metadata. Track also contains private feedback tokens.
#[derive(Serialize, Deserialize)]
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

impl YTMusic {
    /// Export ordered recording metadata as UTF-8 JSON. No network or filesystem access.
    pub fn export_playlist_json(tracks: &[Track]) -> Result<String> {
        let tracks = tracks
            .iter()
            .map(|t| Recording {
                video_id: t.video_id.clone(),
                title: t.title.clone(),
                artists: t.artists.iter().filter_map(|a| a.name.clone()).collect(),
                album: t.album.as_ref().and_then(|a| a.name.clone()),
                duration_seconds: t.duration_seconds,
                is_explicit: t.is_explicit,
                video_type: t.video_type.clone(),
            })
            .collect();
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
        let mut tracks = Vec::new();
        let mut skipped = Vec::new();
        let by_name = |name| MusicRef {
            name: Some(name),
            id: None,
        };
        for (i, row) in file.tracks.into_iter().enumerate() {
            if row.video_id.as_deref().is_some_and(|id| !valid_id(id))
                || (row.video_id.is_none()
                    && row.title.as_deref().is_none_or(|s| s.trim().is_empty()))
            {
                skipped.push(i);
                continue;
            }
            tracks.push(Track {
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
        Ok(PlaylistPreview { tracks, skipped })
    }
}
