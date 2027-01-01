//! YouTube Music playback queues, radio, and shuffle.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// `get_watch_playlist` follows the queue's continuation tokens, skips unplayable
// entries, and returns browse IDs for lyrics and related tracks when available.

use crate::{
    Error, Result, YTMusic,
    content::*,
    page::{Page, contents},
};
use crate::{Pager, Queue, Track};
use futures_util::{StreamExt, stream};
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug)]
/// Queue settings. Provide a video ID, a playlist ID or both.
pub struct WatchOptions<'a> {
    /// Starting video ID.
    pub video_id: Option<&'a str>,
    /// Playlist to load.
    pub playlist_id: Option<&'a str>,
    /// Target number of tracks, including the first page. Complete pages are kept.
    pub limit: usize,
    /// Request a radio mix.
    pub radio: bool,
    /// Request shuffled playback.
    pub shuffle: bool,
}

impl Default for WatchOptions<'_> {
    fn default() -> Self {
        Self {
            video_id: None,
            playlist_id: None,
            limit: 25,
            radio: false,
            shuffle: false,
        }
    }
}

/// A radio filter offered by the current queue.
pub struct RadioFilter {
    /// Localized button label.
    pub title: String,
    /// Whether this filter is currently active.
    pub selected: bool,
    playlist_id: Option<String>,
    video_id: Option<String>,
    params: Option<String>,
}

/// A queue with the filters returned by the service.
pub struct RadioQueue<'a> {
    /// Current playback queue.
    pub playlist: Queue,
    client: &'a YTMusic,
    video_id: Option<String>,
    limit: usize,
    filters: Vec<RadioFilter>,
}

impl RadioQueue<'_> {
    /// Returns the current radio filters without a request.
    pub fn filters(&self) -> &[RadioFilter] {
        &self.filters
    }

    /// Chooses a filter by index. An active filter needs no request. The queue is replaced only
    /// after the requested pages load successfully. Read the filters again after a change.
    pub async fn apply_filter(&mut self, index: usize) -> Result<()> {
        let filter = self
            .filters
            .get(index)
            .ok_or(Error::Invalid("radio filter index"))?;
        if filter.selected {
            return Ok(());
        }
        let options = WatchOptions {
            video_id: filter.video_id.as_deref().or(self.video_id.as_deref()),
            playlist_id: filter.playlist_id.as_deref(),
            limit: self.limit,
            ..Default::default()
        };
        let (playlist, filters) = self.client.watch(options, Some(filter), true).await?;
        self.playlist = playlist;
        self.filters = filters;
        Ok(())
    }
}

fn radio_filter(row: &Value) -> Option<RadioFilter> {
    let chip = row.get("chipCloudChipRenderer")?;
    let selected = chip["isSelected"] == true;
    let endpoint =
        &chip["navigationEndpoint"]["queueUpdateCommand"]["fetchContentsCommand"]["watchEndpoint"];
    let field = |key: &str| {
        endpoint[key]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
    };
    let playlist_id = field("playlistId");
    if !selected && playlist_id.is_none() {
        return None;
    }
    Some(RadioFilter {
        title: text(&chip["text"])?,
        selected,
        playlist_id,
        video_id: field("videoId"),
        params: field("params"),
    })
}

impl YTMusic {
    /// Loads up to 50 distinct video IDs per request and restores input order and duplicates.
    /// Missing or unavailable items become `None`. An empty slice needs no request. Invalid IDs or
    /// a failed batch fail the entire call. Check playback with [`Self::get_song`].
    /// Set `ReadPolicy::parallelism` to overlap independent batches of 50 IDs.
    pub async fn get_song_summaries(&self, video_ids: &[&str]) -> Result<Vec<Option<Track>>> {
        let mut last = HashMap::new();
        let mut unique = Vec::new();
        for (i, &id) in video_ids.iter().enumerate() {
            check_id(id, "video_ids")?;
            if last.insert(id, i).is_none() {
                unique.push(id);
            }
        }

        let mut tracks = vec![None; video_ids.len()];
        // Keep music/get_queue batches at 50 distinct IDs; see the 49/50/51 boundary tests.
        let ids = unique.as_slice();
        let mut requests = stream::iter((0..ids.len()).step_by(50))
            .map(|start| async move {
                let batch = &ids[start..(start + 50).min(ids.len())];
                let body = json!({"videoIds": batch});
                (batch, self.post("music/get_queue", &body, None).await)
            })
            .buffer_unordered(self.batch_parallelism());
        while let Some((batch, response)) = requests.next().await {
            let response = response?;
            let rows = response["queueDatas"]
                .as_array()
                .ok_or(Error::Format("queueDatas"))?;
            for row in rows {
                if let Some(data) = queue_video(&row["content"])
                    && let Some(id) = data["videoId"].as_str()
                    && batch.contains(&id)
                {
                    tracks[last[id]] = Some(queue_track(data)?);
                }
            }
        }

        if unique.len() != video_ids.len() {
            for (i, id) in video_ids.iter().enumerate() {
                let index = last[id];
                if index != i {
                    tracks[i] = tracks[index].clone();
                }
            }
        }
        Ok(tracks)
    }

    /// Loads a queue from a video ID, a playlist ID or both. A null `unplayableText` keeps the track;
    /// a non-null marker skips it. The optional `lyrics` and `related` IDs link to other pages.
    /// Radio prefers its own continuation, then a regular key or a trailing marker.
    /// `LM` and `SE` use playlist continuations unless radio is explicitly requested.
    pub async fn get_watch_playlist(&self, options: WatchOptions<'_>) -> Result<Queue> {
        Ok(self.watch(options, None, false).await?.0)
    }

    /// Loads a queue and its radio filters using the same settings as
    /// [`Self::get_watch_playlist`]. The service may return no filters.
    pub async fn get_watch_playlist_with_filters(
        &self,
        options: WatchOptions<'_>,
    ) -> Result<RadioQueue<'_>> {
        let (playlist, filters) = self.watch(options, None, true).await?;
        Ok(RadioQueue {
            playlist,
            filters,
            client: self,
            video_id: options.video_id.map(str::to_owned),
            limit: options.limit,
        })
    }

    /// Opens the first queue page. The pager controls later reads; `options.limit` is ignored.
    /// Only overlapping rows with identical playlist, index and video ID are collapsed.
    /// The comparison window grows with the largest page seen, starting at 24 entries.
    pub async fn get_watch_playlist_page(
        &self,
        options: WatchOptions<'_>,
    ) -> Result<Pager<'_, Track>> {
        Ok(self.watch_page(options, None, false).await?.2)
    }

    async fn watch(
        &self,
        options: WatchOptions<'_>,
        filter: Option<&RadioFilter>,
        with_filters: bool,
    ) -> Result<(Queue, Vec<RadioFilter>)> {
        let (mut queue, filters, mut pager) =
            self.watch_page(options, filter, with_filters).await?;
        pager.fill(options.limit).await?;
        queue.tracks = pager.items;
        Ok((queue, filters))
    }

    async fn watch_page(
        &self,
        options: WatchOptions<'_>,
        filter: Option<&RadioFilter>,
        with_filters: bool,
    ) -> Result<(Queue, Vec<RadioFilter>, Pager<'_, Track>)> {
        let video = options.video_id.filter(|v| !v.is_empty());
        if let Some(id) = video {
            check_id(id, "videoId")?;
        }
        // A song radio endpoint identifies its mix by RDAMVM followed by the video ID.
        let playlist = options
            .playlist_id
            .filter(|v| !v.is_empty())
            .map(|s| self.readable_playlist(s).map(str::to_owned))
            .transpose()?
            .or_else(|| video.map(|id| format!("RDAMVM{id}")))
            .ok_or(Error::Invalid("video_id or playlist_id"))?;
        let mut body = json!({"enablePersistentPlaylistPanel":true,"isAudioOnly":true,
            "tunerSettingValue":"AUTOMIX_SETTING_NORMAL","playlistId":playlist});
        if let Some(id) = video {
            body["videoId"] = id.into();
            if filter.is_none() && !options.radio && !options.shuffle {
                body["watchEndpointMusicSupportedConfigs"] = json!({"watchEndpointMusicConfig":{
                   "hasPersistentPlaylistPanel":true,"musicVideoType":"MUSIC_VIDEO_TYPE_ATV"}});
            }
        }
        if let Some(filter) = filter {
            if let Some(params) = &filter.params {
                body["params"] = params.as_str().into();
            }
        } else if options.radio || options.shuffle {
            // WEB_REMIX next: radio and shuffle use distinct, already encoded params.
            body["params"] = if options.radio {
                "wAEB"
            } else {
                "wAEB8gECKAE%3D"
            }
            .into();
        }
        let response = self.post("next", &body, None).await?;
        let tabs = &response["contents"]["singleColumnMusicWatchNextResultsRenderer"]["tabbedRenderer"]
            ["watchNextTabbedResultsRenderer"]["tabs"];
        let renderer = list(tabs)
            .iter()
            .find_map(|t| t.pointer("/tabRenderer/content/musicQueueRenderer"))
            .ok_or(Error::Format("queue.renderer"))?;
        let filters = if with_filters {
            list(&renderer["subHeaderChipCloud"]["chipCloudRenderer"]["chips"])
                .iter()
                .filter_map(radio_filter)
                .collect()
        } else {
            Vec::new()
        };
        let panel = &renderer["content"]["playlistPanelRenderer"];
        let rows = contents(panel)?;
        let id = rows
            .iter()
            .filter_map(queue_video)
            .find_map(|r| r["navigationEndpoint"]["watchEndpoint"]["playlistId"].as_str());
        let id = id.or_else(|| filter.and_then(|chip| chip.playlist_id.as_deref()));
        let mut out = Queue {
            playlist_id: id.map(str::to_owned),
            ..Default::default()
        };
        for tab in list(tabs) {
            let tab = &tab["tabRenderer"];
            if tab["unselectable"] == true {
                continue;
            }
            let browse = &tab["endpoint"]["browseEndpoint"];
            let config = &browse["browseEndpointContextSupportedConfigs"]["browseEndpointContextMusicConfig"];
            match config["pageType"].as_str() {
                Some("MUSIC_PAGE_TYPE_TRACK_LYRICS") => out.lyrics = string(&browse["browseId"]),
                Some("MUSIC_PAGE_TYPE_TRACK_RELATED") => out.related = string(&browse["browseId"]),
                _ => {}
            }
        }
        let tracks = queue(rows)?;
        let regular = playlist.starts_with("PL")
            || playlist.starts_with("OLA")
            || matches!(playlist.as_str(), "LM" | "SE");
        let radio = options.radio || filter.is_some() || !regular;
        let kind = Page::Queue { radio };
        let token = crate::page::queue_token(panel, rows, radio)?;
        let mut tail = positions(rows);
        let mut pager = Pager::new(self, body, tracks);
        pager.follow(kind, token, move |rows| {
            let mut items = queue(rows)?;
            let mut next = positions(rows);
            // Only the indexed prefix can overlap. Bound retained history by page size.
            let indexed = next.iter().take_while(|p| p.is_some()).count();
            let overlap = (1..=tail.len().min(indexed))
                .rev()
                .find(|&n| tail.ends_with(&next[..n]))
                .unwrap_or(0);
            items.drain(..overlap);
            let keep = tail.len().max(next.len()).max(24);
            tail.extend(next.drain(overlap..));
            let discard = tail.len().saturating_sub(keep);
            tail.drain(..discard);
            Ok(items)
        });
        Ok((out, filters, pager))
    }
}

// Positions are meaningful only inside the same playlist. A repeated video ID alone is ambiguous.
fn positions(rows: &[Value]) -> Vec<Option<(String, u64, String)>> {
    rows.iter()
        .filter_map(queue_video)
        .map(|v| {
            let endpoint = &v["navigationEndpoint"]["watchEndpoint"];
            Some((
                endpoint["playlistId"]
                    .as_str()
                    .filter(|v| !v.is_empty())?
                    .to_owned(),
                endpoint["index"].as_u64()?,
                v["videoId"].as_str()?.to_owned(),
            ))
        })
        .collect()
}

fn queue_video(row: &Value) -> Option<&Value> {
    let primary = row["playlistPanelVideoWrapperRenderer"]
        .get("primaryRenderer")
        .unwrap_or(row);
    let data = primary.get("playlistPanelVideoRenderer")?;
    data["unplayableText"].is_null().then_some(data)
}

fn queue(rows: &[Value]) -> Result<Vec<Track>> {
    let mut tracks = Vec::new();
    for row in rows {
        let Some(data) = queue_video(row) else {
            if let Some(wrapper) = row.get("playlistPanelVideoWrapperRenderer")
                && !wrapper["primaryRenderer"]["playlistPanelVideoRenderer"].is_object()
            {
                return Err(Error::Format("queue.primaryRenderer"));
            }
            continue;
        };
        let wrapper = &row["playlistPanelVideoWrapperRenderer"];
        let mut track = queue_track(data)?;
        let counterpart = &wrapper["counterpart"];
        if let Some(pair) = list(counterpart)
            .iter()
            .chain(std::iter::once(counterpart))
            .find_map(|p| {
                p["counterpartRenderer"]
                    .get("playlistPanelVideoRenderer")
                    .or_else(|| p.get("playlistPanelVideoRenderer"))
            })
        {
            track.counterpart = Some(Box::new(queue_track(pair)?));
        }
        tracks.push(track);
    }
    Ok(tracks)
}

fn queue_track(data: &Value) -> Result<Track> {
    let video = data["videoId"]
        .as_str()
        .filter(|id| !id.trim().is_empty())
        .ok_or(Error::Format("queue.videoId"))?;
    let like = menu(data).iter().find_map(|m| {
        rating_before_toggle(&m["toggleMenuServiceItemRenderer"]["defaultServiceEndpoint"])
    });
    let mut track = Track {
        video_id: Some(video.to_owned()),
        title: text(&data["title"]),
        duration: text(&data["lengthText"]),
        thumbnails: images(&data["thumbnail"]["thumbnails"]),
        like_status: like.map(str::to_owned),
        video_type: string(video_type(&data["navigationEndpoint"])),
        ..Default::default()
    };
    song_runs(&mut track, list(&data["longBylineText"]["runs"]), false);
    if track.duration_seconds.is_none() {
        track.duration_seconds = track.duration.as_deref().and_then(duration);
    }
    song_menu(&mut track, data);
    Ok(track)
}
