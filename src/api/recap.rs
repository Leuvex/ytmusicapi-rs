//! Annual and seasonal music playlists on the YouTube Recap page.
// SPDX-License-Identifier: MIT

use crate::{
    Error, Recap, RecapPlaylist, Result, YTMusic,
    content::{list, text, valid_id},
    page::{contents, section_list},
};
use serde_json::{Value, json};

impl YTMusic {
    /// Lists annual and seasonal Recap playlists in display order. Requires a session. Playlists
    /// may exist even when listening statistics are unavailable. Pass a `playlist_id` to
    /// [`Self::get_playlist`] for tracks. An empty list means no matching playlists were returned.
    pub async fn get_recap(&self) -> Result<Vec<RecapPlaylist>> {
        Ok(self.get_recap_details().await?.playlists)
    }

    /// Returns Recap playlists and the service's display messages in a single signed-in request.
    /// A notice about missing statistics can coexist with playable lists. Messages are localized
    /// and may contain private information. This method does not estimate listening statistics.
    pub async fn get_recap_details(&self) -> Result<Recap> {
        let data = self
            .post_web("browse", &json!({"browseId":"FErecap_landing"}))
            .await?;
        let mut recap = Recap::default();
        for section in contents(section_list(&data)?)? {
            let rows = if let Some(group) = section.get("itemSectionRenderer") {
                contents(group)?
            } else if section.get("messageRenderer").is_some()
                || section.get("horizontalShelfViewModel").is_some()
                || section.get("linearLayoutViewModel").is_some()
            {
                std::slice::from_ref(section)
            } else {
                return Err(Error::Format("recap.section"));
            };
            for row in rows {
                if let Some(message) = text(&row["messageRenderer"]["text"]) {
                    recap.messages.push(message);
                }
                for item in list(&row["linearLayoutViewModel"]["items"]) {
                    for line in list(&item["basicContentViewModel"]["paragraphs"]) {
                        let label = &line["text"];
                        if let Some(message) = label["content"]
                            .as_str()
                            .filter(|s| !s.trim().is_empty())
                            .map(str::to_owned)
                            .or_else(|| text(label))
                        {
                            recap.messages.push(message);
                        }
                    }
                }
                // Grids on this page also contain unrelated recommendations.
                let Some(shelf) = row.get("horizontalShelfViewModel") else {
                    continue;
                };
                let items = shelf["items"]
                    .as_array()
                    .ok_or(Error::Format("recap.items"))?;
                for item in items {
                    if let Some(playlist) = recap_playlist(&item["lockupViewModel"])? {
                        recap.playlists.push(playlist);
                    }
                }
            }
        }
        Ok(recap)
    }
}

fn recap_playlist(card: &Value) -> Result<Option<RecapPlaylist>> {
    // Music lists are labelled as albums. Match the playback ID, not the localized title.
    if card["contentType"] != "LOCKUP_CONTENT_TYPE_ALBUM" {
        return Ok(None);
    }
    let watch =
        &card["itemPlayback"]["inlinePlayerData"]["onSelect"]["innertubeCommand"]["watchEndpoint"];
    let id = watch["playlistId"]
        .as_str()
        .filter(|id| valid_id(id) && card["contentId"] == *id)
        .ok_or(Error::Format("recap.playlistId"))?;
    let title = card["metadata"]["lockupMetadataViewModel"]["title"]["content"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or(Error::Format("recap.title"))?;
    Ok(Some(RecapPlaylist {
        title: title.to_owned(),
        playlist_id: id.to_owned(),
        url: format!("https://music.youtube.com/playlist?list={id}"),
    }))
}
