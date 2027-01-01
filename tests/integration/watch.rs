//! Playback queue tests.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// Verify radio continuation tokens, related content, and the handling of
// unplayable tracks in the queue.

use super::*;

#[tokio::test]
async fn radio_follows_radio_tokens_and_skips_unplayable_items() {
    let row = json!({"playlistPanelVideoRenderer":{"videoId":"A","title":{"runs":[{"text":"Track"}]},
        "menu":{"menuRenderer":{"items":[
            {"toggleMenuServiceItemRenderer":{"defaultServiceEndpoint":{"likeEndpoint":{"status":"FUTURE"}}}},
            {"toggleMenuServiceItemRenderer":{"defaultServiceEndpoint":{"likeEndpoint":{"status":"INDIFFERENT"}}}}
        ]}},
        "navigationEndpoint":{"watchEndpoint":{"playlistId":"PLx"}}}});
    let panel = json!({"contents":[row,{"playlistPanelVideoRenderer":{"unplayableText":{}}}],
        "continuations":[{"nextRadioContinuationData":{"continuation":"next"}}]});
    let tabs = json!([{"tabRenderer":{"content":{"musicQueueRenderer":{"content":{"playlistPanelRenderer":panel}}}}},
        {"tabRenderer":{"endpoint":{"browseEndpoint":{"browseId":"other","browseEndpointContextSupportedConfigs":{
            "browseEndpointContextMusicConfig":{"pageType":"MUSIC_PAGE_TYPE_TRACK_RELATED"}}}}}}]);
    let first = json!({"contents":{"singleColumnMusicWatchNextResultsRenderer":{"tabbedRenderer":{
        "watchNextTabbedResultsRenderer":{"tabs":tabs}
    }}}})
    .to_string();
    let next = json!({"continuationContents":{"playlistPanelContinuation":{"contents":[row]}}})
        .to_string();
    let (yt, server) = mock(&[&first, &next, &first]).await;
    assert!(matches!(
        yt.get_watch_playlist(Default::default()).await,
        Err(Error::Invalid("video_id or playlist_id"))
    ));
    let out = yt
        .get_watch_playlist(WatchOptions {
            video_id: Some("A"),
            radio: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(out.related.as_deref(), Some("other"));
    assert_eq!(out.tracks[0].like_status(), Some(Rating::Like));
    assert_eq!(out.tracks.len(), 2);
    yt.get_watch_playlist(WatchOptions {
        playlist_id: Some("VLPLx"),
        shuffle: true,
        ..Default::default()
    })
    .await
    .unwrap();
    let calls = server.await.unwrap();
    assert_eq!(calls[0].1["playlistId"], "RDAMVMA");
    assert_eq!(calls[0].1["params"], "wAEB");
    assert_eq!(calls[2].1["playlistId"], "PLx");
    assert!(calls[1].0.ends_with("continuation=next"));
}

#[tokio::test]
async fn summaries_match_ids_and_preserve_missing_and_repeated_tracks() {
    let song = json!({
        "videoId":"A","title":{"runs":[{"text":"Track A"}]},
        "longBylineText":{"runs":[{"text":"Artist","navigationEndpoint":{"browseEndpoint":{"browseId":"UC1"}}}]},
        "lengthText":{"runs":[{"text":"3:14"}]},
        "thumbnail":{"thumbnails":[{"url":"cover"}]}
    });
    let response = json!({"queueDatas":[
        {"content":{"playlistPanelVideoRenderer":{"videoId":"C","title":{"runs":[{"text":"Track C"}]}}}},
        {"content":{"playlistPanelVideoWrapperRenderer":{"primaryRenderer":{"playlistPanelVideoRenderer":song}}}},
        {"content":{"playlistPanelVideoRenderer":{"videoId":"D","unplayableText":{}}}},
        {"content":{"playlistPanelVideoRenderer":{"videoId":"other"}}}
    ]}).to_string();
    let (yt, server) = mock(&[&response]).await;
    assert!(yt.get_song_summaries(&[]).await.unwrap().is_empty());
    let tracks = yt
        .get_song_summaries(&["A", "B", "A", "C", "D"])
        .await
        .unwrap();
    let a = tracks[0].as_ref().unwrap();
    assert_eq!(a.video_id.as_deref(), Some("A"));
    assert_eq!(a.title.as_deref(), Some("Track A"));
    assert_eq!(
        a.artists,
        [MusicRef {
            name: Some("Artist".into()),
            id: Some("UC1".into())
        }]
    );
    assert_eq!(a.duration.as_deref(), Some("3:14"));
    assert_eq!(a.thumbnails[0].url.as_deref(), Some("cover"));
    assert!(tracks[1].is_none());
    assert_eq!(tracks[0], tracks[2]);
    assert_eq!(tracks[3].as_ref().unwrap().video_id.as_deref(), Some("C"));
    assert!(tracks[4].is_none());
    let calls = server.await.unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "/youtubei/v1/music/get_queue?alt=json");
    assert_eq!(calls[0].1["videoIds"], json!(["A", "B", "C", "D"]));
}

#[tokio::test]
async fn summaries_batch_unique_ids_before_sending() {
    let ids: Vec<_> = (0..100).map(|i| format!("id{i}")).collect();
    for n in [1usize, 49, 50, 51, 100] {
        let mut input: Vec<_> = ids[..n].iter().map(String::as_str).collect();
        input.push("id0");
        let replies = [
            r#"{"queueDatas":[{"content":{"playlistPanelVideoRenderer":{"videoId":"id0"}}}]}"#,
            r#"{"queueDatas":[{"content":{"playlistPanelVideoRenderer":{"videoId":"id50"}}}]}"#,
        ];
        let (yt, server) = mock(&replies[..n.div_ceil(50)]).await;
        let tracks = yt.get_song_summaries(&input).await.unwrap();
        assert_eq!(tracks.len(), input.len());
        assert_eq!(tracks[0].as_ref().unwrap().video_id.as_deref(), Some("id0"));
        assert_eq!(tracks[n], tracks[0]);
        if n > 50 {
            assert_eq!(
                tracks[50].as_ref().unwrap().video_id.as_deref(),
                Some("id50")
            );
        }
        let calls = server.await.unwrap();
        assert_eq!(calls.len(), n.div_ceil(50));
        for ((_, body), chunk) in calls.iter().zip(ids[..n].chunks(50)) {
            assert_eq!(body["videoIds"], json!(chunk));
        }
    }
}

#[tokio::test]
async fn summaries_reject_invalid_input_and_propagate_batch_errors() {
    let ids: Vec<_> = (0..51).map(|i| format!("id{i}")).collect();
    let mut input: Vec<_> = ids.iter().map(String::as_str).collect();
    let (yt, server) = signed(&["{}", r#"{"queueDatas":[]}"#, "429"]).await;
    assert!(matches!(
        yt.get_song_summaries(&[""]).await,
        Err(Error::Invalid("video_ids"))
    ));
    input.push(" ");
    assert!(matches!(
        yt.get_song_summaries(&input).await,
        Err(Error::Invalid(_))
    ));
    input.pop();
    assert!(matches!(
        yt.get_song_summaries(&input[..1]).await,
        Err(Error::Format(_))
    ));
    assert!(matches!(
        yt.get_song_summaries(&input).await,
        Err(Error::Http(429))
    ));
    assert_eq!(server.await.unwrap().len(), 3);
}

pub(super) fn radio_page(chips: Value, rows: Value, tokens: Value) -> String {
    let queue = json!({"subHeaderChipCloud":{"chipCloudRenderer":{"chips":chips}},
        "content":{"playlistPanelRenderer":{"contents":rows,"continuations":tokens}}
    });
    json!({"contents":{"singleColumnMusicWatchNextResultsRenderer":{"tabbedRenderer":{
        "watchNextTabbedResultsRenderer":{"tabs":[{"tabRenderer":{"content":{"musicQueueRenderer":queue}}}]}
    }}}}).to_string()
}

fn radio_chip(label: &str, selected: bool, target: Value) -> Value {
    json!({"chipCloudChipRenderer":{"text":{"runs":[{"text":label}]},"isSelected":selected,
        "navigationEndpoint":{"queueUpdateCommand":{"fetchContentsCommand":{"watchEndpoint":target}}}
    }})
}

fn radio_track(id: &str) -> Value {
    json!({"playlistPanelVideoRenderer":{"videoId":id}})
}

#[tokio::test]
async fn radio_filters_replace_queue_and_follow_the_new_continuation_only() {
    let all = radio_chip("Все", true, Value::Null);
    let more = radio_chip(
        "Новинки",
        false,
        json!({"playlistId":"RDfresh","params":"fresh+/="}),
    );
    let first = radio_page(
        json!([all, more, radio_chip("Broken", false, json!({}))]),
        json!([radio_track("old")]),
        json!([]),
    );
    let paired = json!({"playlistPanelVideoWrapperRenderer":{
        "primaryRenderer":radio_track("new"),
        "counterpart":[{"counterpartRenderer":radio_track("video")}]
    }});
    let changed = radio_page(
        json!([
            radio_chip(
                "Все",
                false,
                json!({"playlistId":"RDall","videoId":"seed2"})
            ),
            radio_chip("Новинки", true, Value::Null)
        ]),
        json!([paired]),
        json!([
            {"nextContinuationData":{"continuation":"other"}},
            {"nextRadioContinuationData":{"continuation":"fresh+/="}}
        ]),
    );
    let next = json!({"continuationContents":{"playlistPanelContinuation":{"contents":[radio_track("second")]}}}).to_string();
    let (yt, server) = mock(&[&first, &changed, &next, &first]).await;
    let mut queue = yt
        .get_watch_playlist_with_filters(WatchOptions {
            video_id: Some("seed"),
            radio: true,
            shuffle: true,
            limit: 2,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(queue.filters().len(), 2);
    assert!(queue.filters()[0].selected);
    assert_eq!(queue.filters()[1].title, "Новинки");
    assert_eq!(queue.playlist.tracks[0].video_id.as_deref(), Some("old"));
    queue.apply_filter(0).await.unwrap();
    assert!(matches!(
        queue.apply_filter(2).await,
        Err(Error::Invalid(_))
    ));
    queue.apply_filter(1).await.unwrap();
    assert!(queue.filters()[1].selected);
    assert_eq!(queue.playlist.playlist_id.as_deref(), Some("RDfresh"));
    let tracks = &queue.playlist.tracks;
    assert_eq!(tracks.len(), 2);
    assert_eq!(tracks[0].video_id.as_deref(), Some("new"));
    assert_eq!(
        tracks[0].counterpart.as_ref().unwrap().video_id.as_deref(),
        Some("video")
    );
    assert!(tracks[1].counterpart.is_none());
    assert_eq!(tracks[1].video_id.as_deref(), Some("second"));
    queue.apply_filter(0).await.unwrap();
    assert_eq!(queue.playlist.tracks[0].video_id.as_deref(), Some("old"));
    let calls = server.await.unwrap();
    assert_eq!(calls[0].1["params"], "wAEB");
    assert_eq!(calls[1].1["videoId"], "seed");
    assert_eq!(calls[1].1["playlistId"], "RDfresh");
    assert_eq!(calls[1].1["params"], "fresh+/=");
    assert_eq!(calls[2].1, calls[1].1);
    assert!(calls[2].0.ends_with("continuation=fresh%2B%2F%3D"));
    assert_eq!(calls[3].1["videoId"], "seed2");
    assert_eq!(calls[3].1["playlistId"], "RDall");
    assert!(calls[3].1.get("params").is_none());
}

#[tokio::test]
async fn missing_radio_filters_preserve_the_original_queue_and_shuffle() {
    let first = radio_page(Value::Null, json!([radio_track("one")]), json!([]));
    let (yt, server) = mock(&[&first, &first]).await;
    let options = WatchOptions {
        playlist_id: Some("VLPL1"),
        shuffle: true,
        ..Default::default()
    };
    let plain = yt.get_watch_playlist(options).await.unwrap();
    let mut queue = yt.get_watch_playlist_with_filters(options).await.unwrap();
    assert_eq!(queue.playlist, plain);
    assert!(queue.filters().is_empty());
    assert!(matches!(
        queue.apply_filter(0).await,
        Err(Error::Invalid(_))
    ));
    let calls = server.await.unwrap();
    assert_eq!(calls[1].1, calls[0].1);
    assert_eq!(calls[0].1["params"], "wAEB8gECKAE%3D");
}

#[tokio::test]
async fn failed_radio_change_preserves_previous_queue_and_selected_filter() {
    let first = radio_page(
        json!([
            radio_chip("All", true, Value::Null),
            radio_chip(
                "Discover",
                false,
                json!({"playlistId":"RD2","params":"new"})
            )
        ]),
        json!([radio_track("kept")]),
        json!([]),
    );
    let changed = radio_page(
        json!([]),
        json!([radio_track("replacement")]),
        json!([{"nextContinuationData":{"continuation":"more"}}]),
    );
    let (yt, server) = mock(&[&first, &changed, "429", &changed, &changed]).await;
    let mut queue = yt
        .get_watch_playlist_with_filters(WatchOptions {
            video_id: Some("v"),
            limit: 3,
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(matches!(queue.apply_filter(1).await, Err(Error::Http(429))));
    assert!(queue.filters()[0].selected);
    assert_eq!(queue.playlist.tracks[0].video_id.as_deref(), Some("kept"));
    assert!(matches!(queue.apply_filter(1).await, Err(Error::Format(_))));
    assert_eq!(queue.playlist.tracks[0].video_id.as_deref(), Some("kept"));
    assert_eq!(server.await.unwrap().len(), 5);
}

#[tokio::test]
async fn filtered_radio_handles_inline_tokens_and_cycles() {
    let marker = json!({"continuationItemRenderer":{"continuationEndpoint":{
        "continuationCommand":{"token":"next"}
    }}});
    let first = radio_page(
        json!([radio_chip("More", false, json!({"playlistId":"RD3"}))]),
        json!([]),
        json!([]),
    );
    let changed = radio_page(json!([]), json!([radio_track("A"), marker]), json!([]));
    let more = json!({"continuationContents":{"playlistPanelContinuation":{"contents":[radio_track("B"),marker]}}}).to_string();
    let (yt, server) = mock(&[&first, &changed, &more]).await;
    let mut queue = yt
        .get_watch_playlist_with_filters(WatchOptions {
            video_id: Some("seed"),
            limit: 4,
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(matches!(
        queue.apply_filter(0).await,
        Err(Error::PaginationLoop)
    ));
    assert!(queue.playlist.tracks.is_empty());
    let calls = server.await.unwrap();
    assert!(calls[2].0.starts_with("/youtubei/v1/next?"));
    assert!(calls[2].0.ends_with("continuation=next"));
    assert_eq!(calls[2].1["playlistId"], "RD3");
}

#[tokio::test]
async fn reliability_radio_skips_unavailable_page_and_keeps_the_radio_token() {
    let tokens = |key: &str| json!([{"nextContinuationData":{"continuation":"wrong"}},{"nextRadioContinuationData":{"continuation":key}}]);
    let first = radio_page(json!([]), json!([radio_track("one")]), tokens("radio1"));
    let middle = json!({"continuationContents":{"playlistPanelContinuation":{
        "contents":[{"playlistPanelVideoRenderer":{"unplayableText":{}}}],
        "continuations":tokens("radio2")
    }}})
    .to_string();
    let last=json!({"continuationContents":{"playlistPanelContinuation":{"contents":[radio_track("two")]}}}).to_string();
    let (yt, server) = mock(&[&first, &middle, &last]).await;
    let playlist = yt
        .get_watch_playlist(WatchOptions {
            video_id: Some("seed"),
            radio: true,
            limit: 2,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(playlist.tracks[1].video_id.as_deref(), Some("two"));
    let calls = server.await.unwrap();
    assert!(calls[1].0.ends_with("continuation=radio1"));
    assert!(calls[2].0.ends_with("continuation=radio2"));
}

#[tokio::test]
async fn reliability_radio_rejects_malformed_items_before_replacing_the_queue() {
    let first = radio_page(
        json!([radio_chip("Select", false, json!({"playlistId":"RD1"}))]),
        json!([radio_track("kept")]),
        json!([]),
    );
    let broken = radio_page(
        json!([]),
        json!([{"playlistPanelVideoWrapperRenderer":{"primaryRenderer":{}}}]),
        json!([]),
    );
    let empty = radio_page(json!([]), json!([]), json!([]));
    let (yt, server) = mock(&[&first, &broken, &empty]).await;
    let mut queue = yt
        .get_watch_playlist_with_filters(WatchOptions {
            video_id: Some("v"),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(matches!(queue.apply_filter(0).await, Err(Error::Format(_))));
    assert_eq!(queue.playlist.tracks[0].video_id.as_deref(), Some("kept"));
    queue.apply_filter(0).await.unwrap();
    assert!(queue.playlist.tracks.is_empty());
    assert!(queue.filters().is_empty());
    assert_eq!(server.await.unwrap().len(), 3);
}

#[tokio::test]
async fn paired_tracks_support_single_and_list_counterparts() {
    let wrapper = |pair: Value| json!({"playlistPanelVideoWrapperRenderer":{"primaryRenderer":radio_track("same"),"counterpart":pair}});
    let page = radio_page(
        json!([]),
        json!([
            wrapper(radio_track("one")),
            wrapper(json!([{},{"counterpartRenderer":radio_track("two")}]))
        ]),
        json!([]),
    );
    let (yt, server) = mock(&[&page]).await;
    let q = yt
        .get_watch_playlist(WatchOptions {
            video_id: Some("same"),
            ..Default::default()
        })
        .await
        .unwrap();
    let ids = q
        .tracks
        .iter()
        .map(|t| t.counterpart.as_ref().unwrap().video_id.as_deref())
        .collect::<Vec<_>>();
    assert_eq!(ids, [Some("one"), Some("two")]);
    server.await.unwrap();
}

#[tokio::test]
async fn only_exact_position_overlaps_are_collapsed() {
    let item = |id: &str, index: u64, list: &str| json!({"playlistPanelVideoRenderer":{"videoId":id,"navigationEndpoint":{"watchEndpoint":{"playlistId":list,"index":index}}}});
    let token = |s: &str| json!([{"nextRadioContinuationData":{"continuation":s}}]);
    let first = radio_page(
        json!([]),
        json!([item("a", 0, "RD"), item("b", 1, "RD")]),
        token("next"),
    );
    let other = |rows: Value, t: Value| {
        json!({"continuationContents":{"playlistPanelContinuation":{"contents":rows,"continuations":t}}}).to_string()
    };
    let second = other(
        json!([item("b", 1, "RD"), item("b", 2, "RD"), item("a", 3, "RD")]),
        token("last"),
    );
    let last = other(json!([item("a", 3, "OTHER"), radio_track("a")]), json!([]));
    let (yt, server) = mock(&[&first, &second, &last]).await;
    let mut p = yt
        .get_watch_playlist_page(WatchOptions {
            video_id: Some("a"),
            radio: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(p.items.len(), 2);
    p.load_all().await.unwrap();
    assert_eq!(
        p.items
            .iter()
            .filter_map(|t| t.video_id.as_deref())
            .collect::<Vec<_>>(),
        ["a", "b", "b", "a", "a", "a"]
    );
    assert_eq!(server.await.unwrap().len(), 3);
}

#[tokio::test]
async fn queue_and_lyrics_follow_tab_types_instead_of_positions() {
    let lyrics = |disabled: bool| {
        json!({"tabRenderer":{"unselectable":disabled,"endpoint":{"browseEndpoint":{
        "browseId":"lyrics","browseEndpointContextSupportedConfigs":{"browseEndpointContextMusicConfig":{
        "pageType":"MUSIC_PAGE_TYPE_TRACK_LYRICS"}}}}}})
    };
    let item = json!({"playlistPanelVideoWrapperRenderer":{"primaryRenderer":{"playlistPanelVideoRenderer":{
        "videoId":"A","title":{"runs":[{"text":"Track"}]},"navigationEndpoint":{"watchEndpoint":{"playlistId":"PLx"}}}}}});
    let queue = json!({"tabRenderer":{"content":{"musicQueueRenderer":{"content":{"playlistPanelRenderer":{"contents":[item]}}}}}});
    let page = |tabs: Value| {
        json!({"contents":{"singleColumnMusicWatchNextResultsRenderer":{"tabbedRenderer":{
        "watchNextTabbedResultsRenderer":{"tabs":tabs}}}}})
        .to_string()
    };
    let (yt, server) = mock(&[
        &page(json!([lyrics(false), queue])),
        &page(json!([queue, lyrics(true)])),
        &page(json!([queue])),
    ])
    .await;
    for expected in [Some("lyrics"), None, None] {
        let out = yt
            .get_watch_playlist(WatchOptions {
                video_id: Some("A"),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(out.lyrics.as_deref(), expected);
        assert_eq!(out.playlist_id.as_deref(), Some("PLx"));
        assert_eq!(out.tracks.len(), 1);
    }
    server.await.unwrap();
}

#[tokio::test]
async fn bounded_batches_preserve_positions_and_stop_on_rate_limit() {
    let policy = ytmusicapi::ReadPolicy {
        parallelism: 2,
        ..Default::default()
    };
    let ids: Vec<_> = (0..101).map(|i| format!("id{i}")).collect();
    let page = r#"{"queueDatas":[{"content":{"playlistPanelVideoRenderer":{"videoId":"id0"}}},{"content":{"playlistPanelVideoRenderer":{"videoId":"id50"}}}]}"#;
    let (yt, server) = mock(&[&format!("hold:{page}"), page]).await;
    let yt = yt.with_read_policy(policy).unwrap();
    let input = ids.clone();
    let tracks = tokio::spawn(async move {
        let mut batch: Vec<_> = input[..51].iter().map(String::as_str).collect();
        batch.push("id0");
        yt.get_song_summaries(&batch).await.unwrap()
    })
    .await
    .unwrap();
    assert_eq!(tracks[0].as_ref().unwrap().video_id.as_deref(), Some("id0"));
    assert_eq!(
        tracks[50].as_ref().unwrap().video_id.as_deref(),
        Some("id50")
    );
    assert_eq!(tracks[0], tracks[51]);
    assert_eq!(server.await.unwrap().len(), 2);
    let (yt, server) = mock(&["hold:429", "429"]).await;
    let yt = yt.with_read_policy(policy).unwrap();
    let batch: Vec<_> = ids.iter().map(String::as_str).collect();
    assert!(matches!(
        yt.get_song_summaries(&batch).await,
        Err(Error::Http(429))
    ));
    assert_eq!(yt.read_stats().requests, 2);
    assert_eq!(server.await.unwrap().len(), 2);
}

#[tokio::test]
async fn null_unplayable_text_keeps_tracks_and_unlinked_artist_names() {
    let row = |id: &str, run: Value| {
        json!({"playlistPanelVideoRenderer":{
            "videoId":id,"unplayableText":null,"longBylineText":{"runs":[run]}
        }})
    };
    let data = radio_page(
        json!([]),
        json!([
            row("a",json!({"text":"Review 2024"})),
            {"playlistPanelVideoRenderer":{"videoId":"bad","unplayableText":{"simpleText":"Unavailable"}}},
            {"playlistPanelVideoWrapperRenderer":{"primaryRenderer":row("b", json!({"text":"Review 2024","navigationEndpoint":{"browseEndpoint":{"browseId":"UC123"}}}))}},
            row("c",json!({"text":"Maroon 5"})),
            row("d",json!({"text":"2024 views"})),
            row("e",json!({"text":"조회수 123회"})),
            row("f",json!({"text":"12 млн просмотров"})),
            row("g",json!({"text":"123回視聴"})),
            row("h",json!({"text":"The View 2024"})),
            row("i",json!({"text":"1万回視聴"}))
        ]),
        json!([]),
    );
    let (yt, server) = mock(&[&data]).await;
    let tracks = yt
        .get_watch_playlist(WatchOptions {
            video_id: Some("seed"),
            radio: true,
            ..Default::default()
        })
        .await
        .unwrap()
        .tracks;
    assert_eq!(tracks.len(), 9);
    for (track, name) in tracks
        .iter()
        .zip(["Review 2024", "Review 2024", "Maroon 5"])
    {
        assert_eq!(track.artists[0].name.as_deref(), Some(name));
        assert!(track.views.is_none());
    }
    assert_eq!(tracks[3].views.as_deref(), Some("2024"));
    assert_eq!(tracks[4].views.as_deref(), Some("123회"));
    assert_eq!(tracks[5].views.as_deref(), Some("12 млн"));
    assert_eq!(tracks[6].views.as_deref(), Some("123回視聴"));
    assert_eq!(tracks[7].artists[0].name.as_deref(), Some("The View 2024"));
    assert_eq!(tracks[8].views.as_deref(), Some("1万回視聴"));
    server.await.unwrap();
}

#[tokio::test]
async fn radio_follows_regular_and_inline_tokens_with_or_without_filters() {
    let first = radio_page(
        json!([]),
        json!([radio_track("A")]),
        json!([{"nextContinuationData":{"continuation":"one"}}]),
    );
    let middle = json!({"continuationContents":{"playlistPanelContinuation":{
        "contents":[radio_track("B"),more_rows("two")]
    }}})
    .to_string();
    let end=json!({"continuationContents":{"playlistPanelContinuation":{"contents":[radio_track("C")]}}}).to_string();
    let inline = radio_page(
        json!([]),
        json!([radio_track("B"), more_rows("two")]),
        json!([]),
    );
    let (yt, server) = mock(&[&first, &middle, &end, &first, &middle, &end, &inline, &end]).await;
    let opt = WatchOptions {
        video_id: Some("seed"),
        limit: 3,
        ..Default::default()
    };
    let regular = yt.get_watch_playlist(opt).await.unwrap();
    assert_eq!(regular.tracks.len(), 3);
    let filtered = yt.get_watch_playlist_with_filters(opt).await.unwrap();
    assert_eq!(regular.tracks, filtered.playlist.tracks);
    let mut manual = yt.get_watch_playlist_page(opt).await.unwrap();
    assert!(manual.has_next());
    manual.load_all().await.unwrap();
    assert_eq!(manual.items, regular.tracks[1..]);
    let calls = server.await.unwrap();
    for i in [1, 4] {
        assert!(calls[i].0.ends_with("continuation=one"));
    }
    for i in [2, 5, 7] {
        assert!(calls[i].0.ends_with("continuation=two"));
        assert_eq!(calls[i].1["playlistId"], "RDAMVMseed");
    }
}

#[tokio::test]
async fn playlist_and_radio_select_their_own_tokens_and_reject_broken_pages() {
    let both = radio_page(
        json!([]),
        json!([radio_track("A")]),
        json!([
            {"nextRadioContinuationData":{"continuation":"radio"}},
            {"nextContinuationData":{"continuation":"playlist"}}
        ]),
    );
    let end =
        json!({"continuationContents":{"playlistPanelContinuation":{"items":[radio_track("B")]}}})
            .to_string();
    let broken = radio_page(
        json!([]),
        json!([radio_track("A")]),
        json!([{"nextContinuationData":{}}]),
    );
    let (yt, server) = mock(&[&both, &end, &both, &end, &broken]).await;
    let options = WatchOptions {
        playlist_id: Some("PL1"),
        limit: 2,
        ..Default::default()
    };
    for radio in [false, true] {
        let queue = yt
            .get_watch_playlist(WatchOptions { radio, ..options })
            .await
            .unwrap();
        assert_eq!(queue.tracks.len(), 2);
    }
    assert!(matches!(
        yt.get_watch_playlist_page(options).await,
        Err(Error::Format("pagination.continuation"))
    ));
    let calls = server.await.unwrap();
    assert!(calls[1].0.ends_with("continuation=playlist"));
    assert!(calls[3].0.ends_with("continuation=radio"));
}

#[tokio::test]
async fn personal_queues_prefer_the_playlist_key_unless_radio_is_explicit() {
    let both = radio_page(
        json!([]),
        json!([radio_track("one")]),
        json!([
            {"nextRadioContinuationData":{"continuation":"radio"}},
            {"nextContinuationData":{"continuation":"playlist"}}
        ]),
    );
    let end=json!({"continuationContents":{"playlistPanelContinuation":{"contents":[radio_track("two")]}}}).to_string();
    let only_radio = radio_page(
        json!([]),
        json!([radio_track("one")]),
        json!([{"nextRadioContinuationData":{"continuation":"radio"}}]),
    );
    for id in ["LM", "VLLM", "SE"] {
        let (yt, server) = signed(&[
            &both,
            &end,
            &both,
            &end,
            &both,
            &end,
            &both,
            &end,
            &only_radio,
        ])
        .await;
        let opt = WatchOptions {
            playlist_id: Some(id),
            limit: 2,
            ..Default::default()
        };
        yt.get_watch_playlist(opt).await.unwrap();
        yt.get_watch_playlist_with_filters(opt).await.unwrap();
        yt.get_watch_playlist_page(opt)
            .await
            .unwrap()
            .load_all()
            .await
            .unwrap();
        yt.get_watch_playlist(WatchOptions { radio: true, ..opt })
            .await
            .unwrap();
        assert!(!yt.get_watch_playlist_page(opt).await.unwrap().has_next());
        let calls = server.await.unwrap();
        for i in [1, 3, 5] {
            assert!(calls[i].0.ends_with("continuation=playlist"));
        }
        assert!(calls[7].0.ends_with("continuation=radio"));
    }
}

#[tokio::test]
async fn radio_overlap_can_exceed_twenty_four_positions() {
    for (length, offset, indexed, expected) in [
        (48, 24, true, 72),
        (50, 25, true, 75),
        (50, 24, true, 74),
        (48, 24, false, 96),
    ] {
        let batch = |start| {
            (start..start + length)
                .map(|i| {
                    let mut row = radio_track(&format!("t{i}"));
                    let mut end = json!({"playlistId":"RDmix"});
                    if indexed {
                        end["index"] = json!(i);
                    }
                    row["playlistPanelVideoRenderer"]["navigationEndpoint"] =
                        json!({"watchEndpoint":end});
                    row
                })
                .collect::<Vec<_>>()
        };
        let first = radio_page(
            json!([]),
            json!(batch(0)),
            json!([{"nextRadioContinuationData":{"continuation":"go"}}]),
        );
        let more=json!({"continuationContents":{"playlistPanelContinuation":{"contents":batch(offset)}}}).to_string();
        let (yt, server) = mock(&[&first, &more, &first, &more, &first, &more]).await;
        let args = WatchOptions {
            video_id: Some("seed"),
            limit: 150,
            ..Default::default()
        };
        let a = yt.get_watch_playlist(args).await.unwrap().tracks;
        let b = yt
            .get_watch_playlist_with_filters(args)
            .await
            .unwrap()
            .playlist
            .tracks;
        let mut p = yt.get_watch_playlist_page(args).await.unwrap();
        p.load_all().await.unwrap();
        assert_eq!(a, b);
        assert_eq!(a, p.items);
        let ids = a
            .iter()
            .map(|q| q.video_id.as_deref().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(ids.len(), expected);
        assert_eq!(
            ids.iter()
                .copied()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            length + offset
        );
        assert_eq!(
            ids[length],
            if expected == length * 2 {
                format!("t{offset}")
            } else {
                format!("t{length}")
            }
        );
        assert_eq!(server.await.unwrap().len(), 6);
    }
}

#[tokio::test]
async fn queue_duration_accepts_split_and_simple_text() {
    let f = |t| json!({"playlistPanelVideoRenderer":{"videoId":"a","lengthText":t}});
    let page = radio_page(
        json!([]),
        json!([
            f(json!({"runs":[{"text":"2:"},{"text":"03"}]})),
            f(json!({"simpleText":"2:03"})),
            f(json!({"runs":[{"text":"2:03"}]}))
        ]),
        json!([]),
    );
    let (yt, server) = mock(&[&page]).await;
    let tracks = yt
        .get_watch_playlist(WatchOptions {
            video_id: Some("s"),
            ..Default::default()
        })
        .await
        .unwrap()
        .tracks;
    assert_eq!(
        tracks
            .iter()
            .map(|t| t.duration.as_deref())
            .collect::<Vec<_>>(),
        [Some("2:03"); 3]
    );
    assert_eq!(
        tracks
            .iter()
            .map(|t| t.duration_seconds)
            .collect::<Vec<_>>(),
        [Some(123); 3]
    );
    assert_eq!(server.await.unwrap().len(), 1);
}
