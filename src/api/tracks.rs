//! YouTube Music track metadata, credits, lyrics, and ratings.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// `get_song` requests player data. `get_lyrics` uses a separate request context
// for timed lines so later calls keep the client's original settings.

use crate::{
    Change, Credits, LyricLine, Lyrics, MusicRef, SongDetails, cards::parse, content::string,
};
use crate::{
    Error, Result, Section, YTMusic,
    content::{list, mixed, title},
    page::contents,
};
use serde_json::{Value, json};

impl YTMusic {
    /// Загружает разделы с рекомендациями к треку.
    ///
    /// Передай строку `related` из `get_watch_playlist`. Если сервис вернул `None`, пропусти
    /// запрос.
    pub async fn get_song_related(&self, id: &str) -> Result<Vec<Section>> {
        if id.is_empty() {
            return Err(Error::Invalid("empty related ID"));
        }
        let response = self.browse(id).await?;
        mixed(contents(&response["contents"]["sectionListRenderer"])?)
    }

    /// Показывает, кто работал над записью.
    ///
    /// Используй `credits_browse_id` трека с префиксом `MPTC`. В каждой группе есть заголовок
    /// `localized_title` и список имен `data`. Остальные группы собраны в `other_sections`.
    pub async fn get_song_credits(&self, id: &str) -> Result<Credits> {
        if !id.starts_with("MPTC") {
            return Err(Error::Invalid("credits ID must start with MPTC"));
        }
        let response = self.browse(id).await?;
        let popup = &response["onResponseReceivedActions"][0]["openPopupAction"]["popup"];
        let sections = popup["dismissableDialogRenderer"]["sections"]
            .as_array()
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

    /// Запрашивает сведения о треке и доступности воспроизведения по `video_id`.
    ///
    /// Сначала проверь `SongDetails::status`. Даже успешный запрос может вернуть
    /// недоступный трек. `None` или ноль вместо `signature_timestamp` включает расчет по дате.
    /// Для `add_history_item` сохрани ответ целиком.
    pub async fn get_song(
        &self,
        id: &str,
        signature_timestamp: Option<u64>,
    ) -> Result<SongDetails> {
        let stamp = signature_timestamp.filter(|&n| n > 0).unwrap_or_else(|| {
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
        let length = &details["lengthSeconds"];
        Ok(SongDetails {
            video_id: string(&details["videoId"]),
            title: string(&details["title"]),
            duration_seconds: length.as_u64().or_else(|| length.as_str()?.parse().ok()),
            author: MusicRef {
                name: string(&details["author"]),
                id: string(&details["channelId"]),
            },
            status,
            raw: result,
        })
    }

    /// Находит адрес скрипта плеера на сайте YouTube Music.
    ///
    /// Адрес берется со страницы сайта и должен принадлежать `music.youtube.com`. Клиент
    /// сохраняет сведения о странице до конца своей работы.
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

    /// Читает `signatureTimestamp` из скрипта плеера.
    ///
    /// Передай `None` для автоматического поиска или адрес `base.js` от `get_basejs_url`.
    /// Метод читает текст скрипта без запуска JavaScript. Полученное число подходит для
    /// `get_song`.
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
            })
            .ok_or(Error::Format("signatureTimestamp"))
    }

    /// Получает текст по ID из поля `lyrics` очереди.
    ///
    /// При `timestamps: true` вариант [`Lyrics::Timed`] содержит
    /// строки с `text`, `start_ms` и `end_ms` в миллисекундах. Без меток получишь [`Lyrics::Plain`].
    /// При отсутствии текста получишь `Ok(None)`. Запрос меток с браузерной сессией
    /// выполняется без данных аккаунта.
    pub async fn get_lyrics(&self, id: &str, timestamps: bool) -> Result<Option<Lyrics>> {
        if id.is_empty() {
            return Err(Error::Invalid("empty lyrics ID"));
        }
        let data = if timestamps {
            let mut context = self.context.clone();
            if self.browser_session() {
                context["user"] = json!({});
            }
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
        Ok(
            string(&shelf["description"]["runs"][0]["text"]).map(|text| Lyrics::Plain {
                text,
                source: string(&shelf["runs"][0]["text"]),
            }),
        )
    }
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
/// Оценка трека или плейлиста. Для снятия оценки выбери `Indifferent`.
pub enum LikeStatus {
    /// Поставить отметку «Нравится».
    Like,
    /// Поставить отметку «Не нравится».
    Dislike,
    #[default]
    /// Снять оценку.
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
    /// Ставит или снимает оценку трека в текущем аккаунте.
    ///
    /// Передай `video_id`. Значение `LikeStatus::Indifferent` снимает оценку. После изменения
    /// можно проверить список через `get_liked_songs`.
    pub async fn rate_song(&self, id: &str, rating: LikeStatus) -> Result<Change> {
        self.change(rating.endpoint(), &json!({"target":{"videoId":id}}))
            .await
            .map(Change::from)
    }
}
