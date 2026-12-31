//! Owned responses, including a complete guest flow.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT

use super::*;

fn assert_send<T: Send>(value: T) -> T {
    value
}

#[tokio::test]
async fn search_player_album_and_queue_use_the_same_ids() {
    let search = json!({"contents":{"sectionListRenderer":{"contents":[{"musicCardShelfRenderer":{
        "title":{"runs":[{"text":"Song"}]},
        "subtitle":{"runs":[{"text":"Трек"},{},{"text":"Artist","navigationEndpoint":{"browseEndpoint":{"browseId":"UC1"}}},
            {},{"text":"Album","navigationEndpoint":{"browseEndpoint":{"browseId":"MPRE1"}}}]},
        "onTap":{"watchEndpoint":{"videoId":"v"}}
    }}]}}}).to_string();
    let player = json!({"playabilityStatus":{"status":"OK"},"videoDetails":{
        "videoId":"v","title":"Song","author":"Artist","channelId":"UC1","lengthSeconds":"194"
    }})
    .to_string();
    let album = albums::album_page(track("Song"));
    let row = |id: &str, kind: &str| {
        json!({"playlistPanelVideoRenderer":{
            "videoId":id,"lengthText":{"runs":[{"text":"3:14"}]},
            "navigationEndpoint":{"watchEndpoint":{"watchEndpointMusicSupportedConfigs":{
                "watchEndpointMusicConfig":{"musicVideoType":kind}}}}
        }})
    };
    let queue = watch::radio_page(
        json!([]),
        json!([{"playlistPanelVideoWrapperRenderer":{
            "primaryRenderer":row("v","MUSIC_VIDEO_TYPE_ATV"),
            "counterpart":[{"counterpartRenderer":row("clip","MUSIC_VIDEO_TYPE_OMV")}]
        }}]),
        json!([]),
    );
    let (yt, server) = mock(&[&search, &player, &album, &queue]).await;
    assert_send(async {
        let hits = yt.search("Song", Default::default()).await.unwrap();
        let Card::Song(song) = hits.into_iter().next().unwrap() else {
            panic!()
        };
        let details = yt
            .get_song(song.video_id.as_deref().unwrap(), None)
            .await
            .unwrap();
        assert_eq!(details.status, "OK");
        assert_eq!(details.video_id, song.video_id);
        assert_eq!(details.title, song.title);
        assert_eq!(Some(&details.author), song.artists.first());
        assert_eq!(details.duration_seconds, Some(194));
        let link = song.album.unwrap();
        let album = yt.get_album(link.id.as_deref().unwrap()).await.unwrap();
        assert_eq!(album.title, link.name);
        assert_eq!(album.browse_id, link.id);
        assert_eq!(album.tracks.len(), 1);
        let first = &album.tracks[0];
        assert_eq!(first.album.as_ref(), Some(&link));
        assert_eq!(first.video_id, song.video_id);
        let queue = yt
            .get_watch_playlist(WatchOptions {
                video_id: first.video_id.as_deref(),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(queue.tracks.len(), 1);
        let audio = &queue.tracks[0];
        assert_eq!(audio.video_id, details.video_id);
        assert_eq!(audio.duration_seconds, details.duration_seconds);
        let clip = audio.counterpart.as_deref().unwrap();
        assert_eq!(clip.video_id.as_deref(), Some("clip"));
        assert!(clip.counterpart.is_none());
    })
    .await;
    let calls = server.await.unwrap();
    assert_eq!(calls.len(), 4);
    assert_eq!(calls[1].1["video_id"], "v");
    assert_eq!(calls[2].1["browseId"], "MPRE1");
    assert_eq!(calls[3].1["videoId"], "v");
}

#[tokio::test]
async fn mixed_results_keep_order_and_unknown_entries() {
    let row = |id: &str| {
        json!({"musicResponsiveListItemRenderer":{
            "navigationEndpoint":{"browseEndpoint":{"browseId":id}},
            "flexColumns":[{"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"Item"}]}}},
            {"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"Album"}]}}}]
        }})
    };
    let page = json!({"contents":{"sectionListRenderer":{"contents":[{"musicShelfRenderer":{
        "contents":[row("UC1"),row("MPRE1"),row("VLPL1"),row("future"),row("MPSP1"),row("MPED1")]
    }}]}}})
    .to_string();
    let (yt, server) = mock(&[&page]).await;
    let hits = yt.search("query", Default::default()).await.unwrap();
    let [
        Card::Artist(a),
        Card::Album(b),
        Card::Playlist(p),
        Card::Unknown(raw),
        Card::Podcast(_),
        Card::Episode(_),
    ] = hits.as_slice()
    else {
        panic!()
    };
    assert_eq!(a.browse_id.as_deref(), Some("UC1"));
    assert_eq!(b.browse_id.as_deref(), Some("MPRE1"));
    assert_eq!(p.playlist_id.as_deref(), Some("PL1"));
    assert_eq!(p.browse_id.as_deref(), Some("VLPL1"));
    assert_eq!(
        raw["flexColumns"][0]["musicResponsiveListItemFlexColumnRenderer"]["text"]["runs"][0]["text"],
        "Item"
    );
    assert_eq!(
        raw["navigationEndpoint"]["browseEndpoint"]["browseId"],
        "future"
    );
    assert_eq!(server.await.unwrap().len(), 1);
}

#[test]
fn playlist_entry_requires_both_ids() {
    let mut t = Track::default();
    assert!(matches!(
        PlaylistEntry::try_from(&t),
        Err(Error::Invalid("videoId"))
    ));
    t.video_id = Some("video".into());
    assert!(matches!(
        PlaylistEntry::try_from(&t),
        Err(Error::Invalid("setVideoId"))
    ));
    t.set_video_id = Some(" ".into());
    assert!(matches!(
        PlaylistEntry::try_from(&t),
        Err(Error::Invalid("setVideoId"))
    ));
    t.set_video_id = Some("entry".into());
    assert_eq!(PlaylistEntry::try_from(&t).unwrap().set_video_id, "entry");
}

#[tokio::test]
async fn cards_can_outlive_the_client_and_page() {
    let page = json!({"contents":{"sectionListRenderer":{"contents":[{"musicCardShelfRenderer":{
        "title":{"runs":[{"text":"Song"}]},"subtitle":{"runs":[{"text":"Трек"}]}
    }}]}}})
    .to_string();
    let (yt, server) = mock(&[&page]).await;
    let hits = yt
        .search_page("Song", Default::default())
        .await
        .unwrap()
        .items;
    drop(yt);
    let song = hits[0].track().unwrap();
    assert_eq!(song.title.as_deref(), Some("Song"));
    assert_eq!(song.video_id, None);
    assert_eq!(song.is_available, None);
    assert_eq!(server.await.unwrap().len(), 1);
}

#[test]
fn debug_omits_private_feedback_tokens_and_raw_renderers() {
    let track = Track {
        feedback_token: Some("private".into()),
        ..Default::default()
    };
    let suggestion = Suggestion {
        feedback_token: Some("private".into()),
        ..Default::default()
    };
    let items = [Card::Song(track), Card::Unknown(json!({"x":"private"}))];
    assert!(!format!("{items:?} {suggestion:?}").contains("private"));
}
