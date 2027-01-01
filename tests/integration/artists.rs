//! Artist page and release sorting tests.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// Check localized sections, fallback video IDs, and the continuation used
// to reload albums in the order selected by the caller.

use super::*;

#[tokio::test]
async fn artist_uses_shelf_links_and_keeps_localized_years_out_of_release_types() {
    let shelf = |heading: &str, link: &str, kind: &str, id: &str, label: &str| {
        json!({"musicCarouselShelfRenderer":{
            "header":{"musicCarouselShelfBasicHeaderRenderer":{"title":{"runs":[{"text":heading,
                "navigationEndpoint":{"browseEndpoint":{"browseId":link}}}]}}},
            "contents":[{"musicTwoRowItemRenderer":{
                "title":{"runs":[{"text":"Item","navigationEndpoint":{"browseEndpoint":{"browseId":id,
                    "browseEndpointContextSupportedConfigs":{"browseEndpointContextMusicConfig":{"pageType":kind}}
                }}}]},"subtitle":{"runs":[{"text":label}]}
            }}]
        }})
    };
    let mut page = sections(json!([
        shelf(
            "नई सूची",
            "MPAD1",
            "MUSIC_PAGE_TYPE_ALBUM",
            "MPRE1",
            "2025年"
        ),
        shelf(
            "Singly a\u{a0}EP",
            "MPAD2",
            "MUSIC_PAGE_TYPE_ALBUM",
            "MPRE2",
            "Singl"
        ),
        shelf("Benzer sanatçılar", "", "MUSIC_PAGE_TYPE_ARTIST", "UC2", ""),
        shelf("Featured on", "", "MUSIC_PAGE_TYPE_PLAYLIST", "VLother", ""),
        shelf(
            "Playlists by Artist",
            "UC1",
            "MUSIC_PAGE_TYPE_PLAYLIST",
            "VLown",
            ""
        )
    ]));
    page["header"] = json!({"musicImmersiveHeaderRenderer":{"title":{"runs":[{"text":"Artist"}]}}});
    let (yt, server) = mock(&[&page.to_string()]).await;
    let page = yt.get_artist("UC1").await.unwrap();
    assert_eq!(page.albums.results[0].year.as_deref(), Some("2025"));
    assert!(page.albums.results[0].kind().is_none());
    assert_eq!(page.singles.results[0].kind(), Some(AlbumKind::Single));
    assert_eq!(page.related.results[0].browse_id.as_deref(), Some("UC2"));
    assert_eq!(
        page.playlists.results[0].playlist_id.as_deref(),
        Some("own")
    );
    server.await.unwrap();
}

#[tokio::test]
async fn monthly_listeners_keep_the_full_display_text() {
    let page = |count: Value| {
        let mut page = sections(json!([]));
        page["header"] = json!({"musicImmersiveHeaderRenderer":{
            "title":{"runs":[{"text":"Artist"}]}, "monthlyListenerCount":count,"subscriptionButton":{"subscribeButtonRenderer":{"subscriberCountText":{"runs":[{"text":"10"},{"text":"K"}]}}}
        }});
        page.to_string()
    };
    let (yt, server) = mock(&[
        &page(json!({"runs":[{"text":"1.2M monthly audience"}]})),
        &page(json!({"runs":[{"text":"1,2 млн "},{"text":"слушателей в месяц"}]})),
        &page(json!({"simpleText":"月間リスナー 123 人"})),
    ])
    .await;
    for label in [
        "1.2M monthly audience",
        "1,2 млн слушателей в месяц",
        "月間リスナー 123 人",
    ] {
        let artist = yt.get_artist("UC1").await.unwrap();
        assert_eq!(artist.monthly_listeners.as_deref(), Some(label));
        assert_eq!(artist.subscribers.as_deref(), Some("10K"));
    }
    server.await.unwrap();
}

#[tokio::test]
async fn localized_artist_shelves_keep_menu_video_ids() {
    let shelf = |name: &str, tile: Value| {
        json!({"musicCarouselShelfRenderer":{
            "header":{"musicCarouselShelfBasicHeaderRenderer":{"title":{"runs":[{"text":name}]}}},
            "contents":[{"musicTwoRowItemRenderer":tile}]
        }})
    };
    let video = json!({"menu":{"menuRenderer":{"items":[{"menuServiceItemRenderer":{
        "serviceEndpoint":{"queueAddEndpoint":{"queueTarget":{"videoId":"fallback"}}}
    }}]}}});
    let playlist = json!({"title":{"runs":[{"text":"P","navigationEndpoint":{"browseEndpoint":{"browseId":"VLPL"}}}]}});
    let rows = [
        shelf("Видео", video),
        shelf(
            "Похожие исполнители",
            json!({"title":{"runs":[{"text":"B"}]}}),
        ),
        shelf("Плейлисты исполнителя A", playlist),
    ];
    let page = json!({"header":{"musicImmersiveHeaderRenderer":{"title":{"runs":[{"text":"A"}]}}},
        "contents":{"singleColumnBrowseResultsRenderer":{"tabs":[{"tabRenderer":{"content":{
            "sectionListRenderer":{"contents":rows}}}}]}}})
    .to_string();
    let (yt, server) = mock(&[&page]).await;
    let artist = yt.get_artist("UC1").await.unwrap();
    assert_eq!(
        artist.videos.results[0].video_id.as_deref(),
        Some("fallback")
    );
    assert_eq!(artist.related.results[0].name.as_deref(), Some("B"));
    assert_eq!(
        artist.playlists.results[0].playlist_id.as_deref(),
        Some("PL")
    );
    server.await.unwrap();
}

#[tokio::test]
async fn artist_summary_and_sorted_grid() {
    let item = json!({"musicTwoRowItemRenderer":{"title":{"runs":[{"text":"A","navigationEndpoint":{"browseEndpoint":{"browseId":"MPRE1"}}}]}}});
    let option = json!({"musicMultiSelectMenuItemRenderer":{"title":{"runs":[{"text":"Recency"}]},
        "selectedCommand":{"commandExecutorCommand":{"commands":[{"browseSectionListReloadEndpoint":{
            "continuation":{"reloadContinuationData":{"continuation":"sorted"}}}}]}}}});
    let header = json!({"musicSideAlignedItemRenderer":{"endItems":[{"musicSortFilterButtonRenderer":{
        "menu":{"musicMultiSelectMenuRenderer":{"options":[option]}}}}]}});
    let first =
        json!({"header":{"musicImmersiveHeaderRenderer":{"title":{"runs":[{"text":"Name"}]}}},
        "contents":{"singleColumnBrowseResultsRenderer":{"tabs":[{"tabRenderer":{"content":{
            "sectionListRenderer":{"header":header,"contents":[]}}}}]}}})
        .to_string();
    let sorted =
        json!({"continuationContents":{"sectionListContinuation":{"contents":[{"gridRenderer":{
            "items":[item],"continuations":[{"nextContinuationData":{"continuation":"more"}}]
        }}]}}})
        .to_string();
    let more = json!({"continuationContents":{"gridContinuation":{"items":[item]}}}).to_string();
    let (yt, server) = mock(&[&first, &first, &first, &sorted, &more]).await;
    assert_eq!(yt.get_artist("MPLAUC1").await.unwrap().name, "Name");
    assert!(matches!(
        yt.get_artist_albums("UC1", "p", Some(10), Some("bad"))
            .await,
        Err(Error::Invalid("artist album order"))
    ));
    let albums = yt
        .get_artist_albums("UC1", "p", None, Some("recency"))
        .await
        .unwrap();
    assert_eq!(albums.len(), 2);
    let calls = server.await.unwrap();
    assert_eq!(calls[0].1["browseId"], "UC1");
    assert!(calls[3].0.ends_with("continuation=sorted"));
    assert!(calls[4].0.ends_with("continuation=more"));
}

fn artist_page(rows: Value) -> String {
    let mut page = sections(rows);
    page["header"] = json!({"musicImmersiveHeaderRenderer":{"title":{"runs":[{"text":"Artist"}]}}});
    page.to_string()
}

#[tokio::test]
async fn artist_songs_use_the_loaded_page_and_keep_the_last_page_whole() {
    let summary = artist_page(json!([{"musicShelfRenderer":{
        "title":{"runs":[{"text":"Популярные треки","navigationEndpoint":{
            "browseEndpoint":{"browseId":"VLsongs","params":"p+/="}
        }}]},"contents":[track("preview")]
    }}]));
    let first = sections(json!([{"musicPlaylistShelfRenderer":{
        "contents":[track("A")],"continuations":[{"nextContinuationData":{"continuation":"next+/="}}]
    }}])).to_string();
    let more = json!({"continuationContents":{"musicPlaylistShelfContinuation":{
        "contents":[track("B"),track("C")],
        "continuations":[{"nextContinuationData":{"continuation":"unused"}}]
    }}})
    .to_string();
    let (yt, server) = mock(&[&summary, &first, &more]).await;
    let artist = yt.get_artist("UC1").await.unwrap();
    assert_eq!(artist.songs.params.as_deref(), Some("p+/="));
    let songs = yt.get_artist_songs(&artist, Some(2)).await.unwrap();
    assert_eq!(songs.len(), 3);
    assert_eq!(songs[0].title.as_deref(), Some("A"));
    assert_eq!(songs[2].title.as_deref(), Some("C"));
    assert_eq!(songs[0].video_id.as_deref(), Some("v"));
    let calls = server.await.unwrap();
    assert_eq!(calls[1].1["browseId"], "VLsongs");
    assert_eq!(calls[1].1["params"], "p+/=");
    assert_eq!(calls[1].1, calls[2].1);
    assert!(calls[2].0.ends_with("continuation=next%2B%2F%3D"));
}

#[tokio::test]
async fn artist_songs_keep_the_preview_when_no_link_is_available() {
    let preview = artist_page(json!([{"musicShelfRenderer":{"contents":[track("only")]}}]));
    let empty = artist_page(json!([]));
    let (yt, server) = mock(&[&preview, &empty]).await;
    let artist = yt.get_artist("UC1").await.unwrap();
    let songs = yt.get_artist_songs(&artist, None).await.unwrap();
    assert_eq!(songs[0].title.as_deref(), Some("only"));
    let other = yt.get_artist("UC2").await.unwrap();
    assert!(yt.get_artist_songs(&other, None).await.unwrap().is_empty());
    let invalid = ArtistPage {
        songs: Shelf {
            browse_id: Some(" ".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(matches!(
        yt.get_artist_songs(&invalid, None).await,
        Err(Error::Invalid(_))
    ));
    for invalid in [
        json!({"songs":{"browseId":42}}),
        json!({"songs":{"browseId":"expanded","params":false}}),
        json!({"songs":{"browseId":null,"results":false}}),
    ] {
        assert!(serde_json::from_value::<ArtistPage>(invalid).is_err());
    }
    assert_eq!(server.await.unwrap().len(), 2);
}

#[tokio::test]
async fn artist_songs_support_bottom_links_and_playlist_continuations() {
    let summary = artist_page(json!([{"musicShelfRenderer":{
        "title":{"runs":[{"text":"Top songs"}]},
        "bottomEndpoint":{"browseEndpoint":{"browseId":"VLexpanded"}},"contents":[]
    }}]));
    let first = json!({"contents":{"twoColumnBrowseResultsRenderer":{"secondaryContents":{"sectionListRenderer":{
        "contents":[{"musicPlaylistShelfRenderer":{"contents":[track("first"),
            {"continuationItemRenderer":{"continuationEndpoint":{"continuationCommand":{"token":"more"}}}}
        ]}}]
    }}}}}).to_string();
    let more = json!({"onResponseReceivedActions":[{"appendContinuationItemsAction":{
        "continuationItems":[track("second")]
    }}]})
    .to_string();
    let (addr, server) = serve(&[&summary, &first, &more], "en", None).await;
    let yt = client(addr, "en", None, None);
    let artist = yt.get_artist("UC3").await.unwrap();
    let songs = yt.get_artist_songs(&artist, None).await.unwrap();
    assert_eq!(songs.len(), 2);
    assert_eq!(songs[1].title.as_deref(), Some("second"));
    let calls = server.await.unwrap();
    assert_eq!(calls[1].1["browseId"], "VLexpanded");
    assert!(calls[1].1.get("params").is_none());
    assert_eq!(calls[2].1["continuation"], "more");
    assert!(calls[2].1.get("browseId").is_none());
}

#[tokio::test]
async fn artist_songs_stop_on_cycles_and_propagate_read_errors() {
    let artist = ArtistPage {
        songs: Shelf {
            browse_id: Some("expanded".into()),
            results: vec![Track {
                title: Some("preview".into()),
                ..Default::default()
            }],
            ..Default::default()
        },
        ..Default::default()
    };
    let shelf = json!({"contents":[track("A")],"continuations":[{"nextContinuationData":{"continuation":"cycle"}}]});
    let first = sections(json!([{"musicShelfRenderer":shelf}])).to_string();
    let more = json!({"continuationContents":{"musicShelfContinuation":shelf}}).to_string();
    let (yt, server) = mock(&[&first, &first, &more, &first, "429", "{}"]).await;
    assert_eq!(
        yt.get_artist_songs(&artist, Some(0)).await.unwrap().len(),
        1
    );
    assert!(matches!(
        yt.get_artist_songs(&artist, None).await,
        Err(Error::PaginationLoop)
    ));
    assert!(matches!(
        yt.get_artist_songs(&artist, None).await,
        Err(Error::Http(429))
    ));
    assert!(matches!(
        yt.get_artist_songs(&artist, None).await,
        Err(Error::Format(_))
    ));
    assert_eq!(server.await.unwrap().len(), 6);
}

#[tokio::test]
async fn artist_songs_keep_matching_link_params_and_accept_an_empty_playlist() {
    let summary = artist_page(json!([{"musicShelfRenderer":{
        "title":{"runs":[{"text":"Titres","navigationEndpoint":{"browseEndpoint":{"browseId":"VLsongs"}}}]},
        "bottomEndpoint":{"browseEndpoint":{"browseId":"VLsongs","params":"all"}},"contents":[]
    }}]));
    let empty = sections(json!([{"musicPlaylistShelfRenderer":{"targetId":"songs"}}])).to_string();
    let mut item = track("from playlist");
    item["musicResponsiveListItemRenderer"]["playlistItemData"] = json!({"videoId":"entry"});
    let filled = sections(json!([{"musicPlaylistShelfRenderer":{"contents":[item]}}])).to_string();
    let (yt, server) = mock(&[&summary, &empty, &filled]).await;
    let artist = yt.get_artist("UC1").await.unwrap();
    assert!(yt.get_artist_songs(&artist, None).await.unwrap().is_empty());
    let songs = yt.get_artist_songs(&artist, None).await.unwrap();
    assert_eq!(songs[0].video_id.as_deref(), Some("entry"));
    let calls = server.await.unwrap();
    assert_eq!(calls[1].1["params"], "all");
}

#[tokio::test]
async fn localized_channel_sections_accept_space_variants_and_korean_titles() {
    for (lang, heading, key) in [
        ("de", "Singles & EPs", "singles"),
        ("de", "Singles\u{a0}& EPs", "singles"),
        ("ko", "재생목록", "playlists"),
        ("ko", "팬들이 좋아할 만한 아티스트", "related"),
    ] {
        let mut page = sections(json!([{"musicCarouselShelfRenderer":{
            "header":{"musicCarouselShelfBasicHeaderRenderer":{"title":{"runs":[{"text":heading}]}}},
            "contents":[{"musicTwoRowItemRenderer":{"title":{"runs":[{"text":"Title"}]},
                "navigationEndpoint":{"browseEndpoint":{"browseId":"VLtest"}}}}]
        }}]));
        page["header"] =
            json!({"musicImmersiveHeaderRenderer":{"title":{"runs":[{"text":"Artist"}]}}});
        let page = page.to_string();
        let (addr, server) = serve(&[&page], lang, None).await;
        let artist = client(addr, lang, None, None)
            .get_artist("UC1")
            .await
            .unwrap();
        assert_eq!(
            match key {
                "singles" => artist.singles.results.len(),
                "playlists" => artist.playlists.results.len(),
                _ => artist.related.results.len(),
            },
            1,
            "{heading}"
        );
        server.await.unwrap();
    }
}

#[tokio::test]
async fn artist_albums_follow_carousels_and_inline_grids() {
    let album = |id| json!({"musicTwoRowItemRenderer":{"navigationEndpoint":{"browseEndpoint":{"browseId":id}}}});
    let carousel = sections(json!([{"musicCarouselShelfRenderer":{
        "contents":[album("MPRE1")],"continuations":[{"nextContinuationData":{"continuation":"A"}}]
    }}]))
    .to_string();
    let second = json!({"continuationContents":{"musicCarouselShelfContinuation":{
        "contents":[album("MPRE2"),more_rows("B")]
    }}})
    .to_string();
    let grid =
        sections(json!([{"gridRenderer":{"items":[album("MPRE1"),more_rows("B")]}}])).to_string();
    let last = appended(json!([album("MPRE3")]));
    let (yt, server) = mock(&[&carousel, &second, &last, &grid, &last, &carousel]).await;
    for (limit, expected) in [
        (None, vec!["MPRE1", "MPRE2", "MPRE3"]),
        (None, vec!["MPRE1", "MPRE3"]),
        (Some(1), vec!["MPRE1"]),
    ] {
        let albums = yt.get_artist_albums("UC1", "p", limit, None).await.unwrap();
        assert_eq!(
            albums
                .iter()
                .filter_map(|a| a.browse_id.as_deref())
                .collect::<Vec<_>>(),
            expected
        );
    }
    let calls = server.await.unwrap();
    assert!(calls[1].0.ends_with("continuation=A"));
    assert_eq!(calls[2].1["continuation"], "B");
    assert_eq!(calls[4].1["continuation"], "B");
}
