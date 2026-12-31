//! Track metadata, lyrics, and credit tests.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// Check origin validation, time ranges, and the request context before and
// after a public lyrics request made from a signed-in client.

use super::*;

#[tokio::test]
async fn metadata_is_scoped_to_its_origin_and_fields() {
    let (yt, server) = mock(&[
        "signatureTimestamp:20942;",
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
    let plain = r#"{"contents":{"sectionListRenderer":{"contents":[{"musicDescriptionShelfRenderer":{"description":{"runs":[{"text":"example"}]}}}]}}}"#;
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
    assert!(matches!(result, Lyrics::Plain{text,..} if text=="example"));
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
async fn credits_and_related_sections() {
    let section = |title: &str| {
        json!({"dismissableDialogContentSectionRenderer":{
            "title":{"runs":[{"text":title}]},"subtitle":{"runs":[{"text":"A"},{"text":", "},{"text":"B"}]}
        }})
    };
    let credits = json!({"onResponseReceivedActions":[{"openPopupAction":{"popup":{
        "dismissableDialogRenderer":{"sections":[section("Исполнитель"),section("Other")]}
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
        Err(Error::Invalid("empty related ID"))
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
    assert_eq!(data.video_id, None);
    for _ in 0..2 {
        assert!(matches!(
            yt.get_song("v", Some(1)).await,
            Err(Error::Format(_))
        ));
    }
    assert_eq!(server.await.unwrap().len(), 3);
}
