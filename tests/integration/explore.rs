//! Discovery and chart response tests.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// Exercise category buttons, mixed shelves, and chart variants. Check that
// selective JSON decoding preserves queue IDs and rejects incomplete data.

use super::*;

fn response(rows: Value) -> String {
    sections(rows).to_string()
}

#[tokio::test]
async fn mood_buttons_and_mixed_playlist_selection() {
    let buttons = response(
        json!([{"messageRenderer":{}},{"gridRenderer":{"header":{"gridHeaderRenderer":{"title":{"runs":[{"text":"Жанры"}]}}},
        "items":[{"musicNavigationButtonRenderer":{"buttonText":{"runs":[{"text":"А"},{"text":"Б"}]},
            "clickCommand":{"browseEndpoint":{"params":"tag"}}}}]}}]),
    );
    let (yt, server) = mock(&[&buttons, FIRST, NEXT, FIRST, NEXT]).await;
    assert_eq!(
        json!(yt.get_mood_categories().await.unwrap()),
        json!({"Жанры":[{"title":"АБ","params":"tag"}]})
    );
    assert_eq!(yt.get_moods_genres("tag").await.unwrap().len(), 4);
    let entries = yt.get_mood_playlists("tag").await.unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].playlist_id.as_deref(), Some("PL123"));
    let calls = server.await.unwrap();
    assert_eq!(calls[0].1["browseId"], "FEmusic_moods_and_genres");
    assert!(calls[2].0.contains("continuation="));
    assert!(calls[4].0.contains("continuation="));
    assert_eq!(calls[2].1["params"], "tag");
    assert_eq!(calls[2].1["browseId"], "FEmusic_moods_and_genres_category");
}

fn carousel(id: &str, items: Value) -> Value {
    json!({"musicCarouselShelfRenderer":{
        "header":{"musicCarouselShelfBasicHeaderRenderer":{"title":{"runs":[{"navigationEndpoint":{"browseEndpoint":{"browseId":id}}}]}}},
        "contents":items}})
}

#[tokio::test]
async fn explore_keeps_ranks_only_for_top_songs() {
    let mut item = track("Song");
    item["musicResponsiveListItemRenderer"]["customIndexColumn"] = json!({
        "musicCustomIndexColumnRenderer":{"text":{"runs":[{"text":"3"}]},"icon":{"iconType":"ARROW_DROP_DOWN"}}
    });
    let mut future = item.clone();
    future["musicResponsiveListItemRenderer"]["customIndexColumn"]["musicCustomIndexColumnRenderer"]
        ["icon"]["iconType"] = json!("FUTURE_TREND");
    let page = response(json!([
        carousel("VLPLtop", json!([item, future])),
        carousel("VLOLAtrending", json!([item]))
    ]));
    let (yt, server) = mock(&[&page]).await;
    let explore = yt.get_explore().await.unwrap();
    let top = explore.top_songs.unwrap();
    assert_eq!(top.playlist, "VLPLtop");
    assert_eq!(top.items[0].video_id.as_deref(), Some("v"));
    assert_eq!(top.items[0].rank.as_deref(), Some("3"));
    assert_eq!(top.items[0].trend(), Some(ChartTrend::Down));
    assert_eq!(
        top.items[1].trend(),
        Some(ChartTrend::Unknown("FUTURE_TREND".into()))
    );
    let trending = explore.trending.unwrap();
    assert_eq!(trending.playlist, "VLOLAtrending");
    assert_eq!(trending.items[0].title.as_deref(), Some("Song"));
    assert!(trending.items[0].rank.is_none() && trending.items[0].trend.is_none());
    server.await.unwrap();
}

#[tokio::test]
async fn explore_and_charts_handle_missing_sections() {
    let empty = response(json!([
        {"musicCarouselShelfRenderer":{"header":{"musicCarouselShelfBasicHeaderRenderer":{"title":{"runs":[
            {"navigationEndpoint":{"browseEndpoint":{"browseId":"unrecognized"}}}
        ]}}}}},
        carousel("FEmusic_new_releases_albums", json!([]))
    ]));
    let menu = json!({"musicShelfRenderer":{"subheaders":[{"musicSideAlignedItemRenderer":{
        "startItems":[{"musicSortFilterButtonRenderer":{"title":{"runs":[{"text":"US"}]}}}]
    }}]}});
    let list = |id: &str| {
        carousel(
            "",
            json!([{"musicTwoRowItemRenderer":{"title":{"runs":[{"text":"chart","navigationEndpoint":{"browseEndpoint":{"browseId":id}}}]}}}]),
        )
    };
    let artists = carousel(
        "",
        json!([{"musicResponsiveListItemRenderer":{
            "navigationEndpoint":{"browseEndpoint":{"browseId":"UC1"}},
            "flexColumns":[{},{"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"Подписчики: 4"},{"text":",5 млн"}]}}}],
            "customIndexColumn":{"musicCustomIndexColumnRenderer":{
                "text":{"runs":[{"text":"7"}]},"icon":{"iconType":"ARROW_DROP_UP"}
            }}
        }}]),
    );
    let us = response(json!([menu, list("VL123"), list("MPREabc"), artists]));
    let premium = response(json!([menu, list("VL1"), list("VL2"), list("VL3")]));
    let (yt, server) = mock(&[&empty, &us, &premium, "{}"]).await;
    assert!(yt.get_explore().await.unwrap().new_releases.is_empty());
    let charts = yt.get_charts("US").await.unwrap();
    assert_eq!(charts.videos[0].playlist_id.as_deref(), Some("123"));
    assert!(charts.genres.is_empty());
    assert_eq!(charts.artists[0].subscribers.as_deref(), Some("4,5 млн"));
    let charts = yt.get_charts("IN").await.unwrap();
    assert_eq!(charts.daily[0].playlist_id.as_deref(), Some("1"));
    assert_eq!(charts.weekly[0].playlist_id.as_deref(), Some("2"));
    assert_eq!(charts.languages[0].playlist_id.as_deref(), Some("3"));
    assert!(matches!(
        yt.get_charts("ZZ").await,
        Err(Error::Format("browse.sectionListRenderer"))
    ));
    let calls = server.await.unwrap();
    assert_eq!(calls[0].1["browseId"], "FEmusic_explore");
    assert_eq!(calls[1].1["formData"]["selectedValues"][0], "US");
}

#[tokio::test]
async fn queue_fallback_and_bad_data() {
    let menu = json!({"menuRenderer":{"items":[{"menuServiceItemRenderer":{"serviceEndpoint":{
        "queueAddEndpoint":{"queueTarget":{"videoId":"v"}}
    }}}]}});
    let thumbnail = json!({"musicThumbnailRenderer":{"thumbnail":{"thumbnails":[
        {"trackingParams":"discard","x":[-1,0.5,null,true]}
    ]}}});
    let header = json!({"musicCarouselShelfBasicHeaderRenderer":{"title":{"runs":[{
        "navigationEndpoint":{"browseEndpoint":{"browseId":"FEmusic_new_releases_videos"}}
    }]}}});
    let page = response(json!([{"musicCarouselShelfRenderer":{"header":header,
        "contents":[{"musicTwoRowItemRenderer":{"menu":menu,"thumbnail":thumbnail}}]
    }}]));
    let (yt, server) = mock(&[
        &page,
        "{} {}",
        r#"{"menu":{"unknown":[1}"#,
        r#"{"unknown":""#,
    ])
    .await;
    let video = &yt.get_explore().await.unwrap().new_videos[0];
    assert_eq!(video.video_id.as_deref(), Some("v"));
    assert_eq!(video.thumbnails[0].extra["x"], json!([-1, 0.5, null, true]));
    for _ in 0..3 {
        assert!(matches!(yt.get_explore().await, Err(Error::Json(_))));
    }
    server.await.unwrap();
}

fn release_grid(items: Value, next: Option<&str>) -> String {
    let mut grid = json!({"items":items});
    if let Some(token) = next {
        grid["continuations"] = json!([{"nextContinuationData":{"continuation":token}}]);
    }
    response(json!([{"gridRenderer":grid}]))
}

#[tokio::test]
async fn new_albums_use_their_own_grid_and_open_by_browse_id() {
    let empty = response(json!([]));
    let first = release_grid(
        json!([{"musicTwoRowItemRenderer":{
            "title":{"runs":[{"text":"First","navigationEndpoint":{"browseEndpoint":{"browseId":"MPRE1"}}}]},
            "subtitle":{"runs":[{"text":"Альбом"},{"text":" • "},{"text":"Artist","navigationEndpoint":{"browseEndpoint":{"browseId":"UC1"}}},{"text":" & "},{"text":"Guest"}]},
            "thumbnailRenderer":{"musicThumbnailRenderer":{"thumbnail":{"thumbnails":[{"url":"cover"}]}}}
        }}]),
        Some("albums+/="),
    );
    let more = json!({"continuationContents":{"gridContinuation":{
        "items":[{"musicTwoRowItemRenderer":{
            "title":{"runs":[{"text":"Second"}]},"navigationEndpoint":{"browseEndpoint":{"browseId":"MPRE2"}},
            "subtitle":{"runs":[{"text":"Single"},{"text":" • "},{"text":"Guest"}]}
        }},{"musicTwoRowItemRenderer":{"title":{"runs":[{"text":"Third"}]}}}],
        "continuations":[{"nextContinuationData":{"continuation":"unused"}}]
    }}}).to_string();
    let detail = json!({"contents":{"twoColumnBrowseResultsRenderer":{
        "tabs":[{"tabRenderer":{"content":{"sectionListRenderer":{"contents":[
            {"musicResponsiveHeaderRenderer":{"title":{"runs":[{"text":"First"}]}}}
        ]}}}}],
        "secondaryContents":{"sectionListRenderer":{"contents":[{"musicShelfRenderer":{"contents":[]}}]}}
    }}}).to_string();
    let (yt, server) = mock(&[&empty, &first, &more, &detail]).await;
    assert_eq!(yt.get_explore().await.unwrap(), Explore::default());
    let albums = yt.get_new_albums(Some(2)).await.unwrap();
    assert_eq!(albums.len(), 3);
    assert_eq!(
        json!(albums[0].artists[0]),
        json!({"name":"Artist","id":"UC1"})
    );
    assert_eq!(
        json!(albums[0].artists[1]),
        json!({"name":"Guest","id":null})
    );
    assert_eq!(albums[0].thumbnails[0].url.as_deref(), Some("cover"));
    assert_eq!(albums[1].browse_id.as_deref(), Some("MPRE2"));
    assert_eq!(albums[1].artists[0].name.as_deref(), Some("Guest"));
    assert_eq!(albums[2].title.as_deref(), Some("Third"));
    assert!(albums[2].browse_id.is_none());
    let album = yt
        .get_album(albums[0].browse_id.as_deref().unwrap())
        .await
        .unwrap();
    assert_eq!(album.title, albums[0].title);
    let calls = server.await.unwrap();
    assert_eq!(calls[1].1["browseId"], "FEmusic_new_releases_albums");
    assert_eq!(calls[1].1["context"]["client"]["gl"], "RU");
    assert_eq!(calls[1].1, calls[2].1);
    assert!(calls[2].0.ends_with("continuation=albums%2B%2F%3D"));
    assert_eq!(calls[3].1["browseId"], "MPRE1");
}

#[tokio::test]
async fn new_videos_exclude_podcasts_and_keep_duration_and_availability() {
    let empty = response(json!([]));
    let first = release_grid(
        json!([
            {"musicTwoRowItemRenderer":{
                "title":{"runs":[{"text":"Clip"}]},"navigationEndpoint":{"watchEndpoint":{"videoId":"v"}},
                "subtitle":{"runs":[{"text":"Artist","navigationEndpoint":{"browseEndpoint":{"browseId":"UC"}}},{"text":" • "},{"text":"123 views"}]},
                "thumbnailRenderer":{"musicThumbnailRenderer":{"thumbnail":{"thumbnails":[{"url":"cover"}]}}},
                "lengthText":{"simpleText":"3:12"}
            }},
            {"musicTwoRowItemRenderer":{"navigationEndpoint":{"browseEndpoint":{
                "browseEndpointContextSupportedConfigs":{"browseEndpointContextMusicConfig":{"pageType":"MUSIC_PAGE_TYPE_NON_MUSIC_AUDIO_TRACK_PAGE"}}
            }},"thumbnailOverlay":{"musicItemThumbnailOverlayRenderer":{"content":{"musicPlayButtonRenderer":{
                "playNavigationEndpoint":{"watchEndpoint":{"videoId":"episode"}}
            }}}}}},
            {"musicTwoRowItemRenderer":{"title":{"runs":[{"text":"No duration"}]},
                "thumbnailOverlay":{"musicItemThumbnailOverlayRenderer":{"content":{"musicPlayButtonRenderer":{
                    "playNavigationEndpoint":{"watchEndpoint":{"videoId":"overlay"}}
                }}}}
            }},
            {"musicTwoRowItemRenderer":{"title":{"runs":[{"text":"Unavailable"}]},
                "navigationEndpoint":{"watchEndpoint":{"videoId":"grey"}},
                "musicItemRendererDisplayPolicy":"MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT"
            }},
            {"musicTwoRowItemRenderer":{"title":{"runs":[{"text":"No type","navigationEndpoint":{
                "browseEndpoint":{"browseId":"MPEDepisode"}
            }}]}}},
            {"musicTwoRowItemRenderer":{"title":{"runs":[{"text":"Episode","navigationEndpoint":{
                "watchEndpoint":{"videoId":"episode","watchEndpointMusicSupportedConfigs":{
                    "watchEndpointMusicConfig":{"musicVideoType":"MUSIC_VIDEO_TYPE_PODCAST_EPISODE"}
                }}
            }}]}}},
            {"musicTwoRowItemRenderer":{"title":{"runs":[{"text":"Missing ID"}]}}}
        ]),
        Some("next"),
    );
    let queue = json!({"contents":{"singleColumnMusicWatchNextResultsRenderer":{"tabbedRenderer":{
        "watchNextTabbedResultsRenderer":{"tabs":[{"tabRenderer":{"content":{"musicQueueRenderer":{
            "content":{"playlistPanelRenderer":{"contents":[{"playlistPanelVideoRenderer":{"videoId":"v"}}]}}
        }}}}]}
    }}}}).to_string();
    let (addr, server) = serve(&[&empty, &first, &queue], "en", None).await;
    let yt = client(addr, "en", None, None);
    assert_eq!(yt.get_explore().await.unwrap(), Explore::default());
    let clips = yt.get_new_videos(Some(0)).await.unwrap();
    assert_eq!(clips.len(), 4);
    assert_eq!(clips[0].title.as_deref(), Some("Clip"));
    assert_eq!(clips[0].artists[0].id.as_deref(), Some("UC"));
    assert_eq!(clips[0].thumbnails[0].url.as_deref(), Some("cover"));
    assert_eq!(clips[0].duration.as_deref(), Some("3:12"));
    assert_eq!(clips[0].duration_seconds, Some(192));
    assert_eq!(clips[0].views.as_deref(), Some("123"));
    assert_eq!(clips[0].is_available, Some(true));
    assert_eq!(clips[1].video_id.as_deref(), Some("overlay"));
    assert!(clips[1].duration.is_none());
    assert_eq!(clips[2].is_available, Some(false));
    assert_eq!(clips[3].is_available, Some(false));

    let options = WatchOptions {
        video_id: clips[0].video_id.as_deref(),
        ..Default::default()
    };
    let queue = yt.get_watch_playlist(options).await.unwrap();
    assert_eq!(queue.tracks[0].video_id.as_deref(), Some("v"));
    let calls = server.await.unwrap();
    assert_eq!(calls[1].1["browseId"], "FEmusic_new_releases_videos");
    assert_eq!(calls[1].1["context"]["client"]["hl"], "en");
    assert_eq!(calls[2].1["videoId"], "v");
}

#[tokio::test]
async fn new_videos_follow_grid_tokens_and_distinguish_duration_from_views() {
    let first = release_grid(
        json!([{"musicTwoRowItemRenderer":{
            "navigationEndpoint":{"watchEndpoint":{"videoId":"v1"}},
            "subtitle":{"runs":[{"text":"Artist"},{"text":" • "},{"text":"1:02:03"}]}
        }}]),
        Some("next"),
    );
    let more = json!({"continuationContents":{"gridContinuation":{"items":[
        {"musicTwoRowItemRenderer":{"menu":{"menuRenderer":{"items":[{"menuServiceItemRenderer":{
            "serviceEndpoint":{"queueAddEndpoint":{"queueTarget":{"videoId":"v2"}}}
        }}]}}}}
    ]}}})
    .to_string();
    let (yt, server) = signed(&[&first, &more]).await;
    let clips = yt.get_new_videos(None).await.unwrap();
    assert_eq!(clips[0].duration_seconds, Some(3723));
    assert!(clips[0].views.is_none());
    assert_eq!(clips[1].video_id.as_deref(), Some("v2"));
    let calls = server.await.unwrap();
    assert!(calls[1].0.ends_with("continuation=next"));
    assert_eq!(calls[1].1, calls[0].1);
}

#[tokio::test]
async fn new_releases_distinguish_empty_grids_errors_and_cycles() {
    let empty = release_grid(json!([]), None);
    let bad = response(json!([{"gridRenderer":{"items":null}}]));
    let row = json!({"musicTwoRowItemRenderer":{"title":{"runs":[{"text":"A"}]}}});
    let first = release_grid(json!([row]), Some("same"));
    let same = json!({"continuationContents":{"gridContinuation":{"items":[row],
        "continuations":[{"nextContinuationData":{"continuation":"same"}}]
    }}})
    .to_string();
    let (yt, server) = mock(&[&empty, &empty, &bad, "{}", &first, &same, &first, "429"]).await;
    assert!(yt.get_new_albums(None).await.unwrap().is_empty());
    assert!(yt.get_new_videos(None).await.unwrap().is_empty());
    assert!(matches!(
        yt.get_new_albums(None).await,
        Err(Error::Format(_))
    ));
    assert!(matches!(
        yt.get_new_videos(None).await,
        Err(Error::Format(_))
    ));
    assert!(matches!(
        yt.get_new_albums(None).await,
        Err(Error::PaginationLoop)
    ));
    assert!(matches!(
        yt.get_new_videos(None).await,
        Err(Error::Http(429))
    ));
    assert_eq!(server.await.unwrap().len(), 8);
}

#[tokio::test]
async fn new_videos_continue_past_a_page_of_only_podcast_episodes() {
    let marker = |token: &str| {
        json!({"continuationItemRenderer":{"continuationEndpoint":{
            "continuationCommand":{"token":token}
        }}})
    };
    let first = release_grid(
        json!([{"musicTwoRowItemRenderer":{
        "navigationEndpoint":{"watchEndpoint":{"videoId":"clip1"}},
        "subtitle":{"runs":[{"text":"50 Cent"}]}
    }},marker("one")]),
        None,
    );
    let middle = json!({"onResponseReceivedActions":[{"appendContinuationItemsAction":{
        "continuationItems":[{"musicTwoRowItemRenderer":{"navigationEndpoint":{"watchEndpoint":{
            "videoId":"episode","watchEndpointMusicSupportedConfigs":{"watchEndpointMusicConfig":{
                "musicVideoType":"MUSIC_VIDEO_TYPE_PODCAST_EPISODE"
            }}
        }}}},marker("two")]
    }}]})
    .to_string();
    let last = json!({"onResponseReceivedActions":[{"appendContinuationItemsAction":{
        "continuationItems":[{"musicTwoRowItemRenderer":{
            "title":{"runs":[{"text":"Last","navigationEndpoint":{"watchEndpoint":{"videoId":"clip2"}}}]},
            "lengthText":{"runs":[{"text":"2:"},{"text":"07"}]}
        }}]
    }}]}).to_string();
    let (yt, server) = mock(&[&first, &middle, &last]).await;
    let clips = yt.get_new_videos(None).await.unwrap();
    assert_eq!(clips.len(), 2);
    assert!(clips[0].views.is_none());
    assert_eq!(clips[0].artists[0].name.as_deref(), Some("50 Cent"));
    assert_eq!(clips[1].video_id.as_deref(), Some("clip2"));
    assert_eq!(clips[1].duration_seconds, Some(127));
    let calls = server.await.unwrap();
    assert_eq!(calls[1].1["continuation"], "one");
    assert_eq!(calls[2].1["continuation"], "two");
}

#[tokio::test]
async fn personal_mixes_keep_service_order_and_follow_grid_continuations() {
    let first = sections(json!([{"gridRenderer":{"items":[
        {"musicTwoRowItemRenderer":{
            "title":{"runs":[{"text":"Микс "},{"text":"один"}]},
            "navigationEndpoint":{"browseEndpoint":{"browseId":"VLRD1"}},
            "thumbnailRenderer":{"musicThumbnailRenderer":{"thumbnail":{"thumbnails":[{"url":"cover"}]}}}
        }},
        {"musicTwoRowItemRenderer":{"title":{"runs":[{"text":"Unavailable"}]}}},
        {"musicTwoRowItemRenderer":{"title":{"runs":[{"text":"Two","navigationEndpoint":{"browseEndpoint":{"browseId":"VLPL2"}}}]}}}
    ],"continuations":[{"nextContinuationData":{"continuation":"page+/="}}]}}])).to_string();
    let more = json!({"continuationContents":{"gridContinuation":{"items":[
        {"musicTwoRowItemRenderer":{"title":{"simpleText":"Three"},"navigationEndpoint":{"watchPlaylistEndpoint":{"playlistId":"RD3"}}}}
    ]}}}).to_string();
    let (yt, server) = signed(&[&first, &first, &more]).await;
    let page = yt.get_personal_mixes(Some(0)).await.unwrap();
    assert_eq!(page.len(), 2);
    assert_eq!(page[0].playlist_id.as_deref(), Some("RD1"));
    assert_eq!(page[0].title.as_deref(), Some("Микс один"));
    assert_eq!(page[0].thumbnails[0].url.as_deref(), Some("cover"));
    assert_eq!(page[1].playlist_id.as_deref(), Some("PL2"));
    let mixes = yt.get_personal_mixes(None).await.unwrap();
    assert_eq!(mixes.len(), 3);
    assert_eq!(mixes[2].playlist_id.as_deref(), Some("RD3"));
    let calls = server.await.unwrap();
    assert_eq!(calls[0].1["browseId"], "FEmusic_mixed_for_you");
    assert_eq!(calls[1].1, calls[2].1);
    assert!(calls[2].0.ends_with("continuation=page%2B%2F%3D"));
}

#[tokio::test]
async fn personal_mixes_distinguish_no_recommendations_from_sign_out() {
    let empty = sections(json!([{"gridRenderer":{"items":[]}}])).to_string();
    let no_shelves = sections(json!([])).to_string();
    let mut logged_out = sections(json!([]));
    logged_out["responseContext"] = json!({"mainAppWebResponseContext":{"loggedOut":true}});
    let (yt, server) = signed(&[&empty, &no_shelves, "401", &logged_out.to_string(), "{}"]).await;
    assert!(yt.get_personal_mixes(None).await.unwrap().is_empty());
    assert!(yt.get_personal_mixes(None).await.unwrap().is_empty());
    for _ in 0..2 {
        assert!(matches!(
            yt.get_personal_mixes(None).await,
            Err(Error::SessionExpired)
        ));
    }
    assert!(matches!(
        yt.get_personal_mixes(None).await,
        Err(Error::Format(_))
    ));
    assert_eq!(server.await.unwrap().len(), 5);
}

#[tokio::test]
async fn personal_mixes_never_return_a_partial_list_after_sign_out() {
    let mix = json!({"musicTwoRowItemRenderer":{
        "title":{"simpleText":"One"},"navigationEndpoint":{"browseEndpoint":{"browseId":"VLPL1"}}
    }});
    let initial = sections(json!([{"gridRenderer":{
        "items":[mix],"continuations":[{"nextContinuationData":{"continuation":"a"}}]
    }}]))
    .to_string();
    let inline = sections(json!([{"gridRenderer":{"items":[mix,
        {"continuationItemRenderer":{"continuationEndpoint":{"continuationCommand":{"token":"b"}}}}
    ]}}]))
    .to_string();
    let expired = json!({
        "responseContext":{"mainAppWebResponseContext":{"loggedOut":true}},
        "continuationContents":{"gridContinuation":{"items":[]}},
        "onResponseReceivedActions":[{"appendContinuationItemsAction":{"continuationItems":[]}}]
    })
    .to_string();
    let (yt, server) = signed(&[&initial, &expired, &inline, &expired]).await;
    for _ in 0..2 {
        assert!(matches!(
            yt.get_personal_mixes(None).await,
            Err(Error::SessionExpired)
        ));
    }
    let requests = server.await.unwrap();
    assert!(requests[1].0.ends_with("continuation=a"));
    assert_eq!(requests[3].1["continuation"], "b");
}

#[tokio::test]
async fn explore_groups_releases_moods_and_episodes_by_destination() {
    let page = response(json!([
        {"musicDescriptionShelfRenderer":{}},
        carousel("FEmusic_new_releases_albums", json!([{"musicTwoRowItemRenderer":{
            "title":{"runs":[{"text":"Album","navigationEndpoint":{"browseEndpoint":{"browseId":"MPRE1"}}}]}
        }}])),
        carousel("FEmusic_new_releases_videos", json!([{"musicTwoRowItemRenderer":{
            "title":{"runs":[{"text":"Video"}]},"navigationEndpoint":{"watchEndpoint":{"videoId":"v1"}}
        }}])),
        carousel("FEmusic_moods_and_genres", json!([{"musicNavigationButtonRenderer":{
            "buttonText":{"runs":[{"text":"Focus"}]},"clickCommand":{"browseEndpoint":{"params":"focus"}}
        }}])),
        carousel("FEmusic_top_non_music_audio_episodes", json!([{"musicMultiRowListItemRenderer":{
            "title":{"runs":[{"text":"Episode"}]},"onTap":{"watchEndpoint":{"videoId":"e1"}},
            "secondTitle":{"runs":[{"text":"Show","navigationEndpoint":{"browseEndpoint":{"browseId":"MPSP1"}}}]}
        }}]))
    ]));
    let (yt, server) = mock(&[&page]).await;
    let result = yt.get_explore().await.unwrap();
    assert_eq!(result.new_releases[0].browse_id.as_deref(), Some("MPRE1"));
    assert_eq!(result.new_videos[0].video_id.as_deref(), Some("v1"));
    assert_eq!(result.moods_and_genres[0].params, "focus");
    assert_eq!(result.top_episodes[0].video_id.as_deref(), Some("e1"));
    assert_eq!(
        result.top_episodes[0]
            .podcast
            .as_ref()
            .unwrap()
            .id
            .as_deref(),
        Some("MPSP1")
    );
    server.await.unwrap();
}

#[tokio::test]
async fn unique_tokens_cannot_trigger_unlimited_automatic_requests() {
    let mut pages = vec![
        sections(json!([{"gridRenderer":{"items":[],
        "continuations":[{"nextContinuationData":{"continuation":"0"}}]}}]))
        .to_string(),
    ];
    for token in 1..=1000 {
        pages.push(json!({"continuationContents":{"gridContinuation":{
            "items":[{"musicTwoRowItemRenderer":{"navigationEndpoint":{"watchEndpoint":{"videoId":"v"}}}}],
            "continuations":[{"nextContinuationData":{"continuation":token.to_string()}}]
        }}}).to_string());
    }
    let (yt, server) = mock(&pages.iter().map(String::as_str).collect::<Vec<_>>()).await;
    assert!(matches!(
        yt.get_new_videos(None).await,
        Err(Error::Format("pagination.limit"))
    ));
    assert_eq!(server.await.unwrap().len(), 1001);
}

#[tokio::test]
async fn charts_use_headings_before_position_or_country() {
    let chart = |heading: &str, id: &str| {
        let mut shelf = carousel(
            "",
            json!([{"musicTwoRowItemRenderer":{
                "title":{"runs":[{"text":"chart","navigationEndpoint":{"browseEndpoint":{"browseId":id}}}]}
            }}]),
        );
        shelf["musicCarouselShelfRenderer"]["header"]["musicCarouselShelfBasicHeaderRenderer"]["title"]
            ["runs"][0]["text"] = json!(heading);
        shelf
    };
    let menu = json!({"musicShelfRenderer":{"subheaders":[{},{"musicSideAlignedItemRenderer":{
        "startItems":[{},{"musicSortFilterButtonRenderer":{"title":{"runs":[{"text":"Canada"}]}}}]
    }}]}});
    let page = response(json!([{"notice":{}},menu, chart("Weekly charts","VLW"),
        chart("По жанрам","VLG"),chart("Daily charts","VLD"),chart("By language","VLL")]));
    let localized = page
        .replace("Weekly charts", "Listas semanales")
        .replace("По жанрам", "За жанрами")
        .replace("Daily charts", "Tägliche Charts")
        .replace("By language", "Par langue");
    let (yt, server) = mock(&[&page, &localized, &page, &page]).await;
    for bad in ["USA", " us", "XX", "U1", "日本"] {
        assert!(matches!(
            yt.get_charts(bad).await,
            Err(Error::Invalid("chart country"))
        ));
    }
    let data = yt.get_charts("ca").await.unwrap();
    assert_eq!(data.weekly[0].playlist_id.as_deref(), Some("W"));
    assert_eq!(data.daily[0].playlist_id.as_deref(), Some("D"));
    assert_eq!(data.genres[0].playlist_id.as_deref(), Some("G"));
    assert_eq!(data.languages[0].playlist_id.as_deref(), Some("L"));
    assert!(data.videos.is_empty());
    let other = yt.get_charts("DE").await.unwrap();
    assert_eq!(
        (other.weekly, other.daily, other.genres, other.languages),
        (data.weekly, data.daily, data.genres, data.languages)
    );
    yt.get_charts("").await.unwrap();
    yt.get_charts("zz").await.unwrap();
    let calls = server.await.unwrap();
    assert_eq!(calls[0].1["formData"]["selectedValues"][0], "CA");
    assert!(calls[2].1.get("formData").is_none());
    assert_eq!(calls[3].1["formData"]["selectedValues"][0], "ZZ");
}

#[tokio::test]
async fn selective_decoder_reads_escaped_keys_and_skips_tracking_subtrees() {
    let page = release_grid(
        json!([{"musicTwoRowItemRenderer":{
            "title":{"runs":[{"text":"Clip"}]},
            "navigationEndpoint":{"watchEndpoint":{"videoId":"track"}},
            "trackingParams":{"videoId":"wrong"}
        }}]),
        None,
    )
    .replace("\"videoId\"", r#""video\u0049d""#)
    .replace("\"trackingParams\"", r#""tracking\u0050arams""#);
    let (yt, server) = mock(&[&page]).await;
    let clips = yt.get_new_videos(None).await.unwrap();
    assert_eq!(clips[0].video_id.as_deref(), Some("track"));
    server.await.unwrap();
}

#[tokio::test]
async fn charts_keep_complete_country_names_and_ranks() {
    let chart = |t: Value, r: Value| {
        let menu = json!({"musicShelfRenderer":{"subheaders":[{"musicSideAlignedItemRenderer":{"startItems":[{"musicSortFilterButtonRenderer":{"title":t}}]}}]}});
        let artist = carousel(
            "",
            json!([{"musicResponsiveListItemRenderer":{"navigationEndpoint":{"browseEndpoint":{"browseId":"UC1"}},"customIndexColumn":{"musicCustomIndexColumnRenderer":{"text":r}}}}]),
        );
        response(json!([menu, artist]))
    };
    let split = chart(
        json!({"runs":[{"text":"United "},{"text":"States"}]}),
        json!({"runs":[{"text":"1"},{"text":"2"}]}),
    );
    let simple = chart(json!({"simpleText":"Canada"}), json!({"simpleText":"12"}));
    let good = chart(
        json!({"runs":[{"text":"Canada"}]}),
        json!({"simpleText":"12"}),
    );
    let (yt, server) = mock(&[&split, &simple, &good]).await;
    let a = yt.get_charts("US").await.unwrap();
    assert_eq!(a.countries.selected.text.as_deref(), Some("United States"));
    assert_eq!(a.artists[0].rank.as_deref(), Some("12"));
    assert_eq!(
        yt.get_charts("CA")
            .await
            .unwrap()
            .countries
            .selected
            .text
            .as_deref(),
        Some("Canada")
    );
    let b = yt.get_charts("CA").await.unwrap();
    assert_eq!(b.countries.selected.text.as_deref(), Some("Canada"));
    assert_eq!(b.artists[0].rank.as_deref(), Some("12"));
    assert_eq!(server.await.unwrap().len(), 3);
}
