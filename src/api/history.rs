//! YouTube Music listening history.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// `get_history` keeps the date label for each group of tracks. Adding a play uses
// the song's playback URL; removing entries uses their feedback tokens.

use crate::{
    Error, Pager, Result, YTMusic,
    content::{TrackList, text, track_list},
    page::{Page, Pending, checked_next_token, contents, section_list},
};
use crate::{Feedback, SongDetails, Track, WriteStatus};

fn played_tracks(rows: &[serde_json::Value], label: &Option<String>) -> Result<Vec<Track>> {
    let mut tracks = track_list(rows, TrackList::Regular)?;
    for item in &mut tracks {
        item.played.clone_from(label);
    }
    Ok(tracks)
}

fn history_groups(
    rows: &[serde_json::Value],
    extra: &mut Vec<Pending<Track>>,
) -> Result<Vec<Track>> {
    let mut tracks = Vec::new();
    for group in rows {
        let shelf = &group["musicShelfRenderer"];
        let label = text(&shelf["title"]);
        let group = played_tracks(contents(shelf)?, &label)?;
        if let Some(previous) = extra.last_mut() {
            previous.after.extend(group);
        } else {
            tracks.extend(group);
        }
        if let Some(token) = checked_next_token(shelf)? {
            extra.push(Pending::new(
                Page::HistoryShelf,
                token.to_owned(),
                move |rows, _| played_tracks(rows, &label),
            ));
        }
    }
    Ok(tracks)
}

impl YTMusic {
    /// Reads all available history pages. Empty dated shelves are valid. A notice without
    /// a readable shelf still returns an error. The service may omit older plays.
    pub async fn get_history(&self) -> Result<Vec<Track>> {
        let mut page = self.get_history_page().await?;
        page.load_all().await?;
        Ok(page.items)
    }

    /// Reads the first history page. Continuations preserve the service's date labels and repeats.
    pub async fn get_history_page(&self) -> Result<Pager<'_, Track>> {
        self.require_auth()?;
        let body = serde_json::json!({"browseId":"FEmusic_history"});
        let data = self.browse_tracks(&body, None).await?;
        let section = section_list(&data)?;
        let mut extra = Vec::new();
        let tracks = history_groups(contents(section)?, &mut extra)?;
        let mut page = Pager::new(self, body, tracks);
        if let Some(token) = checked_next_token(section)? {
            extra.push(Pending::new(
                Page::History,
                token.to_owned(),
                history_groups,
            ));
        }
        page.pending.extend(extra);
        Ok(page)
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
