//! YouTube Music track metadata, credits, lyrics, and ratings.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// `get_song` requests player data. `get_lyrics` uses a separate request context
// for timed lines so later calls keep the client's original settings.

use crate::{
    Change, Credits, LyricLine, Lyrics, MusicRef, SongDetails, Thumbnail, cards::parse,
    content::string,
};
use crate::{
    Error, Result, Section, YTMusic,
    content::{check_id, images, list, mixed, text, title},
    page::contents,
};
use serde_json::{Value, json};

impl YTMusic {
    /// Loads related sections using the `related` browse ID from a watch queue.
    pub async fn get_song_related(&self, id: &str) -> Result<Vec<Section>> {
        check_id(id, "empty related ID")?;
        let response = self.browse(id).await?;
        mixed(contents(&response["contents"]["sectionListRenderer"])?)
    }

    /// Loads contributors and metadata sources using the track's `MPTC` credits ID.
    pub async fn get_song_credits(&self, id: &str) -> Result<Credits> {
        if !id.starts_with("MPTC") || id == "MPTC" {
            return Err(Error::Invalid("credits ID must start with MPTC"));
        }
        let response = self.browse(id).await?;
        let sections = list(&response["onResponseReceivedActions"])
            .iter()
            .find_map(|action| {
                action["openPopupAction"]["popup"]["dismissableDialogRenderer"]["sections"]
                    .as_array()
            })
            .ok_or(Error::Format("credits.sections"))?;
        let mut credits = json!({});
        let mut others = Vec::new();
        for section in sections {
            let data = &section["dismissableDialogContentSectionRenderer"];
            let name = title(data)["text"]
                .as_str()
                .ok_or(Error::Format("credits.title"))?;
            let names: Vec<_> = list(&data["subtitle"]["runs"])
                .iter()
                .step_by(2)
                .map(|r| &r["text"])
                .collect();
            let item = json!({"localized_title":name,"data":names});
            if let Some(key) = self.labels.credit(name) {
                credits[key] = item;
            } else {
                others.push(item);
            }
        }
        credits["other_sections"] = Value::Array(others);
        parse(credits, "credits")
    }

    /// Requests player metadata by video ID. Inspect the playback status even after HTTP success.
    /// A missing or zero signature timestamp uses a date-based estimate. Keep the full result for
    /// recording history.
    pub async fn get_song(
        &self,
        id: &str,
        signature_timestamp: Option<u64>,
    ) -> Result<SongDetails> {
        check_id(id, "videoId")?;
        let stamp = signature_timestamp.filter(|&n| n > 0).unwrap_or_else(|| {
            // Estimate the player build day as yesterday in UTC. For an exact value read base.js.
            (time::OffsetDateTime::now_utc().unix_timestamp() / 86400 - 1).max(0) as u64
        });
        let body = json!({"video_id":id,"playbackContext":{"contentPlaybackContext":{"signatureTimestamp":stamp}}});
        let mut result = self.post("player", &body, None).await?;
        let status = result["playabilityStatus"]["status"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(Error::Format("player.playabilityStatus.status"))?;
        if (status == "OK" || result.get("videoDetails").is_some())
            && result["videoDetails"]["videoId"].as_str() != Some(id)
        {
            return Err(Error::Format("player.videoDetails.videoId"));
        }
        let status = status.to_owned();
        if let Some(map) = result.as_object_mut() {
            map.retain(|key, _| {
                matches!(
                    key.as_str(),
                    "videoDetails"
                        | "playabilityStatus"
                        | "streamingData"
                        | "microformat"
                        | "playbackTracking"
                )
            });
        }
        let details = &result["videoDetails"];
        Ok(SongDetails {
            video_id: string(&details["videoId"]),
            title: string(&details["title"]),
            duration_seconds: unsigned(&details["lengthSeconds"]),
            author: MusicRef {
                name: string(&details["author"]),
                id: string(&details["channelId"]),
            },
            status,
            raw: result,
        })
    }

    /// Finds the player script on the YouTube Music site. The client caches site metadata and
    /// accepts only URLs on `music.youtube.com`.
    pub async fn get_basejs_url(&self) -> Result<String> {
        let path = self
            .site()
            .await?
            .script
            .as_deref()
            .ok_or(Error::Format("jsUrl"))?;
        let origin =
            reqwest::Url::parse(crate::http::MUSIC_ORIGIN).map_err(|_| Error::Format("origin"))?;
        let url = origin.join(path).map_err(|_| Error::Format("jsUrl"))?;
        if url.origin() != origin.origin() {
            return Err(Error::Format("foreign jsUrl"));
        }
        Ok(url.into())
    }

    /// Reads the signature timestamp from `base.js` without executing JavaScript. Pass `None` to
    /// locate the script automatically or supply the URL from [`Self::get_basejs_url`]. Use the
    /// first positive timestamp with [`Self::get_song`].
    pub async fn get_signature_timestamp(&self, url: Option<&str>) -> Result<u64> {
        let default;
        let url = match url {
            Some(url) => url,
            None => {
                default = self.get_basejs_url().await?;
                &default
            }
        };
        let source = self.player_script(url).await?;
        source
            .match_indices("signatureTimestamp")
            .find_map(|(i, key)| {
                let value = source[i + key.len()..]
                    .trim_start()
                    .strip_prefix([':', '='])?
                    .trim_start();
                value[..value.bytes().take_while(u8::is_ascii_digit).count()]
                    .parse()
                    .ok()
                    .filter(|&stamp| stamp > 0)
            })
            .ok_or(Error::Format("signatureTimestamp"))
    }

    /// Loads lyrics by their queue ID. Timed lines use milliseconds. Returns `Ok(None)` if
    /// unavailable. Plain lyrics include the source when provided in the footer.
    /// Timed requests omit account credentials and the profile selector.
    pub async fn get_lyrics(&self, id: &str, timestamps: bool) -> Result<Option<Lyrics>> {
        check_id(id, "empty lyrics ID")?;
        let data = if timestamps {
            let mut context = self.context.clone();
            context["user"] = json!({});
            // Use the Android Music 7.21.50 request format for the timed lyrics renderer.
            context["client"]["clientName"] = "ANDROID_MUSIC".into();
            context["client"]["clientVersion"] = "7.21.50".into();
            self.send_api(
                "browse",
                &json!({"browseId":id}),
                None,
                &context,
                crate::decode::Read::Full,
            )
            .await?
        } else {
            self.browse(id).await?
        };
        const TIMED: &str = "/contents/elementRenderer/newElement/type/componentType/model/timedLyricsModel/lyricsData";
        if timestamps && let Some(timed) = data.pointer(TIMED) {
            let Some(lines) = timed["timedLyricsData"].as_array() else {
                return Ok(None);
            };
            let source = string(&timed["sourceMessage"]);
            let lyrics = if lines.iter().all(|l| l.get("cueRange").is_some()) {
                Lyrics::Timed {
                    lines: lines.iter().map(timed_line).collect::<Result<_>>()?,
                    source,
                }
            } else {
                let plain = lines.iter().map(lyric_line).collect::<Result<Vec<_>>>()?;
                Lyrics::Plain {
                    text: plain.join("\n"),
                    source,
                }
            };
            return Ok(Some(lyrics));
        }
        let shelf = &data["contents"]["sectionListRenderer"]["contents"][0]["musicDescriptionShelfRenderer"];
        Ok(text(&shelf["description"]).map(|lyrics| Lyrics::Plain {
            text: lyrics,
            source: text(&shelf["footer"]),
        }))
    }
}

/// Additional song details extracted from the player response.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct SongMetadata {
    pub view_count: Option<u64>,
    pub keywords: Vec<String>,
    pub tags: Vec<String>,
    pub category: Option<String>,
    pub upload_date: Option<String>,
    pub publish_date: Option<String>,
    pub description: Option<String>,
    pub thumbnails: Vec<Thumbnail>,
    /// Whether the recording is live at the time of the request.
    pub is_live: Option<bool>,
    /// Whether the recording originated as live content.
    pub is_live_content: Option<bool>,
    pub is_private: Option<bool>,
    pub is_unlisted: Option<bool>,
    pub is_family_safe: Option<bool>,
    pub reason: Option<String>,
}

impl SongDetails {
    /// Extracts available metadata without making another request. A missing count differs from
    /// zero.
    pub fn metadata(&self) -> SongMetadata {
        let details = &self.raw["videoDetails"];
        let format = &self.raw["microformat"];
        let meta = format
            .get("microformatDataRenderer")
            .filter(|v| v.is_object())
            .unwrap_or(&format["playerMicroformatRenderer"]);
        let strings = |v: &Value| list(v).iter().filter_map(string).collect();
        let description = &meta["description"];
        let mut thumbnails = images(&details["thumbnail"]["thumbnails"]);
        if thumbnails.is_empty() {
            thumbnails = images(&meta["thumbnail"]["thumbnails"]);
        }
        SongMetadata {
            view_count: unsigned(&details["viewCount"]).or_else(|| unsigned(&meta["viewCount"])),
            keywords: strings(&details["keywords"]),
            tags: strings(&meta["tags"]),
            category: string(&meta["category"]),
            upload_date: string(&meta["uploadDate"]),
            publish_date: string(&meta["publishDate"]),
            description: string(&details["shortDescription"])
                .or_else(|| string(description))
                .or_else(|| text(description)),
            thumbnails,
            is_live: details["isLive"].as_bool(),
            is_live_content: details["isLiveContent"].as_bool(),
            is_private: details["isPrivate"].as_bool(),
            is_unlisted: meta["unlisted"]
                .as_bool()
                .or_else(|| meta["isUnlisted"].as_bool()),
            is_family_safe: meta["isFamilySafe"].as_bool(),
            reason: string(&self.raw["playabilityStatus"]["reason"]),
        }
    }
}

fn unsigned(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

fn lyric_line(line: &Value) -> Result<&str> {
    line["lyricLine"].as_str().ok_or(Error::Format("lyricLine"))
}

fn timed_line(line: &Value) -> Result<LyricLine> {
    let cue = &line["cueRange"];
    let integer = |v: &Value| {
        v.as_i64()
            .or_else(|| v.as_str()?.parse().ok())
            .ok_or(Error::Format("cueRange"))
    };
    Ok(LyricLine {
        text: lyric_line(line)?.to_owned(),
        start_ms: integer(&cue["startTimeMilliseconds"])?,
        end_ms: integer(&cue["endTimeMilliseconds"])?,
        id: integer(&cue["metadata"]["id"])?,
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "UPPERCASE")]
/// Rating to submit for a track or playlist.
pub enum LikeStatus {
    /// Mark as liked.
    Like,
    /// Mark as disliked.
    Dislike,
    #[default]
    /// Remove the current rating.
    Indifferent,
}

impl LikeStatus {
    pub(super) fn endpoint(self) -> &'static str {
        match self {
            Self::Like => "like/like",
            Self::Dislike => "like/dislike",
            Self::Indifferent => "like/removelike",
        }
    }
}

impl YTMusic {
    /// Likes a song by video ID. Equivalent to [`Self::rate_song`] with [`LikeStatus::Like`].
    pub async fn like_song(&self, id: &str) -> Result<Change> {
        self.rate_song(id, LikeStatus::Like).await
    }

    /// Clears the current rating, including a dislike. To dislike a song use [`Self::rate_song`].
    pub async fn unlike_song(&self, id: &str) -> Result<Change> {
        self.rate_song(id, LikeStatus::Indifferent).await
    }

    /// Sets or clears a track rating by video ID. Use `LikeStatus::Indifferent` to clear it. Check
    /// the returned status or reload liked songs.
    pub async fn rate_song(&self, id: &str, rating: LikeStatus) -> Result<Change> {
        check_id(id, "videoId")?;
        self.change(rating.endpoint(), &json!({"target":{"videoId":id}}))
            .await
            .map(Change::from)
    }
}
