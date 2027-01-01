//! Search result and suggestion tests.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// Check filter parameters, pagination, localized results and both layouts
// for suggestions from search history.

use super::*;

fn row(name: &str) -> Value {
    let cols: Vec<_> = [name, "Artist"]
        .iter()
        .map(|s| {
            json!({"musicResponsiveListItemFlexColumnRenderer":{
                "text":{"runs":[{"text":s}]}
            }})
        })
        .collect();
    json!({"musicResponsiveListItemRenderer":{"flexColumns":cols,
        "musicItemRendererDisplayPolicy":"MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT"}})
}

#[tokio::test]
async fn filtered_search_uses_endpoints_before_translated_headings() {
    let with_link = |title: &str, endpoint: Value| {
        let mut item = row(title);
        let name = &mut item["musicResponsiveListItemRenderer"]["flexColumns"][0]["musicResponsiveListItemFlexColumnRenderer"]
            ["text"]["runs"][0];
        name["navigationEndpoint"] = endpoint;
        item
    };
    let song = with_link(
        "Song",
        json!({"watchEndpoint":{"videoId":"v",
            "watchEndpointMusicSupportedConfigs":{"watchEndpointMusicConfig":{"musicVideoType":"MUSIC_VIDEO_TYPE_ATV"}}
        }}),
    );
    let album = with_link("Album", json!({"browseEndpoint":{"browseId":"MPRE1"}}));
    let page = json!({"contents":{"sectionListRenderer":{"contents":[
        {"musicShelfRenderer":{"title":{"simpleText":"Alba"},"contents":[album]}},
        {"musicShelfRenderer":{"title":{"simpleText":"Unrelated"},"contents":[row("Other")]}},
        {"musicShelfRenderer":{"title":{"runs":[{"text":"الأغاني"}]},"contents":[song]}}
    ]}}})
    .to_string();
    let (yt, server) = mock(&[&page, &page]).await;
    for filter in [Filter::Songs, Filter::Albums] {
        let items = yt
            .search(
                "a",
                SearchOptions {
                    filter: Some(filter),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(items.len(), 1);
        match (&filter, &items[0]) {
            (Filter::Songs, Card::Song(s)) => {
                assert_eq!(s.video_id.as_deref(), Some("v"));
                assert_eq!(s.category.as_deref(), Some("الأغاني"));
            }
            (Filter::Albums, Card::Album(a)) => {
                assert_eq!(a.browse_id.as_deref(), Some("MPRE1"));
                assert_eq!(a.category.as_deref(), Some("Alba"));
            }
            _ => panic!("wrong shelf"),
        }
    }
    server.await.unwrap();
}

#[tokio::test]
async fn filtered_search_skips_other_localized_shelves_and_keeps_whole_pages() {
    let shelf = |title: &str| {
        json!({"musicShelfRenderer":{"title":{"runs":[{"text":title}]},"contents":[row("A")],
        "continuations":[{"nextContinuationData":{"continuation":"more"}}]}})
    };
    let first =
        json!({"contents":{"sectionListRenderer":{"contents":[shelf("Альбомы"),shelf("Песни")]}}})
            .to_string();
    let more =
        json!({"continuationContents":{"musicShelfContinuation":{"contents":[row("B"),row("C")]}}})
            .to_string();
    let (yt, server) = mock(&[&first, &more]).await;
    let opts = SearchOptions {
        filter: Some(Filter::Songs),
        limit: 2,
        ..Default::default()
    };
    let results = yt.search("query", opts).await.unwrap();
    assert_eq!(results.len(), 3);
    let last = results[2].track().unwrap();
    assert_eq!(last.category.as_deref(), Some("Песни"));
    assert_eq!(last.title.as_deref(), Some("C"));
    let first = results[0].track().unwrap();
    assert_eq!(first.is_available, Some(false));
    assert_eq!(first.artists[0].name.as_deref(), Some("Artist"));
    let calls = server.await.unwrap();
    assert_eq!(calls[0].0, "/youtubei/v1/search?alt=json");
    assert_eq!(calls[0].1["params"], "EgWKAQIIAWoMEA4QChADEAQQCRAF");
    assert_eq!(calls[1].1["query"], "query");
    assert!(calls[1].0.ends_with("continuation=more"));
}

fn search_page(label: &str, category: &str) -> String {
    json!({"contents":{"sectionListRenderer":{"contents":[
        {"musicCardShelfRenderer":{"title":{"runs":[{"text":"Name"}]},"subtitle":{"runs":[{"text":label}]}}},
        {"musicShelfRenderer":{"title":{"runs":[{"text":category}]},"contents":[row("Name")]}}
    ]}}}).to_string()
}

#[tokio::test]
async fn search_recognizes_songs_in_every_supported_language() {
    for (lang, label, heading) in [
        ("ar", "أغنية", "الأغاني"),
        ("cs", "Skladba", "Skladby"),
        ("de", "Titel", "Titel"),
        ("en", "Song", "Songs"),
        ("es", "Canción", "Canciones"),
        ("fr", "Titre", "Titres"),
        ("hi", "गीत", "गाने"),
        ("it", "Brano", "Brani"),
        ("ja", "曲", "曲"),
        ("ko", "노래", "노래"),
        ("nl", "Nummer", "Nummers"),
        ("pt", "Música", "Músicas"),
        ("ru", "Песня", "Треки"),
        ("tr", "Şarkı", "Şarkılar"),
        ("ur", "نغمہ", "گانے"),
        ("zh_CN", "歌曲", "歌曲"),
        ("zh_TW", "歌曲", "歌曲"),
    ] {
        let page = search_page(label, heading);
        let (addr, server) = serve(&[&page], lang, None).await;
        let yt = client(addr, lang, None, None);
        let options = SearchOptions {
            filter: Some(Filter::Songs),
            ..Default::default()
        };
        let hits = yt.search("Name", options).await.unwrap();
        assert!(
            matches!(hits.as_slice(), [Card::Song(_), Card::Song(_)]),
            "{lang}"
        );
        server.await.unwrap();
    }
}

#[tokio::test]
async fn current_russian_categories_and_top_cards() {
    let artist = search_page("Исполнитель", "Исполнители");
    let song = search_page("Трек", "Треки");
    let (yt, server) = mock(&[&artist, &song]).await;
    for (filter, kind) in [(Filter::Artists, "artist"), (Filter::Songs, "song")] {
        let opts = SearchOptions {
            filter: Some(filter),
            ..Default::default()
        };
        let hits = yt.search("x", opts).await.unwrap();
        assert_eq!(hits.len(), 2);
        assert!(hits.iter().all(|h| matches!(
            (kind, h),
            ("song", Card::Song(_)) | ("artist", Card::Artist(_))
        )));
    }
    server.await.unwrap();
}

#[tokio::test]
async fn suggestions_support_both_layouts_and_skip_non_suggestions() {
    let mut entry = json!({"navigationEndpoint":{"searchEndpoint":{"query":"a"}},"suggestion":{"runs":[{"text":"a"}]}});
    let normal = json!({"searchSuggestionRenderer":entry});
    entry["serviceEndpoint"] = json!({"feedbackEndpoint":{"feedbackToken":"test"}});
    let rows = json!([{"historySuggestionRenderer":entry},{"unknown":{}},normal]);
    let first =
        json!({"contents":[{"searchSuggestionsSectionRenderer":{"contents":rows}}]}).to_string();
    let second = json!({"contents":[{"sectionListRenderer":{"contents":[{"musicShelfRenderer":{"contents":rows}}]}}]}).to_string();
    let (yt, server) = mock(&[&first, &second, "{}"]).await;
    assert_eq!(
        yt.get_search_suggestions("a")
            .await
            .unwrap()
            .into_iter()
            .map(|s| s.text)
            .collect::<Vec<_>>(),
        vec!["a", "a"]
    );
    let details = yt.get_search_suggestions("a").await.unwrap();
    assert_eq!(details[0].feedback_token.as_deref(), Some("test"));
    assert!(!details[1].from_history);
    assert!(yt.get_search_suggestions("").await.unwrap().is_empty());
    let calls = server.await.unwrap();
    assert_eq!(
        calls[0].0,
        "/youtubei/v1/music/get_search_suggestions?alt=json"
    );
    assert_eq!(calls[0].1["input"], "a");
}

#[tokio::test]
async fn top_video_and_empty_query_result() {
    let card = json!({"title":{"runs":[{"text":"Example"}]},"subtitle":{"runs":[{"text":"Видео"},{"text":" • "},{"text":"Author"}]},
        "onTap":{"watchEndpoint":{"videoId":"test"}}});
    let first =
        json!({"contents":{"sectionListRenderer":{"contents":[{"musicCardShelfRenderer":card}]}}})
            .to_string();
    let (yt, server) = mock(&[&first, "{}"]).await;
    let hits = yt.search("a", Default::default()).await.unwrap();
    assert!(matches!(hits[0], Card::Video(_)));
    assert_eq!(hits[0].track().unwrap().video_id.as_deref(), Some("test"));
    assert!(yt.search("b", Default::default()).await.unwrap().is_empty());
    assert!(server.await.unwrap()[0].1.get("params").is_none());
}

#[tokio::test]
async fn search_parameters_by_filter_scope_and_spelling() {
    use Filter::*;

    // Each row gives the expected params for catalog, exact and library searches.
    let cases = [
        (
            None,
            None,
            "EhGKAQ4IARABGAEgASgAOAFAAUICCAE%3D",
            Some("agIYBA%3D%3D"),
        ),
        (
            Some(Albums),
            Some("EgWKAQIYAWoMEA4QChADEAQQCRAF"),
            "EgWKAQIYAUICCAFqDBAOEAoQAxAEEAkQBQ%3D%3D",
            Some("EgWKAQIYAWoKEAUQCRADEAoYBA%3D%3D"),
        ),
        (
            Some(Artists),
            Some("EgWKAQIgAWoMEA4QChADEAQQCRAF"),
            "EgWKAQIgAUICCAFqDBAOEAoQAxAEEAkQBQ%3D%3D",
            Some("EgWKAQIgAWoKEAUQCRADEAoYBA%3D%3D"),
        ),
        (
            Some(Playlists),
            Some("Eg-KAQwIABAAGAAgACgBMABqChAEEAMQCRAFEAo%3D"),
            "Eg-KAQwIABAAGAAgACgBMABCAggBagoQBBADEAkQBRAK",
            Some("EgWKAQIoAWoKEAUQCRADEAoYBA%3D%3D"),
        ),
        (
            Some(CommunityPlaylists),
            Some("EgeKAQQoAEABagwQDhAKEAMQBBAJEAU%3D"),
            "EgeKAQQoAEABQgIIAWoMEA4QChADEAQQCRAF",
            None,
        ),
        (
            Some(FeaturedPlaylists),
            Some("EgeKAQQoADgBagwQDhAKEAMQBBAJEAU%3D"),
            "EgeKAQQoADgBQgIIAWoMEA4QChADEAQQCRAF",
            None,
        ),
        (
            Some(Songs),
            Some("EgWKAQIIAWoMEA4QChADEAQQCRAF"),
            "EgWKAQIIAUICCAFqDBAOEAoQAxAEEAkQBQ%3D%3D",
            Some("EgWKAQIIAWoKEAUQCRADEAoYBA%3D%3D"),
        ),
        (
            Some(Videos),
            Some("EgWKAQIQAWoMEA4QChADEAQQCRAF"),
            "EgWKAQIQAUICCAFqDBAOEAoQAxAEEAkQBQ%3D%3D",
            Some("EgWKAQIQAWoKEAUQCRADEAoYBA%3D%3D"),
        ),
        (
            Some(Profiles),
            Some("EgWKAQJYAWoMEA4QChADEAQQCRAF"),
            "EgWKAQJYAUICCAFqDBAOEAoQAxAEEAkQBQ%3D%3D",
            Some("EgWKAQJYAWoKEAUQCRADEAoYBA%3D%3D"),
        ),
        (
            Some(Podcasts),
            Some("EgWKAQJQAWoMEA4QChADEAQQCRAF"),
            "EgWKAQJQAUICCAFqDBAOEAoQAxAEEAkQBQ%3D%3D",
            Some("EgWKAQJQAWoKEAUQCRADEAoYBA%3D%3D"),
        ),
        (
            Some(Episodes),
            Some("EgWKAQJIAWoMEA4QChADEAQQCRAF"),
            "EgWKAQJIAUICCAFqDBAOEAoQAxAEEAkQBQ%3D%3D",
            Some("EgWKAQJIAWoKEAUQCRADEAoYBA%3D%3D"),
        ),
    ];
    let mut expected = Vec::new();
    // Both spelling modes allow 11 catalog, 9 library and 1 upload search.
    let (yt, server) = signed(&["{}"; 2 * (11 + 9 + 1)]).await;
    for (filter, normal, exact, library) in cases {
        let uploads = filter.is_none().then_some("agIYAw%3D%3D");
        for ignore_spelling in [false, true] {
            for (scope, params) in [
                (None, if ignore_spelling { Some(exact) } else { normal }),
                (Some(Scope::Library), library),
                (Some(Scope::Uploads), uploads),
            ] {
                let options = SearchOptions {
                    filter,
                    scope,
                    ignore_spelling,
                    ..Default::default()
                };
                let result = yt.search("test", options).await;
                if scope.is_some() && params.is_none() {
                    assert!(matches!(result, Err(Error::Invalid(_))), "{options:?}");
                } else {
                    assert!(result.unwrap().is_empty());
                    expected.push((options, params));
                }
            }
        }
    }
    let calls = server.await.unwrap();
    assert_eq!(calls.len(), expected.len());
    for ((_, body), (options, params)) in calls.iter().zip(expected) {
        assert_eq!(
            body.get("params"),
            params.map(Value::from).as_ref(),
            "{options:?}"
        );
    }
}

#[tokio::test]
async fn search_pages_keep_query_filter_and_localized_category() {
    let shelf = |title: &str, token: &str| {
        json!({"musicShelfRenderer":{
            "title":{"runs":[{"text":title}]},"contents":[row("A")],
            "continuations":[{"nextContinuationData":{"continuation":token}}]
        }})
    };
    let first = json!({"contents":{"sectionListRenderer":{"contents":[
        shelf("Песни","songs"),shelf("Исполнители","artists")
    ]}}})
    .to_string();
    let more = json!({"continuationContents":{"musicShelfContinuation":{
        "contents":[row("B"),row("C")]
    }}})
    .to_string();
    let (yt, server) = mock(&[&first, &first, &more, &more, "{}"]).await;
    let options = |filter| SearchOptions {
        filter: Some(filter),
        limit: 1,
        ..Default::default()
    };
    let mut songs = yt.search_page("one", options(Filter::Songs)).await.unwrap();
    let mut artists = yt
        .search_page("two", options(Filter::Artists))
        .await
        .unwrap();
    assert_eq!(songs.items.len(), 1);
    fn check_page(items: &[Card], expected: &[&str]) {
        let hits = items.iter();
        assert_eq!(hits.len(), expected.len());
        for (hit, title) in hits.zip(expected) {
            let Card::Song(song) = hit else { panic!() };
            assert_eq!(song.is_available, Some(false));
            assert_eq!(song.video_id, None);
            assert_eq!(song.title.as_deref(), Some(*title));
        }
    }
    check_page(&songs.items, &["A"]);
    assert!(songs.has_next());
    assert!(artists.next_page().await.unwrap());
    let Card::Artist(artist) = &artists.items[0] else {
        panic!()
    };
    assert_eq!(artist.category.as_deref(), Some("Исполнители"));
    assert_eq!(artist.name.as_deref(), Some("B"));
    assert!(songs.next_page().await.unwrap());
    assert_eq!(songs.items.len(), 2);
    assert_eq!(
        songs.items[1].track().unwrap().category.as_deref(),
        Some("Песни")
    );
    check_page(&songs.items, &["B", "C"]);
    assert!(!songs.has_next());
    assert!(!songs.next_page().await.unwrap());
    let empty = yt.search_page("none", Default::default()).await.unwrap();
    assert!(empty.items.is_empty() && !empty.has_next());
    let calls = server.await.unwrap();
    assert_eq!(calls[1].1, calls[2].1);
    assert_eq!(calls[0].1, calls[3].1);
    assert!(calls[2].0.ends_with("continuation=artists"));
    assert!(calls[3].0.ends_with("continuation=songs"));
}

#[tokio::test]
async fn search_pages_follow_each_matching_shelf_in_order() {
    let shelf = |name: &str| {
        json!({"musicShelfRenderer":{"contents":[row(name)],
        "continuations":[{"nextContinuationData":{"continuation":name}}]}})
    };
    let first = json!({"contents":{"sectionListRenderer":{"contents":[shelf("A"),shelf("B")]}}})
        .to_string();
    let more = |name: &str| {
        json!({"continuationContents":{"musicShelfContinuation":{
            "contents":[row(name)]
        }}})
        .to_string()
    };
    let a = more("a");
    let b = more("b");
    let (yt, server) = mock(&[&first, &a, &b, &first, &a, &b, &first]).await;
    let opts = SearchOptions {
        filter: Some(Filter::Songs),
        ..Default::default()
    };
    let mut pages = yt.search_page("x", opts).await.unwrap();
    assert_eq!(pages.items.len(), 2);
    for name in ["a", "b"] {
        assert!(pages.next_page().await.unwrap());
        assert_eq!(
            pages.items[0].track().unwrap().title.as_deref().unwrap(),
            name
        );
    }
    assert!(!pages.has_next());
    let all = yt.search("x", opts).await.unwrap();
    assert_eq!(
        all.iter()
            .map(|v| v.track().unwrap().title.as_deref().unwrap())
            .collect::<Vec<_>>(),
        ["A", "a", "B", "b"]
    );
    let first_only = yt
        .search("x", SearchOptions { limit: 2, ..opts })
        .await
        .unwrap();
    assert_eq!(first_only.len(), 2);
    assert_eq!(first_only[1].track().unwrap().title.as_deref(), Some("B"));
    let calls = server.await.unwrap();
    assert!(calls[1].0.ends_with("continuation=A"));
    assert!(calls[2].0.ends_with("continuation=B"));
}

#[tokio::test]
async fn standard_youtube_links_resolve_without_network() {
    let (addr, assert_offline) = watch_connections();
    let yt = client(addr, "ru", None, None);
    for (url, expected) in [
        (
            "https://music.youtube.com/watch?feature=share&list=PL_7&v=abc-123&t=45",
            json!({"resultType":"video","videoId":"abc-123","playlistId":"PL_7"}),
        ),
        (
            "http://youtu.be/track?si=test",
            json!({"resultType":"video","videoId":"track"}),
        ),
        (
            "https://youtu.be/x?list=RD1",
            json!({"resultType":"video","videoId":"x","playlistId":"RD1"}),
        ),
        (
            "https://m.youtube.com/shorts/short/",
            json!({"resultType":"video","videoId":"short"}),
        ),
        (
            "https://www.youtube.com/playlist?list=PL%5F123&index=3",
            json!({"resultType":"playlist","playlistId":"PL_123"}),
        ),
        (
            "https://music.youtube.com/browse/VLPL42",
            json!({"resultType":"playlist","playlistId":"PL42"}),
        ),
        (
            "https://music.youtube.com/browse/MPREb12",
            json!({"resultType":"album","browseId":"MPREb12"}),
        ),
        (
            "https://youtube.com/channel/UC123",
            json!({"resultType":"channel","browseId":"UC123"}),
        ),
        (
            "https://music.youtube.com/browse/UC123",
            json!({"resultType":"channel","browseId":"UC123"}),
        ),
    ] {
        let link = yt.resolve_url(url).await.unwrap();
        // Downstream matches written for 1.1.0 must remain exhaustive.
        match &link {
            Link::Video { .. }
            | Link::Playlist { .. }
            | Link::Album { .. }
            | Link::Channel { .. } => {}
        }
        assert_eq!(json!(link), expected);
        let detailed = yt.resolve_url_detailed(url).await.unwrap();
        assert_eq!(json!(detailed), expected);
        assert_eq!(detailed, ResolvedLink::Standard(link));
    }
    assert_offline();
}

#[tokio::test]
async fn podcast_links_are_opt_in_and_keep_their_browse_ids() {
    let (addr, assert_offline) = watch_connections();
    let yt = client(addr, "ru", Some(browser()), None);
    for (id, kind) in [("MPSPshow", "podcast"), ("MPEDvideo", "episode")] {
        let url = format!("https://music.youtube.com/browse/{id}");
        assert!(matches!(yt.resolve_url(&url).await, Err(Error::Invalid(_))));
        assert_eq!(
            json!(yt.resolve_url_detailed(&url).await.unwrap()),
            json!({"resultType":kind,"browseId":id})
        );
    }
    assert_offline();
    let reply = r#"{"endpoint":{"browseEndpoint":{"browseId":"MPSPshow"}}}"#;
    let (yt, server) = mock(&[reply, reply]).await;
    let url = "https://youtube.com/@show";
    assert!(matches!(
        yt.resolve_url(url).await,
        Err(Error::Format("resolve_url.endpoint"))
    ));
    assert_eq!(
        yt.resolve_url_detailed(url).await.unwrap(),
        ResolvedLink::Podcast {
            browse_id: "MPSPshow".into()
        }
    );
    assert_eq!(server.await.unwrap().len(), 2);
}

#[tokio::test]
async fn unsafe_ambiguous_and_incomplete_links_fail_before_any_request() {
    let (addr, assert_offline) = watch_connections();
    let yt = client(addr, "ru", Some(browser()), None);
    for url in [
        "",
        "ftp://music.youtube.com/watch?v=id",
        "javascript:alert(1)",
        "https://youtube.com.invalid/@user",
        "https://evil.youtube.com/watch?v=id",
        "https://music.youtube.com@invalid.example/@user",
        "https://user@youtube.com/@a",
        "https://www.youtube.com:8443/@name",
        "https://youtu.be/",
        "https://youtube.com/watch?v=",
        "https://youtube.com/watch?v=x&v=y",
        "https://youtube.com/watch?v=x&list=",
        "https://youtube.com/playlist?list=",
        "https://youtube.com/watch?v=a%2Fb",
        "https://youtube.com/browse/VL",
        "https://music.youtube.com/browse/MPRE",
        "https://music.youtube.com/browse/MPSP",
        "https://music.youtube.com/browse/MPED",
        "https://youtube.com/channel/",
        "https://youtube.com/@a%2Fb",
        "https://youtube.com/@",
        "https://youtube.com/redirect?q=https://example.invalid/",
        "https://youtube.com/watch?v=a\nb",
        "https://youtu.be/a/b",
        "https://music.youtube.com/browse/FEmusic_home",
    ] {
        assert!(
            matches!(yt.resolve_url(url).await, Err(Error::Invalid(_)))
                && matches!(yt.resolve_url_detailed(url).await, Err(Error::Invalid(_))),
            "{url}"
        );
    }
    assert_offline();
}

#[tokio::test]
async fn channel_names_use_only_the_music_resolver_and_drop_tracking_parameters() {
    let browse = json!({"endpoint":{"browseEndpoint":{"browseId":"UCid"}}}).to_string();
    let watch =
        json!({"endpoint":{"watchEndpoint":{"videoId":"v","playlistId":"PL1"}}}).to_string();
    let echo = json!({"endpoint":{"urlEndpoint":{"url":"https://example.invalid/"}}}).to_string();
    let (yt, server) = signed(&[&browse, &watch, &echo, "429"]).await;
    assert_eq!(
        yt.resolve_url("https://www.youtube.com/@artist.name?si=ignore#fragment")
            .await
            .unwrap(),
        Link::Channel {
            browse_id: "UCid".into()
        }
    );
    assert_eq!(
        yt.resolve_url("https://youtube.com/c/name").await.unwrap(),
        Link::Video {
            video_id: "v".into(),
            playlist_id: Some("PL1".into())
        }
    );
    assert!(matches!(
        yt.resolve_url("https://youtube.com/user/name").await,
        Err(Error::Format(_))
    ));
    assert!(matches!(
        yt.resolve_url("https://music.youtube.com/@artist").await,
        Err(Error::Http(429))
    ));
    let calls = server.await.unwrap();
    assert!(
        calls
            .iter()
            .all(|(path, _)| path.starts_with("/youtubei/v1/navigation/resolve_url?"))
    );
    assert_eq!(calls[0].1["url"], "https://music.youtube.com/@artist.name");
    assert_eq!(calls[1].1["url"], "https://music.youtube.com/c/name");
}

#[tokio::test]
async fn unicode_handles_and_resolved_playlist_ids() {
    let playlist = json!({"endpoint":{"watchPlaylistEndpoint":{"playlistId":"RDau"}}}).to_string();
    let album = json!({"endpoint":{"browseEndpoint":{"browseId":"MPREb1"}}}).to_string();
    let (yt, server) = mock(&[&playlist, &album]).await;
    assert_eq!(
        yt.resolve_url("https://youtube.com/@Музыка").await.unwrap(),
        Link::Playlist {
            playlist_id: "RDau".into()
        }
    );
    assert_eq!(
        yt.resolve_url("https://music.youtube.com/@%D0%AF")
            .await
            .unwrap(),
        Link::Album {
            browse_id: "MPREb1".into()
        }
    );
    let calls = server.await.unwrap();
    assert_eq!(calls[1].1["url"], "https://music.youtube.com/@%D0%AF");
}

#[tokio::test]
async fn search_corrections_distinguish_suggestions_from_rewritten_queries() {
    let page = |notice: Value| {
        json!({"contents":{"sectionListRenderer":{"contents":[
            {"itemSectionRenderer":{"contents":[notice]}},
            {"musicShelfRenderer":{"title":{"runs":[{"text":"Песни"}]},"contents":[row("Track")]}}
        ]}}})
        .to_string()
    };
    let suggestion = page(
        json!({"didYouMeanRenderer":{"correctedQuery":{"runs":[{"text":"К"},{"text":"ино","bold":true}]}}}),
    );
    let applied = page(
        json!({"showingResultsForRenderer":{"originalQuery":{"simpleText":"other"},"correctedQuery":{"simpleText":"Кино"}}}),
    );
    let (yt, server) = mock(&[&suggestion, &applied, &applied, &applied]).await;
    let opts = SearchOptions {
        filter: Some(Filter::Songs),
        ..Default::default()
    };
    let hint = yt.search_with_corrections("Кно", opts).await.unwrap();
    assert_eq!(
        json!(hint.correction),
        json!({"query":"Кино","applied":false})
    );
    let fixed = yt.search_with_corrections("Кно", opts).await.unwrap();
    assert_eq!(fixed.query, "Кно");
    assert_eq!(
        json!(fixed.correction),
        json!({"query":"Кино","applied":true})
    );
    assert_eq!(
        fixed.results[0].track().unwrap().title.as_deref().unwrap(),
        "Track"
    );
    assert_eq!(fixed.results, yt.search("Кно", opts).await.unwrap());
    assert_eq!(
        fixed.results,
        yt.search_page("Кно", opts).await.unwrap().items
    );
    let calls = server.await.unwrap();
    assert_eq!(calls.len(), 4);
    assert!(calls.iter().all(|(_, body)| body == &calls[0].1));
}

#[tokio::test]
async fn spelling_uses_the_requested_tab_and_keeps_empty_and_exact_searches() {
    let tab = |items: Value| json!({"tabRenderer":{"content":{"sectionListRenderer":{"contents":items}}}});
    let tabs = json!({"contents":{"tabbedSearchResultsRenderer":{"tabs":[
        tab(json!([{"showingResultsForRenderer":{"correctedQuery":{"simpleText":"Wrong tab"}}}])),
        tab(json!([])), {"tabRenderer":{"selected":true,"content":{"sectionListRenderer":{"contents":[
            {"didYouMeanRenderer":{"navigationEndpoint":{"searchEndpoint":{"query":"Music"}}}}
        ]}}}}
    ]}}}).to_string();
    let exact = json!({"contents":{"sectionListRenderer":{"contents":[{"didYouMeanRenderer":{
        "correctedQuery":{"runs":[{"text":" "}]}
    }}]}}})
    .to_string();
    let (addr, server) = serve(&[&tabs, &exact, "{}"], "en", Some("SAPISIDHASH")).await;
    let yt = client(addr, "en", Some(browser()), None);
    let library = yt
        .search_with_corrections(
            "Musc",
            SearchOptions {
                scope: Some(Scope::Library),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        json!(library.correction),
        json!({"query":"Music","applied":false})
    );
    assert!(library.results.is_empty());
    let opts = SearchOptions {
        ignore_spelling: true,
        ..Default::default()
    };
    for query in ["Music", "nothing"] {
        let hits = yt.search_with_corrections(query, opts).await.unwrap();
        assert_eq!(
            hits,
            SearchResults {
                query: query.into(),
                correction: None,
                results: vec![]
            }
        );
    }
    let calls = server.await.unwrap();
    assert_eq!(calls[1].1["params"], "EhGKAQ4IARABGAEgASgAOAFAAUICCAE%3D");
}

#[tokio::test]
async fn corrected_search_paginates_without_reissuing_the_correction() {
    let first = json!({"contents":{"sectionListRenderer":{"contents":[
        {"showingResultsForRenderer":{"correctedQueryEndpoint":{"searchEndpoint":{"query":"Right"}}}},
        {"musicShelfRenderer":{"contents":[row("A")],"continuations":[{"nextContinuationData":{"continuation":"more"}}]}}
    ]}}}).to_string();
    let more = json!({"continuationContents":{"musicShelfContinuation":{"contents":[row("B")]}}})
        .to_string();
    let (yt, server) = mock(&[&first, &more]).await;
    let result = yt
        .search_with_corrections(
            "Rigt",
            SearchOptions {
                filter: Some(Filter::Songs),
                limit: 2,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        json!(result.correction),
        json!({"query":"Right","applied":true})
    );
    assert_eq!(
        result.results[1].track().unwrap().title.as_deref().unwrap(),
        "B"
    );
    let calls = server.await.unwrap();
    assert_eq!(calls[0].1["query"], "Rigt");
    assert_eq!(calls[1].1, calls[0].1);
    assert!(calls[1].0.ends_with("continuation=more"));
}

#[tokio::test]
async fn library_search_skips_empty_categories_but_rejects_invalid_contents() {
    let page =
        |rows: Value| json!({"contents":{"sectionListRenderer":{"contents":rows}}}).to_string();
    let mut empty =
        json!({"musicShelfRenderer":{"title":{"runs":[{"text":"Albums"}]},"shelfDivider":{}}});
    let songs =
        json!({"musicShelfRenderer":{"title":{"runs":[{"text":"Songs"}]},"contents":[row("A")]}});
    let mixed = page(json!([songs, empty]));
    let none = page(json!([empty]));
    empty["musicShelfRenderer"]["contents"] = json!(false);
    let broken = page(json!([empty]));
    let (yt, server) = signed(&[&mixed, &none, &broken]).await;
    let options = SearchOptions {
        scope: Some(Scope::Library),
        ..Default::default()
    };
    assert_eq!(yt.search("a", options).await.unwrap().len(), 1);
    assert!(yt.search("b", options).await.unwrap().is_empty());
    assert!(matches!(
        yt.search("c", options).await,
        Err(Error::Format(_))
    ));
    assert_eq!(server.await.unwrap().len(), 3);
}

#[tokio::test]
async fn reliability_search_rejects_broken_shapes_and_preserves_known_empty_results() {
    let shelf =
        |rows: Value| json!({"contents":{"sectionListRenderer":{"contents":rows}}}).to_string();
    let unknown = shelf(json!([{"newSearchRenderer":{}}]));
    let invalid = shelf(
        json!([{"musicShelfRenderer":{"contents":[{"musicResponsiveListItemRenderer":{"flexColumns":false}}]}}]),
    );
    let empty = shelf(json!([{"itemSectionRenderer":{"contents":[{"messageRenderer":{}}]}}]));
    let (yt, server) = mock(&[
        r#"{"unexpected":{"private":"secret-body"}}"#,
        &unknown,
        &invalid,
        &empty,
        "{}",
        r#"{"contents":[{"searchSuggestionsSectionRenderer":{"contents":{}}}]}"#,
        r#"{"contents":[]}"#,
    ])
    .await;
    for _ in 0..3 {
        let err = yt
            .search("private-query", Default::default())
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Format(_)));
        let msg = format!("{err} {err:?}");
        assert!(!msg.contains("private-query") && !msg.contains("secret-body"));
    }
    for _ in 0..2 {
        assert!(yt.search("a", Default::default()).await.unwrap().is_empty());
    }
    assert!(matches!(
        yt.get_search_suggestions("a").await,
        Err(Error::Format(_))
    ));
    assert!(yt.get_search_suggestions("a").await.unwrap().is_empty());
    assert_eq!(server.await.unwrap().len(), 7);
}

#[tokio::test]
async fn reliability_search_retries_the_same_page_after_login_or_format_errors() {
    let first=json!({"contents":{"sectionListRenderer":{"contents":[{"musicShelfRenderer":{
        "contents":[row("A")],"continuations":[{"reloadContinuationData":{}},{"nextContinuationData":{"continuation":"private-token"}}]
    }}]}}}).to_string();
    let expired = r#"{"responseContext":{"mainAppWebResponseContext":{"loggedOut":true}}}"#;
    let bad = r#"{"continuationContents":{"musicShelfContinuation":{"contents":[{"musicResponsiveListItemRenderer":{}}]}}}"#;
    let last = json!({"continuationContents":{"musicShelfContinuation":{"contents":[row("B")]}}})
        .to_string();
    let (yt, server) = signed(&[&first, expired, bad, "drop", &last]).await;
    let mut page = yt
        .search_page(
            "q",
            SearchOptions {
                filter: Some(Filter::Songs),
                scope: Some(Scope::Library),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(page.has_next());
    assert!(matches!(page.next_page().await, Err(Error::SessionExpired)));
    assert!(matches!(page.next_page().await, Err(Error::Format(_))));
    let err = page.next_page().await.unwrap_err();
    assert!(matches!(&err, Error::Network(source) if source.url().is_none()));
    let msg = format!("{err:?} {err}");
    for secret in [
        "private-token",
        "music.youtube.com",
        "SAPISIDHASH",
        "__Secure-3PAPISID",
    ] {
        assert!(!msg.contains(secret));
    }
    assert_eq!(
        page.items[0].track().unwrap().title.as_deref().unwrap(),
        "A"
    );
    assert!(page.next_page().await.unwrap());
    assert_eq!(
        page.items[0].track().unwrap().title.as_deref().unwrap(),
        "B"
    );
    assert!(!page.has_next());
    let calls = server.await.unwrap();
    assert_eq!(calls.len(), 5);
    assert!(calls[1..].iter().all(|request| request == &calls[1]));
}

#[tokio::test]
async fn reliability_suggestions_keep_secondary_layout_when_first_group_is_empty() {
    let page = json!({"contents":[{
        "searchSuggestionsSectionRenderer":{"contents":[]},
        "sectionListRenderer":{"contents":[{"musicShelfRenderer":{"contents":[
            {"searchSuggestionRenderer":{"navigationEndpoint":{"searchEndpoint":{"query":"music"}}}}
        ]}}]}
    }]})
    .to_string();
    let (yt, server) = mock(&[&page]).await;
    assert_eq!(
        yt.get_search_suggestions("m")
            .await
            .unwrap()
            .into_iter()
            .map(|s| s.text)
            .collect::<Vec<_>>(),
        vec!["music"]
    );
    assert_eq!(server.await.unwrap().len(), 1);
}

#[tokio::test]
async fn reliability_unknown_rows_do_not_end_a_search_silently() {
    let first = json!({"contents":{"sectionListRenderer":{"contents":[{"musicShelfRenderer":{
        "contents":[row("ok")],"continuations":[{"nextContinuationData":{"continuation":"more"}}]
    }}]}}})
    .to_string();
    let bad = r#"{"continuationContents":{"musicShelfContinuation":{"contents":[{"renamedRenderer":{"title":"ignored"}}]}}}"#;
    let empty = r#"{"continuationContents":{"musicShelfContinuation":{"contents":[]}}}"#;
    let (yt, server) = mock(&[&first, bad, empty]).await;
    let mut page = yt
        .search_page(
            "x",
            SearchOptions {
                filter: Some(Filter::Songs),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(matches!(page.next_page().await, Err(Error::Format(_))));
    assert!(!page.next_page().await.unwrap());
    assert_eq!(
        page.items[0].track().unwrap().title.as_deref().unwrap(),
        "ok"
    );
    let calls = server.await.unwrap();
    assert_eq!(calls[1], calls[2]);
}

#[tokio::test]
async fn top_results_keep_album_playlist_and_episode_links() {
    let card = |label, id, meta: Value| {
        json!({"musicCardShelfRenderer":{
            "title":{"runs":[{"text":"Title","navigationEndpoint":{"browseEndpoint":{"browseId":id}}}]},
            "subtitle":{"runs":[{"text":label},{"text":" • "},meta,{"text":" • "},{"text":"Show"}]}
        }})
    };
    let mut album = card("Альбом", "MPRE1", json!({"text":"2025"}));
    let head = &mut album["musicCardShelfRenderer"];
    head["header"] = json!({"musicCardShelfHeaderBasicRenderer":{"title":{"runs":[{"text":"Лучший "},{"text":"результат"}]}}});
    head["buttons"] =
        json!([{},{"buttonRenderer":{"command":{"watchPlaylistEndpoint":{"playlistId":"OLA1"}}}}]);
    head["subtitle"]["runs"][4]["text"] = json!("1:02:03");
    head["contents"] =
        json!([{"messageRenderer":{"text":{"runs":[{"text":"Tracks"}]}}},row("Song")]);
    let playlist = card("Lista de reproducción", "VLmix", json!({"text":"Owner"}));
    let mut episode = card("выпуск", "MPED1", json!({"text":"Monday"}));
    episode["musicCardShelfRenderer"]["thumbnailOverlay"] = json!({
        "musicItemThumbnailOverlayRenderer":{"content":{"musicPlayButtonRenderer":{
            "playNavigationEndpoint":{"watchEndpoint":{"videoId":"episode"}}
        }}}
    });
    let page = json!({"contents":{"sectionListRenderer":{"contents":[album,playlist,episode]}}})
        .to_string();
    let (yt, server) = mock(&[&page]).await;
    let hits = yt.search("Title", Default::default()).await.unwrap();
    let [
        Card::Album(album),
        song,
        Card::Playlist(list),
        Card::Episode(episode),
    ] = hits.as_slice()
    else {
        panic!("unexpected top result types");
    };
    assert_eq!(album.category.as_deref(), Some("Лучший результат"));
    assert_eq!(list.category, None);
    assert_eq!(album.audio_playlist_id.as_deref(), Some("OLA1"));
    assert_eq!(album.year.as_deref(), Some("2025"));
    assert_eq!(album.duration_seconds, Some(3723));
    assert_eq!(song.track().unwrap().category.as_deref(), Some("Tracks"));
    assert_eq!(list.playlist_id.as_deref(), Some("mix"));
    assert_eq!(list.authors[0].name.as_deref(), Some("Owner"));
    assert_eq!(episode.video_id.as_deref(), Some("episode"));
    assert_eq!(episode.date.as_deref(), Some("Monday"));
    assert_eq!(
        episode.podcast.as_ref().unwrap().name.as_deref(),
        Some("Show")
    );
    server.await.unwrap();
}

#[tokio::test]
async fn upload_search_reads_only_the_uploads_tab_and_uses_the_title_link() {
    let mut artist = row("Artist");
    artist["musicResponsiveListItemRenderer"]["navigationEndpoint"] =
        json!({"browseEndpoint":{"browseId":"upload_artist_1"}});
    let mut album = row("Album");
    let data = &mut album["musicResponsiveListItemRenderer"];
    data["navigationEndpoint"] = json!({"browseEndpoint":{"browseId":"upload_album_1"}});
    data["flexColumns"][1]["musicResponsiveListItemFlexColumnRenderer"]["text"]["runs"] =
        json!([{"text":"Album"},{},{"text":"Artist"},{},{"text":"2025"}]);
    let mut song = row("Song");
    song["musicResponsiveListItemRenderer"]["flexColumns"][0]["musicResponsiveListItemFlexColumnRenderer"]
        ["text"]["runs"][0]["navigationEndpoint"] =
        json!({"watchEndpoint":{"videoId":"private-track"}});
    let page = json!({"contents":{"tabbedSearchResultsRenderer":{"tabs":[{},{},{
        "tabRenderer":{"content":{"sectionListRenderer":{"contents":[
            {"musicShelfRenderer":{"contents":[artist,album,song]}}
        ]}}}
    }]}}})
    .to_string();
    let (yt, server) = signed(&[&page]).await;
    let options = SearchOptions {
        scope: Some(Scope::Uploads),
        ..Default::default()
    };
    let hits = yt.search("mix", options).await.unwrap();
    let [Card::Artist(artist), Card::Album(album), Card::Song(song)] = hits.as_slice() else {
        panic!("unexpected upload types");
    };
    assert_eq!(artist.browse_id.as_deref(), Some("upload_artist_1"));
    assert_eq!(album.artist.as_deref(), Some("Artist"));
    assert_eq!(album.release_date.as_deref(), Some("2025"));
    assert_eq!(song.video_id.as_deref(), Some("private-track"));
    assert_eq!(song.artists[0].name.as_deref(), Some("Artist"));
    server.await.unwrap();
}

#[tokio::test]
async fn suggestion_removal_reports_each_feedback_result() {
    let suggestions = ["a", "b"].map(|token| Suggestion {
        from_history: true,
        feedback_token: Some(token.into()),
        ..Default::default()
    });
    let (yt, server) = signed(&[
        r#"{"feedbackResponses":[{"isProcessed":true},{"isProcessed":false}]}"#,
        r#"{"feedbackResponses":[{}]}"#,
    ])
    .await;
    let result = yt
        .remove_search_suggestions_detailed(&suggestions, Some(&[1, 0]))
        .await
        .unwrap();
    assert_eq!(
        result.iter().map(|r| r.is_processed).collect::<Vec<_>>(),
        [Some(true), Some(false)]
    );
    let missing = yt
        .remove_search_suggestions_detailed(&suggestions, None)
        .await
        .unwrap();
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].is_processed, None);
    assert_eq!(
        server.await.unwrap()[0].1["feedbackTokens"],
        json!(["b", "a"])
    );
}

#[tokio::test]
async fn search_keeps_numeric_artists_and_reads_all_badges() {
    let mut items = Vec::new();

    let artists = ["50 Cent", "3 Doors Down", "21 Savage", "1999", "Maroon 5"];
    for artist in artists {
        let mut item = row("Song");
        let data = &mut item["musicResponsiveListItemRenderer"];
        data["flexColumns"][1]["musicResponsiveListItemFlexColumnRenderer"]["text"]["runs"] =
            json!([{"text":artist},{"text":" • "},{"text":"1,5 млн просмотров"}]);
        data["badges"] = json!([
            {"musicInlineBadgeRenderer":{"accessibilityData":{"accessibilityData":{"label":"Other"}}}},
            {"musicInlineBadgeRenderer":{"icon":{"iconType":"MUSIC_EXPLICIT_BADGE"}}},
            {"liveBadgeRenderer":{}}
        ]);
        items.push(item);
    }
    let mut other = row("Other");
    let v = &mut other["musicResponsiveListItemRenderer"];
    v["badges"] = json!([items[0]["musicResponsiveListItemRenderer"]["badges"][0]]);
    v["flexColumns"][1]["musicResponsiveListItemFlexColumnRenderer"]["text"]["runs"] =
        json!([{"text":"1:02:03:04"}]);
    items.push(other);
    let page = json!({"contents":{"sectionListRenderer":{"contents":[
        {"musicShelfRenderer":{"contents":items}}
    ]}}})
    .to_string();
    let (yt, server) = mock(&[&page, &page]).await;
    let opts = |f| SearchOptions {
        filter: Some(f),
        ..Default::default()
    };
    let songs = yt.search("x", opts(Filter::Songs)).await.unwrap();
    for (item, name) in songs.iter().zip(artists) {
        let song = item.track().unwrap();
        assert_eq!(song.artists[0].name.as_deref(), Some(name));
        assert_eq!(song.views.as_deref(), Some("1,5 млн"));
        assert!(song.year.is_none());
        assert_eq!(song.is_explicit, Some(true));
    }
    let other = songs[artists.len()].track().unwrap();
    assert_eq!(other.is_explicit, Some(false));
    assert!(other.duration_seconds.is_none());
    let episodes = yt.search("x", opts(Filter::Episodes)).await.unwrap();
    assert!(matches!(&episodes[0],Card::Episode(e) if e.live == Some(true)));
    server.await.unwrap();
}

#[tokio::test]
async fn localized_top_cards_and_short_category_names() {
    for (lang, label) in [
        ("ar", "قائمة التشغيل"),
        ("ur", "پروفائل"),
        ("ja", "新しい種類"),
    ] {
        let page = json!({"contents":{"sectionListRenderer":{"contents":[
            {"musicCardShelfRenderer":{"title":{"runs":[{"text":"Name"}]},"subtitle":{"runs":[{"text":label}]}}}
        ]}}}).to_string();
        let (addr, server) = serve(&[&page], lang, None).await;
        let hits = client(addr, lang, None, None)
            .search("x", Default::default())
            .await
            .unwrap();
        assert!(matches!(
            (lang, &hits[0]),
            ("ar", Card::Playlist(_)) | ("ur", Card::Profile(_)) | ("ja", Card::Unknown(_))
        ));
        server.await.unwrap();
    }
    let shelf = |name: &str| json!({"musicShelfRenderer":{"title":{"simpleText":name},"contents":[row(name)]}});
    let page =
        json!({"contents":{"sectionListRenderer":{"contents":[shelf("曲"),shelf("作曲家")]}}})
            .to_string();
    let single =
        json!({"contents":{"sectionListRenderer":{"contents":[shelf("作曲家")]}}}).to_string();
    let (addr, server) = serve(&[&page, &single], "ja", None).await;
    let client = client(addr, "ja", None, None);
    let opts = SearchOptions {
        filter: Some(Filter::Songs),
        ..Default::default()
    };
    assert_eq!(client.search("x", opts).await.unwrap().len(), 1);
    assert!(client.search("x", opts).await.unwrap().is_empty());
    server.await.unwrap();
}

#[tokio::test]
async fn suggestions_keep_order_across_sections_and_shelves() {
    let entry = |s: &str| json!({"searchSuggestionRenderer":{"navigationEndpoint":{"searchEndpoint":{"query":s}}}});
    let shelf = |s: &str| json!({"musicShelfRenderer":{"contents":[entry(s)]}});
    let value = json!({"contents":[{"searchSuggestionsSectionRenderer":{"contents":[entry("first")]}},{"unknown":{}},{"sectionListRenderer":{"contents":[shelf("second"),shelf("third")]}}]});
    let (yt, server) = mock(&[&value.to_string()]).await;
    let items = yt.get_search_suggestions("query").await.unwrap();
    assert_eq!(
        items.iter().map(|v| v.text.as_str()).collect::<Vec<_>>(),
        ["first", "second", "third"]
    );
    server.await.unwrap();
}

#[tokio::test]
async fn mixed_search_distinguishes_user_channels() {
    let channel = |kind: &str| json!({"browseEndpoint":{"browseId":"UCtest","browseEndpointContextSupportedConfigs":{"browseEndpointContextMusicConfig":{"pageType":kind}}}});
    let mut user = row("Profile");
    user["musicResponsiveListItemRenderer"]["navigationEndpoint"] =
        channel("MUSIC_PAGE_TYPE_USER_CHANNEL");
    let mut artist = row("Artist");
    artist["musicResponsiveListItemRenderer"]["flexColumns"][0]["musicResponsiveListItemFlexColumnRenderer"]
        ["text"]["runs"][0]["navigationEndpoint"] = channel("MUSIC_PAGE_TYPE_ARTIST");
    let top = json!({"musicCardShelfRenderer":{"title":{"runs":[{"text":"Profile","navigationEndpoint":channel("MUSIC_PAGE_TYPE_USER_CHANNEL")}]}}});
    let page=json!({"contents":{"sectionListRenderer":{"contents":[top,{"musicShelfRenderer":{"contents":[user,artist]}}]}}}).to_string();
    let mut other = row("Untyped");
    other["musicResponsiveListItemRenderer"]["navigationEndpoint"] =
        json!({"browseEndpoint":{"browseId":"UCother"}});
    let untyped = json!({"contents":{"sectionListRenderer":{"contents":[{"musicShelfRenderer":{"contents":[other]}}]}}}).to_string();
    let (yt, server) = mock(&[&page, &page, &page, &untyped, &untyped]).await;
    let hits = yt.search("name", Default::default()).await.unwrap();
    assert!(matches!(
        hits.as_slice(),
        [Card::Profile(_), Card::Profile(_), Card::Artist(_)]
    ));
    let search = |filter| {
        yt.search(
            "name",
            SearchOptions {
                filter,
                ..Default::default()
            },
        )
    };
    assert!(matches!(
        search(Some(Filter::Artists)).await.unwrap().as_slice(),
        [Card::Artist(_)]
    ));
    assert!(matches!(
        search(Some(Filter::Profiles)).await.unwrap().as_slice(),
        [Card::Profile(_), Card::Profile(_)]
    ));
    assert!(matches!(
        search(None).await.unwrap().as_slice(),
        [Card::Artist(_)]
    ));
    assert!(matches!(
        search(Some(Filter::Profiles)).await.unwrap().as_slice(),
        [Card::Profile(_)]
    ));
    server.await.unwrap();
}

#[tokio::test]
async fn search_report_keeps_good_hits_and_counts_bad_rows_across_pages() {
    let bad = json!({"musicResponsiveListItemRenderer":{}});
    let first = json!({"contents":{"sectionListRenderer":{"contents":[
        {"musicCardShelfRenderer":{}},
        {"musicShelfRenderer":{"contents":[row("First"),bad,{"futureRenderer":{}}],
            "continuations":[{"nextContinuationData":{"continuation":"more"}}]}}
    ]}}})
    .to_string();
    let last = json!({"continuationContents":{"musicShelfContinuation":{
        "contents":[bad,row("Last"),{"messageRenderer":{}}]}}})
    .to_string();
    let (yt, server) = mock(&[&first, &first, &last, &first, "{}"]).await;
    let options = || SearchOptions {
        filter: Some(Filter::Songs),
        limit: 5,
        ..Default::default()
    };
    assert!(matches!(
        yt.search("x", options()).await,
        Err(Error::Format(_))
    ));
    let report = yt.search_with_report("x", options()).await.unwrap();
    assert_eq!(report.skipped, 4);
    assert_eq!(report.first_issue, Some("search.subtitle"));
    let titles: Vec<_> = report
        .value
        .iter()
        .map(|r| r.track().unwrap().title.as_deref().unwrap())
        .collect();
    assert_eq!(titles, ["First", "Last"]);
    assert!(matches!(
        yt.search_with_report("x", options()).await,
        Err(Error::Format(_))
    ));
    assert_eq!(server.await.unwrap().len(), 5);
}

#[tokio::test]
async fn filtered_and_upload_search_validate_continuations_on_every_page() {
    for uploads in [false, true] {
        let opts = SearchOptions {
            filter: (!uploads).then_some(Filter::Songs),
            scope: uploads.then_some(Scope::Uploads),
            limit: 4,
            ..Default::default()
        };
        let page = |tokens: Value, items: Value| {
            let content = json!({"sectionListRenderer":{"contents":[{"musicShelfRenderer":{
                "title":{"simpleText":"Песни"},"contents":items,"continuations":tokens
            }}]}});
            if uploads {
                json!({"contents":{"tabbedSearchResultsRenderer":{"tabs":[{},{},{"tabRenderer":{"content":content}}]}}})
            } else {
                json!({"contents":content})
            }.to_string()
        };
        let broken = page(json!([{"nextContinuationData":{}}]), json!([row("A")]));
        let first = page(json!([]), json!([row("A"), more_rows("one")]));
        let invalid = json!({"continuationContents":{"musicShelfContinuation":{
            "contents":[row("B")],"continuations":[{"nextContinuationData":{"continuation":" "}}]
        }}})
        .to_string();
        let middle=json!({"continuationContents":{"musicShelfContinuation":{
            "contents":[row("B")],"continuations":[{"nextContinuationData":{"continuation":"two"}},{"reloadContinuationData":{}}]
        }}}).to_string();
        let end = appended(json!([row("C")]));
        let (yt, server) = signed(&[&broken, &broken, &first, &invalid, &middle, &end]).await;
        assert!(matches!(
            yt.search("q", opts).await,
            Err(Error::Format("pagination.continuation"))
        ));
        assert!(matches!(
            yt.search_page("q", opts).await,
            Err(Error::Format("pagination.continuation"))
        ));
        let mut pager = yt.search_page("q", opts).await.unwrap();
        assert!(matches!(
            pager.next_page().await,
            Err(Error::Format("pagination.continuation"))
        ));
        assert_eq!(pager.pages_loaded(), 1);
        pager.load_all().await.unwrap();
        assert_eq!(
            pager
                .items
                .iter()
                .map(|v| v.track().unwrap().title.as_deref().unwrap())
                .collect::<Vec<_>>(),
            ["A", "B", "C"]
        );
        let calls = server.await.unwrap();
        assert_eq!(calls[3].1["continuation"], "one");
        assert_eq!(calls[4].1["continuation"], "one");
        assert!(calls[5].0.ends_with("continuation=two"));
        assert_eq!(calls[5].1["query"], "q");
    }
}

#[tokio::test]
async fn search_keeps_split_titles_and_link_ids() {
    let playlist = json!({"musicCardShelfRenderer":{
        "title":{"runs":[{"text":"Road ","navigationEndpoint":{"browseEndpoint":{"browseId":"VLPL1"}}},{"text":"trip"}]},
        "subtitle":{"runs":[{"text":"Playlist"},{"text":" • "},{"text":"Owner"}]}
    }});
    let single = json!({"musicCardShelfRenderer":{
        "title":{"runs":[{"text":"One "},{"text":"more","navigationEndpoint":{"watchEndpoint":{"videoId":"second"}}}]},
        "subtitle":{"runs":[{"text":"Песня"}]}
    }});
    let top =
        json!({"contents":{"sectionListRenderer":{"contents":[playlist,single]}}}).to_string();
    let mut song = row("Road ");
    song["musicResponsiveListItemRenderer"]["flexColumns"][0]["musicResponsiveListItemFlexColumnRenderer"]["text"]["runs"]
        .as_array_mut().unwrap().push(json!({"text":"trip","navigationEndpoint":{"watchEndpoint":{"videoId":"v"}}}));
    let songs=json!({"contents":{"sectionListRenderer":{"contents":[{"musicShelfRenderer":{"contents":[song]}}]}}}).to_string();
    let (yt, server) = mock(&[&top, &songs]).await;
    let items = yt.search("x", Default::default()).await.unwrap();
    let Card::Playlist(item) = &items[0] else {
        panic!()
    };
    assert_eq!(item.title.as_deref(), Some("Road trip"));
    assert_eq!(item.playlist_id.as_deref(), Some("PL1"));
    let top_song = items[1].track().unwrap();
    assert_eq!(top_song.title.as_deref(), Some("One more"));
    assert_eq!(top_song.video_id.as_deref(), Some("second"));
    let songs = yt
        .search(
            "x",
            SearchOptions {
                filter: Some(Filter::Songs),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let hit = songs[0].track().unwrap();
    assert_eq!(hit.title.as_deref(), Some("Road trip"));
    assert_eq!(hit.video_id.as_deref(), Some("v"));
    server.await.unwrap();
}
