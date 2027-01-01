//! Authenticated reads and account changes.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// Check library ordering, history, recommendations and uploads. Requests
// with invalid arguments or missing credentials must fail before sending.

use super::*;

#[tokio::test]
async fn library_reads_playlist_links_from_play_commands_including_the_first_tile() {
    let play = json!({"musicTwoRowItemRenderer":{"title":{"runs":[{"text":"First"}]},
        "navigationEndpoint":{"watchEndpoint":{"playlistId":"one"}}}});
    let browse = json!({"musicTwoRowItemRenderer":{"title":{"runs":[{"text":"Second",
        "navigationEndpoint":{"browseEndpoint":{"browseId":"VLtwo"}}}]},
        "navigationEndpoint":{"watchPlaylistEndpoint":{"playlistId":"other"}}}});
    let title = json!({"musicTwoRowItemRenderer":{"title":{"runs":[{"text":"Third",
        "navigationEndpoint":{"watchPlaylistEndpoint":{"playlistId":"three"}}}]}}});
    let page = sections(json!([{"gridRenderer":{"items":[play,browse,title]}}])).to_string();
    let broken = sections(json!([{"gridRenderer":{"items":[browse,{"musicTwoRowItemRenderer":{"navigationEndpoint":{"watchEndpoint":{"playlistId":""}}}}]}}])).to_string();
    let (yt, server) = signed(&[&page, &broken]).await;
    let items = yt.get_library_playlists(None).await.unwrap();
    assert_eq!(
        items
            .iter()
            .filter_map(|p| p.playlist_id.as_deref())
            .collect::<Vec<_>>(),
        ["one", "two", "three"]
    );
    assert!(matches!(
        yt.get_library_playlists(None).await,
        Err(Error::Format("playlist.browseId"))
    ));
    server.await.unwrap();
}

#[tokio::test]
async fn invalid_catalog_and_account_inputs_do_not_send_requests() {
    let (addr, assert_offline) = watch_connections();
    let yt = client(addr, "ru", Some(browser()), None);
    assert!(matches!(
        yt.search("  ", Default::default()).await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        yt.get_song(" ", None).await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        yt.rate_song("a b", LikeStatus::Like).await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        yt.get_watch_playlist(WatchOptions {
            video_id: Some(" "),
            ..Default::default()
        })
        .await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        yt.get_album("MPRE ").await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        yt.get_artist("MPLA").await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        yt.get_podcast("MPSP", Some(1)).await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        yt.get_episode("MPED ").await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        yt.subscribe_artist(" ").await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        yt.unsubscribe_artists(&[]).await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        yt.unsubscribe_artists(&["UC1", " "]).await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        yt.delete_upload_entity(" ").await,
        Err(Error::Invalid(_))
    ));
    assert_offline();
}

#[tokio::test]
async fn signed_home_and_artist_preferences() {
    let header = json!({"accountName":{"runs":[{"text":"Account"}]},"accountPhoto":{"thumbnails":[{"url":"photo"}]}});
    let info = json!({"actions":[{"notice":{}},{"openPopupAction":{"popup":{"multiPageMenuRenderer":{"header":{"activeAccountHeaderRenderer":header}}}}}]}).to_string();
    let taste = json!({"contents":{"tastebuilderRenderer":{"contents":[{"tastebuilderItemListRenderer":{"contents":[
        {"tastebuilderItemRenderer":{"title":{"runs":[{"text":"A"}]},"selectionFormValue":"a","impressionFormValue":"i"}}
    ]}}]}}}).to_string();
    let (yt, server) = signed(&[
        &info,
        &taste,
        "{}",
        r#"{"status":"STATUS_FAILED"}"#,
        r#"{"status":"OTHER"}"#,
        FIRST,
    ])
    .await;
    let account = yt.get_account_info().await.unwrap();
    assert_eq!(account.account_name, "Account");
    assert_eq!(account.account_photo_url, "photo");
    assert!(account.channel_handle.is_none());
    let profile = yt.get_tasteprofile().await.unwrap();
    assert!(matches!(
        yt.set_tasteprofile(&["unknown"], Some(&profile)).await,
        Err(Error::Invalid("unknown artist"))
    ));
    yt.set_tasteprofile(&["A"], Some(&profile)).await.unwrap();
    assert!(matches!(
        yt.set_tasteprofile(&["A"], Some(&profile)).await,
        Err(Error::Rejected)
    ));
    assert!(matches!(
        yt.set_tasteprofile(&["A"], Some(&profile)).await,
        Err(Error::UnknownOutcome)
    ));
    assert_eq!(yt.get_home(1).await.unwrap().len(), 2);
    let calls = server.await.unwrap();
    assert_eq!(
        calls[2].1["formData"],
        json!({"selectedValues":["a"],"impressionValues":["i"]})
    );
}

#[tokio::test]
async fn history_and_library_feedback_use_the_selected_tokens() {
    let history = sections(json!([{"musicShelfRenderer":{
        "title":{"runs":[{"text":"Today"}]},"contents":[track("Song")]
    }}]))
    .to_string();
    let empty = sections(json!([{"musicShelfRenderer":{"contents":[]}}])).to_string();
    let notice = sections(json!([{"musicNotifierShelfRenderer":{}}])).to_string();
    let (yt, server) = signed(&[
        &history,
        &empty,
        &notice,
        "{}",
        r#"{"feedbackResponses":[{"isProcessed":true},{"isProcessed":false}]}"#,
    ])
    .await;
    assert_eq!(
        yt.get_history().await.unwrap()[0].played.as_deref(),
        Some("Today")
    );
    assert!(yt.get_history().await.unwrap().is_empty());
    assert!(matches!(
        yt.get_history().await,
        Err(Error::Format("section.contents"))
    ));
    yt.remove_history_items(&["x", "y"]).await.unwrap();
    for tokens in [&[][..], &[" "][..]] {
        assert!(matches!(
            yt.edit_song_library_status(tokens).await,
            Err(Error::Invalid(_))
        ));
    }
    let responses = yt
        .edit_song_library_status(&["save", "remove"])
        .await
        .unwrap();
    assert_eq!(
        responses.iter().map(|v| v.is_processed).collect::<Vec<_>>(),
        [Some(true), Some(false)]
    );
    let calls = server.await.unwrap();
    assert_eq!(calls[3].1["feedbackTokens"], json!(["x", "y"]));
    assert_eq!(calls[4].1["feedbackTokens"], json!(["save", "remove"]));
}

#[tokio::test]
async fn library_lists_orders_and_empty_pages() {
    let tile = json!({"musicTwoRowItemRenderer":{"title":{"runs":[{"text":"Title","navigationEndpoint":{"browseEndpoint":{"browseId":"VLPL"}}}]}}});
    let grid = |items: Value| {
        sections(json!([{"itemSectionRenderer":{"contents":[{"gridRenderer":{"items":items}}]}}]))
            .to_string()
    };
    let lists = grid(json!([{}, tile]));
    let albums = grid(json!([tile]));
    let artists = sections(json!([{"musicShelfRenderer":{"contents":[{"musicResponsiveListItemRenderer":{
        "navigationEndpoint":{"browseEndpoint":{"browseId":"UC1","browseEndpointContextSupportedConfigs":{"browseEndpointContextMusicConfig":{"pageType":"FUTURE_CHANNEL"}}}},
        "flexColumns":[{"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"Artist"}]}}},
        {"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"1"},{"text":"5 songs"}]}}}]
    }}]}}])).to_string();
    let none = sections(json!([])).to_string();
    let (yt, server) = signed(&[
        &lists, &albums, &artists, &artists, &lists, &none, &albums, &artists, "{}",
    ])
    .await;
    assert_eq!(
        yt.get_library_playlists(None).await.unwrap()[0]
            .playlist_id
            .as_deref()
            .unwrap(),
        "PL"
    );
    assert_eq!(
        yt.get_library_albums(Some(1), Some(LibraryOrder::AToZ))
            .await
            .unwrap()[0]
            .title
            .as_deref()
            .unwrap(),
        "Title"
    );
    let artists = yt
        .get_library_artists(None, Some(LibraryOrder::ZToA))
        .await
        .unwrap();
    assert_eq!(artists[0].subscribers.as_deref(), Some("15"));
    assert_eq!(artists[0].browse_id.as_deref(), Some("UC1"));
    assert_eq!(artists[0].name.as_deref(), Some("Artist"));
    assert_eq!(
        artists[0].kind(),
        Some(ArtistKind::Unknown("FUTURE_CHANNEL".into()))
    );
    assert_eq!(
        yt.get_library_subscriptions(None, Some(LibraryOrder::RecentlyAdded))
            .await
            .unwrap(),
        artists
    );
    assert_eq!(yt.get_library_podcasts(None, None).await.unwrap().len(), 1);
    assert!(
        yt.get_library_channels(None, None)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        yt.get_library_upload_albums(None, None).await.unwrap()[0]
            .browse_id
            .as_deref()
            .unwrap(),
        "VLPL"
    );
    assert_eq!(
        yt.get_library_upload_artists(None, None).await.unwrap(),
        artists
    );
    assert!(matches!(
        yt.get_library_playlists(None).await,
        Err(Error::Format("library.tabs"))
    ));
    let calls = server.await.unwrap();
    for (i, p) in ["ggMGKgQIARAA", "ggMGKgQIARAB", "ggMGKgQIABAB"]
        .iter()
        .enumerate()
    {
        assert_eq!(calls[i + 1].1["params"], *p);
    }
    assert_eq!(calls[3].1["browseId"], "FEmusic_library_corpus_artists");
    assert_eq!(
        calls[5].1["browseId"],
        "FEmusic_library_non_music_audio_channels_list"
    );
}

#[tokio::test]
async fn validated_songs_retry_incomplete_reads_and_keep_the_longest_response() {
    let page = |rows: Value| {
        sections(json!([{"musicShelfRenderer":{"contents":rows,"continuations":[{"nextContinuationData":{"continuation":"more"}}]}}])).to_string()
    };
    let short = page(json!([track("1")]));
    let long = page(json!([{}, track("1"), track("2")]));
    let last = json!({"continuationContents":{"musicShelfContinuation":{"contents":[track("3")]}}})
        .to_string();
    let (yt, server) = signed(&[&short, &long, &short, &short, &last, &long]).await;
    assert!(matches!(
        yt.get_library_songs(None, true, None).await,
        Err(Error::Invalid("validation requires a limit"))
    ));
    let songs = yt.get_library_songs(Some(3), true, None).await.unwrap();
    assert_eq!(
        songs
            .iter()
            .map(|v| v.title.as_deref().unwrap())
            .collect::<Vec<_>>(),
        ["1", "2", "3"]
    );
    assert_eq!(
        yt.get_library_songs(Some(1), false, None)
            .await
            .unwrap()
            .len(),
        2
    );
    let calls = server.await.unwrap();
    assert!(calls[4].0.ends_with("continuation=more"));
    assert_eq!(calls[5].1, calls[0].1);
}

#[tokio::test]
async fn unavailable_playlists_are_distinct_from_malformed_pages() {
    let missing = r#"{"microformat":{"microformatDataRenderer":{"noindex":true}}}"#;
    let (yt, server) = signed(&[missing, missing, "{}"]).await;
    assert!(matches!(
        yt.get_episodes_playlist(None).await,
        Err(Error::PlaylistUnavailable)
    ));
    assert!(matches!(
        yt.get_playlist("PL", Default::default()).await,
        Err(Error::PlaylistUnavailable)
    ));
    assert!(matches!(
        yt.get_episodes_playlist(None).await,
        Err(Error::Format(_))
    ));
    server.await.unwrap();
}

#[tokio::test]
async fn special_playlists_and_episode_list() {
    let header = json!({"musicResponsiveHeaderRenderer":{"title":{"runs":[{"text":"Mix"}]},"subtitle":{"runs":[{},{},{"text":"2026"}]},
        "description":{"musicDescriptionShelfRenderer":{"description":{"runs":[{"text":"My "},{"text":"list"}]}}}}});
    let page = |content: Value| {
        json!({"microformat":{"microformatDataRenderer":{"noindex":true}},"contents":{"twoColumnBrowseResultsRenderer":{
            "tabs":[{"tabRenderer":{"content":{"sectionListRenderer":{"contents":[header]}}}}],
            "secondaryContents":{"sectionListRenderer":{"contents":[content]}}
        }}})
        .to_string()
    };
    let empty = page(json!({"musicPlaylistShelfRenderer":{}}));
    let episodes = page(
        json!({"musicShelfRenderer":{"contents":[{"musicMultiRowListItemRenderer":{"title":{"runs":[{"text":"Episode"}]}}}]}}),
    );
    let (yt, server) = signed(&[&empty, &empty, &episodes]).await;
    assert!(yt.get_liked_songs(None).await.unwrap().tracks.is_empty());
    assert_eq!(
        yt.get_saved_episodes(Some(5))
            .await
            .unwrap()
            .duration_seconds
            .unwrap(),
        0
    );
    let list = yt.get_episodes_playlist(None).await.unwrap();
    assert_eq!(list.episodes[0].title.as_deref(), Some("Episode"));
    assert_eq!(list.description.as_deref(), Some("My list"));
    assert_eq!(list.privacy(), None);
    let (guest, public) = mock(&[&episodes]).await;
    assert_eq!(
        guest
            .get_episodes_playlist(Some("VLPL"))
            .await
            .unwrap()
            .year
            .as_deref()
            .unwrap(),
        "2026"
    );
    assert_eq!(public.await.unwrap()[0].1["browseId"], "VLPL");
    let calls = server.await.unwrap();
    assert_eq!(
        calls
            .iter()
            .map(|(_, v)| &v["browseId"])
            .collect::<Vec<_>>(),
        ["VLLM", "VLSE", "VLRDPN"]
    );
}

#[tokio::test]
async fn ratings_subscriptions_and_suggestions() {
    let (yt, server) = signed(&[
        "{}",
        "{}",
        "{}",
        "{}",
        "{}",
        "{}",
        "{}",
        r#"{"feedbackResponses":[{"isProcessed":true}]}"#,
    ])
    .await;
    assert!(serde_json::from_str::<LikeStatus>(r#""LIK""#).is_err());
    assert_eq!(
        serde_json::from_str::<LikeStatus>(r#""INDIFFERENT""#).unwrap(),
        LikeStatus::Indifferent
    );
    for rating in [
        LikeStatus::Like,
        LikeStatus::Dislike,
        LikeStatus::Indifferent,
    ] {
        yt.rate_song("v", rating).await.unwrap();
    }
    yt.rate_playlist("PL", LikeStatus::Like).await.unwrap();
    yt.subscribe_artist("UC1").await.unwrap();
    yt.subscribe_artist("UC2").await.unwrap();
    yt.unsubscribe_artists(&["a", "b"]).await.unwrap();
    let suggestions = [
        Suggestion {
            from_history: false,
            feedback_token: Some("not-history".into()),
            ..Default::default()
        },
        Suggestion {
            from_history: true,
            feedback_token: Some("one".into()),
            ..Default::default()
        },
    ];
    assert!(matches!(
        yt.remove_search_suggestions(&suggestions, Some(&[3])).await,
        Err(Error::Invalid("suggestion index"))
    ));
    assert!(
        !yt.remove_search_suggestions(&suggestions, Some(&[0]))
            .await
            .unwrap()
    );
    assert!(
        yt.remove_search_suggestions(&suggestions, None)
            .await
            .unwrap()
    );
    let calls = server.await.unwrap();
    for (i, name) in [
        "like/like",
        "like/dislike",
        "like/removelike",
        "like/like",
        "subscription/subscribe",
        "subscription/subscribe",
        "subscription/unsubscribe",
        "feedback",
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(calls[i].0, format!("/youtubei/v1/{name}?alt=json"));
    }
    assert_eq!(calls[0].1["target"], json!({"videoId":"v"}));
    assert_eq!(calls[3].1["target"], json!({"playlistId":"PL"}));
    assert_eq!(calls[6].1["channelIds"], json!(["a", "b"]));
    assert_eq!(calls[7].1["feedbackTokens"], json!(["one"]));
}

#[tokio::test]
async fn personal_requests_fail_before_network_when_unauthorized() {
    let (addr, assert_offline) = watch_connections();
    let yt = client(addr, "ru", None, None);
    for result in [
        yt.get_saved_episodes(None).await.map(|_| ()),
        yt.get_episodes_playlist(None).await.map(|_| ()),
        yt.get_playlist("VLSE", Default::default())
            .await
            .map(|_| ()),
        yt.get_episodes_playlist(Some("VLRDPN")).await.map(|_| ()),
        yt.get_watch_playlist(WatchOptions {
            playlist_id: Some("VLLM"),
            ..Default::default()
        })
        .await
        .map(|_| ()),
    ] {
        assert!(matches!(result, Err(Error::AuthenticationRequired)));
    }
    for scope in [Scope::Library, Scope::Uploads] {
        let opts = SearchOptions {
            scope: Some(scope),
            ..Default::default()
        };
        assert!(matches!(
            yt.search("x", opts).await,
            Err(Error::AuthenticationRequired)
        ));
    }
    assert!(matches!(
        yt.get_account_info().await,
        Err(Error::AuthenticationRequired)
    ));
    assert!(matches!(
        yt.get_library_albums(None, None).await,
        Err(Error::AuthenticationRequired)
    ));
    assert!(matches!(
        yt.delete_playlist("id").await,
        Err(Error::AuthenticationRequired)
    ));
    assert!(matches!(
        yt.upload_song("absent").await,
        Err(Error::AuthenticationRequired)
    ));
    assert_offline();
}

#[tokio::test]
async fn personal_upload_details_and_deletion() {
    let mut song = track("Upload");
    let v = &mut song["musicResponsiveListItemRenderer"];
    v["fixedColumns"] = json!([{"musicResponsiveListItemFixedColumnRenderer":{"text":{"runs":[{"text":"2:"},{"text":"13"}]}}}]);
    let command = json!({"musicDeletePrivatelyOwnedEntityCommand":{"entityId":"entity"}});
    let confirm =
        json!({"confirmDialogRenderer":{"confirmButton":{"buttonRenderer":{"command":command}}}});
    v["menu"] = json!({"menuRenderer":{"items":[
        {"menuServiceItemRenderer":{"serviceEndpoint":{"queueAddEndpoint":{"queueTarget":{"videoId":"video"}}}}},
        {"menuNavigationItemRenderer":{"navigationEndpoint":{"confirmDialogEndpoint":{"content":confirm}}}},{"otherMenuItem":{}}
    ],"topLevelButtons":[{},{"likeButtonRenderer":{"likeStatus":"LIKE"}}]}});
    let mut data = sections(
        json!([{"musicShelfRenderer":{"contents":[song],"continuations":[{"nextContinuationData":{"continuation":"next"}}]}}]),
    );
    data["header"] = json!({"musicDetailHeaderRenderer":{"title":{"runs":[{"text":"Album"}]},
        "description":{"runs":[{"text":"My "},{"text":"record"}]},
        "menu":{"menuRenderer":{"topLevelButtons":[{"buttonRenderer":{
            "defaultServiceEndpoint":{"likeEndpoint":{"status":"LIKE"}}
        }},{}]}},
        "secondSubtitle":{"runs":[{"text":"1 song"},{},{"text":"2:13"}]}}});
    let first = data.to_string();
    let more =
        json!({"continuationContents":{"musicShelfContinuation":{"contents":[song]}}}).to_string();
    let pair = sections(json!([{"musicShelfRenderer":{"contents":[song,song]}}])).to_string();
    let empty = sections(json!([{"musicShelfRenderer":{"contents":[]}}])).to_string();
    let (yt, server) = signed(&[
        &pair,
        &first,
        &more,
        &first,
        &more,
        "{}",
        &empty,
        r#"{"status":"STATUS_SUCCEEDED"}"#,
        r#"{"error":"denied"}"#,
        r#"{"status":"STATUS_FAILED"}"#,
    ])
    .await;
    let rows = yt.get_library_upload_songs(Some(1), None).await.unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].entity_id.as_deref(), Some("entity"));
    assert_eq!(rows[0].like_status.as_deref(), Some("LIKE"));
    assert_eq!(rows[0].video_id.as_deref(), Some("video"));
    assert_eq!(
        yt.get_library_upload_artist("artist", None)
            .await
            .unwrap()
            .len(),
        2
    );
    let album = yt.get_library_upload_album("album").await.unwrap();
    assert_eq!(album.tracks.len(), 2);
    assert_eq!(album.duration_seconds, Some(266));
    assert_eq!(album.track_count, Some(1));
    assert_eq!(album.description.as_deref(), Some("My record"));
    assert_eq!(album.like_status.as_deref(), Some("INDIFFERENT"));
    assert!(matches!(
        yt.delete_upload_entity("FEmusic_library_privately_owned_release_detail")
            .await,
        Err(Error::Invalid("entity ID"))
    ));
    yt.delete_upload_entity("entity").await.unwrap();
    yt.delete_upload_entity("FEmusic_library_privately_owned_release_detailalbum")
        .await
        .unwrap();
    for id in ["denied", "failed"] {
        assert!(matches!(
            yt.delete_upload_entity(id).await,
            Err(Error::Rejected)
        ));
    }
    let calls = server.await.unwrap();
    assert_eq!(calls.len(), 10);
    assert!(calls[4].0.ends_with("continuation=next"));
    assert_eq!(calls[4].1["browseId"], "album");
    assert_eq!(calls[5].1["entityId"], "entity");
    assert_eq!(calls[7].1["entityId"], "album");
}

#[tokio::test]
async fn upload_checks_size_host_and_final_status() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("size.mp3");
    let (yt, server) = signed(&[
        "foreign", "start", "409", "start", "done", "400", "start", "done", "start", "409", "500",
        "start", "500",
    ])
    .await;
    assert!(matches!(
        yt.upload_song(dir.path().join("bad.txt")).await,
        Err(Error::Invalid("file type"))
    ));
    let folder = dir.path().join("folder.mp3");
    std::fs::create_dir(&folder).unwrap();
    assert!(matches!(
        yt.upload_song(&folder).await,
        Err(Error::Invalid("regular file required"))
    ));
    let file = std::fs::File::create(&path).unwrap();
    assert!(matches!(
        yt.upload_song(&path).await,
        Err(Error::Invalid("empty upload"))
    ));
    file.set_len(300 * 1024 * 1024).unwrap();
    assert!(matches!(
        yt.upload_song(&path).await,
        Err(Error::Invalid("file must be smaller than 300 MiB"))
    ));
    let path = dir.path().join("a & b.Mp3");
    std::fs::write(&path, vec![42; 131073]).unwrap();
    assert!(matches!(
        yt.upload_song(&path).await,
        Err(Error::Format("upload URL"))
    ));
    assert!(
        matches!(yt.upload_song(&path).await.unwrap(),UploadResult::Rejected(r) if r.status()==409)
    );
    assert!(matches!(
        yt.upload_song(&path).await.unwrap(),
        UploadResult::Succeeded
    ));
    assert!(
        matches!(yt.upload_song(&path).await.unwrap(), UploadResult::Rejected(r) if r.status()==400)
    );
    assert_eq!(
        yt.upload_song_status(&path).await.unwrap(),
        WriteStatus::Accepted(200)
    );
    assert_eq!(
        yt.upload_song_status(&path).await.unwrap(),
        WriteStatus::Rejected(409)
    );
    assert_eq!(
        yt.upload_song_status(&path).await.unwrap(),
        WriteStatus::Unconfirmed(500)
    );
    assert!(matches!(
        yt.upload_song_status(&path).await,
        Err(Error::UnknownOutcome)
    ));
    let calls = server.await.unwrap();
    assert_eq!(calls[0].0, "/upload/usermusic/http?authuser=0");
    assert_eq!(calls[0].1, "filename=a+%26+b.Mp3");
    assert_eq!(calls[4].1, 131073);
}

#[tokio::test]
async fn playback_accepts_only_trusted_stats_urls() {
    let (yt, server) = signed(&["204", "204", "204", "400", "500"]).await;
    let song = |url: &str| SongDetails {
        video_id: None,
        title: None,
        author: MusicRef::default(),
        duration_seconds: None,
        status: "OK".into(),
        raw: json!({"playbackTracking":{"videostatsPlaybackUrl":{"baseUrl":url}}}),
    };
    for url in [
        "https://example.invalid/api/stats/playback",
        "https://s.youtube.com.invalid/api/stats/playback",
        "https://user@s.youtube.com/api/stats/playback",
        "https://s.youtube.com:444/api/stats/playback",
        "http://s.youtube.com/api/stats/playback",
        "https://s.youtube.com/other",
    ] {
        assert!(matches!(
            yt.add_history_item(&song(url)).await,
            Err(Error::Invalid("playback URL"))
        ));
    }
    let playback = song("https://s.youtube.com/api/stats/playback?docid=test");
    assert_eq!(yt.add_history_item(&playback).await.unwrap().status(), 204);
    let music = song("https://music.youtube.com/api/stats/playback?t=1");
    assert_eq!(yt.add_history_item(&music).await.unwrap().status(), 204);
    assert_eq!(
        yt.record_history(&music).await.unwrap(),
        WriteStatus::Accepted(204)
    );
    assert_eq!(
        yt.record_history(&music).await.unwrap(),
        WriteStatus::Rejected(400)
    );
    assert_eq!(
        yt.record_history(&music).await.unwrap(),
        WriteStatus::Unconfirmed(500)
    );
    let calls = server.await.unwrap();
    let prefix = "/api/stats/playback?t=1&ver=2&c=WEB_REMIX&cpn=";
    assert_eq!(calls[1].0.strip_prefix(prefix).unwrap().len(), 16);
}

#[tokio::test]
async fn library_preserves_first_song_and_skips_only_the_shuffle_button() {
    let first = track("A");
    let second = track("B");
    let shuffle = json!({"musicResponsiveListItemRenderer":{
        "thumbnail":{"musicIconBadgeRenderer":{"icon":{"iconType":"MUSIC_SHUFFLE"}}},
        "navigationEndpoint":{"watchPlaylistEndpoint":{"playlistId":"mix"}},
        "flexColumns":[{"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"Mix"}]}}}]
    }});
    let page =
        |rows: Value| sections(json!([{"musicShelfRenderer":{"contents":rows}}])).to_string();
    let first_page = sections(json!([{"musicShelfRenderer":{
        "contents":[shuffle, first],
        "continuations":[{"nextContinuationData":{"continuation":"more"}}]
    }}]))
    .to_string();
    let next = json!({"continuationContents":{"musicShelfContinuation":{
        "contents":[second, track("C")]
    }}})
    .to_string();
    let (yt, server) = signed(&[
        &page(json!([first, second])),
        &page(json!([shuffle, first, second])),
        &page(json!([first])),
        &page(json!([shuffle])),
        &page(json!([])),
        &first_page,
        &next,
    ])
    .await;
    for expected in [
        &["A", "B"][..],
        &["A", "B"],
        &["A"],
        &[],
        &[],
        &["A", "B", "C"],
    ] {
        let songs = yt.get_library_songs(None, false, None).await.unwrap();
        assert_eq!(
            songs
                .iter()
                .map(|s| s.title.as_deref().unwrap())
                .collect::<Vec<_>>(),
            expected
        );
    }
    server.await.unwrap();
}

#[tokio::test]
async fn personal_reads_require_a_session_before_sending() {
    let (addr, assert_offline) = watch_connections();
    let yt = client(addr, "ru", None, None);
    assert!(matches!(
        yt.get_personal_mixes(None).await,
        Err(Error::AuthenticationRequired)
    ));
    assert!(matches!(
        yt.get_accounts().await,
        Err(Error::AuthenticationRequired)
    ));
    assert!(matches!(
        yt.get_playlist_choices("v").await,
        Err(Error::AuthenticationRequired)
    ));
    assert_offline();
}

#[tokio::test]
async fn account_switcher_keeps_only_profile_fields_and_does_not_switch_users() {
    let primary = json!({"accountItem":{
        "accountName":{"simpleText":"Personal"},"isSelected":true,
        "serviceEndpoint":{"selectActiveIdentityEndpoint":{"supportedTokens":[
            {"datasyncIdToken":{"datasyncIdToken":"||private"}},
            {"accountSigninToken":{"signinUrl":"private"}}
        ]}}
    }});
    let brand = json!({"accountItemRenderer":{
        "accountName":{"runs":[{"text":"Brand "},{"text":"A"}]},"channelHandle":{"simpleText":"@a"},
        "isSelected":false,"serviceEndpoint":{"selectActiveIdentityEndpoint":{"supportedTokens":[
            {"pageIdToken":{"pageId":"brand1"}},{"datasyncIdToken":{"datasyncIdToken":"brand1||private"}}
        ]}}
    }});
    let popup = json!({"getMultiPageMenuAction":{"menu":{"multiPageMenuRenderer":{"sections":[
        {"accountSectionListRenderer":{"contents":[{"accountItemSectionRenderer":{"contents":[primary]}}]}}
    ]}}}});
    let page = json!({"updateChannelSwitcherPageAction":{"page":{"channelSwitcherPageRenderer":{"contents":[
        brand,brand,{"accountItemRenderer":{"accountName":{"simpleText":"Brand A"},"onBehalfOfParameter":"brand2"}},
        {"accountItemRenderer":{"accountName":{"simpleText":"Unknown"}}}
    ]}}}});
    let response = json!({"actions":[popup,page]}).to_string();
    let empty = sections(json!([])).to_string();
    let (addr, server) = serve(&[&response, &empty, &empty], "ru", Some("SAPISIDHASH")).await;
    let yt = client(addr, "ru", Some(browser()), None);
    let profiles = yt.get_accounts().await.unwrap();
    assert_eq!(profiles.len(), 4);
    assert_eq!(profiles[0].is_brand, Some(false));
    assert_eq!(profiles[0].is_selected, Some(true));
    assert!(profiles[0].user.is_none());
    assert_eq!(profiles[1].account_name, "Brand A");
    assert_eq!(profiles[1].channel_handle.as_deref(), Some("@a"));
    assert_eq!(profiles[1].user.as_deref(), Some("brand1"));
    assert_eq!(profiles[1].is_brand, Some(true));
    assert_eq!(profiles[2].user.as_deref(), Some("brand2"));
    assert!(profiles[3].user.is_none());
    assert!(profiles[3].is_brand.is_none());
    assert!(!json!(profiles).to_string().contains("private"));
    yt.get_personal_mixes(None).await.unwrap();
    let other = client(addr, "ru", Some(browser()), profiles[1].user.as_deref());
    other.get_personal_mixes(None).await.unwrap();
    let calls = server.await.unwrap();
    assert!(
        calls[0]
            .0
            .starts_with("/youtubei/v1/account/accounts_list?")
    );
    assert_eq!(
        calls[0].1["requestType"],
        "ACCOUNTS_LIST_REQUEST_TYPE_CHANNEL_SWITCHER"
    );
    assert_eq!(calls[0].1["callCircumstance"], "SWITCHING_USERS_FULL");
    assert_eq!(calls[0].1["context"]["client"]["clientName"], "WEB");
    assert_eq!(calls[1].1["context"]["user"], json!({}));
    assert_eq!(calls[2].1["context"]["user"]["onBehalfOfUser"], "brand1");
}

#[tokio::test]
async fn account_list_handles_a_single_profile_and_rejected_access() {
    let one = json!({"actions":[{"updateChannelSwitcherPageAction":{"page":{"channelSwitcherPageRenderer":{
        "contents":[{"accountItemRenderer":{"accountName":{"simpleText":"One"},"isSelected":true,
            "serviceEndpoint":{"selectActiveIdentityEndpoint":{"supportedTokens":[
                {"pageIdToken":{"pageId":""}},{"datasyncIdToken":{"datasyncIdToken":"brand||private"}}
            ]}}
        }}]
    }}}}]}).to_string();
    let logged_out = json!({"responseContext":{"serviceTrackingParams":[
        {"service":"GFEEDBACK","params":[{"key":"logged_in","value":"0"}]}
    ]},"actions":[]})
    .to_string();
    let (yt, server) = signed(&[&one, "403", "401", &logged_out, "{}"]).await;
    let profiles = yt.get_accounts().await.unwrap();
    assert_eq!(profiles.len(), 1);
    assert_eq!(profiles[0].user.as_deref(), Some("brand"));
    assert_eq!(profiles[0].is_selected, Some(true));
    assert!(matches!(yt.get_accounts().await, Err(Error::Http(403))));
    for _ in 0..2 {
        assert!(matches!(
            yt.get_accounts().await,
            Err(Error::SessionExpired)
        ));
    }
    assert!(matches!(yt.get_accounts().await, Err(Error::Format(_))));
    assert_eq!(server.await.unwrap().len(), 5);
}

#[tokio::test]
async fn account_list_combines_a_repeated_handle_with_its_nested_identity() {
    let info = json!({"accountItemRenderer":{
        "accountName":{"simpleText":"Channel"},"channelHandle":{"simpleText":"@one"},"isSelected":true
    }});
    let identity = json!({"accountItem":{
        "accountName":{"simpleText":"Channel"},"channelHandle":{"simpleText":"@one"},
        "serviceEndpoint":{"commandExecutorCommand":{"commands":[{"selectActiveIdentityEndpoint":{
            "supportedTokens":[{"pageIdToken":{"pageId":"page"}}]
        }}]}}
    }});
    let data =
        json!({"actions":[{"getMultiPageMenuAction":{"menu":{"contents":[info,identity]}}}]})
            .to_string();
    let (yt, server) = signed(&[&data]).await;
    let accounts = yt.get_accounts().await.unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].is_selected, Some(true));
    assert_eq!(accounts[0].user.as_deref(), Some("page"));
    assert_eq!(accounts[0].is_brand, Some(true));
    server.await.unwrap();
}

#[tokio::test]
async fn reliability_library_keeps_first_card_and_distinguishes_notices_from_broken_shelves() {
    let tile = json!({"musicTwoRowItemRenderer":{"title":{"runs":[{"text":"My first",
        "navigationEndpoint":{"browseEndpoint":{"browseId":"VLfirst"}}}]}}});
    let grid = json!({"gridRenderer":{"items":[tile]}});
    let notice = json!({"messageRenderer":{"text":{"simpleText":"Empty"}}});
    let albums = sections(json!([{"itemSectionRenderer":{"contents":[notice,grid]}}])).to_string();
    let direct = sections(json!([grid])).to_string();
    let empty = sections(json!([notice])).to_string();
    let bad = sections(json!([{"itemSectionRenderer":{"contents":"broken"}}])).to_string();
    let other = sections(json!([{"newLibraryRenderer":{"tracks":[1]}}])).to_string();
    let (yt, server) = signed(&[&direct, &direct, &albums, &empty, &bad, &other]).await;
    assert_eq!(
        yt.get_library_playlists(None).await.unwrap()[0]
            .playlist_id
            .as_deref()
            .unwrap(),
        "first"
    );
    assert_eq!(
        yt.get_library_podcasts(None, None).await.unwrap()[0]
            .title
            .as_deref()
            .unwrap(),
        "My first"
    );
    assert_eq!(
        yt.get_library_albums(None, None).await.unwrap()[0]
            .browse_id
            .as_deref()
            .unwrap(),
        "VLfirst"
    );
    assert!(yt.get_library_playlists(None).await.unwrap().is_empty());
    for _ in 0..2 {
        assert!(matches!(
            yt.get_library_playlists(None).await,
            Err(Error::Format(_))
        ));
    }
    assert_eq!(server.await.unwrap().len(), 6);
}

#[tokio::test]
async fn reliability_signed_out_is_not_an_empty_read_or_a_successful_write() {
    let expired = r#"{"responseContext":{"mainAppWebResponseContext":{"loggedOut":true}},"status":"STATUS_SUCCEEDED"}"#;
    let feedback = r#"{"responseContext":{"serviceTrackingParams":[{"service":"GFEEDBACK","params":[{"key":"logged_in","value":"0"}]}]}}"#;
    let (yt, server) = signed(&[expired, feedback, expired, feedback, expired]).await;
    assert!(matches!(
        yt.get_library_songs(Some(3), true, None).await,
        Err(Error::SessionExpired)
    ));
    assert!(matches!(
        yt.get_playlist_page("LM").await,
        Err(Error::SessionExpired)
    ));
    assert!(matches!(yt.get_explore().await, Err(Error::SessionExpired)));
    assert!(matches!(
        yt.rate_song("v", LikeStatus::Like).await,
        Err(Error::SessionExpired)
    ));
    assert!(matches!(
        yt.delete_upload_entity("e").await,
        Err(Error::SessionExpired)
    ));
    assert_eq!(server.await.unwrap().len(), 5);
}

#[tokio::test]
async fn reliability_upload_finalization_is_never_retried() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.mp3");
    std::fs::write(&path, [42; 16]).unwrap();
    let (yt, server) = signed(&["start", "drop", "start", "500", "start", "done"]).await;
    for _ in 0..2 {
        assert!(matches!(
            yt.upload_song(&path).await,
            Err(Error::UnknownOutcome)
        ));
    }
    assert!(matches!(
        yt.upload_song(&path).await,
        Ok(UploadResult::Succeeded)
    ));
    assert_eq!(server.await.unwrap().len(), 6);
}

#[tokio::test]
async fn reliability_writes_do_not_confirm_unrecognized_deletions_or_transmit_missing_values() {
    let (yt, server) = signed(&[
        r#"{"message":"private-contents"}"#,
        r#"{"status":"STATUS_SUCCEEDED"}"#,
    ])
    .await;
    assert!(matches!(
        yt.delete_upload_entity("private-id").await,
        Err(Error::UnknownOutcome)
    ));
    let profile = TasteProfile::default();
    assert!(matches!(
        yt.set_tasteprofile(&["name"], Some(&profile)).await,
        Err(Error::Invalid(_))
    ));
    yt.delete_upload_entity("id").await.unwrap();
    let calls = server.await.unwrap();
    assert_eq!(calls.len(), 2);
    assert!(
        calls
            .iter()
            .all(|(url, _)| url.contains("music/delete_privately_owned_entity"))
    );
}

#[tokio::test]
async fn reliability_rejected_and_malformed_responses_do_not_expose_body_text() {
    let (yt, server) = signed(&[
        r#"{"error":{"message":"private-body"}}"#,
        r#"{"message":"private-body","invalid":}"#,
        "[]",
    ])
    .await;
    let err = yt.get_library_playlists(None).await.unwrap_err();
    assert!(matches!(err, Error::Rejected));
    let malformed = yt.get_library_playlists(None).await.unwrap_err();
    assert!(matches!(malformed, Error::Json(_)));
    assert!(matches!(
        yt.get_library_playlists(None).await,
        Err(Error::Format("non-object response"))
    ));
    for error in [err, malformed] {
        assert!(!format!("{error:?} {error}").contains("private-body"));
    }
    assert_eq!(server.await.unwrap().len(), 3);
}

#[tokio::test]
async fn reliability_library_uses_the_tile_link_when_title_has_no_link() {
    let grid = sections(json!([{"gridRenderer":{"items":[
        {"musicTwoRowItemRenderer":{"title":{"runs":[{"text":"New playlist"}]}}},
        {"musicTwoRowItemRenderer":{"title":{"runs":[{"text":"Mix"}]},
         "navigationEndpoint":{"browseEndpoint":{"browseId":"VLtest"}}}}
    ]}}]))
    .to_string();
    let (yt, server) = signed(&[&grid, &grid]).await;
    let lists = yt.get_library_playlists(None).await.unwrap();
    assert_eq!(lists.len(), 1);
    assert_eq!(lists[0].playlist_id.as_deref(), Some("test"));
    assert!(lists[0].tracks.is_empty());
    let podcasts = yt.get_library_podcasts(None, None).await.unwrap();
    assert_eq!(podcasts[0].browse_id.as_deref(), Some("VLtest"));
    assert_eq!(server.await.unwrap().len(), 2);
}

#[tokio::test]
async fn library_stops_on_empty_pages_and_rejects_repeated_tokens() {
    let token = json!([{"nextContinuationData":{"continuation":"again"}}]);
    let start = sections(json!([{"musicShelfRenderer":{
        "contents":[track("One")],"continuations":token
    }}]))
    .to_string();
    let page = |rows: Value| {
        json!({"continuationContents":{"musicShelfContinuation":{
            "contents":rows,"continuations":token
        }}})
        .to_string()
    };
    let (yt, server) = signed(&[
        &start,
        &page(json!([])),
        &start,
        &page(json!([track("Two")])),
    ])
    .await;
    assert!(matches!(
        yt.get_library_songs(None, false, None).await,
        Err(Error::PaginationLoop)
    ));
    assert!(matches!(
        yt.get_library_songs(None, false, None).await,
        Err(Error::PaginationLoop)
    ));
    server.await.unwrap();
}

#[tokio::test]
async fn builder_applies_settings_and_rating_shortcuts_send_one_request_each() {
    let ok = r#"{"status":"STATUS_SUCCEEDED"}"#;
    let (addr, server) = serve(&[ok, ok], "cs", Some("SAPISIDHASH")).await;
    let yt = YTMusic::builder()
        .language("cs")
        .region("RU")
        .user("profile")
        .session(browser())
        .http(http(addr))
        .timeout(std::time::Duration::from_secs(8))
        .build()
        .unwrap();
    assert_eq!(
        yt.like_song("v").await.unwrap().status(),
        Some(ChangeStatus::Succeeded)
    );
    assert_eq!(
        yt.unlike_song("v").await.unwrap().status(),
        Some(ChangeStatus::Succeeded)
    );
    let calls = server.await.unwrap();
    for ((path, body), action) in calls.iter().zip(["like", "removelike"]) {
        assert!(path.starts_with(&format!("/youtubei/v1/like/{action}?")));
        assert_eq!(body["target"]["videoId"], "v");
        assert_eq!(body["context"]["user"]["onBehalfOfUser"], "profile");
    }
    assert!(matches!(
        YTMusic::builder().proxy("://").build(),
        Err(Error::Invalid("proxy"))
    ));
    assert!(matches!(
        YTMusic::builder().region("bad").build(),
        Err(Error::Invalid("region"))
    ));
}

#[tokio::test]
async fn error_hints_and_json_locations_hide_private_values() {
    let (yt, server) = mock(&["429", "{\n\"x\":}"]).await;
    let err = yt.get_home(1).await.err().unwrap();
    assert!(err.hint().contains("rate"));
    let err = yt.get_home(1).await.err().unwrap();
    assert!(err.to_string().contains("line 2, column"));
    assert!(Error::UnknownOutcome.hint().contains("before retrying"));
    let private = Error::Json(serde_json::from_str::<u32>(r#""private-value""#).unwrap_err());
    assert!(!format!("{private} {}", private.hint()).contains("private-value"));
    server.await.unwrap();
}

#[tokio::test]
async fn short_library_keeps_the_selected_tab_and_stops_after_confirmation() {
    let mut data = sections(json!([{"musicShelfRenderer":{"contents":[track("A"),track("B")]}}]));
    let tabs = data["contents"]["singleColumnBrowseResultsRenderer"]["tabs"]
        .as_array_mut()
        .unwrap();
    tabs[0]["tabRenderer"]["selected"] = json!(true);
    tabs.insert(
        0,
        json!({"tabRenderer":{"content":{"sectionListRenderer":{"contents":[]}}}}),
    );
    let page = data.to_string();
    let (yt, server) = signed(&[&page, &page, &page]).await;
    let songs = yt.get_library_songs(Some(100), true, None).await.unwrap();
    assert_eq!(songs.len(), 2);
    assert_eq!(
        yt.get_library_songs(Some(0), false, None)
            .await
            .unwrap()
            .len(),
        2
    );
    assert_eq!(server.await.unwrap().len(), 3);
}

#[tokio::test]
async fn account_switcher_preserves_service_order_across_named_sections() {
    let page = r#"{"actions":[{
        "z":{"accountItem":{"accountName":{"simpleText":"First"},"onBehalfOfParameter":"page1"}},
        "a":{"accountItem":{"accountName":{"simpleText":"Second"},"onBehalfOfParameter":"page2"}}
    }]}"#;
    let (yt, server) = signed(&[page]).await;
    let accounts = yt.get_accounts().await.unwrap();
    assert_eq!(
        accounts
            .iter()
            .map(|a| a.account_name.as_str())
            .collect::<Vec<_>>(),
        ["First", "Second"]
    );
    server.await.unwrap();
}

#[tokio::test]
async fn deletion_notification_requires_a_successful_read_back() {
    let notice=json!({"actions":[{"addToToastAction":{"item":{"notificationActionRenderer":{"responseText":{"runs":[{"text":"Notice"}]}}}}},{"hideEnclosingAction":{}}]}).to_string();
    let empty = sections(json!([{"musicShelfRenderer":{"contents":[]}}])).to_string();
    let mut song = track("Still here");
    song["musicResponsiveListItemRenderer"]["menu"] = json!({"menuRenderer":{"items":[
        {"menuServiceItemRenderer":{"serviceEndpoint":{"queueAddEndpoint":{"queueTarget":{"videoId":"v"}}}}},
        {"menuNavigationItemRenderer":{"navigationEndpoint":{"confirmDialogEndpoint":{"content":{"confirmDialogRenderer":{
            "confirmButton":{"buttonRenderer":{"command":{"musicDeletePrivatelyOwnedEntityCommand":{"entityId":"track"}}}}
        }}}}}}
    ]}});
    let present = sections(json!([{"musicShelfRenderer":{"contents":[song]}}])).to_string();
    let mut nested: Value = serde_json::from_str(&empty).unwrap();
    nested["contents"]["singleColumnBrowseResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]
        ["sectionListRenderer"]["continuations"] =
        json!([{"nextContinuationData":{"continuation":"more"}}]);
    let split = sections(
        json!([{"musicShelfRenderer":{"contents":[]}},{"musicShelfRenderer":{"contents":[song]}}]),
    )
    .to_string();
    let (yt, server) = signed(&[
        &notice,
        &empty,
        &notice,
        &present,
        &notice,
        &split,
        &notice,
        &nested.to_string(),
        &notice,
        "{}",
        r#"{"actions":[{"hideEnclosingAction":{}}]}"#,
    ])
    .await;
    yt.delete_upload_entity("track").await.unwrap();
    for _ in 0..5 {
        assert!(matches!(
            yt.delete_upload_entity("track").await,
            Err(Error::UnknownOutcome)
        ));
    }
    let calls = server.await.unwrap();
    assert_eq!(calls.len(), 11);
    for i in [1, 3, 5, 7, 9] {
        assert_eq!(
            calls[i].1["browseId"],
            "FEmusic_library_privately_owned_tracks"
        );
    }
    let unknown =
        sections(json!([{"musicShelfRenderer":{"contents":[track("No menu")]}}])).to_string();
    let grid = sections(json!([{"gridRenderer":{"items":[]}}])).to_string();
    let (yt, server) = signed(&[&notice, &unknown, &notice, &grid]).await;
    assert!(matches!(
        yt.delete_upload_entity("track").await,
        Err(Error::UnknownOutcome)
    ));
    yt.delete_upload_entity("FEmusic_library_privately_owned_release_detailalbum")
        .await
        .unwrap();
    let calls = server.await.unwrap();
    assert_eq!(calls[2].1["entityId"], "album");
    assert_eq!(
        calls[3].1["browseId"],
        "FEmusic_library_privately_owned_releases"
    );
}

#[tokio::test]
async fn upload_deadline_is_independent() {
    use std::time::Duration;
    assert!(matches!(
        YTMusic::new().unwrap().with_upload_timeout(Duration::ZERO),
        Err(Error::Invalid(_))
    ));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file.mp3");
    std::fs::write(&path, [42; 64]).unwrap();
    let (addr, server) = serve(
        &["start", "slow:done", "start", "stall"],
        "ru",
        Some("SAPISIDHASH"),
    )
    .await;
    let yt = YTMusic::builder()
        .language("ru")
        .region("RU")
        .session(browser())
        .http(http(addr))
        .timeout(Duration::from_millis(500))
        .build()
        .unwrap();
    assert!(matches!(
        yt.upload_song(&path).await,
        Ok(UploadResult::Succeeded)
    ));
    let yt = yt.with_upload_timeout(Duration::from_millis(100)).unwrap();
    assert!(matches!(
        tokio::time::timeout(Duration::from_millis(500), yt.upload_song(&path)).await,
        Ok(Err(Error::UnknownOutcome))
    ));
    assert_eq!(server.await.unwrap().len(), 4);
}

#[tokio::test]
async fn upload_deletion_checks_beyond_empty_pages() {
    let first=sections(json!([{"gridRenderer":{"items":[],"continuations":[{"nextContinuationData":{"continuation":"one"}}]}}])).to_string();
    let next = |token: &str| {
        json!({"continuationContents":{"gridContinuation":{"items":[],"continuations":[{"nextContinuationData":{"continuation":token}}]}}}).to_string()
    };
    let tile = json!({"musicTwoRowItemRenderer":{"navigationEndpoint":{"browseEndpoint":{"browseId":"FEmusic_library_privately_owned_release_detailalbum"}}}});
    let end = json!({"continuationContents":{"gridContinuation":{"items":[tile]}}}).to_string();
    let (yt, server) = signed(&[
        "{}",
        &first,
        &next("two"),
        &end,
        "{}",
        &first,
        &next(""),
        "{}",
        &first,
        &next("one"),
        "{}",
        &first,
        &next("two"),
        &end,
    ])
    .await;
    for _ in 0..3 {
        assert!(matches!(
            yt.delete_upload_entity("FEmusic_library_privately_owned_release_detailalbum")
                .await,
            Err(Error::UnknownOutcome)
        ));
    }
    yt.delete_upload_entity("FEmusic_library_privately_owned_release_detailother")
        .await
        .unwrap();
    assert_eq!(server.await.unwrap().len(), 14);
}

#[tokio::test]
async fn history_preserves_group_order_across_continuations() {
    let mut first = sections(json!([
        {"musicShelfRenderer":{"title":{"runs":[{"text":"Today"}]},"contents":[track("A")],
            "continuations":[{"nextContinuationData":{"continuation":"today"}}]}},
        {"musicShelfRenderer":{"title":{"runs":[{"text":"Yesterday"}]},"contents":[track("B")]}}
    ]));
    first["contents"]["singleColumnBrowseResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]["sectionListRenderer"]
        ["continuations"] = json!([{"nextContinuationData":{"continuation":"older"}}]);
    let first = first.to_string();
    let repeat =
        json!({"continuationContents":{"musicShelfContinuation":{"contents":[track("A")]}}})
            .to_string();
    let last = json!({"continuationContents":{"sectionListContinuation":{"contents":[
        {"musicShelfRenderer":{"title":{"simpleText":"Earlier"},"contents":[],
        "continuations":[{"nextContinuationData":{"continuation":"another"}}]}}
    ]}}})
    .to_string();
    let empty = sections(json!([])).to_string();
    let (yt, server) = signed(&[&first, &repeat, &last, &repeat, &empty, &first, "{}"]).await;
    let items = yt.get_history().await.unwrap();
    assert_eq!(
        items
            .iter()
            .map(|t| (t.title.as_deref().unwrap(), t.played.as_deref().unwrap()))
            .collect::<Vec<_>>(),
        [
            ("A", "Today"),
            ("A", "Today"),
            ("B", "Yesterday"),
            ("A", "Earlier")
        ]
    );
    assert!(yt.get_history_page().await.unwrap().items.is_empty());
    assert!(matches!(
        yt.get_history().await,
        Err(Error::Format("continuation.items"))
    ));
    assert_eq!(server.await.unwrap().len(), 7);
}

fn song_page(first: bool, rows: Value, token: Option<&str>) -> String {
    let mut shelf = json!({"contents":rows});
    if let Some(token) = token {
        shelf["continuations"] = json!([{"nextContinuationData":{"continuation":token}}]);
    }
    if first {
        sections(json!([{"musicShelfRenderer":shelf}]))
    } else {
        json!({"continuationContents":{"musicShelfContinuation":shelf}})
    }
    .to_string()
}

#[tokio::test]
async fn saved_song_pages_preserve_distinct_occurrences_and_progress() {
    use std::sync::Arc;
    let row = |id: &str| {
        let mut r = track("repeat");
        r["musicResponsiveListItemRenderer"]["playlistItemData"] =
            json!({"videoId":"v","playlistSetVideoId":id});
        r
    };
    let first = song_page(true, json!([row("one"), row("two=")]), Some("A"));
    let second = song_page(
        false,
        json!([row("two="), row("three"), track("repeat")]),
        Some("B"),
    );
    let last = song_page(false, json!([track("repeat")]), None);
    let repeated = song_page(false, json!([row("one"), row("two=")]), Some("A"));
    let (yt, server) = signed(&[
        &first, &second, &last, &first, &second, &last, &first, &second, &first, &first, &first,
        &first, &second, &second, &second, &second, &last, &first, &repeated,
    ])
    .await;
    let all = yt.get_library_songs(None, false, None).await.unwrap();
    assert_eq!(all.len(), 5);
    let yt = Arc::new(yt);
    let mut page = yt
        .get_library_songs_page(None)
        .await
        .unwrap()
        .into_owned(&yt)
        .unwrap();
    assert_eq!(page.pages_loaded(), 1);
    assert!(page.next_page().await.unwrap());
    assert_eq!((page.items.len(), page.pages_loaded()), (2, 2));
    let page = tokio::spawn(async move {
        page.load_all().await.unwrap();
        page
    })
    .await
    .unwrap();
    assert_eq!(page.pages_loaded(), 3);
    assert_eq!(page.items, all[2..]);
    assert!(matches!(
        page.into_owned(&Arc::new(YTMusic::new().unwrap())),
        Err(Error::Invalid("pager client"))
    ));
    let yt = Arc::into_inner(yt).unwrap().with_page_limit(1).unwrap();
    let mut page = yt.get_library_songs_page(None).await.unwrap();
    assert!(matches!(
        page.load_all().await,
        Err(Error::Format("pagination.limit"))
    ));
    assert_eq!((page.pages_loaded(), page.items.len()), (2, 4));
    assert!(page.has_next());
    let yt = yt.with_page_limit(2).unwrap();
    assert_eq!(
        yt.get_library_songs(Some(5), true, None).await.unwrap(),
        all
    );
    assert!(matches!(
        yt.get_library_songs(None, false, None).await,
        Err(Error::PaginationLoop)
    ));
    assert_eq!(server.await.unwrap().len(), 19);
    for n in [0, 100_001] {
        assert!(YTMusic::new().unwrap().with_page_limit(n).is_err());
    }
}

#[tokio::test]
async fn saved_song_stream_releases_previous_pages() {
    use futures_util::StreamExt;
    let rows = Value::Array(vec![track("same"); 20]);
    // Two consecutive empty pages still advance beyond the default 1,000 continuations.
    let pages: Vec<_> = (0..1002)
        .map(|n| {
            song_page(
                n == 0,
                if matches!(n, 500 | 501) {
                    json!([])
                } else {
                    rows.clone()
                },
                (n < 1001).then_some(n.to_string()).as_deref(),
            )
        })
        .collect();
    let (yt, server) = signed(&pages.iter().map(String::as_str).collect::<Vec<_>>()).await;
    drop(pages);
    let yt = yt.with_page_limit(1001).unwrap();
    let mut stream = std::pin::pin!(yt.get_library_songs_page(None).await.unwrap().into_stream());
    let mut count = 0;
    while let Some(items) = stream.next().await {
        let items = items.unwrap();
        assert_eq!(items.len(), 20);
        count += items.len();
        let empty = if count > 10_000 { 2 } else { 0 };
        assert_eq!(yt.read_stats().requests as usize, count / 20 + empty);
    }
    assert_eq!(count, 20_000);
    assert_eq!(server.await.unwrap().len(), 1002);
}

#[tokio::test]
async fn track_lists_keep_linked_credits_without_page_types() {
    let mut song = track("Title");
    let columns = song["musicResponsiveListItemRenderer"]["flexColumns"]
        .as_array_mut()
        .unwrap();
    for (name, id) in [("Album", "MPRE1"), ("Artist", "UC1"), ("Other", "VL1")] {
        columns.push(
            json!({"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[
                {"text":name,"navigationEndpoint":{"browseEndpoint":{"browseId":id}}}
            ]}}}),
        );
    }
    let mut typed = song.clone();
    typed["musicResponsiveListItemRenderer"]["flexColumns"].as_array_mut().unwrap().push(
        json!({"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[
            {"text":"Main","navigationEndpoint":{"browseEndpoint":{"browseId":"UC2",
                "browseEndpointContextSupportedConfigs":{"browseEndpointContextMusicConfig":{"pageType":"MUSIC_PAGE_TYPE_ARTIST"}}
            }}}
        ]}}})
    );
    let rows = json!([song, typed]);
    let playlist = json!({"contents":{"twoColumnBrowseResultsRenderer":{"secondaryContents":{
        "sectionListRenderer":{"contents":[{"musicPlaylistShelfRenderer":{"contents":rows}}]}
    }}}})
    .to_string();
    let page = song_page(true, rows, None);
    let mut artist = ArtistPage::default();
    artist.songs.browse_id = Some("VLsongs".into());
    let (yt, server) = signed(&[&playlist, &page, &page, &page]).await;
    for tracks in [
        yt.get_playlist("OLA1", Default::default())
            .await
            .unwrap()
            .tracks,
        yt.get_library_songs(None, false, None).await.unwrap(),
        yt.get_history().await.unwrap(),
        yt.get_artist_songs(&artist, None).await.unwrap(),
    ] {
        assert_eq!(tracks[0].video_id.as_deref(), Some("v"));
        assert_eq!(tracks[0].artists[0].id.as_deref(), Some("UC1"));
        assert_eq!(
            tracks[0].album.as_ref().unwrap().id.as_deref(),
            Some("MPRE1")
        );
        assert_eq!(tracks[1].artists[0].id.as_deref(), Some("UC2"));
    }
    server.await.unwrap();
}

#[tokio::test]
async fn library_follows_marker_only_grids_and_checks_inline_tokens() {
    let grid = sections(json!([{"gridRenderer":{"items":[more_rows("first")]}}])).to_string();
    let tile = json!({"musicTwoRowItemRenderer":{"title":{"simpleText":"List"},
        "navigationEndpoint":{"watchEndpoint":{"playlistId":"one"}}}});
    let next = appended(json!([tile, more_rows("more")]));
    let end = json!({"continuationContents":{"gridContinuation":{"items":[tile]}}}).to_string();
    let repeated = appended(json!([more_rows("first")]));
    let broken = appended(json!([more_rows(""), tile]));
    let (yt, server) = signed(&[&grid, &next, &end, &grid, &repeated, &grid, &broken]).await;
    assert_eq!(yt.get_library_playlists(None).await.unwrap().len(), 2);
    assert!(matches!(
        yt.get_library_playlists(None).await,
        Err(Error::PaginationLoop)
    ));
    assert!(matches!(
        yt.get_library_playlists(None).await,
        Err(Error::Format(_))
    ));
    let calls = server.await.unwrap();
    assert_eq!(calls[1].1["continuation"], "first");
    assert_eq!(calls[2].1["continuation"], "more");
}

#[tokio::test]
async fn saved_songs_keep_boundary_ids_across_both_token_formats() {
    let mut shared = track("shared");
    shared["musicResponsiveListItemRenderer"]["playlistItemData"] =
        json!({"videoId":"v","playlistSetVideoId":"occurrence"});
    let first = song_page(true, json!([shared, more_rows("A")]), None);
    let middle = song_page(false, json!([shared, track("second")]), Some("B"));
    let last = appended(json!([track("third")]));
    let (yt, server) = signed(&[&first, &middle, &last, &first, &middle, &last]).await;
    let all = yt.get_library_songs(None, false, None).await.unwrap();
    let mut pager = yt.get_library_songs_page(None).await.unwrap();
    assert!(pager.has_next());
    pager.load_all().await.unwrap();
    for rows in [all, pager.items] {
        assert_eq!(
            rows.iter()
                .filter_map(|r| r.title.as_deref())
                .collect::<Vec<_>>(),
            ["shared", "second", "third"]
        );
    }
    let calls = server.await.unwrap();
    assert_eq!(calls.len(), 6);
    for chunk in calls.as_chunks::<3>().0 {
        assert!(!chunk[1].0.contains("continuation="));
        assert_eq!(chunk[1].1["continuation"], "A");
        assert!(chunk[2].0.ends_with("continuation=B"));
        assert_eq!(chunk[2].1["browseId"], "FEmusic_liked_videos");
    }
}

#[tokio::test]
async fn history_follows_inline_shelves_before_older_groups() {
    let group = |day, rows: Value| json!({"musicShelfRenderer":{"title":{"simpleText":day},"contents":rows}});
    let first = sections(json!([
        group("Today", json!([track("A"), more_rows("day")])),
        group("Yesterday", json!([track("C")])),
        more_rows("older")
    ]))
    .to_string();
    let day = appended(json!([track("B")]));
    let older = appended(json!([group("Last week", json!([track("D")]))]));
    let (yt, server) = signed(&[&first, &day, &older]).await;
    let rows = yt.get_history().await.unwrap();
    assert_eq!(
        rows.iter()
            .map(|r| (r.title.as_deref().unwrap(), r.played.as_deref().unwrap()))
            .collect::<Vec<_>>(),
        [
            ("A", "Today"),
            ("B", "Today"),
            ("C", "Yesterday"),
            ("D", "Last week")
        ]
    );
    let calls = server.await.unwrap();
    assert_eq!(calls[1].1["continuation"], "day");
    assert_eq!(calls[2].1["continuation"], "older");
}

#[tokio::test]
async fn upload_deletion_requires_an_unambiguous_complete_collection() {
    let album = "FEmusic_library_privately_owned_release_detailalbum";
    let grid = json!({"gridRenderer":{"items":[]}});
    let outside =
        sections(json!([{"musicShelfRenderer":{"contents":[]}}, more_rows("outer")])).to_string();
    let nested = sections(json!([{"itemSectionRenderer":{"contents":[grid,more_rows("outer")]}}]))
        .to_string();
    let first = sections(json!([{"gridRenderer":{"items":[more_rows("albums")]}}])).to_string();
    let found = appended(
        json!([{"musicTwoRowItemRenderer":{"navigationEndpoint":{"browseEndpoint":{"browseId":album}}}}]),
    );
    let broken = appended(json!([more_rows(" ")]));
    let ambiguous = json!({"continuationContents":{"gridContinuation":{"items":[]}},
        "onResponseReceivedActions":[{"appendContinuationItemsAction":{"continuationItems":[]}}]})
    .to_string();
    let (yt, server) = signed(&[
        "{}", &outside, "{}", &nested, "{}", &first, &found, "{}", &first, &broken, "{}", &first,
        &ambiguous, "{}", &first, &found,
    ])
    .await;
    for id in ["track", album, album, album, album] {
        assert!(matches!(
            yt.delete_upload_entity(id).await,
            Err(Error::UnknownOutcome)
        ));
    }
    yt.delete_upload_entity("FEmusic_library_privately_owned_release_detailother")
        .await
        .unwrap();
    let calls = server.await.unwrap();
    for i in [6, 9, 12, 15] {
        assert_eq!(calls[i].1["continuation"], "albums");
    }
}

#[tokio::test]
async fn split_titles_keep_the_full_text_and_playlist_ids_across_views() {
    let mut tile = json!({"musicTwoRowItemRenderer":{
        "title":{"runs":[{"text":"Road "},{"text":"trip"}]},
        "navigationEndpoint":{"browseEndpoint":{"browseId":"VLPL1"}}
    }});
    let grid = sections(json!([{"gridRenderer":{"items":[tile]}}])).to_string();
    tile["musicTwoRowItemRenderer"]["navigationEndpoint"]["browseEndpoint"]["browseEndpointContextSupportedConfigs"] =
        json!({"browseEndpointContextMusicConfig":{"pageType":"MUSIC_PAGE_TYPE_PLAYLIST"}});
    let second = json!({"musicTwoRowItemRenderer":{
        "title":{"runs":[{"text":"Side "},{"text":"B","navigationEndpoint":{"browseEndpoint":{
            "browseId":"MPRE1","browseEndpointContextSupportedConfigs":{"browseEndpointContextMusicConfig":{"pageType":"MUSIC_PAGE_TYPE_ALBUM"}}
        }}}]}
    }});
    let home = sections(json!([{"gridRenderer":{"items":[tile,second]}}])).to_string();
    let mut artist = sections(json!([{"musicCarouselShelfRenderer":{
        "header":{"musicCarouselShelfBasicHeaderRenderer":{"title":{"runs":[{"text":"Playlists","navigationEndpoint":{"browseEndpoint":{"browseId":"UC1"}}}]}}},
        "contents":[tile]
    }}]));
    artist["header"] =
        json!({"musicImmersiveHeaderRenderer":{"title":{"runs":[{"text":"Artist"}]}}});
    let (yt, server) = signed(&[&grid, &grid, &home, &artist.to_string()]).await;
    let library = yt.get_library_playlists(None).await.unwrap();
    let profile = yt.get_user_playlists("user", "p").await.unwrap();
    let feed = yt.get_home(1).await.unwrap();
    let SectionContents::Items(cards) = &feed[0].contents else {
        panic!()
    };
    let Card::Playlist(home) = &cards[0] else {
        panic!()
    };
    let Card::Album(album) = &cards[1] else {
        panic!()
    };
    assert_eq!(album.title.as_deref(), Some("Side B"));
    assert_eq!(album.browse_id.as_deref(), Some("MPRE1"));
    let artist = yt.get_artist("UC1").await.unwrap();
    for p in [&library[0], &profile[0], home, &artist.playlists.results[0]] {
        assert_eq!(p.title.as_deref(), Some("Road trip"));
        assert_eq!(p.playlist_id.as_deref(), Some("PL1"));
    }
    server.await.unwrap();
}

#[tokio::test]
async fn account_fields_accept_split_and_simple_text() {
    let data = |field: Value| {
        let header = json!({"accountName":field,"channelHandle":field,"accountPhoto":{"thumbnails":[{"url":"photo"}]}});
        json!({"actions":[{"openPopupAction":{"popup":{"multiPageMenuRenderer":{"header":{"activeAccountHeaderRenderer":header}}}}}]}).to_string()
    };
    let split = data(json!({"runs":[{"text":"Part "},{"text":"Two"}]}));
    let simple = data(json!({"simpleText":"Solo"}));
    let blank = data(json!({"simpleText":" "}));
    let (yt, server) = signed(&[&split, &simple, &simple, &blank]).await;
    for expected in ["Part Two", "Solo"] {
        let info = yt.get_account_info().await.unwrap();
        assert_eq!(info.account_name, expected);
        assert_eq!(info.channel_handle.as_deref(), Some(expected));
    }
    assert_eq!(yt.check_session().await.unwrap(), AccessKind::Browser);
    assert!(matches!(
        yt.get_account_info().await,
        Err(Error::Format("account.name"))
    ));
    server.await.unwrap();
}

#[tokio::test]
async fn verification_rechecks_a_stale_upload_listing_without_deleting_twice() {
    let mut song = track("Uploaded");
    song["musicResponsiveListItemRenderer"]["menu"] = json!({"menuRenderer":{"items":[
        {"menuNavigationItemRenderer":{"navigationEndpoint":{"confirmDialogEndpoint":{"content":{"confirmDialogRenderer":{
            "confirmButton":{"buttonRenderer":{"command":{"musicDeletePrivatelyOwnedEntityCommand":{"entityId":"track"}}}}
        }}}}}}
    ]}});
    let old = sections(json!([{"musicShelfRenderer":{"contents":[song]}}])).to_string();
    let empty = sections(json!([{"musicShelfRenderer":{"contents":[]}}])).to_string();
    let (yt, server) = signed(&["{}", &old, &empty, "{}", &old, &old, "{}", "{}"]).await;
    let yt = yt
        .with_read_policy(ytmusicapi::ReadPolicy {
            max_attempts: 2,
            ..Default::default()
        })
        .unwrap();
    yt.delete_upload_entity("track").await.unwrap();
    for _ in 0..2 {
        assert!(matches!(
            yt.delete_upload_entity("track").await,
            Err(Error::UnknownOutcome)
        ));
    }
    let calls = server.await.unwrap();
    let writes: Vec<_> = calls
        .iter()
        .enumerate()
        .filter(|(_, (url, _))| url.contains("delete_privately_owned_entity"))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(writes, [0, 3, 6]);
    assert_eq!(calls.len(), 8);
}

#[tokio::test]
async fn last_upload_needs_an_independent_empty_collection_after_a_notice() {
    let notice = sections(
        json!([{"musicNotifierShelfRenderer":{"title":{"runs":[{"text":"No uploads"}]}}}]),
    )
    .to_string();
    let empty = sections(json!([{"gridRenderer":{"items":[]}}])).to_string();
    let nonempty=sections(json!([{"gridRenderer":{"items":[{"musicTwoRowItemRenderer":{"navigationEndpoint":{"browseEndpoint":{"browseId":"album"}}}}]}}])).to_string();
    let unrelated =
        sections(json!([{"messageRenderer":{"text":{"simpleText":"Retry"}}}])).to_string();
    let (yt, server) = signed(&[
        "{}", &notice, &empty, "{}", &notice, &nonempty, "{}", &unrelated,
    ])
    .await;
    yt.delete_upload_entity("track").await.unwrap();
    for _ in 0..2 {
        assert!(matches!(
            yt.delete_upload_entity("track").await,
            Err(Error::UnknownOutcome)
        ));
    }
    let calls = server.await.unwrap();
    assert_eq!(calls.len(), 8);
    assert_eq!(
        calls[1].1["browseId"],
        "FEmusic_library_privately_owned_tracks"
    );
    assert_eq!(
        calls[2].1["browseId"],
        "FEmusic_library_privately_owned_releases"
    );
}

#[cfg(feature = "diagnostics")]
#[tokio::test]
async fn upload_verification_explains_bad_pages_without_exposing_values() {
    use ytmusicapi::{HTTP_EVENTS, HttpEvent};
    thread_local! {static EVENTS: std::cell::RefCell<Vec<HttpEvent>> = const {std::cell::RefCell::new(vec![])};}
    let missing_id =
        sections(json!([{"musicShelfRenderer":{"contents":[track("private title")]}}])).to_string();
    let (yt, server) = signed(&["{}", &missing_id]).await;
    let result = HTTP_EVENTS
        .scope(
            |e| EVENTS.with_borrow_mut(|v| v.push(e)),
            yt.delete_upload_entity("private-id"),
        )
        .await;
    assert!(matches!(result, Err(Error::UnknownOutcome)));
    assert_eq!(server.await.unwrap().len(), 2);
    let trace = format!("{:?}", EVENTS.take());
    assert!(!trace.contains("private-id") && !trace.contains("private title"));
    assert!(trace.contains("upload.entityId"));
}

#[tokio::test]
async fn live_regression_new_episodes_accepts_playlist_rows_but_not_missing_content() {
    let page = |rows: Value| {
        json!({"contents":{"twoColumnBrowseResultsRenderer":{
        "tabs":[{"tabRenderer":{"content":{"sectionListRenderer":{"contents":[
            {"musicResponsiveHeaderRenderer":{"title":{"runs":[{"text":"New episodes"}]}}}
        ]}}}}],
        "secondaryContents":{"sectionListRenderer":{"contents":[{"musicPlaylistShelfRenderer":{"contents":rows}}]}}
    }}}).to_string()
    };
    let first = page(json!([track("One"), more_rows("next")]));
    let last = appended(json!([track("Two")]));
    let broken = page(json!([{"messageRenderer":{}}]));
    let (yt, server) = signed(&[&first, &last, &broken]).await;
    let feed = yt.get_episodes_playlist(None).await.unwrap();
    assert_eq!(feed.title, "New episodes");
    assert_eq!(
        feed.episodes
            .iter()
            .filter_map(|e| e.title.as_deref())
            .collect::<Vec<_>>(),
        ["One", "Two"]
    );
    assert!(matches!(
        yt.get_episodes_playlist(None).await,
        Err(Error::Format(_))
    ));
    let calls = server.await.unwrap();
    assert_eq!(calls[0].1["browseId"], "VLRDPN");
    assert_eq!(calls[1].1["continuation"], "next");
}

#[tokio::test]
async fn live_regression_empty_upload_views_require_independent_evidence() {
    let msg = json!({"messageRenderer":{"text":{"runs":[{"text":"No uploads"}]}}});
    let nested = sections(json!([{"itemSectionRenderer":{"contents":[msg]}}])).to_string();
    let notice =
        sections(json!([{"musicNotifierShelfRenderer":{"title":{"simpleText":"No uploads"}}}]))
            .to_string();
    let grid = sections(json!([{"gridRenderer":{"items":[]}}])).to_string();
    let retry = sections(json!([{"musicNotifierShelfRenderer":{"title":{"simpleText":"Retry"}}}]))
        .to_string();
    let more = sections(json!([{"itemSectionRenderer":{"contents":[msg,more_rows("token")]}}]))
        .to_string();
    let (yt, server) = signed(&[
        "{}", &nested, &grid, "{}", &nested, &notice, "{}", &notice, &retry, "{}", &more,
    ])
    .await;
    yt.delete_upload_entity("last").await.unwrap();
    yt.delete_upload_entity("last").await.unwrap();
    for _ in 0..2 {
        assert!(matches!(
            yt.delete_upload_entity("last").await,
            Err(Error::UnknownOutcome)
        ));
    }
    let calls = server.await.unwrap();
    assert_eq!(calls.len(), 11);
    for i in [2, 5, 8] {
        assert_eq!(
            calls[i].1["browseId"],
            "FEmusic_library_privately_owned_releases"
        );
    }
}

#[tokio::test]
async fn last_upload_rejects_mixed_notice_and_incomplete_page() {
    let msg = json!({"messageRenderer":{"text":{"simpleText":"No uploads"}}});
    let mixed=sections(json!([{"itemSectionRenderer":{"contents":[msg]},"musicShelfRenderer":{"contents":[track("Song")]}}])).to_string();
    let grid = sections(json!([{"gridRenderer":{"items":[]}}])).to_string();
    let (yt, server) = signed(&["{}", &mixed, &grid]).await;
    assert!(matches!(
        yt.delete_upload_entity("track").await,
        Err(Error::UnknownOutcome)
    ));
    server.abort();
}

#[tokio::test]
async fn last_upload_matches_empty_messages_to_the_verified_view() {
    let message = |text: &str| {
        sections(json!([{"messageRenderer":{"text":{"runs":[{"text":text}]}}}])).to_string()
    };
    let songs = message("You haven’t uploaded any songs yet.");
    let albums = message("You haven't uploaded any albums yet.");
    let retry = message("You haven't uploaded any songs yet. Try again.");
    let (yt, server) = signed(&["{}", &songs, &albums, "{}", &songs, &songs, "{}", &retry]).await;
    yt.delete_upload_entity("last").await.unwrap();
    for _ in 0..2 {
        assert!(matches!(
            yt.delete_upload_entity("last").await,
            Err(Error::UnknownOutcome)
        ));
    }
    let calls = server.await.unwrap();
    assert_eq!(calls.len(), 8);
    for i in [2, 5] {
        assert_eq!(
            calls[i].1["browseId"],
            "FEmusic_library_privately_owned_releases"
        );
    }
}

#[tokio::test]
async fn last_upload_never_accepts_an_album_message_for_the_tracks_tab() {
    let wrong = sections(json!([{"messageRenderer":{"text":{"simpleText":"No uploaded albums"}}}]))
        .to_string();
    let grid = sections(json!([{"gridRenderer":{"items":[]}}])).to_string();
    let (yt, server) = signed(&["{}", &wrong, &grid]).await;
    assert!(matches!(
        yt.delete_upload_entity("last").await,
        Err(Error::UnknownOutcome)
    ));
    server.abort();
}

#[tokio::test]
async fn last_upload_rejects_a_retry_banner_alongside_an_empty_shelf() {
    let mixed=sections(json!([{"messageRenderer":{"text":{"simpleText":"Retry"}}},{"musicShelfRenderer":{"contents":[]}}])).to_string();
    let (yt, server) = signed(&["{}", &mixed]).await;
    assert!(matches!(
        yt.delete_upload_entity("last").await,
        Err(Error::UnknownOutcome)
    ));
    assert_eq!(server.await.unwrap().len(), 2);
}

#[tokio::test]
async fn generic_upload_prompts_need_an_actual_empty_grid() {
    let prompt = sections(json!([{"messageRenderer":{"text":"Upload music"}}])).to_string();
    let grid = sections(json!([{"gridRenderer":{"items":[]}}])).to_string();
    let (yt, server) = signed(&["{}", &prompt, &grid, "{}", &prompt, &prompt]).await;
    yt.delete_upload_entity("last").await.unwrap();
    assert!(matches!(
        yt.delete_upload_entity("last").await,
        Err(Error::UnknownOutcome)
    ));
    assert_eq!(server.await.unwrap().len(), 6);
}
