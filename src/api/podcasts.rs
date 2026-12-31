//! YouTube Music podcast channels, shows, and episodes.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// `get_podcast` follows continuation tokens to list episodes. `get_episode` keeps
// playback progress and timestamps so callers can resume or jump to a segment.

use crate::{Episode, EpisodeList, EpisodeSummary, Podcast, Profile, cards::parse};
use crate::{
    Error, Result, YTMusic,
    content::*,
    page::{Page, contents, section_list},
};
use serde_json::{Value, json};

fn saved(header: &Value) -> Value {
    list(&header["buttons"])
        .iter()
        .find_map(|b| b["toggleButtonRenderer"]["isToggled"].as_bool())
        .into()
}

fn episodes(rows: &[Value]) -> Result<Vec<Value>> {
    rows.iter()
        .filter_map(|r| r.get(EPISODE))
        .map(episode)
        .collect()
}

impl YTMusic {
    /// Loads a podcast channel and its initial sections.
    pub async fn get_channel(&self, channel_id: &str) -> Result<Profile> {
        let data = self.browse(channel_id).await?;
        let header = &data["header"]["musicVisualHeaderRenderer"];
        let name = title(header)["text"]
            .as_str()
            .ok_or(Error::Format("channel.title"))?;
        let mut result = json!({"title":name,"thumbnails":thumbnails(header)});
        channel_sections(self.labels, &mut result, contents(section_list(&data)?)?)?;
        parse(result, "podcast.channel")
    }

    /// Loads all pages of channel episodes using the browse ID and parameters from the same section.
    pub async fn get_channel_episodes(
        &self,
        channel_id: &str,
        params: &str,
    ) -> Result<Vec<EpisodeSummary>> {
        self.user_grid(channel_id, params, EPISODE, episode).await
    }

    /// Loads a show and its episodes. The `MPSP` prefix is optional. Use `None` for all pages.
    pub async fn get_podcast(&self, playlist_id: &str, limit: Option<usize>) -> Result<Podcast> {
        let id = playlist_id.strip_prefix("MPSP").unwrap_or(playlist_id);
        check_id(id, "podcast ID")?;
        let body = json!({"browseId":format!("MPSP{id}")});
        let response = self.post("browse", &body, None).await?;
        let (mut out, header, second) = podcast_page(&response)?;
        out["description"] =
            text(&header["description"]["musicDescriptionShelfRenderer"]["description"]).into();
        out["saved"] = saved(header);
        let shelf = &second["musicShelfRenderer"];
        out["episodes"] = Value::Array(self.episode_pages(&body, shelf, limit).await?);
        parse(out, "podcast")
    }

    async fn episode_pages(
        &self,
        body: &Value,
        shelf: &Value,
        limit: Option<usize>,
    ) -> Result<Vec<Value>> {
        let rows = contents(shelf)?;
        let mut results = episodes(rows)?;
        let (kind, token) = Page::Shelf.with_inline_token(shelf, rows);
        self.extend(
            kind,
            body,
            token,
            &mut results,
            limit.unwrap_or(usize::MAX),
            episodes,
        )
        .await?;
        Ok(results)
    }

    /// Loads all episodes from a playlist. `None` selects the signed-in user's new episodes feed,
    /// which may be unavailable for some accounts.
    pub async fn get_episodes_playlist(&self, playlist_id: Option<&str>) -> Result<EpisodeList> {
        let id = self.readable_playlist(playlist_id.unwrap_or("RDPN"))?;
        let body = json!({"browseId":format!("VL{id}")});
        let data = self.post("browse", &body, None).await?;
        let page = super::playlists::playlist_contents(&data)?;
        let edit = &data["header"]["musicEditablePlaylistDetailHeaderRenderer"];
        let header = if !edit.is_null() {
            &edit["header"]["musicDetailHeaderRenderer"]
        } else if let Some(h) = data["header"].get("musicDetailHeaderRenderer") {
            h
        } else {
            &section_list(&data)?["contents"][0]["musicResponsiveHeaderRenderer"]
        };
        let mut out = super::playlists::header_meta(header)?;
        out["owned"] = (!edit.is_null()).into();
        out["privacy"] = if edit.is_null() {
            "PUBLIC".into()
        } else {
            edit["editHeader"]["musicPlaylistEditHeaderRenderer"]["privacy"].clone()
        };
        if out["thumbnails"].is_null() {
            out["thumbnails"] = header["thumbnail"]["croppedSquareThumbnailRenderer"]["thumbnail"]
                ["thumbnails"]
                .clone();
        }
        out["description"] =
            text(&header["description"]["musicDescriptionShelfRenderer"]["description"]).into();
        out["year"] = header["subtitle"]["runs"][2]["text"].clone();
        let shelf = &page["twoColumnBrowseResultsRenderer"]["secondaryContents"]["sectionListRenderer"]
            ["contents"][0]["musicShelfRenderer"];
        out["episodes"] = Value::Array(self.episode_pages(&body, shelf, None).await?);
        parse(out, "episode.list")
    }

    /// Loads an episode by video ID, with or without `MPED`, including available playback
    /// information.
    pub async fn get_episode(&self, video_id: &str) -> Result<Episode> {
        let id = video_id.strip_prefix("MPED").unwrap_or(video_id);
        check_id(id, "episode ID")?;
        let response = self.browse(&format!("MPED{id}")).await?;
        let (mut out, header, second) = podcast_page(&response)?;
        let progress = &header["progress"]["musicPlaybackProgressRenderer"];
        out["date"] = header["subtitle"]["runs"][0]["text"].clone();
        out["duration"] = progress["durationText"]["runs"][1]["text"].clone();
        out["progressPercentage"] = progress["playbackProgressPercentage"].clone();
        out["saved"] = saved(header);
        let buttons = list(&header["buttons"]);
        out["playlistId"] = buttons
            .iter()
            .flat_map(|b| list(&b["menuRenderer"]["items"]))
            .map(|i| &i["menuNavigationItemRenderer"])
            .find(|v| v["icon"]["iconType"] == "BROADCAST")
            .map_or(Value::Null, |v| browse_id(v).clone());
        let runs = list(&second["musicDescriptionShelfRenderer"]["description"]["runs"]);
        out["description"] = if runs.is_empty() {
            Value::Null
        } else {
            runs.iter()
                .map(|r| {
                    let nav = &r["navigationEndpoint"];
                    let mut part = json!({"text":r["text"]});
                    if let Some(url) = nav["urlEndpoint"].get("url") {
                        part["url"] = url.clone();
                    } else if let Some(watch) = nav.get("watchEndpoint") {
                        part["seconds"] = watch["startTimeSeconds"].clone();
                    }
                    part
                })
                .collect()
        };
        parse(out, "episode")
    }
}

fn podcast_page(response: &Value) -> Result<(Value, &Value, &Value)> {
    let header = &section_list(response)?["contents"][0]["musicResponsiveHeaderRenderer"];
    let title = title(header)["text"]
        .as_str()
        .ok_or(Error::Format("podcast.title"))?;
    let channel = &header["straplineTextOne"]["runs"][0];
    let author = channel.get("text").map(|_| name_id(channel));
    let second = &response["contents"]["twoColumnBrowseResultsRenderer"]["secondaryContents"]["sectionListRenderer"]
        ["contents"][0];
    Ok((
        json!({"title":title,"author":author,"thumbnails":thumbnails(header)}),
        header,
        second,
    ))
}
