//! Album lookup and response validation tests.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// Check escaped album IDs and playlist query encoding through the public API.
// A broken track must surface as a format error.

use super::*;

#[test]
fn album_kind_uses_localized_labels_and_preserves_unknown_text() {
    let kind = |label: &str| {
        Album {
            kind: Some(label.to_owned()),
            ..Default::default()
        }
        .kind()
    };
    for label in [
        "Album",
        "Альбом",
        "Álbum",
        "アルバム",
        "앨범",
        "ألبوم",
        "एल्\u{200d}बम",
        "Albüm",
        "البم",
        "专辑",
        "專輯",
        "  ÁLBUM  ",
    ] {
        assert_eq!(kind(label), Some(AlbumKind::Album), "{label}");
    }
    for label in [
        "Single",
        "Сингл",
        "أغنية منفردة",
        "Singl",
        "सिंगल",
        "Singolo",
        "シングル",
        "싱글",
        "واحد",
        "单曲",
        "單曲",
    ] {
        assert_eq!(kind(label), Some(AlbumKind::Single), "{label}");
    }
    for label in ["EP", "Ep", "мини-альбом", "ألبوم قصير", "ईपी", "迷你专辑"]
    {
        assert_eq!(kind(label), Some(AlbumKind::Ep), "{label}");
    }
    assert_eq!(kind("Сборник"), Some(AlbumKind::Compilation));
    assert_eq!(
        kind(" New Type "),
        Some(AlbumKind::Unknown(" New Type ".into()))
    );
    assert_eq!(Album::default().kind(), None);
}

#[tokio::test]
async fn album_link_escapes_and_id_validation() {
    let (yt, server) = mock(&[r#"\x22MPREb_abc\x22"#, r#"\u0022MPREb_def\u0022"#]).await;
    assert!(matches!(yt.get_album("bad").await, Err(Error::Invalid(_))));
    assert_eq!(
        yt.get_album_browse_id("a+b").await.unwrap().as_deref(),
        Some("MPREb_abc")
    );
    assert_eq!(
        yt.get_album_browse_id("other").await.unwrap().as_deref(),
        Some("MPREb_def")
    );
    assert_eq!(server.await.unwrap()[0].0, "/playlist?list=a%2Bb");
}

#[tokio::test]
async fn linked_album_id() {
    let (yt, server) = mock(&[
        r#"{"id":"MPRE123"}"#,
        r#"{\"id\":\"MPREb_EX\"}"#,
        "unavailable",
    ])
    .await;
    for expected in [Some("MPRE123"), Some("MPREb_EX"), None] {
        assert_eq!(
            yt.get_album_browse_id("list").await.unwrap().as_deref(),
            expected
        );
    }
    server.await.unwrap();
}

pub(super) fn album_page(item: Value) -> String {
    let header = json!({"musicResponsiveHeaderRenderer":{
        "title":{"runs":[{"text":"Album"}]},
        "straplineTextOne":{"runs":[{"text":"Artist"}]}
    }});
    let shelf = json!({"musicShelfRenderer":{"contents":[item]}});
    json!({"contents":{"twoColumnBrowseResultsRenderer":{
        "tabs":[{"tabRenderer":{"content":{"sectionListRenderer":{"contents":[header]}}}}],
        "secondaryContents":{"sectionListRenderer":{"contents":[shelf]}}
    }}})
    .to_string()
}

#[tokio::test]
async fn album_tracks_inherit_the_artist_and_keep_their_position() {
    let mut item = track("Song");
    let row = &mut item["musicResponsiveListItemRenderer"];
    row["index"] = json!({"simpleText":"7"});
    row["fixedColumns"] = json!([{"musicResponsiveListItemFixedColumnRenderer":{"text":{"runs":[{"text":"2:"},{"text":"03"}]}}}]);
    let (yt, server) = mock(&[&album_page(item)]).await;
    let album = yt.get_album("MPRE123").await.unwrap();
    assert_eq!(album.title.as_deref(), Some("Album"));
    assert_eq!(album.like_status(), None);
    assert_eq!(album.duration_seconds, Some(123));
    let song = &album.tracks[0];
    assert_eq!(song.title.as_deref(), Some("Song"));
    assert_eq!(song.track_number, Some(7));
    assert_eq!(song.album.as_ref().unwrap().name.as_deref(), Some("Album"));
    assert_eq!(song.artists[0].name.as_deref(), Some("Artist"));
    assert_eq!(server.await.unwrap()[0].1["browseId"], "MPRE123");
}

#[tokio::test]
async fn malformed_track_is_reported() {
    let page = album_page(json!({"musicResponsiveListItemRenderer":{}}));
    let (yt, server) = mock(&[&page]).await;
    assert!(matches!(
        yt.get_album("MPRE123").await,
        Err(Error::Format("track.flexColumns"))
    ));
    server.await.unwrap();
}

#[tokio::test]
async fn reliability_album_rejects_an_empty_track_layout() {
    let broken = album_page(json!({"musicResponsiveListItemRenderer":{"flexColumns":[]}}));
    let (yt, server) = mock(&[&broken]).await;
    assert!(matches!(
        yt.get_album("MPRE123").await,
        Err(Error::Format(_))
    ));
    assert_eq!(server.await.unwrap().len(), 1);
}

#[tokio::test]
async fn album_keeps_linked_description_and_separates_editions_from_recommendations() {
    let mut page: Value = serde_json::from_str(&album_page(track("Song"))).unwrap();
    let layout = &mut page["contents"]["twoColumnBrowseResultsRenderer"];
    let header = &mut layout["tabs"][0]["tabRenderer"]["content"]["sectionListRenderer"]["contents"]
        [0]["musicResponsiveHeaderRenderer"];
    header["buttons"] = json!([{"musicPlayButtonRenderer":{
        "playNavigationEndpoint":{"watchPlaylistEndpoint":{"playlistId":"OLA1"}}
    }}]);
    header["description"] = json!({"musicDescriptionShelfRenderer":{"description":{"runs":[
        {"text":"More "},{},{"text":"here","navigationEndpoint":{"urlEndpoint":{"url":"https://example.invalid"}}}
    ]}}});
    let rows = layout["secondaryContents"]["sectionListRenderer"]["contents"]
        .as_array_mut()
        .unwrap();
    for (size, title) in [("SMALL", "Related"), ("MEDIUM", "Edition")] {
        rows.push(json!({"musicCarouselShelfRenderer":{
            "itemSize":format!("COLLECTION_STYLE_ITEM_SIZE_{size}"),
            "contents":[{"musicTwoRowItemRenderer":{"title":{"runs":[{"text":title}]},
                "subtitle":{"runs":[{"text":"Album"},{},{"text":"2025"}]}}}]
        }}));
    }
    let (yt, server) = mock(&[&page.to_string()]).await;
    let album = yt.get_album("MPRE1").await.unwrap();
    assert_eq!(album.audio_playlist_id.as_deref(), Some("OLA1"));
    assert_eq!(album.description.as_deref(), Some("More here"));
    assert_eq!(
        album.description_runs[1].url.as_deref(),
        Some("https://example.invalid")
    );
    assert_eq!(
        album.related_recommendations[0].title.as_deref(),
        Some("Related")
    );
    assert_eq!(album.other_versions[0].title.as_deref(), Some("Edition"));
    assert_eq!(album.other_versions[0].year.as_deref(), Some("2025"));
    server.await.unwrap();
}

#[tokio::test]
async fn album_only_caches_complete_pages_and_sums_all_tracks() {
    let mut first: Value = serde_json::from_str(&album_page(track("A"))).unwrap();
    first["contents"]["twoColumnBrowseResultsRenderer"]["secondaryContents"]["sectionListRenderer"]
        ["contents"][0]["musicShelfRenderer"]["continuations"] =
        json!([{"nextContinuationData":{"continuation":"one"}}]);
    let first = first.to_string();
    let mut song = track("B");
    song["musicResponsiveListItemRenderer"]["flexColumns"][0]["musicResponsiveListItemFlexColumnRenderer"]["text"]["runs"].as_array_mut().unwrap().insert(0,json!({"text":"Part "}));
    song["musicResponsiveListItemRenderer"]["fixedColumns"] =
        json!([{"musicResponsiveListItemFixedColumnRenderer":{"text":{"simpleText":"2:03"}}}]);
    let middle =
        json!({"continuationContents":{"musicShelfContinuation":{"contents":[more_rows("two")]}}})
            .to_string();
    let last = appended(json!([song]));
    let (yt, server) = mock(&[&first, "{}", &first, &middle, &last]).await;
    let yt = yt
        .with_read_policy(ytmusicapi::ReadPolicy {
            album_ttl: std::time::Duration::from_secs(60),
            ..Default::default()
        })
        .unwrap();
    assert!(matches!(yt.get_album("MPRE1").await, Err(Error::Format(_))));
    let album = yt.get_album("MPRE1").await.unwrap();
    assert_eq!(album.tracks.len(), 2);
    assert_eq!(album.tracks[1].title.as_deref(), Some("Part B"));
    assert_eq!(album.tracks[1].video_id.as_deref(), Some("v"));
    assert_eq!(yt.get_album("MPRE1").await.unwrap().tracks, album.tracks);
    assert_eq!(yt.read_stats().cache_hits, 1);
    assert_eq!(album.tracks[1].artists[0].name.as_deref(), Some("Artist"));
    assert_eq!(
        album.tracks[1].album.as_ref().unwrap().id.as_deref(),
        Some("MPRE1")
    );
    assert_eq!(album.duration_seconds, Some(123));
    let calls = server.await.unwrap();
    assert_eq!(calls[3].1["browseId"], "MPRE1");
    assert_eq!(calls[4].1["continuation"], "two");
}
