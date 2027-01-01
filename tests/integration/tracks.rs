//! Track metadata, lyrics, and credit tests.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// Check origin validation, time ranges, and the request context before and
// after a public lyrics request made from a signed-in client.

use super::*;

#[tokio::test]
async fn metadata_is_scoped_to_its_origin_and_fields() {
    let (yt, server) = mock(&[
        "signatureTimestamp:0;signatureTimestamp:20942;",
        r#"{"videoDetails":{"videoId":"test"},"playabilityStatus":{"status":"OK"},"unknown":true}"#,
    ])
    .await;
    assert!(matches!(
        yt.get_signature_timestamp(Some("https://example.com/base.js"))
            .await,
        Err(Error::Invalid("player URL"))
    ));
    assert_eq!(
        yt.get_basejs_url().await.unwrap(),
        "https://music.youtube.com/s/player/test/base.js"
    );
    assert_eq!(yt.get_signature_timestamp(None).await.unwrap(), 20942);
    let song = yt.get_song("test", Some(20942)).await.unwrap();
    assert!(song.raw.get("unknown").is_none());
    assert_eq!(song.video_id.as_deref(), Some("test"));
    let calls = server.await.unwrap();
    assert_eq!(calls[0].0, "/s/player/test/base.js");
    assert_eq!(
        calls[1].1["playbackContext"]["contentPlaybackContext"]["signatureTimestamp"],
        20942
    );
}

#[tokio::test]
async fn timed_and_plain_text_do_not_share_mutable_context() {
    let line = json!({"lyricLine":"test","cueRange":{"startTimeMilliseconds":"100","endTimeMilliseconds":200,"metadata":{"id":"7"}}});
    let timed = |lines| {
        json!({"contents":{"elementRenderer":{"newElement":{"type":{"componentType":{"model":{
            "timedLyricsModel":{"lyricsData":{"timedLyricsData":lines}}
        }}}}}}})
        .to_string()
    };
    let first = timed(json!([line]));
    let missing = timed(json!([line,{"lyricLine":"test2"}]));
    let plain = r#"{"contents":{"sectionListRenderer":{"contents":[{"musicDescriptionShelfRenderer":{"footer":{"simpleText":"Provider"},"description":{"runs":[{"text":"ex"},{"text":"ample"}]}}}]}}}"#;
    let (yt, server) = mock(&[&first, &missing, plain, "{}"]).await;
    let result = yt.get_lyrics("id", true).await.unwrap().unwrap();
    let Lyrics::Timed { lines, .. } = result else {
        panic!()
    };
    assert_eq!(
        lines,
        [LyricLine {
            text: "test".into(),
            start_ms: 100,
            end_ms: 200,
            id: 7
        }]
    );
    let result = yt.get_lyrics("id", true).await.unwrap().unwrap();
    assert!(matches!(result, Lyrics::Plain{text,..} if text=="test\ntest2"));
    let result = yt.get_lyrics("id", false).await.unwrap().unwrap();
    assert!(
        matches!(result, Lyrics::Plain{text,source:Some(s)} if text=="example" && s=="Provider")
    );
    assert!(yt.get_lyrics("id", false).await.unwrap().is_none());
    let calls = server.await.unwrap();
    assert_eq!(
        calls[0].1["context"]["client"]["clientName"],
        "ANDROID_MUSIC"
    );
    assert_eq!(calls[2].1["context"]["client"]["clientName"], "WEB_REMIX");
}

#[tokio::test]
async fn mobile_lyrics_do_not_send_or_expire_the_browser_session() {
    let (addr, server) = serve(&["401", "401"], "ru", Some("SAPISIDHASH")).await;
    let yt = client(addr, "ru", Some(browser()), Some("brand"));
    assert!(matches!(
        yt.get_lyrics("id", true).await,
        Err(Error::Http(401))
    ));
    assert!(matches!(
        yt.get_lyrics("id", false).await,
        Err(Error::SessionExpired)
    ));
    let calls = server.await.unwrap();
    assert_eq!(calls[0].1["context"]["user"], json!({}));
    assert_eq!(calls[1].1["context"]["user"]["onBehalfOfUser"], "brand");
}

#[tokio::test]
async fn related_text_joins_runs_and_keeps_whitespace() {
    let data = json!({"contents":{"sectionListRenderer":{"contents":[
        {"musicDescriptionShelfRenderer":{"description":{"runs":[
            {"text":"Первая "},{"text":"строка\n"},{"text":"Вторая."}
        ]}}},
        {"musicDescriptionShelfRenderer":{"description":{"simpleText":"Дальше"}}}
    ]}}})
    .to_string();
    let (yt, server) = mock(&[&data]).await;
    let sections = yt.get_song_related("related").await.unwrap();
    assert!(
        matches!(&sections[0].contents, SectionContents::Text(s) if s == "Первая строка\nВторая.")
    );
    assert!(matches!(&sections[1].contents, SectionContents::Text(s) if s == "Дальше"));
    server.await.unwrap();
}

#[tokio::test]
async fn credits_and_related_sections() {
    let section = |title: &str| {
        json!({"dismissableDialogContentSectionRenderer":{
            "title":{"runs":[{"text":title}]},"subtitle":{"runs":[{"text":"A"},{"text":", "},{"text":"B"}]}
        }})
    };
    let credits = json!({"onResponseReceivedActions":[{},{"openPopupAction":{"popup":{
        "dismissableDialogRenderer":{"sections":[section("ИСПОЛНИТЕЛЬ"),section("Other")]}
    }}}]})
    .to_string();
    let (yt, server) = mock(&[
        &credits,
        r#"{"contents":{"sectionListRenderer":{"contents":[]}}}"#,
    ])
    .await;
    assert!(matches!(
        yt.get_song_credits("bad").await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        yt.get_song_related("").await,
        Err(Error::Invalid("related ID"))
    ));
    assert!(matches!(
        yt.get_song_related("bad id").await,
        Err(Error::Invalid("related ID"))
    ));
    assert!(matches!(
        yt.get_lyrics("bad id", false).await,
        Err(Error::Invalid("lyrics ID"))
    ));
    let out = yt.get_song_credits("MPTCx").await.unwrap();
    assert_eq!(out.performed_by.unwrap().data, ["A", "B"]);
    assert_eq!(out.other_sections[0].localized_title, "Other");
    assert!(yt.get_song_related("related").await.unwrap().is_empty());
    server.await.unwrap();
}

#[tokio::test]
async fn reliability_player_distinguishes_unavailable_missing_and_wrong_tracks() {
    let offline = r#"{"responseContext":{"mainAppWebResponseContext":{"loggedOut":true}},"playabilityStatus":{"status":"UNPLAYABLE"}}"#;
    let (yt, server) = mock(&[
        offline,
        "{}",
        r#"{"playabilityStatus":{"status":"OK"},"videoDetails":{"videoId":"wrong"}}"#,
    ])
    .await;
    let data = yt.get_song("v", Some(1)).await.unwrap();
    assert_eq!(data.status, "UNPLAYABLE");
    assert_eq!(data.status(), Playability::Unplayable);
    assert_eq!(data.video_id, None);
    for _ in 0..2 {
        assert!(matches!(
            yt.get_song("v", Some(1)).await,
            Err(Error::Format(_))
        ));
    }
    assert_eq!(server.await.unwrap().len(), 3);
}

#[tokio::test]
async fn song_metadata_keeps_zero_and_falls_back_to_the_player_format() {
    let full = json!({
        "playabilityStatus":{"status":"OK"},
        "videoDetails":{"videoId":"v","lengthSeconds":"17","viewCount":"0",
            "keywords":["one",null,"two"],"shortDescription":"Text",
            "isLive":false,"isLiveContent":true,"isPrivate":true,
            "thumbnail":{"thumbnails":[{"url":"pic","width":90,"future":42}]}},
        "microformat":{"microformatDataRenderer":{"category":"Music","tags":["live"],
            "uploadDate":"2026-01-01","publishDate":"2026-01-02","viewCount":5,
            "unlisted":false,"isFamilySafe":true}}
    })
    .to_string();
    let fallback = json!({
        "playabilityStatus":{"status":"OK"},
        "videoDetails":{"videoId":"v","viewCount":"18446744073709551616"},
        "microformat":{"playerMicroformatRenderer":{"viewCount":123,
            "description":{"runs":[{"text":"A "},{"text":"B"}]},"isUnlisted":true,
            "thumbnail":{"thumbnails":[{"url":"backup"}]}}}
    })
    .to_string();
    let blocked = r#"{"playabilityStatus":{"status":"UNPLAYABLE","reason":"Unavailable"}}"#;
    let (yt, server) = mock(&[&full, &fallback, blocked]).await;
    let song = yt.get_song("v", None).await.unwrap();
    assert_eq!(song.duration_seconds, Some(17));
    let meta = song.metadata();
    assert_eq!(meta.view_count, Some(0));
    assert_eq!(meta.keywords, ["one", "two"]);
    assert_eq!(meta.tags, ["live"]);
    assert_eq!(meta.category.as_deref(), Some("Music"));
    assert_eq!(meta.upload_date.as_deref(), Some("2026-01-01"));
    assert_eq!(meta.publish_date.as_deref(), Some("2026-01-02"));
    assert_eq!(meta.description.as_deref(), Some("Text"));
    assert_eq!(meta.thumbnails[0].extra["future"], 42);
    assert_eq!(meta.is_live, Some(false));
    assert_eq!(meta.is_live_content, Some(true));
    assert_eq!(meta.is_private, Some(true));
    assert_eq!(meta.is_unlisted, Some(false));
    assert_eq!(meta.is_family_safe, Some(true));
    let meta = yt.get_song("v", None).await.unwrap().metadata();
    assert_eq!(meta.view_count, Some(123));
    assert_eq!(meta.description.as_deref(), Some("A B"));
    assert_eq!(meta.thumbnails[0].url.as_deref(), Some("backup"));
    assert_eq!(meta.is_unlisted, Some(true));
    let meta = yt.get_song("v", None).await.unwrap().metadata();
    assert_eq!(meta.view_count, None);
    assert_eq!(meta.reason.as_deref(), Some("Unavailable"));
    assert!(meta.keywords.is_empty() && meta.tags.is_empty());
    server.await.unwrap();
}

#[test]
fn response_codes_keep_unknown_values_distinct_from_missing_fields() {
    let track = Track {
        like_status: Some("FUTURE".into()),
        video_type: Some("MUSIC_VIDEO_TYPE_UGC".into()),
        trend: Some("neutral".into()),
        ..Default::default()
    };
    assert_eq!(track.like_status(), Some(Rating::Unknown("FUTURE".into())));
    assert_eq!(track.video_type(), Some(VideoType::UserVideo));
    assert_eq!(track.trend(), Some(ChartTrend::Neutral));
    assert_eq!(Track::default().like_status(), None);
    let artist = Artist {
        kind: Some("channel".into()),
        trend: Some("up".into()),
        ..Default::default()
    };
    assert_eq!(artist.kind(), Some(ArtistKind::Channel));
    assert_eq!(artist.trend(), Some(ChartTrend::Up));
    let album = Album {
        kind: Some("Мини-альбом".into()),
        like_status: Some("INDIFFERENT".into()),
        ..Default::default()
    };
    assert_eq!(album.kind(), Some(AlbumKind::Ep));
    assert_eq!(album.like_status(), Some(Rating::Indifferent));
    let list = Playlist {
        privacy: Some("FRIENDS".into()),
        ..Default::default()
    };
    assert_eq!(list.privacy(), Some(Visibility::Unknown("FRIENDS".into())));
    let episode = EpisodeSummary {
        video_type: Some("MUSIC_VIDEO_TYPE_PODCAST_EPISODE".into()),
        ..Default::default()
    };
    assert_eq!(episode.video_type(), Some(VideoType::PodcastEpisode));
    assert_eq!(Change::from(json!({})).status(), None);
    assert_eq!(
        Change::from(json!({"status":"DENIED"})).status(),
        Some(ChangeStatus::Denied)
    );
    assert_eq!(
        Change::from(json!({"status":"STATUS_FAILED"})).status(),
        Some(ChangeStatus::Failed)
    );
}

#[tokio::test]
async fn future_codes_survive_player_and_playlist_responses() {
    let (yt, server) = signed(&[
        r#"{"playabilityStatus":{"status":"FUTURE_PLAYER"}}"#,
        r#"{"status":"FUTURE_EDIT","extra":42}"#,
    ])
    .await;
    let song = yt.get_song("v", None).await.unwrap();
    assert_eq!(song.status(), Playability::Unknown("FUTURE_PLAYER".into()));
    let edit = yt
        .add_playlist_items("PL", &["v"], None, false)
        .await
        .unwrap();
    assert_eq!(
        edit.status(),
        Some(ChangeStatus::Unknown("FUTURE_EDIT".into()))
    );
    assert_eq!(edit.raw["extra"], 42);
    assert!(edit.added.is_empty());
    assert_eq!(server.await.unwrap().len(), 2);
}

#[tokio::test]
async fn timed_lyrics_leave_bearer_and_profile_out_of_mobile_requests() {
    let (addr, server) = serve(&["401", "401"], "ru", Some("Bearer")).await;
    let session = Session::from_json(r#"{"Authorization":"Bearer example"}"#, None).unwrap();
    let yt = client(addr, "ru", Some(session), Some("brand"));
    assert!(matches!(
        yt.get_lyrics("id", true).await,
        Err(Error::Http(401))
    ));
    assert!(matches!(
        yt.get_lyrics("id", false).await,
        Err(Error::SessionExpired)
    ));
    let calls = server.await.unwrap();
    assert_eq!(calls[0].1["context"]["user"], json!({}));
    assert_eq!(calls[1].1["context"]["user"]["onBehalfOfUser"], "brand");
}

#[tokio::test]
async fn related_sections_follow_both_token_formats_and_reject_damaged_tails() {
    let section = |s| json!({"musicDescriptionShelfRenderer":{"description":{"simpleText":s}}});
    let first = json!({"contents":{"sectionListRenderer":{"contents":[section("A")],
        "continuations":[{"nextContinuationData":{"continuation":"more"}}]}}})
    .to_string();
    let middle=json!({"continuationContents":{"sectionListContinuation":{"contents":[section("B"),more_rows("inline")]}}}).to_string();
    let last = appended(json!([section("C")]));
    let bad = appended(json!([more_rows(" ")]));
    let cycle=json!({"continuationContents":{"sectionListContinuation":{"contents":[],"continuations":[{"nextContinuationData":{"continuation":"more"}}]}}}).to_string();
    let (yt, server) = mock(&[&first, &middle, &last, &first, &bad, &first, &cycle]).await;
    let rows = yt.get_song_related("related").await.unwrap();
    assert_eq!(rows.len(), 3);
    for (row, label) in rows.iter().zip(["A", "B", "C"]) {
        assert!(matches!(&row.contents,SectionContents::Text(t) if t==label));
    }
    assert!(matches!(
        yt.get_song_related("related").await,
        Err(Error::Format("pagination.continuation"))
    ));
    assert!(matches!(
        yt.get_song_related("related").await,
        Err(Error::PaginationLoop)
    ));
    let calls = server.await.unwrap();
    assert!(calls[1].0.ends_with("continuation=more"));
    assert_eq!(calls[1].1["browseId"], "related");
    assert_eq!(calls[2].1["continuation"], "inline");
}

#[tokio::test]
async fn similar_tracks_include_later_related_sections_only_once() {
    let tabs = json!([
        {"tabRenderer":{"content":{"musicQueueRenderer":{"content":{"playlistPanelRenderer":{"contents":[{"playlistPanelVideoRenderer":{"videoId":"seed"}}]}}}}}},
        {"tabRenderer":{"endpoint":{"browseEndpoint":{"browseId":"related","browseEndpointContextSupportedConfigs":{"browseEndpointContextMusicConfig":{"pageType":"MUSIC_PAGE_TYPE_TRACK_RELATED"}}}}}}
    ]);
    let queue=json!({"contents":{"singleColumnMusicWatchNextResultsRenderer":{"tabbedRenderer":{"watchNextTabbedResultsRenderer":{"tabs":tabs}}}}}).to_string();
    let first =
        json!({"contents":{"sectionListRenderer":{"contents":[more_rows("more")]}}}).to_string();
    let last =
        appended(json!([{"musicCarouselShelfRenderer":{"contents":[track("A"),track("A")]}}]));
    let (yt, server) = mock(&[&queue, &first, &last]).await;
    let list = yt.find_similar_tracks("seed").await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].video_id.as_deref(), Some("v"));
    assert_eq!(server.await.unwrap()[2].1["continuation"], "more");
}
