//! Podcast and episode metadata tests.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// Check show pagination, saved status, and the positions of timestamped
// links in episode descriptions.

use super::*;

#[tokio::test]
async fn podcast_continuation_and_episode_timestamps() {
    let header = json!({"musicResponsiveHeaderRenderer":{"title":{"runs":[{"text":"Title"}]},
        "description":{"musicDescriptionShelfRenderer":{"description":{"runs":[{"text":"A "},{"text":"show"}]}}},
        "buttons":[{"menuRenderer":{"items":[{"menuNavigationItemRenderer":{"icon":{"iconType":"BROADCAST"},"navigationEndpoint":{"browseEndpoint":{"browseId":"MPSP1"}}}}]}},
            {},{"toggleButtonRenderer":{"isToggled":true}},{}]}});
    let page = |second: Value| {
        json!({"contents":{"twoColumnBrowseResultsRenderer":{
            "tabs":[{"tabRenderer":{"content":{"sectionListRenderer":{"contents":[header]}}}}],
            "secondaryContents":{"sectionListRenderer":{"contents":[second]}}
        }}})
        .to_string()
    };
    let podcast = page(
        json!({"musicShelfRenderer":{"contents":[],"continuations":[{"nextContinuationData":{"continuation":"episodes"}}]}}),
    );
    let more = json!({"continuationContents":{"musicShelfContinuation":{"contents":[
        {"musicMultiRowListItemRenderer":{"title":{"runs":[{"text":"First"}]},
         "description":{"runs":[{"text":"One "},{"text":"episode"}]},
         "subtitle":{"runs":[{"text":"10 "},{"text":"May"},{"text":" • "},{"text":"Show"}]},
         "playbackProgress":{"musicPlaybackProgressRenderer":{"durationText":{"simpleText":"1:07"}}}}}
    ]}}})
    .to_string();
    let episode = page(
        json!({"musicDescriptionShelfRenderer":{"description":{"runs":[
            {"text":"01:00","navigationEndpoint":{"watchEndpoint":{"startTimeSeconds":60}}}
        ]}}}),
    );
    let (yt, server) = mock(&[&podcast, &more, &episode, &podcast, &more]).await;
    let data = yt.get_podcast("PL", None).await.unwrap();
    assert_eq!(data.saved, Some(true));
    assert_eq!(data.description.as_deref(), Some("A show"));
    assert_eq!(data.episodes[0].description.as_deref(), Some("One episode"));
    assert_eq!(data.episodes[0].title.as_deref(), Some("First"));
    assert_eq!(data.episodes[0].date.as_deref(), Some("10 May"));
    assert_eq!(data.episodes[0].duration.as_deref(), Some("1:07"));
    let episode = yt.get_episode("MPEDx").await.unwrap();
    assert_eq!(episode.description[0].seconds, Some(60));
    assert_eq!(episode.saved, Some(true));
    assert_eq!(episode.playlist_id.as_deref(), Some("MPSP1"));
    let list = yt.get_episodes_playlist(Some("PL")).await.unwrap();
    assert_eq!(list.episodes[0].title.as_deref(), Some("First"));
    let calls = server.await.unwrap();
    assert_eq!(calls[4].1["browseId"], "VLPL");
    assert_eq!(calls[0].1["browseId"], "MPSPPL");
    assert_eq!(calls[2].1["browseId"], "MPEDx");
}

#[tokio::test]
async fn reliability_podcast_checks_episode_rows_and_keeps_empty_seasons() {
    let page = |rows: Value| {
        json!({"contents":{"twoColumnBrowseResultsRenderer":{
        "tabs":[{"tabRenderer":{"content":{"sectionListRenderer":{"contents":[
            {"musicResponsiveHeaderRenderer":{"title":{"runs":[{"text":"Show"}]}}}
        ]}}}}],
        "secondaryContents":{"sectionListRenderer":{"contents":[{"musicShelfRenderer":{"contents":rows}}]}}
    }}}).to_string()
    };
    let empty = page(json!([]));
    let invalid = page(json!([{"musicMultiRowListItemRenderer":false}]));
    let (yt, server) = mock(&[&empty, &invalid, &empty, &invalid]).await;
    assert!(
        yt.get_podcast("show", None)
            .await
            .unwrap()
            .episodes
            .is_empty()
    );
    assert!(matches!(
        yt.get_podcast("show", None).await,
        Err(Error::Format(_))
    ));
    assert!(
        yt.get_episodes_playlist(Some("PL"))
            .await
            .unwrap()
            .episodes
            .is_empty()
    );
    assert!(matches!(
        yt.get_episodes_playlist(Some("PL")).await,
        Err(Error::Format(_))
    ));
    assert_eq!(server.await.unwrap().len(), 4);
}

#[tokio::test]
async fn episode_playlist_follows_only_a_matching_show_link() {
    let row = |id: &str| {
        json!({"musicResponsiveListItemRenderer":{
            "overlay":{"musicItemThumbnailOverlayRenderer":{"content":{"musicPlayButtonRenderer":{"playNavigationEndpoint":{
                "watchEndpoint":{"watchEndpointMusicSupportedConfigs":{"watchEndpointMusicConfig":{"musicVideoType":"MUSIC_VIDEO_TYPE_PODCAST_EPISODE"}}}
            }}}}},
            "flexColumns":[{},{"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"navigationEndpoint":{"browseEndpoint":{"browseId":id}}}]}}}]
        }})
    };
    let page = |tab: Value, shelf: Value| {
        json!({"contents":{"twoColumnBrowseResultsRenderer":{
            "tabs":[{"tabRenderer":{"content":{"sectionListRenderer":tab}}}],
            "secondaryContents":{"sectionListRenderer":{"contents":[shelf]}}
        }}})
        .to_string()
    };
    let no_header = |id: &str| {
        page(
            json!({}),
            json!({"musicPlaylistShelfRenderer":{"contents":[row(id)]}}),
        )
    };
    let title = json!({"contents":[{"musicResponsiveHeaderRenderer":{"title":{"runs":[{"text":"Show"}]}}}]});
    let show = page(
        title.clone(),
        json!({"musicShelfRenderer":{"contents":[{"musicMultiRowListItemRenderer":{"title":{"runs":[{"text":"Episode"}]}}}]}}),
    );
    let (yt, server) = mock(&[&no_header("MPSPPL1"), &show, &no_header("MPSPother")]).await;
    let list = yt.get_episodes_playlist(Some("VLPL1")).await.unwrap();
    assert_eq!(list.title, "Show");
    assert_eq!(list.episodes[0].title.as_deref(), Some("Episode"));
    assert!(list.privacy().is_none());
    assert!(matches!(
        yt.get_episodes_playlist(Some("PL1")).await,
        Err(Error::Format(_))
    ));
    let calls = server.await.unwrap();
    assert_eq!(calls[1].1["browseId"], "MPSPPL1");
    let next=json!({"continuationContents":{"musicPlaylistShelfContinuation":{"contents":[track("Next")]}}}).to_string();
    let saved = page(
        title,
        json!({"musicPlaylistShelfRenderer":{"contents":[track("Saved")],
            "continuations":[{"nextContinuationData":{"continuation":"more"}}]}}),
    );
    let (yt, server) = signed(&[&saved, &next]).await;
    let list = yt.get_episodes_playlist(Some("SE")).await.unwrap();
    assert_eq!(list.episodes[0].video_id.as_deref(), Some("v"));
    assert_eq!(list.episodes[0].title.as_deref(), Some("Saved"));
    assert_eq!(list.episodes[1].title.as_deref(), Some("Next"));
    assert!(list.privacy().is_none());
    assert_eq!(server.await.unwrap()[0].1["browseId"], "VLSE");
    let empty = page(
        json!({"contents":[{"musicResponsiveHeaderRenderer":{"title":{"runs":[{"text":"Saved"}]}}}]}),
        json!({"musicPlaylistShelfRenderer":{"emptyState":{}}}),
    );
    let malformed = empty.replace("emptyState", "unexpected");
    let unknown = empty.replace("\"emptyState\":{}", "\"contents\":[{\"unsupported\":{}}]");
    let (yt, server) = signed(&[&empty, &malformed, &unknown]).await;
    assert!(
        yt.get_episodes_playlist(Some("SE"))
            .await
            .unwrap()
            .episodes
            .is_empty()
    );
    for _ in 0..2 {
        assert!(matches!(
            yt.get_episodes_playlist(Some("SE")).await,
            Err(Error::Format(_))
        ));
    }
    assert_eq!(server.await.unwrap().len(), 3);
}

#[tokio::test]
async fn episode_and_show_metadata_accept_split_and_simple_text() {
    let show = |duration: Value| {
        let h = json!({"musicResponsiveHeaderRenderer":{
          "title":{"runs":[{"text":"Title"}]},
          "straplineTextOne":{"runs":[{"text":"Two "},{"text":"Words","navigationEndpoint":{"browseEndpoint":{"browseId":"UC1"}}}]},
          "subtitle":{"runs":[{"text":"12 "},{"text":"May"}]},
          "progress":{"musicPlaybackProgressRenderer":{"durationText":duration}}
        }});
        json!({"contents":{"twoColumnBrowseResultsRenderer":{
            "tabs":[{"tabRenderer":{"content":{"sectionListRenderer":{"contents":[h]}}}}],
            "secondaryContents":{"sectionListRenderer":{"contents":[{"musicShelfRenderer":{"contents":[]}}]}}
        }}}).to_string()
    };
    let single = show(json!({"runs":[{"text":"5:20"}]}));
    let pair = show(json!({"runs":[{"text":" • "},{"text":"5:20"}]}));
    let split = show(json!({"runs":[{"text":" • "},{"text":"5:"},{"text":"20"}]}));
    let simple = show(json!({"simpleText":"5:20"}));
    let (yt, server) = mock(&[&single, &single, &pair, &simple, &split]).await;
    let p = yt.get_podcast("PL", None).await.unwrap();
    let a = p.author.unwrap();
    assert_eq!(a.name.as_deref(), Some("Two Words"));
    assert_eq!(a.id.as_deref(), Some("UC1"));
    for _ in 0..4 {
        let ep = yt.get_episode("MPED1").await.unwrap();
        assert_eq!(ep.date.as_deref(), Some("12 May"));
        assert_eq!(ep.duration.as_deref(), Some("5:20"));
        assert_eq!(ep.author.as_ref(), Some(&a));
    }
    assert_eq!(server.await.unwrap().len(), 5);
}

#[tokio::test]
async fn episode_date_skips_views_and_keeps_a_split_publication_date() {
    let page=json!({"contents":{"twoColumnBrowseResultsRenderer":{
        "tabs":[{"tabRenderer":{"content":{"sectionListRenderer":{"contents":[
            {"musicResponsiveHeaderRenderer":{"title":{"runs":[{"text":"Show"}]}}}
        ]}}}}],
        "secondaryContents":{"sectionListRenderer":{"contents":[{"musicShelfRenderer":{"contents":[
            {"musicMultiRowListItemRenderer":{"title":{"simpleText":"One"},"subtitle":{"runs":[
                {"text":"12K views"},{"text":" • "},{"text":"2d "},{"text":"ago"},{"text":" • "},{"text":"Show"}]}}},
            {"musicMultiRowListItemRenderer":{"title":{"simpleText":"Two"},"subtitle":{"simpleText":"1 view"}}},
            {"musicMultiRowListItemRenderer":{"title":{"simpleText":"Three"},"subtitle":{"simpleText":"Yesterday • 5 views"}}}
        ]}}]}}
    }}}).to_string();
    let (yt, server) = mock(&[&page]).await;
    let show = yt.get_podcast("PL", Some(3)).await.unwrap();
    assert_eq!(
        show.episodes
            .iter()
            .map(|e| e.date.as_deref())
            .collect::<Vec<_>>(),
        [Some("2d ago"), None, Some("Yesterday")]
    );
    server.await.unwrap();
}
