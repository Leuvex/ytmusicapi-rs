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
         "description":{"runs":[{"text":"One "},{"text":"episode"}]}}}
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
