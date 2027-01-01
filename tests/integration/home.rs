//! Home feed pagination tests.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// Compare full sections across pages and check request counts, encoded
// continuations, pagination loops, and distinct error responses.

use super::*;

#[tokio::test]
async fn home_keeps_whole_pages_and_encodes_the_continuation() {
    let (yt, server) = mock(&[FIRST, FIRST, NEXT]).await;
    assert_eq!(yt.get_home(1).await.unwrap().len(), 2);
    let all = yt.get_home(3).await.unwrap();
    assert_eq!(
        all.iter().map(|s| s.title.as_deref()).collect::<Vec<_>>(),
        [
            Some("Для тебя"),
            Some("По настроению"),
            Some("Новинки"),
            Some("Примечание")
        ]
    );
    let SectionContents::Items(items) = &all[1].contents else {
        panic!()
    };
    let [Card::Playlist(playlist)] = items.as_slice() else {
        panic!()
    };
    assert_eq!(playlist.playlist_id.as_deref(), Some("PL123"));
    assert_eq!(playlist.owned, Some(false));
    assert_eq!(playlist.track_count, Some(10));
    assert_eq!(playlist.authors[0].name.as_deref(), Some("Автор"));
    assert_eq!(playlist.description.as_deref(), Some("Автор • 10 songs"));
    let SectionContents::Items(items) = &all[0].contents else {
        panic!()
    };
    let mut first = items.iter();
    assert_eq!(first.len(), 3);
    let Card::Album(album) = first.next().unwrap() else {
        panic!()
    };
    assert_eq!(
        (album.browse_id.as_deref(), album.year.as_deref()),
        (Some("MPREa"), Some("2026"))
    );
    let Card::Unknown(raw) = first.next().unwrap() else {
        panic!()
    };
    assert_eq!(raw["title"]["runs"][0]["text"], "Недоступно");
    let Card::Artist(artist) = first.next().unwrap() else {
        panic!()
    };
    assert_eq!(artist.browse_id.as_deref(), Some("UC123"));
    let SectionContents::Items(items) = &all[2].contents else {
        panic!()
    };
    let track = items[0].track().unwrap();
    assert_eq!(
        (track.video_id.as_deref(), track.duration_seconds),
        (Some("test"), Some(123))
    );
    assert_eq!(track.is_available, None);
    assert!(matches!(all[3].contents, SectionContents::Text(_)));
    let requests = server.await.unwrap();
    assert_eq!(requests[0].0, "/youtubei/v1/browse?alt=json");
    assert_eq!(requests[0].1["browseId"], "FEmusic_home");
    assert_eq!(requests[1].1, requests[2].1);
    assert!(
        requests[2]
            .0
            .ends_with("&ctoken=next%2Bpage%2F%3D&continuation=next%2Bpage%2F%3D")
    );
}

#[tokio::test]
async fn stops_on_an_empty_page_or_a_cycle() {
    let page = |rows: Value| {
        json!({"continuationContents":{"sectionListContinuation":{
        "contents":rows,"continuations":[{"nextContinuationData":{"continuation":"next+page/="}}]
    }}}).to_string()
    };
    let empty = page(json!([]));
    let cycle = page(json!([{"musicCarouselShelfRenderer":{"contents":[]}}]));
    let (yt, server) = mock(&[FIRST, &empty, FIRST, &cycle, FIRST, "{}"]).await;
    assert!(matches!(yt.get_home(20).await, Err(Error::PaginationLoop)));
    assert!(matches!(yt.get_home(20).await, Err(Error::PaginationLoop)));
    assert!(matches!(yt.get_home(20).await, Err(Error::Format(_))));
    server.await.unwrap();
}

#[tokio::test]
async fn separates_errors_from_empty_content() {
    let empty = sections(json!([])).to_string();
    let (yt, server) = mock(&["429", "{", "{}", &empty]).await;
    assert!(matches!(yt.get_home(1).await, Err(Error::Http(429))));
    assert!(matches!(yt.get_home(1).await, Err(Error::Json(_))));
    assert!(matches!(yt.get_home(1).await, Err(Error::Format(_))));
    assert!(yt.get_home(1).await.unwrap().is_empty());
    server.await.unwrap();
}

#[tokio::test]
async fn home_pages_load_on_demand_and_retry_the_same_continuation() {
    let (yt, server) = mock(&[FIRST, FIRST, "429", NEXT]).await;
    let first = yt.get_home_page().await.unwrap();
    assert_eq!(first.items.len(), 2);
    assert!(first.home_filters().is_empty());
    assert!(first.has_next());
    drop(first);

    let mut feed = yt.get_home_page().await.unwrap();
    let before = json!(feed.items);
    assert!(matches!(feed.next_page().await, Err(Error::Http(429))));
    assert_eq!(json!(feed.items), before);
    assert!(feed.next_page().await.unwrap());
    let expected = feed.items.clone();
    assert_eq!(expected.len(), 2);
    assert_eq!(expected[0].title.as_deref(), Some("Новинки"));
    assert!(matches!(&expected[1].contents, SectionContents::Text(t) if t == "Тестовая строка"));
    assert!(!feed.has_next());
    assert!(!feed.next_page().await.unwrap());
    assert_eq!(feed.items, expected);
    let calls = server.await.unwrap();
    assert_eq!(calls[0], calls[1]);
    assert_eq!(calls[2], calls[3]);
    assert!(calls[2].0.ends_with("continuation=next%2Bpage%2F%3D"));
}

#[tokio::test]
async fn manual_pages_follow_empty_results_and_reject_longer_cycles() {
    let page = |token: &str, rows: Value| {
        json!({"continuationContents":{"sectionListContinuation":{
            "contents":rows,"continuations":[{"nextContinuationData":{"continuation":token}}]
        }}})
        .to_string()
    };
    let empty = page("unused", json!([]));
    let rows = json!([{"musicCarouselShelfRenderer":{"contents":[]}}]);
    let second = page("second", rows.clone());
    let cycle = page("next+page/=", rows);
    let last = r#"{"continuationContents":{"sectionListContinuation":{"contents":[]}}}"#;
    let (yt, server) = mock(&[FIRST, &empty, last, FIRST, &second, &cycle]).await;
    let mut feed = yt.get_home_page().await.unwrap();
    assert!(!feed.next_page().await.unwrap());
    assert!(!feed.has_next());
    let mut feed = yt.get_home_page().await.unwrap();
    assert!(feed.next_page().await.unwrap());
    assert!(feed.next_page().await.unwrap());
    assert!(matches!(feed.next_page().await, Err(Error::PaginationLoop)));
    assert_eq!(server.await.unwrap().len(), 6);
}

fn home_with_filters(heading: &str, chips: Value, token: &str) -> Value {
    let mut home = sections(json!([{"musicDescriptionShelfRenderer":{
        "header":{"runs":[{"text":heading}]},"description":{"runs":[{"text":"Description"}]}
    }}]));
    let page = &mut home["contents"]["singleColumnBrowseResultsRenderer"]["tabs"][0]["tabRenderer"]
        ["content"]["sectionListRenderer"];
    page["header"] = json!({"chipCloudRenderer":{"chips":chips}});
    page["continuations"] = json!([{"nextContinuationData":{"continuation":token}}]);
    home
}

#[tokio::test]
async fn home_filters_share_the_first_request_and_replace_the_whole_feed() {
    let home = home_with_filters(
        "Главная",
        json!([
            {"chipCloudChipRenderer":{"text":{"runs":[{"text":"В "},{"text":"дорогу"}]},
                "navigationEndpoint":{"browseEndpoint":{"params":"drive+/="}}}},
            {"chipCloudChipRenderer":{"text":{"simpleText":"Отдых"},
                "navigationEndpoint":{"browseEndpoint":{"browseId":"FErest"}}}}
        ]),
        "original",
    )
    .to_string();
    let drive = home_with_filters(
        "Дорога",
        json!([
            {"chipCloudChipRenderer":{"text":{"simpleText":"В дорогу"},"isSelected":true}},
            {"chipCloudChipRenderer":{"text":{"simpleText":"Отдых"},
                "navigationEndpoint":{"browseEndpoint":{"browseId":"FErest"}}}}
        ]),
        "filtered",
    )
    .to_string();
    let rest = home_with_filters("Отдых", json!([]), "rest").to_string();
    let (yt, server) = mock(&[&home, &drive, NEXT, &rest, &home, NEXT]).await;
    let mut feed = yt.get_home_page().await.unwrap();
    let filters = feed.home_filters();
    assert_eq!(
        json!(filters),
        json!([
            {"title":"В дорогу", "selected":false},
            {"title":"Отдых", "selected":false}
        ])
    );
    feed.apply_home_filter(Some(0)).await.unwrap();
    assert_eq!(feed.items[0].title.as_deref(), Some("Дорога"));
    assert!(feed.home_filters()[0].selected);
    feed.apply_home_filter(Some(0)).await.unwrap();
    assert!(feed.next_page().await.unwrap());
    assert!(!feed.has_next());
    assert!(feed.home_filters()[0].selected);
    feed.apply_home_filter(Some(1)).await.unwrap();
    assert_eq!(feed.items[0].title.as_deref(), Some("Отдых"));
    assert!(feed.home_filters().is_empty());
    feed.apply_home_filter(None).await.unwrap();
    assert_eq!(feed.items[0].title.as_deref(), Some("Главная"));
    assert!(feed.next_page().await.unwrap());
    let calls = server.await.unwrap();
    assert_eq!(calls[0], calls[4]);
    assert_eq!(calls[1].1["browseId"], "FEmusic_home");
    assert_eq!(calls[1].1["params"], "drive+/=");
    assert_eq!(calls[1].1, calls[2].1);
    assert!(calls[2].0.ends_with("continuation=filtered"));
    assert_eq!(calls[3].1["browseId"], "FErest");
    assert!(calls[3].1.get("params").is_none());
    assert!(calls[4].1.get("params").is_none());
    assert!(calls[5].0.ends_with("continuation=original"));
}

#[tokio::test]
async fn signed_home_uses_selected_tab_and_keeps_page_on_filter_error() {
    let mut home = home_with_filters(
        "For you",
        json!([
            {"chipCloudChipRenderer":{"text":{"simpleText":"Missing action"}}},
            {"chipCloudChipRenderer":{"text":{"simpleText":"  "},"isSelected":true}},
            {"chipCloudChipRenderer":{"text":{"runs":[{"text":"Focus"}]},
                "navigationEndpoint":{"browseEndpoint":{"browseId":"FEfocus","params":"focus"}}}}
        ]),
        "previous",
    );
    let tabs = home["contents"]["singleColumnBrowseResultsRenderer"]["tabs"]
        .as_array_mut()
        .unwrap();
    tabs[0]["tabRenderer"]["selected"] = true.into();
    tabs.insert(
        0,
        json!({"tabRenderer":{"content":{"sectionListRenderer":{"contents":[]}}}}),
    );
    let data = home.to_string();
    let (addr, server) = serve(&[&data, "429", NEXT], "en", Some("SAPISIDHASH")).await;
    let yt = client(addr, "en", Some(browser()), None);
    let mut feed = yt.get_home_page().await.unwrap();
    assert_eq!(feed.home_filters().len(), 1);
    assert_eq!(feed.home_filters()[0].title, "Focus");
    assert!(matches!(
        feed.apply_home_filter(Some(1)).await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        feed.apply_home_filter(Some(0)).await,
        Err(Error::Http(429))
    ));
    assert_eq!(feed.items[0].title.as_deref(), Some("For you"));
    assert!(!feed.home_filters()[0].selected);
    assert!(feed.next_page().await.unwrap());
    let calls = server.await.unwrap();
    assert_eq!(calls[1].1["browseId"], "FEfocus");
    assert_eq!(calls[1].1["params"], "focus");
    assert_eq!(calls[0].1, calls[2].1);
    assert!(calls[2].0.ends_with("continuation=previous"));
}

#[tokio::test]
async fn reliability_home_checks_grid_and_carousel_contents_and_allows_empty_sections() {
    let make = |row: Value| sections(json!([row])).to_string();
    let bad_grid = make(json!({"gridRenderer":{"items":false}}));
    let no_rows = make(json!({"musicCarouselShelfRenderer":{"header":{}}}));
    let empty = make(json!({"gridRenderer":{"items":[]}}));
    let (yt, server) = mock(&[&bad_grid, &no_rows, &empty]).await;
    for _ in 0..2 {
        assert!(matches!(yt.get_home(1).await, Err(Error::Format(_))));
    }
    assert_eq!(yt.get_home(1).await.unwrap().len(), 1);
    assert_eq!(server.await.unwrap().len(), 3);
}

#[tokio::test]
async fn home_rows_keep_song_metadata_and_distinguish_videos_from_episodes() {
    let media = |kind: &str| {
        let mut row = track("Title");
        row["musicResponsiveListItemRenderer"]["overlay"] = json!({
            "musicItemThumbnailOverlayRenderer":{"content":{"musicPlayButtonRenderer":{
                "playNavigationEndpoint":{"watchEndpoint":{
                    "videoId":"preview","playlistId":"PL",
                    "watchEndpointMusicSupportedConfigs":{"watchEndpointMusicConfig":{"musicVideoType":kind}}
                }}
            }}}
        });
        row
    };
    let column =
        |run: Value| json!({"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[run]}}});
    let mut song = media("MUSIC_VIDEO_TYPE_ATV");
    let cols = song["musicResponsiveListItemRenderer"]["flexColumns"]
        .as_array_mut()
        .unwrap();
    cols.push(column(
        json!({"text":"Artist","navigationEndpoint":{"browseEndpoint":{"browseId":"UC1"}}}),
    ));
    cols.push(column(
        json!({"text":"Album","navigationEndpoint":{"browseEndpoint":{"browseId":"MPRE1"}}}),
    ));
    let mut episode = media("MUSIC_VIDEO_TYPE_PODCAST_EPISODE");
    let row = &mut episode["musicResponsiveListItemRenderer"];
    row["playlistItemData"] = json!({"videoId":"episode"});
    row["flexColumns"] = json!([
        column(
            json!({"text":"Episode","navigationEndpoint":{"browseEndpoint":{"browseId":"MPE1"}}})
        ),
        column(json!({"text":"Show"})),
        column(json!({"text":"2026-01-01"}))
    ]);
    let shelf = |items: Value| {
        sections(json!([{"musicCarouselShelfRenderer":{"contents":items}}])).to_string()
    };
    let page = shelf(json!([
        song,
        media("MUSIC_VIDEO_TYPE_OMV"),
        episode,
        track("No type"),
        media("NEW_TYPE")
    ]));
    let broken = shelf(json!([{"musicResponsiveListItemRenderer":{"flexColumns":[]}}]));
    let (yt, server) = mock(&[&page, &broken]).await;
    let feed = yt.get_home(1).await.unwrap();
    let SectionContents::Items(items) = &feed[0].contents else {
        panic!()
    };
    let [
        Card::Song(song),
        Card::Video(_),
        Card::Episode(episode),
        Card::Track(_),
        Card::Unknown(_),
    ] = items.as_slice()
    else {
        panic!()
    };
    assert_eq!(song.video_id.as_deref(), Some("v"));
    assert_eq!(song.playlist_id.as_deref(), Some("PL"));
    assert_eq!(song.artists[0].id.as_deref(), Some("UC1"));
    assert_eq!(song.album.as_ref().unwrap().id.as_deref(), Some("MPRE1"));
    assert_eq!(episode.video_id.as_deref(), Some("episode"));
    assert_eq!(episode.browse_id.as_deref(), Some("MPE1"));
    assert_eq!(
        episode.podcast.as_ref().unwrap().name.as_deref(),
        Some("Show")
    );
    assert_eq!(episode.date.as_deref(), Some("2026-01-01"));
    assert!(items[2].track().is_none());
    assert!(matches!(
        yt.get_home(1).await,
        Err(Error::Format("track.title"))
    ));
    server.await.unwrap();
}

#[tokio::test]
async fn spoken_audio_duration_ignores_dates_counts_and_linked_names() {
    let tile = |label: &str| {
        json!({"musicTwoRowItemRenderer":{
            "title":{"runs":[{"text":"Talk"}]},
            "navigationEndpoint":{"browseEndpoint":{"browseId":"MPT1",
                "browseEndpointContextSupportedConfigs":{"browseEndpointContextMusicConfig":{
                    "pageType":"MUSIC_PAGE_TYPE_NON_MUSIC_AUDIO_TRACK_PAGE"
                }}}},
            "subtitle":{"runs":[{"text":"10 sec","navigationEndpoint":{"browseEndpoint":{"browseId":"UC1"}}},
                {"text":"2026"},{"text":label}]}
        }})
    };
    let mut explicit = tile("10 sec");
    explicit["musicTwoRowItemRenderer"]["lengthText"] = json!({"simpleText":"1:02"});
    let page = sections(json!([{"gridRenderer":{"items":[
        tile("30 СЕК."),tile("12秒"),tile("15초"),tile("2:05"),tile("42 views"),explicit
    ]}}]))
    .to_string();
    let (yt, server) = mock(&[&page]).await;
    let feed = yt.get_home(1).await.unwrap();
    let SectionContents::Items(items) = &feed[0].contents else {
        panic!()
    };
    let durations: Vec<_> = items
        .iter()
        .map(|item| {
            let track = item.track().unwrap();
            (track.duration.as_deref(), track.duration_seconds)
        })
        .collect();
    assert_eq!(
        durations,
        [
            (Some("30 СЕК."), Some(30)),
            (Some("12秒"), Some(12)),
            (Some("15초"), Some(15)),
            (Some("2:05"), Some(125)),
            (None, None),
            (Some("1:02"), Some(62))
        ]
    );
    server.await.unwrap();
}

#[tokio::test]
async fn home_grid_distinguishes_browse_links_play_links_and_spoken_audio() {
    let tile = |name: &str, kind: &str, id: &str| {
        json!({"musicTwoRowItemRenderer":{
            "title":{"runs":[{"text":name}]},
            "navigationEndpoint":{"browseEndpoint":{"browseId":id,
                "browseEndpointContextSupportedConfigs":{"browseEndpointContextMusicConfig":{"pageType":kind}}
            }}
        }})
    };
    let show = tile("Show", "MUSIC_PAGE_TYPE_PODCAST_SHOW_DETAIL_PAGE", "MPSP1");
    let mut audio = tile("Talk", "MUSIC_PAGE_TYPE_NON_MUSIC_AUDIO_TRACK_PAGE", "MPT1");
    let host = tile("Host", "MUSIC_PAGE_TYPE_ARTIST", "UC1");
    audio["musicTwoRowItemRenderer"]["subtitle"] = json!({"runs":[
        {"text":"Host","navigationEndpoint":host["musicTwoRowItemRenderer"]["navigationEndpoint"]},
        {"text":"30 sec"}
    ]});
    let page = sections(json!([
        {"gridRenderer":{"items":[show,audio,
            {"musicTwoRowItemRenderer":{"navigationEndpoint":{"watchPlaylistEndpoint":{"playlistId":"RD1"}}}},
            {"musicTwoRowItemRenderer":{"navigationEndpoint":{"browseEndpoint":{"browseId":"VLPL1"}}}}
        ]}},
        {"musicShelfRenderer":{"contents":[{"musicMultiRowListItemRenderer":{
            "title":{"runs":[{"text":"Episode"}]},"onTap":{"watchEndpoint":{"videoId":"episode"}}
        }}]}}
    ])).to_string();
    let (yt, server) = mock(&[&page]).await;
    let feed = yt.get_home(2).await.unwrap();
    let SectionContents::Items(items) = &feed[0].contents else {
        panic!()
    };
    let [
        Card::Podcast(show),
        Card::Track(talk),
        Card::Playlist(radio),
        Card::Playlist(list),
    ] = items.as_slice()
    else {
        panic!()
    };
    assert_eq!(show.browse_id.as_deref(), Some("MPSP1"));
    assert_eq!(talk.artists[0].id.as_deref(), Some("UC1"));
    assert_eq!(talk.duration.as_deref(), Some("30 sec"));
    assert_eq!(talk.duration_seconds, Some(30));
    assert_eq!(radio.playlist_id.as_deref(), Some("RD1"));
    assert_eq!(list.playlist_id.as_deref(), Some("PL1"));
    assert!(matches!(&feed[1].contents, SectionContents::Items(items)
        if matches!(items.as_slice(), [Card::Episode(e)] if e.video_id.as_deref()==Some("episode"))));
    server.await.unwrap();
}

#[tokio::test]
async fn home_checks_initial_and_later_tokens_and_retries_inline_pages() {
    let page = |tokens: Value| {
        let mut home = home_with_filters("A", json!([]), "unused");
        home["contents"]["singleColumnBrowseResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]
            ["sectionListRenderer"]["continuations"] = tokens;
        home.to_string()
    };
    let invalid = page(json!([{"nextContinuationData":{}}]));
    let last = page(json!([{"reloadContinuationData":{"continuation":"refresh"}}]));
    let with_next = page(
        json!([{"reloadContinuationData":{}},{"nextContinuationData":{"continuation":"one"}}]),
    );
    let grid = json!({"gridRenderer":{"items":[]}});
    let first = sections(json!([grid, more_rows("one")])).to_string();
    let bad = appended(json!([grid, more_rows(" ")]));
    let middle = appended(json!([grid, more_rows("two")]));
    let end = appended(json!([grid]));
    let (yt, server) = mock(&[
        &invalid, &invalid, &first, &bad, &middle, &end, &last, &with_next,
    ])
    .await;
    assert!(matches!(
        yt.get_home(5).await,
        Err(Error::Format("pagination.continuation"))
    ));
    assert!(matches!(
        yt.get_home_page().await,
        Err(Error::Format("pagination.continuation"))
    ));
    let mut feed = yt.get_home_page().await.unwrap();
    assert!(matches!(
        feed.next_page().await,
        Err(Error::Format("pagination.continuation"))
    ));
    assert_eq!(feed.pages_loaded(), 1);
    assert_eq!(feed.items.len(), 1);
    feed.load_all().await.unwrap();
    assert_eq!(feed.items.len(), 3);
    assert!(!yt.get_home_page().await.unwrap().has_next());
    assert!(yt.get_home_page().await.unwrap().has_next());
    let calls = server.await.unwrap();
    assert_eq!(calls[3].1["continuation"], "one");
    assert_eq!(calls[4].1["continuation"], "one");
    assert_eq!(calls[5].1["continuation"], "two");
}
