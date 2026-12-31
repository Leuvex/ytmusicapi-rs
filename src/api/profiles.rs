//! Public YouTube Music user profiles.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// `get_user` reads the channel's public sections. The playlist and video methods
// use each section's browse parameters to load the corresponding grid.

use crate::{
    Error, Result, YTMusic,
    content::*,
    page::{contents, section_list},
};
use crate::{Playlist, Profile, Track, cards::parse};
use serde_json::{Value, json};

impl YTMusic {
    /// Loads a public channel profile and its available sections.
    pub async fn get_user(&self, channel_id: &str) -> Result<Profile> {
        let data = self.browse(channel_id).await?;
        let name = title(&data["header"]["musicVisualHeaderRenderer"])["text"]
            .as_str()
            .ok_or(Error::Format("user.name"))?;
        let mut out = json!({"name":name});
        channel_sections(self.labels, &mut out, contents(section_list(&data)?)?)?;
        parse(out, "user")
    }

    /// Lists a profile's public playlists. Use the ID and parameters from its playlist section.
    pub async fn get_user_playlists(
        &self,
        channel_id: &str,
        params: &str,
    ) -> Result<Vec<Playlist>> {
        self.user_grid(channel_id, params, TILE, |v| playlist(v, false))
            .await
    }

    /// Lists a profile's public videos. Use the ID and parameters from its video section.
    pub async fn get_user_videos(&self, channel_id: &str, params: &str) -> Result<Vec<Track>> {
        self.user_grid(channel_id, params, TILE, |v| Ok(video(v)))
            .await
    }

    pub(super) async fn user_grid<T: serde::de::DeserializeOwned>(
        &self,
        id: &str,
        params: &str,
        key: &str,
        parse: fn(&Value) -> Result<Value>,
    ) -> Result<Vec<T>> {
        check_id(id, "channel ID")?;
        let response = self
            .post("browse", &json!({"browseId":id,"params":params}), None)
            .await?;
        let items = &section_list(&response)?["contents"][0]["gridRenderer"]["items"];
        items
            .as_array()
            .ok_or(Error::Format("profile.grid.items"))?
            .iter()
            .filter_map(|item| item.get(key))
            .map(|item| crate::cards::parse(parse(item)?, "profile.item"))
            .collect()
    }
}
