use super::*;

fn grid(token: bool) -> String {
    let mut data = sections(json!([{"gridRenderer":{"items":[
        {"musicTwoRowItemRenderer":{"title":{"runs":[{"text":"P"}]},"navigationEndpoint":{"browseEndpoint":{"browseId":"VLtest"}}}},
        {"futureCard":{}}
    ]}}]));
    let s = &mut data["contents"]["singleColumnBrowseResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]
        ["sectionListRenderer"];
    if token {
        s["contents"][0]["gridRenderer"]["continuations"] =
            json!([{"nextContinuationData":{"continuation":"next"}}]);
    }
    let chip = json!({"chipCloudChipRenderer":{"text":{"runs":[{"text":"Tracks"}]},"navigationEndpoint":{"commandExecutorCommand":{"commands":[{"browseEndpoint":{"browseId":"FEmusic_liked_videos","params":"opaque"}}]}}}});
    s["header"] = json!({"musicSideAlignedItemRenderer":{"startItems":[{"chipCloudRenderer":{"chips":[chip]}}]}});
    data.to_string()
}
#[tokio::test]
async fn library_filters_are_local_and_switch_only_after_parsing() {
    let songs = sections(json!([{"musicShelfRenderer":{"contents":[track("Title")]}}])).to_string();
    let first = grid(true);
    let (yt, server) = signed(&[&first, "{}", &songs, &first]).await;
    let yt = std::sync::Arc::new(yt);
    let mut page = yt
        .get_library_page()
        .await
        .unwrap()
        .into_owned(&yt)
        .unwrap();
    drop(yt);
    assert_eq!(page.library_filters()[0].title, "Tracks");
    assert!(
        !serde_json::to_string(page.library_filters())
            .unwrap()
            .contains("opaque")
    );
    assert!(page.apply_library_filter(Some(9)).await.is_err());
    assert!(page.apply_library_filter(Some(0)).await.is_err());
    assert!(page.has_next());
    let stats = YTMusic::get_library_stats(&page.items);
    assert_eq!((stats.playlists, stats.unknown), (1, 1));
    page.apply_library_filter(Some(0)).await.unwrap();
    assert_eq!(
        page.items[0].track().unwrap().title.as_deref(),
        Some("Title")
    );
    assert!(!page.has_next());
    page.apply_library_filter(None).await.unwrap();
    assert_eq!(page.pages_loaded(), 1);
    assert_eq!(page.items.len(), 2);
    let req = server.await.unwrap();
    assert_eq!(req[1].1["params"], "opaque");
    assert_eq!(req[3].1["browseId"], "FEmusic_library_landing");
}

#[tokio::test]
async fn page_limits_are_lazy_and_keep_progress() {
    let first = grid(true);
    let more =
        json!({"continuationContents":{"gridContinuation":{"items":[{"unknown":{}}]}}}).to_string();
    let (yt, server) = signed(&[&first, "{}", &more, &first, &more]).await;
    let mut page = yt.get_library_page().await.unwrap();
    page.load_pages(0).await.unwrap();
    page.load_until(2).await.unwrap();
    assert!(page.load_all().await.is_err());
    assert_eq!(page.items.len(), 2);
    page.load_pages(1).await.unwrap();
    page.load_all().await.unwrap();
    assert_eq!(page.items.len(), 3);
    assert_eq!(yt.get_library(None).await.unwrap().len(), 3);
    assert_eq!(server.await.unwrap().len(), 5);
}
#[tokio::test]
async fn streaming_does_not_prefetch() {
    use futures_util::StreamExt;
    let first = grid(true);
    let (yt, server) = signed(&[&first]).await;
    let mut stream = std::pin::pin!(yt.get_library_page().await.unwrap().into_stream());
    assert_eq!(stream.next().await.unwrap().unwrap().len(), 2);
    assert_eq!(server.await.unwrap().len(), 1);
}

#[tokio::test]
async fn empty_library_is_distinct_from_unknown_content() {
    let empty = sections(json!([{"messageRenderer":{}}])).to_string();
    let other = sections(json!([{"unknown":{}}])).to_string();
    let (yt, server) = signed(&[&empty, &other]).await;
    assert!(yt.get_library(Some(0)).await.unwrap().is_empty());
    assert!(matches!(yt.get_library_page().await, Err(Error::Format(_))));
    server.await.unwrap();
    assert!(YTMusic::new().unwrap().get_library_page().await.is_err());
}

#[tokio::test]
async fn library_sort_uses_only_reload_tokens_and_preserves_state() {
    let mut first: Value = serde_json::from_str(&grid(false)).unwrap();
    let menu=first.pointer_mut("/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/header/musicSideAlignedItemRenderer").unwrap();
    let commands = json!([{"musicCheckboxFormItemMutatedCommand":{}},{"browseSectionListReloadEndpoint":{"continuation":{"reloadContinuationData":{"continuation":"opaque"}}}}]);
    let option = json!({"musicMultiSelectMenuItemRenderer":{"title":{"simpleText":"Recent"},"selectedCommand":{"commandExecutorCommand":{"commands":commands}}}});
    menu["endItems"] = json!([{"musicSortFilterButtonRenderer":{"menu":{"musicMultiSelectMenuRenderer":{"options":[option]}}}}]);
    let next = json!({"continuationContents":{"sectionListContinuation":{"contents":[{"gridRenderer":{"items":[{"new":{}}]}}]}}});
    let (yt, server) = signed(&[&first.to_string(), "{}", &next.to_string()]).await;
    let mut p = yt.get_library_page().await.unwrap();
    assert_eq!(p.library_sorts()[0].title, "Recent");
    assert!(
        !serde_json::to_string(p.library_sorts())
            .unwrap()
            .contains("opaque")
    );
    assert!(p.apply_library_sort(3).await.is_err());
    assert!(p.apply_library_sort(0).await.is_err());
    assert_eq!(p.items.len(), 2);
    p.apply_library_sort(0).await.unwrap();
    assert_eq!(
        (
            p.items.len(),
            p.library_sorts().len(),
            p.library_filters().len()
        ),
        (1, 1, 1)
    );
    let requests = server.await.unwrap();
    assert_eq!(requests[2].1["continuation"], "opaque");
    assert!(requests[2].1.get("commands").is_none());
}

#[tokio::test]
async fn large_mixed_library_preserves_ids_order_and_page_boundaries() {
    // Fifty pages of 100 songs and ten playlists. The partial limit falls inside a page.
    let mut replies = Vec::new();
    for page in 0..50 {
        let mut items = Vec::new();
        for n in page * 100..(page + 1) * 100 {
            let mut row = track("Test");
            row["musicResponsiveListItemRenderer"]["flexColumns"][0]["musicResponsiveListItemFlexColumnRenderer"]
                ["text"]["runs"][0]["navigationEndpoint"]["watchEndpoint"]["videoId"] =
                json!(format!("v{n}"));
            items.push(row);
        }
        for n in page * 10..(page + 1) * 10 {
            items.push(json!({"musicTwoRowItemRenderer":{
                "title":{"runs":[{"text":"P"}]},
                "navigationEndpoint":{"browseEndpoint":{"browseId":format!("VLPL{n}")}}
            }}));
        }
        let mut grid = json!({"items":items});
        if page < 49 {
            grid["continuations"] =
                json!([{"nextContinuationData":{"continuation":format!("p{}",page+1)}}]);
        }
        let response = if page == 0 {
            sections(json!([{"gridRenderer":grid}]))
        } else {
            json!({"continuationContents":{"gridContinuation":grid}})
        };
        replies.push(response.to_string());
    }
    let (yt, server) = signed(&replies.iter().map(String::as_str).collect::<Vec<_>>()).await;
    let mut landing = yt.get_library_page().await.unwrap();
    landing.load_until(1101).await.unwrap();
    assert_eq!(landing.items.len(), 1210);
    assert_eq!(yt.read_stats().requests, 11);
    landing.load_all().await.unwrap();
    assert!(!landing.has_next());
    let stats = YTMusic::get_library_stats(&landing.items);
    assert_eq!(
        (stats.tracks, stats.playlists, stats.unknown),
        (5000, 500, 0)
    );
    for (i, chunk) in landing.items.as_chunks::<110>().0.iter().enumerate() {
        for (j, c) in chunk[..100].iter().enumerate() {
            assert_eq!(
                c.track().unwrap().video_id.as_ref().unwrap(),
                &format!("v{}", i * 100 + j)
            );
        }
        for (j, c) in chunk[100..].iter().enumerate() {
            let Card::Playlist(p) = c else {
                panic!("expected playlist")
            };
            assert_eq!(
                p.playlist_id.as_ref().unwrap(),
                &format!("PL{}", i * 10 + j)
            );
        }
    }
    let diff = YTMusic::get_library_changes(&landing.items, &landing.items[110..]);
    assert!(
        diff.added.is_empty()
            && diff.unidentified_before.is_empty()
            && diff.unidentified_after.is_empty()
    );
    assert!(diff.removed.into_iter().eq(0..110));
    assert_eq!(server.await.unwrap().len(), 50);
}

#[tokio::test]
async fn library_reports_keep_good_cards_songs_and_artists() {
    let bad = json!({"musicResponsiveListItemRenderer":{}});
    let page =
        sections(json!([{"musicShelfRenderer":{"contents":[track("One"),bad,track("Two")]}}]))
            .to_string();
    let artist = json!({"musicResponsiveListItemRenderer":{"navigationEndpoint":{"browseEndpoint":{"browseId":"UCtest"}}}});
    let artists = sections(json!([{"musicShelfRenderer":{"contents":[bad,artist]}}])).to_string();
    let (yt, server) = signed(&[&page, &page, &page, &page, &artists, &artists, "{}"]).await;
    assert!(matches!(yt.get_library(None).await, Err(Error::Format(_))));
    let mixed = yt.get_library_with_report(None).await.unwrap();
    assert_eq!(
        (mixed.value.len(), mixed.skipped, mixed.first_issue),
        (2, 1, Some("track.title"))
    );
    assert!(matches!(
        yt.get_library_songs(None, false, None).await,
        Err(Error::Format(_))
    ));
    let songs = yt.get_library_songs_with_report(None, None).await.unwrap();
    assert_eq!(
        (songs.value.len(), songs.skipped, songs.first_issue),
        (2, 1, Some("track.flexColumns"))
    );
    assert!(matches!(
        yt.get_library_artists(None, None).await,
        Err(Error::Format(_))
    ));
    let list = yt
        .get_library_artists_with_report(None, None)
        .await
        .unwrap();
    assert_eq!(
        (list.value.len(), list.skipped, list.first_issue),
        (1, 1, Some("artist.browseId"))
    );
    assert!(matches!(
        yt.get_library_with_report(None).await,
        Err(Error::Format(_))
    ));
    assert_eq!(server.await.unwrap().len(), 7);
}

#[tokio::test]
async fn mixed_library_emits_the_whole_first_page_before_shelf_tails() {
    let shelf = |name, key| json!({"musicShelfRenderer":{"contents":[track(name)],"continuations":[{"nextContinuationData":{"continuation":key}}]}});
    let tail = |name| {
        json!({"continuationContents":{"musicShelfContinuation":{"contents":[track(name)]}}})
            .to_string()
    };
    let page = sections(json!([shelf("A1", "a"), shelf("B1", "b")])).to_string();
    let (yt, server) = signed(&[&page, &tail("A2"), &tail("B2")]).await;
    let mut result = yt.get_library_page().await.unwrap();
    assert_eq!(result.items.len(), 2);
    result.load_all().await.unwrap();
    assert_eq!(
        result
            .items
            .iter()
            .map(|c| c.track().unwrap().title.as_deref().unwrap())
            .collect::<Vec<_>>(),
        ["A1", "B1", "A2", "B2"]
    );
    let calls = server.await.unwrap();
    assert!(calls[1].0.ends_with("continuation=a"));
    assert!(calls[2].0.ends_with("continuation=b"));
}
