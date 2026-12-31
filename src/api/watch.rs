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
use crate::{Queue, Track};
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug)]
/// Настройки очереди. Заполни хотя бы одно поле из `video_id` и `playlist_id`.
pub struct WatchOptions<'a> {
    /// Стартовый `video_id`. Без плейлиста клиент запросит радио по этому треку.
    pub video_id: Option<&'a str>,
    /// ID плейлиста для очереди.
    pub playlist_id: Option<&'a str>,
    /// Сколько треков запросить. По умолчанию 25.
    pub limit: usize,
    /// Запросить радио. Имеет приоритет над `shuffle`.
    pub radio: bool,
    /// Перемешать очередь. По умолчанию выключено.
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

/// Вариант очереди из ответа сервиса. Параметры выбора остаются внутри клиента.
pub struct RadioFilter {
    /// Подпись на языке клиента.
    pub title: String,
    /// Сервис отметил вариант как активный.
    pub selected: bool,
    playlist_id: Option<String>,
    video_id: Option<String>,
    params: Option<String>,
}

/// Очередь и варианты радио из одного ответа [`YTMusic::get_watch_playlist_with_filters`].
pub struct RadioQueue<'a> {
    /// Текущая очередь в формате [`YTMusic::get_watch_playlist`].
    pub playlist: Queue,
    client: &'a YTMusic,
    video_id: Option<String>,
    limit: usize,
    filters: Vec<RadioFilter>,
}

impl RadioQueue<'_> {
    /// Показывает варианты радио в порядке сервиса без запроса. Список может быть пустым.
    pub fn filters(&self) -> &[RadioFilter] {
        &self.filters
    }

    /// Выбирает вариант по позиции в [`Self::filters`], начиная с нуля.
    ///
    /// Активный вариант не требует запроса. Новая очередь заменяет прежнюю только
    /// после успешной загрузки всех запрошенных страниц. Затем прочитай фильтры заново.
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
    /// Получает карточки треков по списку `video_id` из поиска или плейлиста.
    ///
    /// Клиент запрашивает до 50 разных ID за раз. Порядок и повторы сохраняются.
    /// Если сервис пропустил трек или пометил его как недоступный, на его месте будет `None`.
    /// Пустой список не требует запросов. Пустой ID или ID с пробелами вызывает
    /// `Error::Invalid`. Ошибка любого запроса прерывает весь вызов.
    /// Для проверки статуса воспроизведения используй [`Self::get_song`].
    pub async fn get_song_summaries(&self, video_ids: &[&str]) -> Result<Vec<Option<Track>>> {
        let mut last = HashMap::new();
        let mut unique = Vec::new();
        for (i, &id) in video_ids.iter().enumerate() {
            if id.is_empty() || id.contains(char::is_whitespace) {
                return Err(Error::Invalid("video_ids"));
            }
            if last.insert(id, i).is_none() {
                unique.push(id);
            }
        }

        let mut tracks = vec![None; video_ids.len()];
        for batch in unique.chunks(50) {
            let body = json!({"videoIds": batch});
            let response = self.post("music/get_queue", &body, None).await?;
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

    /// Строит очередь для трека или плейлиста.
    ///
    /// Задай `video_id`, `playlist_id` или оба поля. Недоступные треки пропускаются. В
    /// `lyrics` и `related` могут быть ID для запроса текста и рекомендаций. Если вкладки нет,
    /// значение равно `None`.
    pub async fn get_watch_playlist(&self, options: WatchOptions<'_>) -> Result<Queue> {
        Ok(self.watch(options, None, false).await?.0)
    }

    /// Загружает очередь вместе с вариантами радио. Принимает те же параметры,
    /// что и [`Self::get_watch_playlist`]. Сервис может не прислать кнопки.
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

    async fn watch(
        &self,
        options: WatchOptions<'_>,
        filter: Option<&RadioFilter>,
        with_filters: bool,
    ) -> Result<(Queue, Vec<RadioFilter>)> {
        let video = options.video_id.filter(|v| !v.is_empty());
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
        let renderer = &tabs[0]["tabRenderer"]["content"]["musicQueueRenderer"];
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
        let id = rows.iter().find_map(|r| {
            r["playlistPanelVideoRenderer"]["navigationEndpoint"]["watchEndpoint"]["playlistId"]
                .as_str()
        });
        let id = id.or_else(|| filter.and_then(|chip| chip.playlist_id.as_deref()));
        let mut out = Queue {
            playlist_id: id.map(str::to_owned),
            ..Default::default()
        };
        for tab in list(tabs) {
            let tab = &tab["tabRenderer"];
            if tab.get("unselectable").is_some() {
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
        let mut tracks = queue(rows)?;
        let radio = !playlist.starts_with("PL") && !playlist.starts_with("OLA");
        let kind = if with_filters && (radio || options.radio || filter.is_some()) {
            Page::Radio
        } else {
            Page::Queue { radio }
        };
        let token = kind.token(panel);
        drop(response);
        self.extend(kind, &body, token, &mut tracks, options.limit, queue)
            .await?;
        out.tracks = tracks;
        Ok((out, filters))
    }
}

fn queue_video(row: &Value) -> Option<&Value> {
    let primary = row["playlistPanelVideoWrapperRenderer"]
        .get("primaryRenderer")
        .unwrap_or(row);
    let data = primary.get("playlistPanelVideoRenderer")?;
    data.get("unplayableText").is_none().then_some(data)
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
        if let Some(pair) =
            wrapper["counterpart"][0]["counterpartRenderer"].get("playlistPanelVideoRenderer")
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
        let action = &m["toggleMenuServiceItemRenderer"]["defaultServiceEndpoint"]["likeEndpoint"];
        action["status"]
            .as_str()
            .map(|s| if s == "LIKE" { "INDIFFERENT" } else { "LIKE" })
    });
    let mut track = Track {
        video_id: Some(video.to_owned()),
        title: string(&title(data)["text"]),
        duration: string(&data["lengthText"]["runs"][0]["text"]),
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
