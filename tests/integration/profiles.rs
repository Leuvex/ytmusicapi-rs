//! Channel and public profile tests.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// Exercise the shared grid layout for playlists, videos, and episodes
// while checking the distinct header fields of channels and user profiles.

use super::*;

#[tokio::test]
async fn profiles_and_channels_share_sections_but_keep_distinct_headers() {
    let tile = json!({"musicTwoRowItemRenderer":{
        "title":{"runs":[{"text":"Mix","navigationEndpoint":{"browseEndpoint":{"browseId":"VLtest"}}}]},
        "navigationEndpoint":{"watchEndpoint":{"videoId":"v"}},
        "thumbnailRenderer":{"musicThumbnailRenderer":{"thumbnail":{"thumbnails":[{"url":"image"}]}}}
    }});
    let episode = json!({"musicMultiRowListItemRenderer":{"title":{"runs":[{"text":"Episode"}]}}});
    let profile = |name: &str, thumbnail: &str| {
        json!({
            "header":{"musicVisualHeaderRenderer":{
                "title":{"runs":[{"text":name}]},
                "thumbnail":{"musicThumbnailRenderer":{"thumbnail":{"thumbnails":[{"url":thumbnail}]}}}
            }},
            "contents":sections(json!([]))["contents"]
        }).to_string()
    };
    let user = profile("Listener", "user-photo");
    let channel = profile("Show", "channel-photo");
    let grid = sections(json!([{"gridRenderer":{"items":[tile,episode]}}])).to_string();
    let (yt, server) = mock(&[&user, &channel, &grid, &grid, &grid]).await;
    let profile = yt.get_user("user").await.unwrap();
    assert_eq!(profile.name, "Listener");
    assert!(profile.thumbnails.is_empty());
    let channel = yt.get_channel("channel").await.unwrap();
    assert_eq!(channel.name, "Show");
    assert_eq!(channel.thumbnails[0].url.as_deref(), Some("channel-photo"));
    let playlists = yt.get_user_playlists("user", "p").await.unwrap();
    assert_eq!(playlists[0].playlist_id.as_deref(), Some("test"));
    assert_eq!(playlists[0].thumbnails[0].url.as_deref(), Some("image"));
    assert_eq!(
        yt.get_user_videos("user", "v").await.unwrap()[0]
            .video_id
            .as_deref()
            .unwrap(),
        "v"
    );
    assert_eq!(
        yt.get_channel_episodes("channel", "e").await.unwrap()[0]
            .title
            .as_deref()
            .unwrap(),
        "Episode"
    );
    assert_eq!(server.await.unwrap()[4].1["params"], "e");
}
