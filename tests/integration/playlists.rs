//! Playlist reads and edits.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// Check pagination, duplicate entries and edit requests. A lost response
// must not cause the client to submit a change twice.

use super::*;

#[tokio::test]
async fn playlist_switches_between_inline_and_shelf_continuations() {
    let marker = |token| json!({"continuationItemRenderer":{"continuationEndpoint":{"continuationCommand":{"token":token}}}});
    let shelf = |name, token| json!({"contents":[track(name)],"continuations":[{"nextContinuationData":{"continuation":token}}]});
    let first = |list: Value| {
        json!({"contents":{"twoColumnBrowseResultsRenderer":{"secondaryContents":{"sectionListRenderer":{
        "contents":[{"messageRenderer":{}},{"musicPlaylistShelfRenderer":list}]
    }}}}}).to_string()
    };
    let inline = first(json!({"contents":[track("1"),marker("one")]}));
    let other = first(shelf("2", "two"));
    let middle =
        json!({"continuationContents":{"musicPlaylistShelfContinuation":shelf("2", "two")}})
            .to_string();
    let last = json!({"onResponseReceivedActions":[{"appendContinuationItemsAction":{
        "continuationItems":[track("3"),marker("three")]
    }}]})
    .to_string();
    let end = json!({"continuationContents":{"musicPlaylistShelfContinuation":{"contents":[track("4")]}}}).to_string();
    let (yt, server) = mock(&[&inline, &middle, &last, &end, &other, &end]).await;
    let list = yt.get_playlist("OLA1", Default::default()).await.unwrap();
    assert_eq!(
        list.tracks
            .iter()
            .filter_map(|t| t.title.as_deref())
            .collect::<Vec<_>>(),
        ["1", "2", "3", "4"]
    );
    let mut page = yt.get_playlist_page("OLA1").await.unwrap();
    assert!(page.next_page().await.unwrap());
    assert_eq!(page.items[0].title.as_deref(), Some("4"));
    assert!(!page.has_next());
    let calls = server.await.unwrap();
    assert_eq!(calls[1].1["continuation"], "one");
    for i in [2, 5] {
        assert!(calls[i].0.ends_with("continuation=two"));
        assert_eq!(calls[i].1["browseId"], "VLOLA1");
    }
    assert_eq!(calls[3].1["continuation"], "three");
}

#[tokio::test]
async fn invalid_playlist_inputs_never_reach_the_server() {
    let (addr, assert_offline) = watch_connections();
    let yt = client(addr, "ru", Some(browser()), None);
    for name in ["", " \t", "a<b"] {
        assert!(matches!(
            yt.create_playlist(name, "", Default::default()).await,
            Err(Error::Invalid("playlist title"))
        ));
        let edit = EditPlaylist {
            title: Some(name),
            ..Default::default()
        };
        assert!(matches!(
            yt.edit_playlist("PL", edit).await,
            Err(Error::Invalid("playlist title"))
        ));
    }
    for id in ["  ", "VL ", "bad id"] {
        assert!(matches!(
            yt.get_playlist(id, Default::default()).await,
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            yt.delete_playlist(id).await,
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            yt.add_playlist_items("PL", &["v", id], None, false).await,
            Err(Error::Invalid(_))
        ));
        let create = CreatePlaylist {
            source_playlist: Some(id),
            ..Default::default()
        };
        assert!(matches!(
            yt.create_playlist("Good", "", create).await,
            Err(Error::Invalid(_))
        ));
    }
    let edit = EditPlaylist {
        move_item: Some(("valid", Some(""))),
        ..Default::default()
    };
    assert!(matches!(
        yt.edit_playlist("PL", edit).await,
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        yt.join_collaborative_playlist("PL", " ").await,
        Err(Error::Invalid(_))
    ));
    assert_offline();
}

#[tokio::test]
async fn keeps_duplicate_tracks_and_uses_body_continuations() {
    let track = json!({"musicResponsiveListItemRenderer":{"flexColumns":[
        {"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"one","navigationEndpoint":{"watchEndpoint":{"videoId":"A"}}}]}}}
    ]}});
    let token = json!({"continuationItemRenderer":{"continuationEndpoint":{"commandExecutorCommand":{
        "commands":[{"continuationCommand":{"request":"CONTINUATION_REQUEST_TYPE_BROWSE","token":"more"}}]
    }}}});
    let first = json!({"contents":{"twoColumnBrowseResultsRenderer":{"secondaryContents":{"sectionListRenderer":{
        "contents":[{"musicPlaylistShelfRenderer":{"targetId":"OLA1","contents":[track,token]}}]
    }}}}}).to_string();
    let more = json!({"onResponseReceivedActions":[{"appendContinuationItemsAction":{"continuationItems":[track]}}]}).to_string();
    let (yt, server) = mock(&[&first, &more, &first, "{}"]).await;
    let out = yt.get_playlist("VLOLA1", Default::default()).await.unwrap();
    assert_eq!(out.track_count, Some(2));
    assert_eq!(out.tracks[0], out.tracks[1]);
    assert_eq!(out.playlist_id.as_deref(), Some("OLA1"));
    assert_eq!(
        out.tracks
            .iter()
            .map(|t| t.video_id.as_deref())
            .collect::<Vec<_>>(),
        [Some("A"), Some("A")]
    );
    assert!(matches!(
        yt.get_playlist("OLA1", Default::default()).await,
        Err(Error::Format(_))
    ));
    let calls = server.await.unwrap();
    assert_eq!(calls[0].1["browseId"], "VLOLA1");
    assert_eq!(calls[1].1["continuation"], "more");
    assert!(calls[1].1.get("browseId").is_none());
}

#[tokio::test]
async fn collaborative_playlist_keeps_avatars_votes_and_the_album_after_the_contributor() {
    let header = json!({"musicResponsiveHeaderRenderer":{
        "title":{"runs":[{"text":"Shared"}]},
        "facepile":{"avatarStackViewModel":{
            "avatars":[{"avatarViewModel":{"image":{"sources":[{"url":"avatar"}]}}}],
            "rendererContext":{
                "accessibilityContext":{"label":"Two people"},
                "commandContext":{"onTap":{"innertubeCommand":{
                    "showEngagementPanelEndpoint":{"identifier":{"tag":"PAplaylist_collaborate"}}
                }}}
            }
        }}
    }});
    let mut row = track("Song");
    let item = &mut row["musicResponsiveListItemRenderer"];
    for name in ["Artist", "Contributor", "Album"] {
        item["flexColumns"].as_array_mut().unwrap().push(json!({
            "musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":name}]}}
        }));
    }
    item["flexColumns"][2]["musicResponsiveListItemFlexColumnRenderer"]["text"]["runs"][0]["navigationEndpoint"] =
        json!({"browseEndpoint":{"browseId":"UCcontributor"}});
    item["engagementBar"] = json!({"engagementBarViewModel":{"actions":[
        {"votingViewModel":{"initialState":{"votes":3,"status":"UPVOTED"}}}
    ]}});
    let page = json!({"contents":{"twoColumnBrowseResultsRenderer":{
        "tabs":[{"tabRenderer":{"content":{"sectionListRenderer":{"contents":[header]}}}}],
        "secondaryContents":{"sectionListRenderer":{"contents":[{"musicPlaylistShelfRenderer":{"contents":[row]}}]}}
    }}}).to_string();
    let (yt, server) = mock(&[&page]).await;
    let list = yt.get_playlist("PL1", Default::default()).await.unwrap();
    let people = list.collaborators.unwrap();
    assert_eq!(people.text.as_deref(), Some("Two people"));
    assert_eq!(people.avatars[0].url.as_deref(), Some("avatar"));
    let song = &list.tracks[0];
    assert_eq!(song.artists[0].name.as_deref(), Some("Artist"));
    assert_eq!(song.album.as_ref().unwrap().name.as_deref(), Some("Album"));
    let vote = song.community_vote_status.as_ref().unwrap();
    assert_eq!(vote.net_vote_value, Some(3));
    assert_eq!(vote.status.as_deref(), Some("UPVOTED"));
    assert_eq!(vote.status(), Some(VoteStatus::Upvoted));
    server.await.unwrap();
}

#[tokio::test]
async fn owner_can_request_suggestions_and_related_playlists_in_order() {
    let header = json!({"musicEditablePlaylistDetailHeaderRenderer":{"playlistId":"PL1",
        "header":{"musicResponsiveHeaderRenderer":{"title":{"runs":[{"text":"Mix"}]}}}}});
    let next = |token: &str| json!([{"nextContinuationData":{"continuation":token}}]);
    let page = json!({"contents":{"twoColumnBrowseResultsRenderer":{
        "tabs":[{"tabRenderer":{"content":{"sectionListRenderer":{"contents":[header]}}}}],
        "secondaryContents":{"sectionListRenderer":{"continuations":next("suggestions"),
            "contents":[{"musicPlaylistShelfRenderer":{"contents":[]}}]}}
    }}})
    .to_string();
    let reload = |token: &str| json!([{"reloadContinuationData":{"continuation":token}}]);
    let suggestions = json!({"continuationContents":{"sectionListContinuation":{
        "contents":[{"musicShelfRenderer":{"contents":[track("First")],"continuations":reload("more")}}],
        "continuations":next("related")
    }}}).to_string();
    let more = json!({"continuationContents":{"musicShelfContinuation":{
        "contents":[track("Second")],"continuations":next("last")
    }}})
    .to_string();
    let last = json!({"continuationContents":{"musicShelfContinuation":{
        "contents":[track("Third")],"continuations":reload("unused")
    }}})
    .to_string();
    let related = json!({"continuationContents":{"sectionListContinuation":{
        "contents":[{"musicCarouselShelfRenderer":{"contents":[{"musicTwoRowItemRenderer":{
            "title":{"runs":[{"text":"Other","navigationEndpoint":{"browseEndpoint":{"browseId":"VLPL2"}}}]}
        }}]}}]
    }}}).to_string();
    let no_shelf = json!({"continuationContents":{"sectionListContinuation":{
        "contents":[],"continuations":next("related")
    }}})
    .to_string();
    for (first, suggestions_limit) in [(&suggestions, 0), (&no_shelf, 0), (&no_shelf, 3)] {
        let (yt, server) = signed(&[&page, first, &related]).await;
        let result = yt
            .get_playlist(
                "PL1",
                PlaylistOptions {
                    related: true,
                    suggestions_limit,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(result.suggestions.is_empty());
        assert_eq!(result.related[0].playlist_id.as_deref(), Some("PL2"));
        let calls = server.await.unwrap();
        assert!(calls[2].0.ends_with("continuation=related"));
    }

    let (yt, server) = signed(&[&page, "{}"]).await;
    assert!(matches!(
        yt.get_playlist(
            "PL1",
            PlaylistOptions {
                related: true,
                ..Default::default()
            }
        )
        .await,
        Err(Error::Format("playlist.sectionListContinuation"))
    ));
    server.await.unwrap();

    let empty = r#"{"continuationContents":{"musicShelfContinuation":{"contents":[]}}}"#;
    let (yt, server) = signed(&[&page, &suggestions, empty]).await;
    let partial = yt
        .get_playlist(
            "PL1",
            PlaylistOptions {
                suggestions_limit: 2,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(partial.suggestions.len(), 1);
    assert_eq!(partial.suggestions[0].title.as_deref(), Some("First"));
    assert!(partial.related.is_empty());
    server.await.unwrap();

    let repeated = json!({"continuationContents":{"musicShelfContinuation":{
        "contents":[track("Second")],"continuations":reload("more")
    }}})
    .to_string();
    let (yt, server) = signed(&[&page, &suggestions, &repeated]).await;
    let options = PlaylistOptions {
        suggestions_limit: 3,
        ..Default::default()
    };
    assert!(matches!(
        yt.get_playlist("PL1", options).await,
        Err(Error::PaginationLoop)
    ));
    server.await.unwrap();

    let (yt, server) = signed(&[&page, &suggestions, &more, &last, &related]).await;
    let out = yt
        .get_playlist(
            "PL1",
            PlaylistOptions {
                suggestions_limit: 3,
                related: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        out.suggestions
            .iter()
            .map(|s| s.title.as_deref())
            .collect::<Vec<_>>(),
        [Some("First"), Some("Second"), Some("Third")]
    );
    assert_eq!(out.related[0].playlist_id.as_deref(), Some("PL2"));
    let calls = server.await.unwrap();
    for (request, token) in calls[1..]
        .iter()
        .zip(["suggestions", "more", "last", "related"])
    {
        assert!(
            request.0.ends_with(&format!("continuation={token}")),
            "expected {token}"
        );
    }
}

#[tokio::test]
async fn playlist_duration_prefers_fixed_columns_and_sums_known_lengths() {
    let row = |fixed: Option<&str>| {
        let mut item = json!({"flexColumns":[
            {"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"1:02"}]}}}
        ]});
        if let Some(text) = fixed {
            item["fixedColumns"] = json!([{"musicResponsiveListItemFixedColumnRenderer":{
                "text":{"simpleText":text}
            }}]);
        }
        json!({"musicResponsiveListItemRenderer":item})
    };
    let tracks = json!({"musicPlaylistShelfRenderer":{"contents":[
        row(None), row(Some(" 2:03 ")), row(Some("unknown"))
    ]}});
    let page = json!({"contents":{"twoColumnBrowseResultsRenderer":{
        "secondaryContents":{"sectionListRenderer":{"contents":[tracks]}}
    }}})
    .to_string();
    let (yt, server) = mock(&[&page]).await;
    let result = yt.get_playlist("OLA1", Default::default()).await.unwrap();
    assert_eq!(result.duration_seconds, Some(185));
    assert_eq!(result.tracks[0].duration_seconds, Some(62));
    assert_eq!(result.tracks[1].duration_seconds, Some(123));
    assert_eq!(result.tracks[2].duration_seconds, None);
    server.await.unwrap();
}

#[tokio::test]
async fn playlist_lifecycle_keeps_entry_ids_and_distinguishes_false() {
    let ok = r#"{"status":"STATUS_SUCCEEDED"}"#;
    let added = json!({"status":"STATUS_SUCCEEDED","playlistEditResults":[
        {"playlistEditVideoAddedResultData":{"videoId":"v","setVideoId":"first"}},
        {"playlistEditVideoAddedResultData":{"videoId":"v","setVideoId":"second"}}
    ]})
    .to_string();
    let invite = r#"{"status":"STATUS_SUCCEEDED","collaborationInviteLink":"https://music.youtube.com/playlist?list=PL&jct=abc%3D"}"#;
    let deleted = r#"{"responseContext":{}}"#;
    let (yt, server) = signed(&[
        r#"{"playlistId":"PL"}"#,
        &added,
        ok,
        ok,
        invite,
        ok,
        ok,
        deleted,
    ])
    .await;
    assert!(matches!(
        yt.create_playlist("<bad>", "", Default::default()).await,
        Err(Error::Invalid("playlist title"))
    ));
    let result = yt
        .create_playlist(
            "Mix",
            "<b>text</b>",
            CreatePlaylist {
                video_ids: Some(&["a"]),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(result, "PL");
    assert!(matches!(
        yt.add_playlist_items("PL", &[], None, true).await,
        Err(Error::Invalid("empty playlist update"))
    ));
    assert!(matches!(
        yt.add_playlist_items("PL", &["v", "v"], None, false).await,
        Err(Error::Invalid("duplicate video ID"))
    ));
    let rows = yt
        .add_playlist_items("VLPL", &["v", "v"], None, true)
        .await
        .unwrap();
    let second = rows.added[1].as_ref().unwrap();
    assert_eq!(second.set_video_id, "second");
    let edit = EditPlaylist {
        title: Some("New"),
        description: Some("D"),
        privacy: Some(PrivacyStatus::Unlisted),
        collaboration: Some(false),
        move_item: Some(("second", Some("first"))),
        add_playlist_id: Some("source"),
        sort_order: Some(PlaylistSortOrder::TopVoted),
        add_to_top: Some(false),
        vote_option: Some(PlaylistVoteEditOptions::CollaboratorsOnly),
    };
    assert_eq!(
        yt.edit_playlist("VLPL", edit)
            .await
            .unwrap()
            .status
            .as_deref(),
        Some("STATUS_SUCCEEDED")
    );
    for (video, entry) in [("v", ""), ("", "id"), ("v", " ")] {
        let bad = PlaylistEntry {
            video_id: video.into(),
            set_video_id: entry.into(),
        };
        assert!(matches!(
            yt.remove_playlist_items("PL", &[second.clone(), bad]).await,
            Err(Error::Invalid(_))
        ));
    }
    yt.remove_playlist_items("PL", std::slice::from_ref(second))
        .await
        .unwrap();
    let token = yt
        .edit_playlist(
            "PL",
            EditPlaylist {
                collaboration: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(token.join_collaboration_token.as_deref(), Some("abc="));
    yt.join_collaborative_playlist("PL", "abc=").await.unwrap();
    yt.add_playlist_items("PL", &[], Some("source"), false)
        .await
        .unwrap();
    assert_eq!(yt.delete_playlist("VLPL").await.unwrap().status, None);
    let calls = server.await.unwrap();
    assert_eq!(calls[0].1["description"], "text");
    assert_eq!(calls[0].1["privacyStatus"], "PRIVATE");
    assert_eq!(calls[1].1["playlistId"], "PL");
    assert_eq!(
        calls[1].1["actions"][1]["dedupeOption"],
        "DEDUPE_OPTION_SKIP"
    );
    let actions = &calls[2].1["actions"];
    assert_eq!(actions.as_array().unwrap().len(), 9);
    assert_eq!(actions[2]["playlistPrivacy"], "UNLISTED");
    assert_eq!(actions[3]["closedToContributions"], true);
    assert_eq!(actions[4]["setVideoId"], "second");
    assert_eq!(actions[4]["movedSetVideoIdSuccessor"], "first");
    assert_eq!(actions[6]["playlistVideoOrder"], 6);
    assert_eq!(actions[7]["addToTop"], "false");
    assert_eq!(actions[8]["itemVotePermission"], 2);
    assert_eq!(calls[3].1["actions"][0]["setVideoId"], "second");
    assert_eq!(calls[5].1["actions"][0]["joinCollaborationToken"], "abc=");
    assert_eq!(
        calls[6].1["actions"][1].get("addedVideoId"),
        Some(&Value::Null)
    );
    assert_eq!(calls[7].1["playlistId"], "PL");
}

#[tokio::test]
async fn empty_description_and_successful_invite_without_token() {
    let ok = r#"{"status":"STATUS_SUCCEEDED"}"#;
    let (yt, server) = signed(&[ok, ok]).await;
    assert!(matches!(
        yt.edit_playlist("PL", Default::default()).await,
        Err(Error::Invalid(_))
    ));
    let clear = EditPlaylist {
        description: Some(""),
        ..Default::default()
    };
    assert_eq!(
        yt.edit_playlist("PL", clear)
            .await
            .unwrap()
            .status
            .as_deref(),
        Some("STATUS_SUCCEEDED")
    );
    let invite = EditPlaylist {
        collaboration: Some(true),
        ..Default::default()
    };
    let updated = yt.edit_playlist("PL", invite).await.unwrap();
    assert_eq!(updated.status.as_deref(), Some("STATUS_SUCCEEDED"));
    assert_eq!(updated.status(), Some(ChangeStatus::Succeeded));
    assert!(updated.join_collaboration_token.is_none());
    let calls = server.await.unwrap();
    assert_eq!(
        calls[0].1["actions"],
        json!([{"action":"ACTION_SET_PLAYLIST_DESCRIPTION","playlistDescription":""}])
    );
}

#[tokio::test]
async fn mutations_are_not_retried_on_ambiguous_failure() {
    let (yt, server) = signed(&[
        r#"{"actions":[{"showEngagementPanelEndpoint":{}}]}"#,
        "401",
        "drop",
        r#"{"status":"DENIED"}"#,
    ])
    .await;
    assert!(matches!(
        yt.create_playlist("title", "", Default::default()).await,
        Err(Error::ConfirmationRequired)
    ));
    assert!(matches!(
        yt.unsubscribe_artists(&["a"]).await,
        Err(Error::SessionExpired)
    ));
    assert!(matches!(
        yt.delete_playlist("id").await,
        Err(Error::UnknownOutcome)
    ));
    assert_eq!(
        yt.join_collaborative_playlist("id", "token")
            .await
            .unwrap()
            .status
            .as_deref(),
        Some("DENIED")
    );
    let calls = server.await.unwrap();
    assert_eq!(calls.len(), 4);
    assert!(calls[3].0.contains("edit_playlist"));
}

#[tokio::test]
async fn playlist_pages_keep_individual_entry_ids_and_send_body_tokens() {
    let entry = |id: &str| {
        let mut row = track("same song");
        row["musicResponsiveListItemRenderer"]["menu"] = json!({"menuRenderer":{"items":[
            {"menuServiceItemRenderer":{"serviceEndpoint":{"playlistEditEndpoint":{
                "actions":[{"setVideoId":id,"removedVideoId":"song"}]
            }}}}
        ]}});
        row
    };
    let token = json!({"continuationItemRenderer":{"continuationEndpoint":{
        "continuationCommand":{"token":"more+/="}
    }}});
    let first = json!({"contents":{"twoColumnBrowseResultsRenderer":{"secondaryContents":{"sectionListRenderer":{
        "contents":[{"musicPlaylistShelfRenderer":{"targetId":"OLA1","contents":[entry("one"),token]}}]
    }}}}}).to_string();
    let more = json!({"onResponseReceivedActions":[{"appendContinuationItemsAction":{
        "continuationItems":[entry("two"),token]
    }}]})
    .to_string();
    let (yt, server) = mock(&[&first, "{}", &more]).await;
    assert!(matches!(
        yt.get_playlist_page("LM").await,
        Err(Error::AuthenticationRequired)
    ));
    let mut list = yt.get_playlist_page("VLOLA1").await.unwrap();
    assert_eq!(list.items[0].set_video_id.as_deref(), Some("one"));
    assert!(matches!(list.next_page().await, Err(Error::Format(_))));
    assert!(list.next_page().await.unwrap());
    assert_eq!(list.items.len(), 1);
    assert_eq!(list.items[0].set_video_id.as_deref(), Some("two"));
    assert!(matches!(list.next_page().await, Err(Error::PaginationLoop)));
    let calls = server.await.unwrap();
    assert_eq!(calls[0].1["browseId"], "VLOLA1");
    assert_eq!(calls[1], calls[2]);
    assert_eq!(calls[1].0, "/youtubei/v1/browse?alt=json");
    assert_eq!(calls[1].1["continuation"], "more+/=");
    assert!(calls[1].1.get("browseId").is_none());
}

#[tokio::test]
async fn playlist_limit_starts_after_first_page_and_keeps_last_page_whole() {
    let token = json!({"continuationItemRenderer":{"continuationEndpoint":{
        "continuationCommand":{"token":"more"}
    }}});
    let first = json!({"contents":{"twoColumnBrowseResultsRenderer":{"secondaryContents":{"sectionListRenderer":{
        "contents":[{"musicPlaylistShelfRenderer":{"targetId":"OLA1","contents":[track("one"),token]}}]
    }}}}}).to_string();
    let more = json!({"onResponseReceivedActions":[{"appendContinuationItemsAction":{
        "continuationItems":[track("two"),track("three"),token]
    }}]})
    .to_string();
    let (yt, server) = mock(&[&first, &first, &more]).await;
    for (limit, count) in [(0, 1), (1, 3)] {
        let options = PlaylistOptions {
            limit: Some(limit),
            ..Default::default()
        };
        let list = yt.get_playlist("OLA1", options).await.unwrap();
        assert_eq!(list.tracks.len(), count);
        assert_eq!(list.track_count, Some(count as u64));
    }
    assert_eq!(server.await.unwrap().len(), 3);
}

#[tokio::test]
async fn choice_actions_must_target_the_exact_playlist_and_video() {
    let offered = json!({
        "playlistId":"PLcopy", "title":{"simpleText":"copy"}, "containsSelectedVideos":"ALL",
        "addToPlaylistServiceEndpoint":{"playlistEditEndpoint":{
            "playlistId":"PLcopy","actions":[{"action":"ACTION_ADD_VIDEO","addedVideoId":"track"}]}},
        "removeFromPlaylistServiceEndpoint":{"playlistEditEndpoint":{
            "playlistId":"PLcopy","actions":[{"action":"ACTION_REMOVE_VIDEO_BY_VIDEO_ID","removedVideoId":"track"}]}}
    });
    let mut rows = vec![offered.clone()];
    for (path, value) in [
        (
            "/addToPlaylistServiceEndpoint/playlistEditEndpoint/playlistId",
            json!("PLother"),
        ),
        (
            "/removeFromPlaylistServiceEndpoint/playlistEditEndpoint/actions/0/removedVideoId",
            json!("other"),
        ),
        (
            "/removeFromPlaylistServiceEndpoint/playlistEditEndpoint/actions/0/action",
            json!("ACTION_ADD_VIDEO"),
        ),
        ("/addToPlaylistServiceEndpoint", json!({})),
    ] {
        let mut row = offered.clone();
        *row.pointer_mut(path).unwrap() = value;
        rows.push(row);
    }
    for flags in [
        json!({"canEdit":false}),
        json!({"isEditable":false,"canEdit":true}),
        json!({"isEditable":true,"canEdit":false}),
        json!({"isEditable":"unknown"}),
        json!({"isDisabled":true}),
    ] {
        let mut row = offered.clone();
        row.as_object_mut()
            .unwrap()
            .extend(flags.as_object().unwrap().clone());
        rows.push(row);
    }
    let options = rows
        .into_iter()
        .map(|o| json!({"playlistAddToOptionRenderer":o}))
        .collect::<Vec<_>>();
    let response = json!({"addToPlaylistRenderer":{"playlists":options}}).to_string();
    let (yt, server) = signed(&[&response]).await;
    let choices = yt.get_playlist_choices("track").await.unwrap();
    assert_eq!(
        choices.iter().map(|c| c.is_editable).collect::<Vec<_>>(),
        [
            Some(true),
            None,
            None,
            None,
            None,
            Some(false),
            Some(false),
            Some(false),
            None,
            None
        ]
    );
    let calls = server.await.unwrap();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].0.contains("playlist/get_add_to_playlist?"));
    assert!(calls[0].1.get("actions").is_none());
}

#[tokio::test]
async fn playlist_choices_keep_duplicates_and_only_report_explicit_flags() {
    let own = json!({"playlistAddToOptionRenderer":{
        "playlistId":"PLown","title":{"simpleText":"Shared title"},
        "containsSelectedVideos":"ALL","isEditable":true
    }});
    let saved = json!({"playlistAddToOptionRenderer":{
        "playlistId":"PLsaved","title":{"runs":[{"text":"Shared "},{"text":"title"}]},
        "containsSelectedVideos":"NONE","isEditable":false
    }});
    let shared = json!({"playlistAddToOptionRenderer":{
        "playlistId":"PLshared","title":{"simpleText":"Collaboration"},
        "containsSelectedVideos":"SOME","addToPlaylistServiceEndpoint":{}
    }});
    let response = json!({"contents":[{"addToPlaylistRenderer":{"playlists":[
        own, saved, {"buttonRenderer":{}}, shared
    ]}}]})
    .to_string();
    let (yt, server) = signed(&[&response]).await;
    let choices = yt.get_playlist_choices("v").await.unwrap();
    assert_eq!(
        json!(choices).as_array().unwrap().as_slice(),
        [
            json!({"playlistId":"PLown","title":"Shared title","containsVideo":true,"isEditable":true}),
            json!({"playlistId":"PLsaved","title":"Shared title","containsVideo":false,"isEditable":false}),
            json!({"playlistId":"PLshared","title":"Collaboration","containsVideo":null,"isEditable":null}),
        ]
    );
    let calls = server.await.unwrap();
    assert_eq!(calls.len(), 1);
    assert!(
        calls[0]
            .0
            .starts_with("/youtubei/v1/playlist/get_add_to_playlist?")
    );
    assert_eq!(calls[0].1["videoIds"], json!(["v"]));
    assert!(calls[0].1.get("actions").is_none());
}

#[tokio::test]
async fn playlist_choices_handle_empty_popup_and_rejections() {
    let empty = json!({"actions":[{"openPopupAction":{"popup":{"addToPlaylistRenderer":{"playlists":[]}}}}]}).to_string();
    let (yt, server) = signed(&[&empty, "401", "403", "{}"]).await;
    for id in ["", "a b", "a/b"] {
        assert!(matches!(
            yt.get_playlist_choices(id).await,
            Err(Error::Invalid(_))
        ));
    }
    assert!(yt.get_playlist_choices("v").await.unwrap().is_empty());
    assert!(matches!(
        yt.get_playlist_choices("v").await,
        Err(Error::SessionExpired)
    ));
    assert!(matches!(
        yt.get_playlist_choices("v").await,
        Err(Error::Http(403))
    ));
    assert!(matches!(
        yt.get_playlist_choices("v").await,
        Err(Error::Format(_))
    ));
    assert_eq!(server.await.unwrap().len(), 4);
}

fn cover_file() -> tempfile::NamedTempFile {
    let file = tempfile::NamedTempFile::new().unwrap();
    // A 1x1 grayscale PNG.
    std::fs::write(
        file.path(),
        [
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1,
            8, 0, 0, 0, 0, 58, 126, 155, 85, 0, 0, 0, 10, 73, 68, 65, 84, 120, 156, 99, 96, 0, 0,
            0, 2, 0, 1, 72, 175, 164, 113, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
        ],
    )
    .unwrap();
    file
}

#[tokio::test]
async fn playlist_cover_upload_then_removal_only_change_the_image() {
    let file = cover_file();
    let blob = r#"{"encryptedBlobId":"image"}"#;
    let updated = r#"{"newHeader":{"musicResponsiveHeaderRenderer":{"thumbnail":{"musicThumbnailRenderer":{"thumbnail":{"thumbnails":[{"url":"cover"}]}}}}}}"#;
    let ok = r#"{"status":"STATUS_SUCCEEDED"}"#;
    let (yt, server) = signed(&[
        "image-slot",
        blob,
        ok,
        ok,
        ok,
        "image-alt",
        blob,
        updated,
        updated,
    ])
    .await;
    yt.set_playlist_thumbnail("VLPL1", file.path())
        .await
        .unwrap();
    yt.remove_playlist_thumbnail("PL1").await.unwrap();
    yt.remove_playlist_thumbnail("VLPL1").await.unwrap();
    yt.set_playlist_thumbnail("PL1", file.path()).await.unwrap();
    assert!(matches!(
        yt.remove_playlist_thumbnail("PL1").await,
        Err(Error::UnknownOutcome)
    ));
    let calls = server.await.unwrap();
    let url = "/playlist_image_upload/playlist_custom_thumbnail";
    assert_eq!(calls[0].0, url);
    assert_eq!(calls[0].1, 67);
    assert_eq!(
        calls[1].0,
        format!("{url}?upload_id=a%2B%2F%3D&upload_protocol=resumable")
    );
    assert_eq!(calls[1].1, 67);
    assert_eq!(
        calls[6].0,
        format!("{url}?upload_id=alt&upload_protocol=resumable")
    );
    for i in [2, 3, 4, 7] {
        assert!(calls[i].0.starts_with("/youtubei/v1/browse/edit_playlist?"));
        assert_eq!(calls[i].1["playlistId"], "PL1");
        let action = if i == 2 || i == 7 {
            json!({"action":"ACTION_SET_CUSTOM_THUMBNAIL","addedCustomThumbnail":{
                "playlistScottyEncryptedBlobId":"image",
                "imageKey":{"name":"studio_square_thumbnail","type":"PLAYLIST_IMAGE_TYPE_CUSTOM_THUMBNAIL"}
            }})
        } else {
            json!({"action":"ACTION_REMOVE_CUSTOM_THUMBNAIL","deletedCustomThumbnail":{
                "type":"PLAYLIST_IMAGE_TYPE_CUSTOM_THUMBNAIL","name":"studio_square_thumbnail"
            }})
        };
        assert_eq!(calls[i].1["actions"], json!([action]));
    }
}

#[tokio::test]
async fn cover_rejects_invalid_files_and_missing_credentials_before_network() {
    let (addr, assert_offline) = watch_connections();
    let guest = client(addr, "ru", None, None);
    assert!(matches!(
        guest.set_playlist_thumbnail("PL", "absent").await,
        Err(Error::AuthenticationRequired)
    ));
    assert!(matches!(
        guest.remove_playlist_thumbnail("PL").await,
        Err(Error::AuthenticationRequired)
    ));
    let bearer = Session::from_json(r#"{"Authorization":"Bearer example"}"#, None).unwrap();
    let oauth = client(addr, "ru", Some(bearer), None);
    assert!(matches!(
        oauth.set_playlist_thumbnail("PL", "absent").await,
        Err(Error::Invalid("browser session required"))
    ));
    let yt = client(addr, "ru", Some(browser()), None);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("image.png");
    for id in ["", "VL", "PL invalid", "../PL"] {
        assert!(matches!(
            yt.set_playlist_thumbnail(id, &path).await,
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            yt.remove_playlist_thumbnail(id).await,
            Err(Error::Invalid(_))
        ));
    }
    assert!(matches!(
        yt.set_playlist_thumbnail("PL", dir.path()).await,
        Err(Error::Invalid(_))
    ));
    for data in [
        b"".as_slice(),
        b"not an image",
        b"\x89PNG\r\n\x1a\n",
        b"\xff\xd8\xff\x00",
    ] {
        std::fs::write(&path, data).unwrap();
        assert!(matches!(
            yt.set_playlist_thumbnail("PL", &path).await,
            Err(Error::Invalid(_))
        ));
    }
    std::fs::File::create(&path)
        .unwrap()
        .set_len(16 * 1024 * 1024 + 1)
        .unwrap();
    assert!(matches!(
        yt.set_playlist_thumbnail("PL", &path).await,
        Err(Error::Invalid("cover size"))
    ));
    assert_offline();
}

#[tokio::test]
async fn cover_upload_refuses_foreign_targets_and_stops_before_editing() {
    let file = cover_file();
    let (yt, server) = signed(&[
        "foreign",
        "image-wrong-path",
        "401",
        "403",
        "image-slot",
        "drop",
        "image-slot",
        r#"{"encryptedBlobId":""}"#,
        "image-url",
        "403",
    ])
    .await;
    for _ in 0..2 {
        assert!(matches!(
            yt.set_playlist_thumbnail("PL", file.path()).await,
            Err(Error::Format(_))
        ));
    }
    assert!(matches!(
        yt.set_playlist_thumbnail("PL", file.path()).await,
        Err(Error::SessionExpired)
    ));
    assert!(matches!(
        yt.set_playlist_thumbnail("PL", file.path()).await,
        Err(Error::Http(403))
    ));
    assert!(matches!(
        yt.set_playlist_thumbnail("PL", file.path()).await,
        Err(Error::Network(_))
    ));
    assert!(matches!(
        yt.set_playlist_thumbnail("PL", file.path()).await,
        Err(Error::Format(_))
    ));
    assert!(matches!(
        yt.set_playlist_thumbnail("PL", file.path()).await,
        Err(Error::Http(403))
    ));
    let calls = server.await.unwrap();
    assert!(
        calls
            .iter()
            .all(|(path, _)| path.starts_with("/playlist_image_upload/playlist_custom_thumbnail"))
    );
    assert!(
        calls[9]
            .0
            .ends_with("?upload_id=url%2Bid&upload_protocol=resumable")
    );
}

#[tokio::test]
async fn cover_edits_reject_denials_and_never_retry_ambiguous_results() {
    let file = cover_file();
    let blob = r#"{"encryptedBlobId":"blob"}"#;
    let denied = r#"{"status":"STATUS_FAILED","newHeader":{}}"#;
    let (yt, server) = signed(&[
        "image-slot",
        blob,
        denied,
        "image-slot",
        blob,
        "drop",
        "image-slot",
        blob,
        "403",
        "400",
        "403",
        denied,
        "{}",
        "204",
        "500",
    ])
    .await;
    assert!(matches!(
        yt.set_playlist_thumbnail("PL", file.path()).await,
        Err(Error::Rejected)
    ));
    assert!(matches!(
        yt.set_playlist_thumbnail("PL", file.path()).await,
        Err(Error::UnknownOutcome)
    ));
    assert!(matches!(
        yt.set_playlist_thumbnail("PL", file.path()).await,
        Err(Error::Http(403))
    ));
    assert!(matches!(
        yt.remove_playlist_thumbnail("PL").await,
        Err(Error::Http(400))
    ));
    assert!(matches!(
        yt.remove_playlist_thumbnail("PL").await,
        Err(Error::Http(403))
    ));
    assert!(matches!(
        yt.remove_playlist_thumbnail("PL").await,
        Err(Error::Rejected)
    ));
    for _ in 0..3 {
        assert!(matches!(
            yt.remove_playlist_thumbnail("PL").await,
            Err(Error::UnknownOutcome)
        ));
    }
    assert_eq!(server.await.unwrap().len(), 15);
}

#[tokio::test]
async fn jpeg_cover_is_identified_by_content_and_requires_confirmation() {
    let file = tempfile::NamedTempFile::new().unwrap();
    // Baseline 1x1 grayscale JPEG.
    std::fs::write(
        file.path(),
        [
            255, 216, 255, 219, 0, 67, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
            1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
            1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 255, 192, 0, 11, 8, 0, 1, 0, 1, 1, 1,
            17, 0, 255, 196, 0, 38, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 16, 1, 0,
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 218, 0, 8, 1, 1, 0, 0, 63, 0, 63,
            255, 217,
        ],
    )
    .unwrap();
    let (yt, server) = signed(&["image-slot", r#"{"encryptedBlobId":"image"}"#, "{}"]).await;
    assert!(matches!(
        yt.set_playlist_thumbnail("PL", file.path()).await,
        Err(Error::UnknownOutcome)
    ));
    let calls = server.await.unwrap();
    assert_eq!(calls[1].1, 137);
    assert_eq!(calls.len(), 3);
}

#[tokio::test]
async fn reliability_playlist_skips_unrelated_actions_and_deleted_pages() {
    let marker = |token: &str| {
        json!({"continuationItemRenderer":{"continuationEndpoint":{
            "continuationCommand":{"token":token}
        }}})
    };
    let first = json!({"contents":{"twoColumnBrowseResultsRenderer":{"secondaryContents":{"sectionListRenderer":{
        "contents":[{"musicPlaylistShelfRenderer":{"targetId":"OLA1","contents":[track("First"),marker("one")]}}]
    }}}}}).to_string();
    let more = |rows: Value| {
        json!({"onResponseReceivedActions":[{"unrelatedAction":{}},
        {"appendContinuationItemsAction":{"continuationItems":rows}}]})
        .to_string()
    };
    let placeholder = |label: &str| {
        json!({"musicResponsiveListItemRenderer":{
            "musicItemRendererDisplayPolicy":"MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT",
            "flexColumns":[{"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":label}]}}}]
        }})
    };
    let middle = more(json!([
        placeholder("Song deleted"),
        placeholder("Песня удалена"),
        marker("two")
    ]));
    let mut unavailable = placeholder("Unavailable");
    unavailable["musicResponsiveListItemRenderer"]["playlistItemData"] = json!({"videoId":"known"});
    let last = more(json!([track("Last"), track("Song deleted"), unavailable]));
    let (yt, server) = mock(&[&first, &middle, &last]).await;
    let mut page = yt.get_playlist_page("OLA1").await.unwrap();
    assert!(page.next_page().await.unwrap());
    assert_eq!(page.items[0].title.as_deref(), Some("Last"));
    assert_eq!(page.items[1].title.as_deref(), Some("Song deleted"));
    assert_eq!(page.items[1].video_id.as_deref(), Some("v"));
    assert_eq!(page.items[2].is_available, Some(false));
    assert!(!page.has_next());
    let calls = server.await.unwrap();
    assert_eq!(calls[1].1["continuation"], "one");
    assert_eq!(calls[2].1["continuation"], "two");
}

#[tokio::test]
async fn reliability_playlist_confirmation_and_literal_description_are_preserved() {
    let confirm = r#"{"actions":[{"update":{}},{"showEngagementPanelEndpoint":{}}]}"#;
    let (yt, server) = signed(&[
        confirm,
        r#"{"playlistId":"PL"}"#,
        r#"{"status":"STATUS_SUCCEEDED"}"#,
    ])
    .await;
    assert!(matches!(
        yt.delete_playlist("PL").await,
        Err(Error::ConfirmationRequired)
    ));
    let desc = r#"2 < 3 > 1, <a title="1 > 0">Музыка</a> &amp; <b>jazz</b> <end"#;
    assert_eq!(
        yt.create_playlist("name", desc, Default::default())
            .await
            .unwrap(),
        "PL"
    );
    yt.edit_playlist(
        "PL",
        EditPlaylist {
            description: Some(desc),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let calls = server.await.unwrap();
    assert_eq!(calls.len(), 3);
    assert_eq!(
        calls[2].1["actions"][0]["playlistDescription"],
        calls[1].1["description"]
    );
    assert_eq!(
        calls[1].1["description"],
        "2 < 3 > 1, Музыка &amp; jazz <end"
    );
}

#[tokio::test]
async fn reliability_cover_signout_prevents_editing_even_with_a_blob_id() {
    let file = cover_file();
    let body = r#"{"responseContext":{"mainAppWebResponseContext":{"loggedOut":true}},"encryptedBlobId":"private-blob"}"#;
    let (yt, server) = signed(&["image-slot", body]).await;
    assert!(matches!(
        yt.set_playlist_thumbnail("PL", file.path()).await,
        Err(Error::SessionExpired)
    ));
    let calls = server.await.unwrap();
    assert_eq!(calls.len(), 2);
    assert!(
        calls
            .iter()
            .all(|(path, _)| path.starts_with("/playlist_image_upload/"))
    );
}

#[tokio::test]
async fn saved_and_pinned_tracks_keep_the_right_feedback_actions() {
    let toggle = |icon: &str, off: &str, on: &str| {
        json!({"toggleMenuServiceItemRenderer":{
            "defaultIcon":{"iconType":icon},
            "defaultServiceEndpoint":{"feedbackEndpoint":{"feedbackToken":off}},
            "toggledServiceEndpoint":{"feedbackEndpoint":{"feedbackToken":on}}
        }})
    };
    let mut item = track("Saved");
    item["musicResponsiveListItemRenderer"]["menu"] = json!({"menuRenderer":{"items":[
        toggle("BOOKMARK","remove","add"),toggle("KEEP_OFF","unpin","pin"),
        {"menuNavigationItemRenderer":{"navigationEndpoint":{"browseEndpoint":{"browseId":"MPTC1"}}}}
    ]}});
    let page = json!({"contents":{"twoColumnBrowseResultsRenderer":{"secondaryContents":{"sectionListRenderer":{
        "contents":[{"musicPlaylistShelfRenderer":{"contents":[item]}}]
    }}}}}).to_string();
    let (yt, server) = signed(&[&page]).await;
    let list = yt.get_playlist("OLA1", Default::default()).await.unwrap();
    let song = &list.tracks[0];
    assert_eq!(song.in_library, Some(true));
    assert_eq!(song.pinned_to_listen_again, Some(true));
    let library = song.feedback_tokens.as_ref().unwrap();
    assert_eq!(library.add.as_deref(), Some("add"));
    assert_eq!(library.remove.as_deref(), Some("remove"));
    let pin = song.listen_again_feedback_tokens.as_ref().unwrap();
    assert_eq!(pin.pin.as_deref(), Some("pin"));
    assert_eq!(pin.unpin.as_deref(), Some("unpin"));
    assert_eq!(song.credits_browse_id.as_deref(), Some("MPTC1"));
    server.await.unwrap();
}

#[tokio::test]
async fn playlist_header_separates_author_views_and_total_from_loaded_tracks() {
    let header = json!({"musicResponsiveHeaderRenderer":{
        "title":{"runs":[{"text":"My "},{"text":"mix"}]},
        "description":{"musicDescriptionShelfRenderer":{"description":{"runs":[{"text":"A "},{"text":"mix"}]}}},
        "buttons":[{"musicPlayButtonRenderer":{"playNavigationEndpoint":{"watchPlaylistEndpoint":{"playlistId":"PL1"}}}}],
        "facepile":{"avatarStackViewModel":{
            "text":{"content":"Owner"},"rendererContext":{"commandContext":{"onTap":{
                "innertubeCommand":{"browseEndpoint":{"browseId":"UC1"}}
            }}}
        }},
        "secondSubtitle":{"runs":[{"text":"123 views"},{},{"text":"51 songs"},{},{"text":"2 hours"}]}
    }});
    let page = json!({"contents":{"twoColumnBrowseResultsRenderer":{
        "tabs":[{},{"tabRenderer":{"selected":true,"content":{"sectionListRenderer":{"contents":[header]}}}}],
        "secondaryContents":{"sectionListRenderer":{"contents":[{"musicPlaylistShelfRenderer":{"contents":[track("Song")]}}]}}
    }}}).to_string();
    let (yt, server) = mock(&[&page]).await;
    let list = yt.get_playlist("VLPL1", Default::default()).await.unwrap();
    assert_eq!(list.title.as_deref(), Some("My mix"));
    assert_eq!(list.description.as_deref(), Some("A mix"));
    assert_eq!(list.authors[0].id.as_deref(), Some("UC1"));
    assert!(list.collaborators.is_none());
    assert_eq!(list.views, Some(123));
    assert_eq!(list.track_count, Some(51));
    assert_eq!(list.duration.as_deref(), Some("2 hours"));
    assert_eq!(list.tracks.len(), 1);
    server.await.unwrap();
}

#[tokio::test]
async fn playlist_sort_orders_use_distinct_fixed_and_dynamic_actions() {
    use PlaylistSortOrder::*;
    let orders = [
        (Manual, 0),
        (NewestFirst, 1),
        (NewestLast, 2),
        (TopVoted, 6),
        (Title, 1),
        (Artist, 2),
        (Album, 3),
    ];
    let (yt, server) = signed(&[r#"{"status":"STATUS_SUCCEEDED"}"#; 7]).await;
    for (sort, _) in orders {
        yt.edit_playlist(
            "PL1",
            EditPlaylist {
                sort_order: Some(sort),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    }
    for ((sort, value), (_, body)) in orders.into_iter().zip(server.await.unwrap()) {
        let expected = if matches!(sort, Title | Artist | Album) {
            json!({"action":"ACTION_SET_PLAYLIST_DYNAMIC_SORT_PREFERENCE","playlistDynamicSortPreference":value})
        } else {
            json!({"action":"ACTION_SET_PLAYLIST_VIDEO_ORDER","playlistVideoOrder":value})
        };
        assert_eq!(body["actions"], json!([expected]));
    }
}

fn move_entries() -> [PlaylistEntry; 2] {
    ["one", "two"].map(|id| PlaylistEntry {
        video_id: "song".into(),
        set_video_id: id.into(),
    })
}

fn copy_response(entries: &[PlaylistEntry]) -> String {
    let rows: Vec<_> = entries
        .iter()
        .map(|e| {
            json!({"playlistEditVideoAddedResultData":{
                "videoId":e.video_id,"setVideoId":e.set_video_id
            }})
        })
        .collect();
    json!({"status":"STATUS_SUCCEEDED","playlistEditResults":rows}).to_string()
}

#[tokio::test]
async fn move_validates_the_entire_selection_before_copying() {
    let (addr, offline) = watch_connections();
    let yt = client(addr, "ru", Some(browser()), None);
    let mut entries = move_entries();
    for (src, dst, items) in [
        ("PL", "VLPL", &entries[..]),
        ("A", "B", &[][..]),
        ("A", " ", &entries[..]),
    ] {
        assert!(matches!(
            yt.move_playlist_items(src, dst, items).await,
            Err(Error::Invalid(_))
        ));
    }
    for bad in ["one", " "] {
        entries[1].set_video_id = bad.into();
        assert!(matches!(
            yt.move_playlist_items("A", "B", &entries).await,
            Err(Error::Invalid(_))
        ));
    }
    offline();
}

#[tokio::test]
async fn move_never_removes_after_a_missing_mismatched_or_repeated_confirmation() {
    let entries = move_entries();
    let mut wrong = entries.clone();
    wrong[1].video_id = "different".into();
    let mut duplicate = entries.clone();
    duplicate[1] = duplicate[0].clone();
    let (yt, server) = signed(&[
        r#"{"status":"STATUS_FAILED"}"#,
        "{}",
        "500",
        "drop",
        &copy_response(&entries[..1]),
        &copy_response(&wrong),
        &copy_response(&duplicate),
        r#"{"status":"STATUS_SUCCEEDED","playlistEditResults":[{},{}]}"#,
    ])
    .await;
    for i in 0..8 {
        let error = yt
            .move_playlist_items("A", "B", &entries)
            .await
            .unwrap_err();
        if i == 0 {
            assert!(matches!(error, Error::Rejected));
        } else {
            assert!(matches!(error, Error::UnknownOutcome));
        }
    }
    let calls = server.await.unwrap();
    assert!(calls.iter().all(|(_, body)| body["playlistId"] == "B"));
}

#[tokio::test]
async fn move_reports_destination_ids_even_when_removal_is_unconfirmed() {
    let entries = move_entries();
    let copies = ["new1", "new2"].map(|id| PlaylistEntry {
        video_id: "song".into(),
        set_video_id: id.into(),
    });
    let added = copy_response(&copies);
    let (yt, server) = signed(&[
        &added,
        r#"{"status":"STATUS_SUCCEEDED"}"#,
        &added,
        r#"{"status":"DENIED"}"#,
        &added,
        "drop",
        &added,
        "{}",
    ])
    .await;
    for i in 0..4 {
        let result = yt
            .move_playlist_items("VLfrom", "VLto", &entries)
            .await
            .unwrap();
        match result {
            PlaylistMove::Moved { added } => {
                assert_eq!(i, 0);
                assert_eq!(added, copies);
            }
            PlaylistMove::RemovalFailed { added, error } => {
                assert_eq!(added, copies);
                assert!(matches!(
                    (i, error),
                    (1, Error::Rejected) | (2 | 3, Error::UnknownOutcome)
                ));
            }
            _ => panic!("unexpected move result"),
        }
    }
    let calls = server.await.unwrap();
    assert_eq!(calls.len(), 8);
    for pair in calls.as_chunks::<2>().0 {
        assert_eq!(pair[0].1["playlistId"], "to");
        assert_eq!(pair[1].1["playlistId"], "from");
        for (i, e) in entries.iter().enumerate() {
            assert_eq!(pair[0].1["actions"][i]["addedVideoId"], e.video_id);
            assert_eq!(pair[1].1["actions"][i]["setVideoId"], e.set_video_id);
        }
    }
}

#[tokio::test]
async fn cover_uses_the_upload_deadline() {
    let file = cover_file();
    let (addr, server) = serve(
        &[
            "image-slot",
            r#"slow:{"encryptedBlobId":"cover"}"#,
            r#"{"status":"STATUS_SUCCEEDED"}"#,
        ],
        "ru",
        Some("SAPISIDHASH"),
    )
    .await;
    let yt = YTMusic::builder()
        .language("ru")
        .region("RU")
        .session(browser())
        .http(http(addr))
        .timeout(std::time::Duration::from_millis(500))
        .build()
        .unwrap()
        .with_upload_timeout(std::time::Duration::from_secs(3))
        .unwrap();
    yt.set_playlist_thumbnail("PL1", file.path()).await.unwrap();
    assert_eq!(server.await.unwrap().len(), 3);
}

#[tokio::test]
async fn playlist_report_preserves_tracks_after_failed_optional_reads() {
    let header = json!({"musicEditablePlaylistDetailHeaderRenderer":{"playlistId":"PL1",
        "header":{"musicResponsiveHeaderRenderer":{"title":{"runs":[{"text":"Mix"}]}}}}});
    let page = |items: Value| {
        json!({"contents":{"twoColumnBrowseResultsRenderer":{
        "tabs":[{"tabRenderer":{"content":{"sectionListRenderer":{"contents":[header]}}}}],
        "secondaryContents":{"sectionListRenderer":{"continuations":[{"nextContinuationData":{"continuation":"extras"}}],
          "contents":[{"musicPlaylistShelfRenderer":{"contents":items}}]}}
    }}}).to_string()
    };
    let broken = page(json!([track("First"),{"musicResponsiveListItemRenderer":{}},track("Last")]));
    let clean = page(json!([track("Only")]));
    let mut missing: Value = serde_json::from_str(&clean).unwrap();
    *missing.pointer_mut("/contents/twoColumnBrowseResultsRenderer/secondaryContents/sectionListRenderer/contents/0/musicPlaylistShelfRenderer").unwrap() = json!({});
    let missing = missing.to_string();
    let malformed = page(json!([{"continuationItemRenderer":{}}]));
    let unknown = page(json!([{"unsupported":{}}]));
    let empty = r#"{"continuationContents":{"sectionListContinuation":{"contents":[]}}}"#;
    let (yt, server) = signed(&[
        &broken, &broken, "500", &clean, empty, &clean, "{}", &clean, "{}", "500", &missing,
        &malformed, &unknown,
    ])
    .await;
    let options = PlaylistOptions {
        related: true,
        suggestions_limit: 1,
        ..Default::default()
    };
    assert!(matches!(
        yt.get_playlist("PL1", Default::default()).await,
        Err(Error::Format(_))
    ));
    let report = yt.get_playlist_with_report("PL1", options).await.unwrap();
    assert_eq!(report.skipped, 1);
    assert_eq!(report.value.tracks.len(), 2);
    assert!(matches!(report.extras_error, Some(Error::Http(500))));
    let report = yt.get_playlist_with_report("PL1", options).await.unwrap();
    assert_eq!(report.skipped, 0);
    assert!(report.extras_error.is_none() && report.value.related.is_empty());
    let report = yt.get_playlist_with_report("PL1", options).await.unwrap();
    assert!(matches!(report.extras_error, Some(Error::Format(_))));
    assert_eq!(report.value.tracks.len(), 1);
    assert!(matches!(
        yt.get_playlist("PL1", options).await,
        Err(Error::Format(_))
    ));
    assert!(matches!(
        yt.get_playlist_with_report("PL1", options).await,
        Err(Error::Http(500))
    ));
    for _ in 0..2 {
        assert!(matches!(
            yt.get_playlist_with_report("PL1", Default::default()).await,
            Err(Error::Format(_))
        ));
    }
    let partial = yt
        .get_playlist_with_report("PL1", Default::default())
        .await
        .unwrap();
    assert_eq!(
        (
            partial.value.tracks.len(),
            partial.skipped,
            partial.first_issue
        ),
        (0, 1, Some("unavailable row"))
    );
    assert_eq!(server.await.unwrap().len(), 13);
}

#[tokio::test]
async fn creation_requires_a_valid_id_and_no_conflicting_status() {
    let (yt, server) = signed(&[
        r#"{"status":"STATUS_FAILED","playlistId":"PL1"}"#,
        r#"{"status":"DENIED","playlistId":"PL2"}"#,
        r#"{"status":"STATUS_SUCCEEDED"}"#,
        r#"{"status":"FUTURE","playlistId":"PL3"}"#,
        r#"{"status":false,"playlistId":"PL3"}"#,
        r#"{"status":"STATUS_SUCCEEDED","playlistId":"PL4"}"#,
        r#"{"playlistId":"PL5"}"#,
    ])
    .await;
    let create = || yt.create_playlist("Test", "", Default::default());
    assert!(matches!(create().await, Err(Error::Rejected)));
    assert!(matches!(
        yt.copy_playlist("PL1", "copy").await,
        Err(Error::Rejected)
    ));
    for _ in 0..3 {
        assert!(matches!(create().await, Err(Error::UnknownOutcome)));
    }
    assert_eq!(create().await.unwrap(), "PL4");
    assert_eq!(create().await.unwrap(), "PL5");
    server.await.unwrap();
}

#[tokio::test]
async fn read_only_header_does_not_imply_public_visibility() {
    let page = |header: Value| {
        json!({"contents":{"twoColumnBrowseResultsRenderer":{
        "tabs":[{"tabRenderer":{"content":{"sectionListRenderer":{"contents":[header]}}}}],
        "secondaryContents":{"sectionListRenderer":{"contents":[{"musicPlaylistShelfRenderer":{"contents":[]}}]}}
    }}}).to_string()
    };
    let header = json!({"musicResponsiveHeaderRenderer":{"title":{"runs":[{"text":"Shared"}]}}});
    let mut unlisted = header.clone();
    unlisted["musicResponsiveHeaderRenderer"]["privacy"] = json!("UNLISTED");
    let owned = json!({"musicEditablePlaylistDetailHeaderRenderer":{"playlistId":"PL1","header":header,
        "editHeader":{"musicPlaylistEditHeaderRenderer":{"privacy":"PRIVATE"}}}});
    let (yt, server) = mock(&[
        &page(header),
        &page(unlisted),
        &page(owned),
        &page(Value::Null),
    ])
    .await;
    for (id, expected) in [
        ("PL1", None),
        ("PL1", Some(Visibility::Unlisted)),
        ("PL1", Some(Visibility::Private)),
        ("OLA1", None),
    ] {
        assert_eq!(
            yt.get_playlist(id, Default::default())
                .await
                .unwrap()
                .privacy(),
            expected
        );
    }
    server.await.unwrap();
}

#[tokio::test]
async fn live_regression_shared_playlist_without_a_play_button_uses_its_own_shelf() {
    let page = |target: &str| {
        json!({"contents":{"twoColumnBrowseResultsRenderer":{
            "tabs":[{"tabRenderer":{"content":{"sectionListRenderer":{"contents":[
                {"musicResponsiveHeaderRenderer":{"title":{"runs":[{"text":"Copy"}]}}}
            ]}}}}],
            "secondaryContents":{"sectionListRenderer":{"contents":[{"musicPlaylistShelfRenderer":{
                "targetId":target,"contents":[track("Song")]
            }}]}}
        }}})
        .to_string()
    };
    let (yt, server) = signed(&[&page("PLcopy"), &page("PLother")]).await;
    let p = yt
        .get_playlist("VLPLcopy", Default::default())
        .await
        .unwrap();
    assert_eq!(p.playlist_id.as_deref(), Some("PLcopy"));
    assert_eq!(p.owned, Some(false));
    assert_eq!(p.tracks.len(), 1);
    let other = yt.get_playlist("PLcopy", Default::default()).await.unwrap();
    assert_ne!(other.playlist_id.as_deref(), Some("PLcopy"));
    server.await.unwrap();
}

#[cfg(feature = "diagnostics")]
#[tokio::test]
async fn rejected_invitation_reports_safe_categories_and_is_never_replayed() {
    use ytmusicapi::{HTTP_EVENTS, HttpEvent};
    thread_local! {static EVENTS: std::cell::RefCell<Vec<HttpEvent>> = const {std::cell::RefCell::new(vec![])};}
    let (yt, server) = signed(&[r#"400:{"error":{"code":400,"status":"FAILED_PRECONDITION","message":"private-text","errors":[{"reason":"playlistForbidden"},{"reason":"private-field"}],"details":[{"reason":"private-data"}]}}"#]).await;
    let result = HTTP_EVENTS
        .scope(
            |e| EVENTS.with_borrow_mut(|events| events.push(e)),
            yt.edit_playlist(
                "PLprivate",
                EditPlaylist {
                    collaboration: Some(true),
                    ..Default::default()
                },
            ),
        )
        .await;
    assert!(matches!(result, Err(Error::Http(400))));
    let calls = server.await.unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].1["actions"],
        json!([{"action":"ACTION_CREATE_COLLABORATION_INVITE_LINK"}])
    );
    let events = EVENTS.take();
    let debug = format!("{events:?}");
    assert!(!debug.contains("private"));
    assert!(debug.contains("FAILED_PRECONDITION") && debug.contains("playlistForbidden"));
    assert!(
        events
            .iter()
            .any(|e| matches!(e,HttpEvent::Received{bytes,..} if *bytes>0))
    );
}

#[tokio::test]
async fn playlist_choices_distinguish_first_playlist_prompt_from_a_damaged_menu() {
    let menu = json!({
        "title":{"simpleText":"Add to playlist"},
        "emptyState":{"messageRenderer":{"text":{"runs":[{"text":"You haven't created any playlists"}]}}},
        "button":{"createPlaylistEndpoint":{"videoIds":["v"]}}
    });
    let response =
        |m: &serde_json::Value| json!({"contents":{"addToPlaylistRenderer":m}}).to_string();
    let valid = response(&menu);
    let mut broken = Vec::new();
    for (key, bad) in [
        ("playlists", json!(null)),
        ("playlists", json!("invalid")),
        (
            "emptyState",
            json!({"messageRenderer":{"text":{"simpleText":"Try again"}}}),
        ),
        ("button", json!({})),
        (
            "button",
            json!({"createPlaylistEndpoint":{"videoIds":["other"]}}),
        ),
        ("other", json!({"playlistAddToOptionRenderer":{}})),
        ("alertRenderer", json!({"type":"ERROR"})),
    ] {
        let mut m = menu.clone();
        m[key] = bad;
        broken.push(response(&m));
    }
    let mut bodies = vec![valid.as_str()];
    bodies.extend(broken.iter().map(String::as_str));
    let (yt, server) = signed(&bodies).await;
    assert!(yt.get_playlist_choices("v").await.unwrap().is_empty());
    for _ in broken {
        assert!(matches!(
            yt.get_playlist_choices("v").await,
            Err(Error::Format("playlist.choices"))
        ));
    }
    assert_eq!(server.await.unwrap().len(), 8);
}
