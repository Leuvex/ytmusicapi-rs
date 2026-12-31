//! YouTube Music listening history.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// `get_history` keeps the date label for each group of tracks. Adding a play uses
// the song's playback URL; removing entries uses their feedback tokens.

use crate::{
    Error, Result, YTMusic,
    content::{TrackList, title, track_list},
    page::{contents, section_list},
};
use crate::{Feedback, SongDetails, Track, WriteStatus, content::string};

impl YTMusic {
    /// Reads listening history for the signed-in account. An unavailable history page returns
    /// [`Error::Format`].
    pub async fn get_history(&self) -> Result<Vec<Track>> {
        self.require_auth()?;
        let data = self.browse("FEmusic_history").await?;
        let mut out = Vec::new();
        for group in contents(section_list(&data)?)? {
            let shelf = &group["musicShelfRenderer"];
            let rows = contents(shelf)?;
            if rows.is_empty() {
                return Err(Error::Format("history unavailable"));
            }
            let mut tracks = track_list(rows, TrackList::Regular)?;
            let played = &title(shelf)["text"];
            for track in &mut tracks {
                track.played = string(played);
            }
            out.extend(tracks);
        }
        Ok(out)
    }

    /// Removes history entries using their feedback tokens. Keep the returned results in service
    /// order.
    pub async fn remove_history_items(&self, tokens: &[&str]) -> Result<Vec<Feedback>> {
        self.edit_song_library_status(tokens).await
    }

    /// Records a play from a full song response and returns the HTTP outcome without the request
    /// URL.
    pub async fn record_history(&self, song: &SongDetails) -> Result<WriteStatus> {
        let code = self.add_history_item(song).await?.status();
        Ok(if code.is_success() {
            WriteStatus::Accepted(code.as_u16())
        } else {
            WriteStatus::failure(code)
        })
    }

    /// Records one play using playback data from [`Self::get_song`]. The raw HTTP response may
    /// contain a private URL. Use [`Self::record_history`] for a status only. Call just one method
    /// per play.
    pub async fn add_history_item(&self, song: &SongDetails) -> Result<reqwest::Response> {
        self.require_auth()?;
        let raw = song.raw["playbackTracking"]["videostatsPlaybackUrl"]["baseUrl"]
            .as_str()
            .ok_or(Error::Invalid("playback URL"))?;
        self.send_playback(raw).await
    }
}
