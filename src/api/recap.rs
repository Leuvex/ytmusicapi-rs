//! Annual and seasonal music playlists on the YouTube Recap page.
// SPDX-License-Identifier: MIT

use crate::{
    Error, RecapPlaylist, Result, YTMusic,
    content::valid_id,
    page::{contents, section_list},
};
use serde_json::{Value, json};

impl YTMusic {
    /// Возвращает годовые и сезонные плейлисты Recap в порядке сервиса. Нужен вход.
    ///
    /// Если подборок пока нет, список пуст. Для загрузки треков передай `playlist_id`
    /// в [`Self::get_playlist`]. Веб-страница может содержать плейлисты даже без
    /// статистики прослушивания. Метод не запрашивает историю или треки.
    pub async fn get_recap(&self) -> Result<Vec<RecapPlaylist>> {
        let data = self
            .post_web("browse", &json!({"browseId":"FErecap_landing"}))
            .await?;
        let mut playlists = Vec::new();
        for section in contents(section_list(&data)?)? {
            let Some(group) = section.get("itemSectionRenderer") else {
                if section.get("messageRenderer").is_some() {
                    continue;
                }
                return Err(Error::Format("recap.section"));
            };
            for row in contents(group)? {
                // The grid on the same page contains unrelated recommendations.
                let Some(shelf) = row.get("horizontalShelfViewModel") else {
                    continue;
                };
                let items = shelf["items"]
                    .as_array()
                    .ok_or(Error::Format("recap.items"))?;
                for item in items {
                    if let Some(playlist) = recap_playlist(&item["lockupViewModel"])? {
                        playlists.push(playlist);
                    }
                }
            }
        }
        Ok(playlists)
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
