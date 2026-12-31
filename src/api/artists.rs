//! YouTube Music artist pages, releases, and subscriptions.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// `get_artist_albums` resolves a sort label to a reload token before fetching
// releases in that order. Subscription changes use the artist's channel ID.

use crate::{Album, ArtistPage, Change, Track, cards::parse};
use crate::{
    Error, Result, YTMusic,
    content::*,
    page::{Page, contents, section_list},
};
use serde_json::{Value, json};

impl YTMusic {
    /// Открывает страницу исполнителя по `browse_id` из поиска.
    ///
    /// Передай ответ в [`Self::get_artist_songs`], чтобы открыть список песен. Для альбомов
    /// передай `albums.browse_id` и `albums.params` в [`Self::get_artist_albums`]. Для подписки
    /// нужен `channel_id` исполнителя.
    pub async fn get_artist(&self, channel_id: &str) -> Result<ArtistPage> {
        let id = channel_id.strip_prefix("MPLA").unwrap_or(channel_id);
        check_id(id, "channel ID")?;
        let response = self
            .browse_page(&json!({"browseId":id}), crate::decode::Read::Tracks)
            .await?;
        let header = &response["header"]["musicImmersiveHeaderRenderer"];
        let name = title(header)["text"]
            .as_str()
            .ok_or(Error::Format("artist.name"))?;
        let button = &header["subscriptionButton"]["subscribeButtonRenderer"];
        let rows = contents(section_list(&response)?)?;
        let monthly = text(&header["monthlyListenerCount"]);
        let mut out = json!({
            "description":null, "descriptionRuns":[], "views":null, "name":name,
            "channelId":button["channelId"],"subscribed":button["subscribed"],
            "subscribers":button["subscriberCountText"]["runs"][0]["text"],
            "monthlyListeners":monthly,"thumbnails":thumbnails(header),
            "shuffleId":header["playButton"]["buttonRenderer"]["navigationEndpoint"]["watchEndpoint"]["playlistId"],
            "radioId":playlist_id(&header["startRadioButton"]["buttonRenderer"]["navigationEndpoint"]),
            "songs":{"browseId":null}
        });
        if let Some(desc) = rows
            .iter()
            .find_map(|r| r.get("musicDescriptionShelfRenderer"))
        {
            description(&mut out, &desc["description"]["runs"]);
            out["views"] = desc["subheader"]["runs"][0]["text"].clone();
        }
        let mut preview = Vec::new();
        if let Some(shelf) = rows.iter().find_map(|r| r.get("musicShelfRenderer")) {
            let link = browse(title(shelf));
            let bottom = &shelf["bottomEndpoint"]["browseEndpoint"];
            let endpoint = if link["browseId"]
                .as_str()
                .is_some_and(|id| !id.trim().is_empty())
            {
                link
            } else {
                bottom
            };
            out["songs"]["browseId"] = endpoint["browseId"].clone();
            let params = endpoint["params"].as_str().or_else(|| {
                bottom["params"]
                    .as_str()
                    .filter(|_| link["browseId"] == bottom["browseId"])
            });
            if let Some(params) = params {
                out["songs"]["params"] = params.into();
            }
            preview = track_list(contents(shelf)?, TrackList::Regular)?;
        }
        channel_sections(self.labels, &mut out, rows)?;
        let mut page: ArtistPage = parse(out, "artist")?;
        page.songs.results = preview;
        Ok(page)
    }

    /// Открывает расширенный список песен из ответа [`Self::get_artist`].
    ///
    /// Если ссылки нет, вернет `songs.results` без запроса. Если раздела нет, список пуст.
    /// `Some(0)` оставляет первую страницу. `None` загружает все доступные страницы.
    /// Последняя страница приходит целиком. Сервис может показать только часть песен.
    pub async fn get_artist_songs(
        &self,
        artist: &ArtistPage,
        limit: Option<usize>,
    ) -> Result<Vec<Track>> {
        let songs = &artist.songs;
        let Some(id) = &songs.browse_id else {
            return Ok(songs.results.clone());
        };
        check_id(id, "artist.songs.browseId")?;
        let mut body = json!({"browseId":id});
        if let Some(params) = &songs.params {
            body["params"] = params.as_str().into();
        }
        let response = self.browse_page(&body, crate::decode::Read::Tracks).await?;
        let section = &response["contents"]["twoColumnBrowseResultsRenderer"]["secondaryContents"];
        let page = match section.get("sectionListRenderer") {
            Some(list) => list,
            None => section_list(&response)?,
        };
        let (shelf, kind) = contents(page)?
            .iter()
            .find_map(|row| {
                row.get("musicPlaylistShelfRenderer")
                    .map(|s| (s, Page::PlaylistShelf))
                    .or_else(|| row.get("musicShelfRenderer").map(|s| (s, Page::Shelf)))
            })
            .ok_or(Error::Format("artist.songs"))?;
        if matches!(kind, Page::PlaylistShelf)
            && shelf.is_object()
            && shelf.get("contents").is_none()
        {
            return Ok(Vec::new());
        }
        let rows = contents(shelf)?;
        let parse = |rows: &[Value]| track_list(rows, TrackList::Regular);
        let mut tracks = parse(rows)?;
        let (kind, token) = kind.with_inline_token(shelf, rows);
        drop(response);
        self.extend(
            kind,
            &body,
            token,
            &mut tracks,
            limit.unwrap_or(usize::MAX),
            parse,
        )
        .await?;
        Ok(tracks)
    }

    /// Загружает альбомы или синглы из выбранного раздела исполнителя.
    ///
    /// Возьми `channel_id` и `params` из полей `browse_id` и `params` одного раздела. Для
    /// `order` подходит подпись из меню сортировки на языке клиента. Регистр не важен. `None`
    /// оставляет исходный порядок.
    pub async fn get_artist_albums(
        &self,
        channel_id: &str,
        params: &str,
        limit: Option<usize>,
        order: Option<&str>,
    ) -> Result<Vec<Album>> {
        check_id(channel_id, "channel ID")?;
        let body = json!({"browseId":channel_id,"params":params});
        let (mut albums, token) = {
            let response = self.post("browse", &body, None).await?;
            let section = section_list(&response)?;
            let sorted;
            let page = if let Some(order) = order.filter(|s| !s.is_empty()) {
                let options = &section["header"]["musicSideAlignedItemRenderer"]["endItems"][0]["musicSortFilterButtonRenderer"]
                    ["menu"]["musicMultiSelectMenuRenderer"]["options"];
                let order = order.to_lowercase();
                let selected = list(options)
                    .iter()
                    .map(|o| &o["musicMultiSelectMenuItemRenderer"])
                    .find(|o| {
                        title(o)["text"]
                            .as_str()
                            .is_some_and(|s| s.to_lowercase() == order)
                    })
                    .ok_or(Error::Invalid("artist album order"))?;
                let last = list(&selected["selectedCommand"]["commandExecutorCommand"]["commands"])
                    .last()
                    .ok_or(Error::Format("artist.sort.command"))?;
                let reload = &last["browseSectionListReloadEndpoint"]["continuation"];
                let token = reload["reloadContinuationData"]["continuation"]
                    .as_str()
                    .ok_or(Error::Format("artist.sort.continuation"))?;
                sorted = self.post("browse", &body, Some(token)).await?;
                &sorted["continuationContents"]["sectionListContinuation"]
            } else {
                section
            };
            let first = &page["contents"][0];
            let grid = &first["gridRenderer"];
            let rows = grid
                .get("items")
                .or_else(|| first["musicCarouselShelfRenderer"].get("contents"))
                .and_then(Value::as_array)
                .ok_or(Error::Format("artist.albums"))?;
            (artist_albums(rows)?, Page::Grid.token(grid))
        };
        self.extend(
            Page::Grid,
            &body,
            token,
            &mut albums,
            limit.unwrap_or(usize::MAX),
            artist_albums,
        )
        .await?;
        Ok(albums)
    }
}

pub(super) fn artist_albums(rows: &[Value]) -> Result<Vec<Album>> {
    rows.iter()
        .filter_map(|r| r.get(TILE))
        .map(|v| {
            let name = title(v);
            let id = tile_browse_id(v).ok_or(Error::Format("artist.album.browseId"))?;
            let runs = list(&v["subtitle"]["runs"]);
            let label = runs.first().and_then(|run| run["text"].as_str());
            let year = label.and_then(year);
            let mut album = Album {
                browse_id: Some(id.to_owned()),
                title: string(&name["text"]),
                thumbnails: images(thumbnails(v)),
                audio_playlist_id: string(menu_playlist_id(v)),
                kind: label.filter(|_| year.is_none()).map(str::to_owned),
                year: year.map(str::to_owned),
                ..Default::default()
            };
            album_runs(&mut album, runs.get(2..).unwrap_or_default(), false);
            Ok(album)
        })
        .collect()
}

impl YTMusic {
    /// Подписывает текущий аккаунт на исполнителя.
    ///
    /// Возьми `channel_id` из ответа `get_artist`. Состояние подписки можно проверить по полю
    /// `subscribed` при повторном запросе страницы.
    pub async fn subscribe_artist(&self, id: &str) -> Result<Change> {
        check_id(id, "channel ID")?;
        self.change("subscription/subscribe", &json!({"channelIds":[id]}))
            .await
            .map(Change::from)
    }

    /// Отменяет подписки на перечисленные каналы.
    ///
    /// Передай срез ID каналов. Для одного исполнителя достаточно `&[channel_id]`. Обнови
    /// `get_library_subscriptions`, чтобы проверить результат.
    pub async fn unsubscribe_artists(&self, ids: &[&str]) -> Result<Change> {
        if ids.is_empty() {
            return Err(Error::Invalid("channel IDs"));
        }
        for id in ids {
            check_id(id, "channel ID")?;
        }
        self.change("subscription/unsubscribe", &json!({"channelIds":ids}))
            .await
            .map(Change::from)
    }
}
