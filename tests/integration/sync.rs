use super::*;
const OK: &str = r#"{"status":"STATUS_SUCCEEDED"}"#;
fn page(id: &str, values: &[(&str, &str)]) -> String {
    let rows=values.iter().map(|(v,e)|{
        let mut row=track("test");
        let item=&mut row["musicResponsiveListItemRenderer"];
        item["flexColumns"][0]["musicResponsiveListItemFlexColumnRenderer"]["text"]["runs"][0]["navigationEndpoint"]["watchEndpoint"]["videoId"]=json!(v);
        item["menu"]=json!({"menuRenderer":{"items":[{"menuServiceItemRenderer":{"serviceEndpoint":{"playlistEditEndpoint":{"actions":[{"setVideoId":e,"removedVideoId":v}]}}}}]}});
        row
    }).collect::<Vec<_>>();
    let header = json!({"musicEditablePlaylistDetailHeaderRenderer":{"playlistId":id,"header":{"musicResponsiveHeaderRenderer":{"secondSubtitle":{"runs":[{"text":format!("{} songs",values.len())}]},"title":{"runs":[{"text":"List"}]}}}}});
    json!({"contents":{"twoColumnBrowseResultsRenderer":{
        "tabs":[{"tabRenderer":{"content":{"sectionListRenderer":{"contents":[header]}}}}],
        "secondaryContents":{"sectionListRenderer":{"contents":[{"musicPlaylistShelfRenderer":{"contents":rows}}]}}
    }}}).to_string()
}
fn entry(v: &str, e: &str) -> PlaylistEntry {
    PlaylistEntry {
        video_id: v.into(),
        set_video_id: e.into(),
    }
}
fn list(ids: &[&str]) -> Vec<Track> {
    ids.iter()
        .map(|v| Track {
            video_id: Some((*v).into()),
            ..Default::default()
        })
        .collect()
}

#[test]
fn diff_consumes_each_occurrence_once() {
    let from = list(&["a", "b", "a", "b"]);
    let to = list(&["b", "a", "a", "c"]);
    let diff = YTMusic::compare_playlists(&from, &to).unwrap();
    assert_eq!(diff.add, ["b"]);
    assert_eq!(diff.remove, [3]);
    assert_eq!(diff.order, [Some(1), Some(0), Some(2), None]);
    assert_eq!(YTMusic::find_playlist_duplicates(&from), [2, 3]);
    assert_eq!(YTMusic::get_playlist_stats(&from).unique, 2);
    assert!(YTMusic::compare_playlists(&[Track::default()], &to).is_err());
    assert_eq!(
        YTMusic::get_playlist_stats(&[Track::default()]).unidentified,
        1
    );
}

#[tokio::test]
async fn adds_seventy_of_one_hundred_and_skips_existing_ids() {
    let ids = (0..100).map(|i| format!("v{i}")).collect::<Vec<_>>();
    let pairs = ids
        .iter()
        .map(|s| (s.as_str(), s.as_str()))
        .collect::<Vec<_>>();
    let first = page("PL1", &pairs[..30]);
    let last = page("PL1", &pairs);
    let (yt, server) = signed(&[&first, &first, OK, &last, &last]).await;
    let mut requested = ids.iter().map(String::as_str).collect::<Vec<_>>();
    requested.push("v99");
    assert_eq!(
        yt.add_missing_playlist_items("VLPL1", &requested)
            .await
            .unwrap(),
        ids[30..]
    );
    assert!(
        yt.add_missing_playlist_items("PL1", &requested)
            .await
            .unwrap()
            .is_empty()
    );
    let req = server.await.unwrap();
    assert_eq!(req[2].1["actions"].as_array().unwrap().len(), 70);
    assert_eq!(req[2].1["actions"][0]["addedVideoId"], "v30");
}
#[tokio::test]
async fn missing_items_stop_on_unknown_rejected_or_partial_write() {
    let first = page("PL1", &[("a", "1")]);
    let (yt, server) = signed(&[
        &first,
        &first,
        r#"{"status":"STATUS_FAILED"}"#,
        &first,
        &first,
        "500",
        &first,
        &first,
    ])
    .await;
    let add = || yt.add_missing_playlist_items("PL1", &["b"]);
    assert!(matches!(add().await, Err(Error::Rejected)));
    assert!(matches!(add().await, Err(Error::UnknownOutcome)));
    assert!(matches!(add().await, Err(Error::UnknownOutcome)));
    let calls = server.await.unwrap();
    assert_eq!(
        calls
            .iter()
            .filter(|(path, _)| path.contains("edit_playlist"))
            .count(),
        2
    );
}
#[tokio::test]
async fn stale_or_empty_plans_cannot_write() {
    let a = page("PL1", &[("a", "1")]);
    let empty = page("PL1", &[]);
    let b = page("PL2", &[("b", "2")]);
    let changed = page("PL2", &[("b", "3")]);
    let (yt, server) = signed(&[&empty, &a, &b, &a, &changed, &a, &b]).await;
    assert!(yt.plan_playlist_sync("VLPL1", "PL1").await.is_err());
    assert!(yt.plan_playlist_sync("PL1", "PL2").await.is_err());
    let plan = yt.plan_playlist_sync("PL1", "PL2").await.unwrap();
    assert!(matches!(
        yt.sync_playlists(&plan).await,
        Err(Error::Invalid("stale playlist plan"))
    ));
    assert!(matches!(
        yt.sync_playlists(&plan).await,
        Err(Error::Invalid("bulk playlist removal"))
    ));
    server.await.unwrap();
}
#[tokio::test]
async fn manual_order_and_duplicate_removal_use_exact_occurrences() {
    let first = page("PL1", &[("a", "1"), ("a", "2"), ("b", "3")]);
    let last = page("PL1", &[("a", "1"), ("b", "3")]);
    let reversed = page("PL1", &[("b", "3"), ("a", "1")]);
    let (yt, server) = signed(&[
        &first, &first, &first, OK, &last, &last, &last, OK, &reversed,
    ])
    .await;
    assert!(
        yt.remove_playlist_duplicates("PL1", &[entry("a", "1")])
            .await
            .is_err()
    );
    yt.remove_playlist_duplicates("PL1", &[entry("a", "2")])
        .await
        .unwrap();
    yt.reorder_playlist_items("PL1", &[entry("b", "3"), entry("a", "1")])
        .await
        .unwrap();
    let calls = server.await.unwrap();
    assert_eq!(calls[3].1["actions"][0]["setVideoId"], "2");
    assert_eq!(calls[7].1["actions"][0]["movedSetVideoIdSuccessor"], "1");
}
#[tokio::test]
async fn copy_is_private_and_merge_preserves_repeats() {
    let a = page("PL1", &[("a", "1"), ("a", "2")]);
    let b = page("PL2", &[("a", "3")]);
    let c = page("PL2", &[("a", "3"), ("a", "4")]);
    let (yt, server) = signed(&[r#"{"playlistId":"PLnew"}"#, &a, &b, &b, &a, OK, &c]).await;
    assert_eq!(yt.copy_playlist("VLPL1", "copy").await.unwrap(), "PLnew");
    assert_eq!(yt.merge_playlists("PL1", "PL2").await.unwrap(), ["a"]);
    let calls = server.await.unwrap();
    assert_eq!(calls[0].1["privacyStatus"], "PRIVATE");
    assert_eq!(calls[0].1["sourcePlaylistId"], "PL1");
}

#[tokio::test]
async fn sync_requires_new_preview_between_stages() {
    let source = page("PL1", &[("b", "1"), ("a", "2")]);
    let before = page("PL2", &[("a", "3"), ("c", "4")]);
    let added = page("PL2", &[("a", "3"), ("c", "4"), ("b", "5")]);
    let removed = page("PL2", &[("a", "3"), ("b", "5")]);
    let ordered = page("PL2", &[("b", "5"), ("a", "3")]);
    let (yt, server) = signed(&[
        &source, &before, &source, &before, &before, &source, OK, &added, &source, &added, &source,
        &added, &added, &source, OK, &removed, &source, &removed, &source, &removed, &removed,
        &source, OK, &ordered, &source, &source, &ordered, &source, &ordered, &ordered, &source,
    ])
    .await;
    for done in [false, false, true, true] {
        let plan = yt.plan_playlist_sync("PL1", "PL2").await.unwrap();
        assert_eq!(yt.sync_playlists(&plan).await.unwrap(), done);
    }
    let calls = server.await.unwrap();
    assert_eq!(
        calls
            .iter()
            .filter(|(path, _)| path.contains("edit_playlist"))
            .count(),
        3
    );
}
#[tokio::test]
async fn reject_partial_or_unidentified_snapshots_before_any_write() {
    let list = page("PL1", &[("a", "1")]);
    let mut partial: Value = serde_json::from_str(&list).unwrap();
    let rows=partial.pointer_mut("/contents/twoColumnBrowseResultsRenderer/secondaryContents/sectionListRenderer/contents/0/musicPlaylistShelfRenderer/contents").unwrap();
    rows.as_array_mut()
        .unwrap()
        .push(json!({"unknownRenderer":{}}));
    let (yt, server) = signed(&[&partial.to_string(), &list]).await;
    assert!(
        yt.add_missing_playlist_items("PL1", &["bad id"])
            .await
            .is_err()
    );
    assert!(matches!(
        yt.add_missing_playlist_items("PL1", &["b"]).await,
        Err(Error::Format(_))
    ));
    assert!(
        yt.reorder_playlist_items("PL1", &[entry("a", "wrong")])
            .await
            .is_err()
    );
    assert_eq!(server.await.unwrap().len(), 2);
}

#[tokio::test]
async fn delayed_order_and_conflicting_edits_never_replay_a_move() {
    let before = page("PL1", &[("a", "1"), ("b", "2")]);
    let after = page("PL1", &[("b", "2"), ("a", "1")]);
    let conflict = page("PL1", &[("b", "2"), ("a", "3")]);
    let (yt, server) = signed(&[
        &before, &before, OK, &before, &after, &before, &before, OK, &conflict,
    ])
    .await;
    let order = [entry("b", "2"), entry("a", "1")];
    yt.reorder_playlist_items("PL1", &order).await.unwrap();
    assert!(matches!(
        yt.reorder_playlist_items("PL1", &order).await,
        Err(Error::UnknownOutcome)
    ));
    let calls = server.await.unwrap();
    let writes = calls
        .iter()
        .enumerate()
        .filter_map(|(i, (path, _))| path.contains("edit_playlist").then_some(i))
        .collect::<Vec<_>>();
    assert_eq!(writes, [2, 7]);
}

const SHELF: &str = "/contents/twoColumnBrowseResultsRenderer/secondaryContents/sectionListRenderer/contents/0/musicPlaylistShelfRenderer";
const HEADER: &str = "/contents/twoColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents/0/musicEditablePlaylistDetailHeaderRenderer";

#[tokio::test]
async fn incomplete_sources_and_unconfirmed_targets_never_authorize_removal() {
    let from = page("PL1", &[("a", "1")]);
    let target = page("PL2", &[("a", "2"), ("b", "3")]);
    let mut source: Value = serde_json::from_str(&from).unwrap();
    source.pointer_mut(HEADER).unwrap()["header"]["musicResponsiveHeaderRenderer"]
        .as_object_mut()
        .unwrap()
        .remove("secondSubtitle");
    let uncounted = source.to_string();
    source.pointer_mut(SHELF).unwrap()["continuations"] =
        json!([{"nextContinuationData":{"continuation":""}}]);
    let mut wrong: Value = serde_json::from_str(&target).unwrap();
    wrong
        .pointer_mut(HEADER)
        .unwrap()
        .as_object_mut()
        .unwrap()
        .remove("playlistId");
    let missing = wrong.to_string();
    let (yt, server) = signed(&[
        &source.to_string(),
        &uncounted,
        &target,
        &from,
        &missing,
        &missing,
    ])
    .await;
    for _ in 0..3 {
        assert!(matches!(
            yt.plan_playlist_sync("PL1", "PL2").await,
            Err(Error::Format(_))
        ));
    }
    assert!(
        yt.get_playlist("PL2", Default::default())
            .await
            .unwrap()
            .playlist_id
            .is_none()
    );
    assert!(
        server
            .await
            .unwrap()
            .iter()
            .all(|(path, _)| path.contains("browse") && !path.contains("edit_playlist"))
    );
}

#[tokio::test]
async fn empty_middle_page_and_broken_followup_do_not_truncate_sync() {
    let target = page("PL2", &[("a", "2"), ("b", "3")]);
    let mut source: Value = serde_json::from_str(&page("PL1", &[("a", "1"), ("b", "4")])).unwrap();
    let shelf = source.pointer_mut(SHELF).unwrap();
    let last = shelf["contents"].as_array_mut().unwrap().pop().unwrap();
    shelf["continuations"] = json!([{"nextContinuationData":{"continuation":"one"}}]);
    let first = source.to_string();
    let next = |value: Value| {
        json!({"continuationContents":{"musicPlaylistShelfContinuation":{"contents":[],"continuations":value}}}).to_string()
    };
    let mid = next(json!([{"nextContinuationData":{"continuation":"two"}}]));
    let end =
        json!({"continuationContents":{"musicPlaylistShelfContinuation":{"contents":[last]}}})
            .to_string();
    let bad = next(json!([{"unknownContinuation":{}}]));
    let cycle = next(json!([{"nextContinuationData":{"continuation":"one"}}]));
    let (yt, server) = signed(&[&first, &mid, &end, &target, &first, &bad, &first, &cycle]).await;
    let plan = yt.plan_playlist_sync("PL1", "PL2").await.unwrap();
    assert!(plan.changes.remove.is_empty() && plan.changes.add.is_empty());
    assert!(matches!(
        yt.plan_playlist_sync("PL1", "PL2").await,
        Err(Error::Format(_))
    ));
    assert!(matches!(
        yt.plan_playlist_sync("PL1", "PL2").await,
        Err(Error::PaginationLoop)
    ));
    assert_eq!(server.await.unwrap().len(), 8);
}

#[tokio::test]
async fn stale_add_is_blocked_until_the_new_occurrence_is_observed() {
    let before = page("PL1", &[("a", "1")]);
    let after = page("PL1", &[("a", "1"), ("b", "2")]);
    let complete = page("PL1", &[("a", "1"), ("b", "2"), ("c", "3")]);
    let (yt, server) = signed(&[
        &before, &before, OK, &before, &before, &before, &before, &before, &after, &after, OK,
        &complete,
    ])
    .await;
    for id in ["VLPL1", "PL1"] {
        assert!(matches!(
            yt.add_missing_playlist_items(id, &["b"]).await,
            Err(Error::UnknownOutcome)
        ));
    }
    assert_eq!(
        yt.add_missing_playlist_items("PL1", &["b", "c"])
            .await
            .unwrap(),
        ["c"]
    );
    let requests = server.await.unwrap();
    let added = requests
        .iter()
        .filter(|(p, _)| p.contains("edit_playlist"))
        .map(|(_, b)| b["actions"][0]["addedVideoId"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(added, ["b", "c"]);
}

#[tokio::test]
async fn another_edit_between_snapshot_and_write_is_rejected() {
    let before = page("PL1", &[("a", "1"), ("a", "2")]);
    let other = page("PL1", &[("a", "1"), ("a", "3")]);
    let (yt, server) = signed(&[&before, &other, &before, &other]).await;
    assert!(matches!(
        yt.remove_playlist_duplicates("PL1", &[entry("a", "2")])
            .await,
        Err(Error::Invalid("stale playlist target"))
    ));
    assert!(matches!(
        yt.add_missing_playlist_items("PL1", &["b"]).await,
        Err(Error::Invalid("stale playlist target"))
    ));
    assert!(
        server
            .await
            .unwrap()
            .iter()
            .all(|(p, _)| !p.contains("edit_playlist"))
    );
}

#[tokio::test]
async fn simultaneous_additions_cannot_both_use_the_same_snapshot() {
    let before = page("PL1", &[("a", "1")]);
    let after = page("PL1", &[("a", "1"), ("b", "2")]);
    let (yt, server) = signed(&[&before, &before, &before, OK, &after, &after]).await;
    let add = || yt.add_missing_playlist_items("PL1", &["b"]);
    let (a, b) = tokio::join!(add(), add());
    let results = [a, b];
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert!(
        results
            .iter()
            .any(|r| matches!(r, Err(Error::Invalid("stale playlist target"))))
    );
    assert_eq!(
        server
            .await
            .unwrap()
            .iter()
            .filter(|(p, _)| p.contains("edit_playlist"))
            .count(),
        1
    );
}

#[tokio::test]
async fn cancelled_add_cannot_be_replayed() {
    let before = page("PL1", &[("a", "1")]);
    let (yt, server) = signed(&[&before, &before, "stall", &before, &before]).await;
    let add = || yt.add_missing_playlist_items("PL1", &["b"]);
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(350), add())
            .await
            .is_err()
    );
    assert!(matches!(add().await, Err(Error::UnknownOutcome)));
    let calls = server.await.unwrap();
    assert_eq!(
        calls
            .iter()
            .filter(|(path, _)| path.contains("edit_playlist"))
            .count(),
        1
    );
}

#[tokio::test]
async fn changed_source_blocks_every_sync_stage() {
    let target = page("PL2", &[("a", "3"), ("b", "4")]);
    let changed = page("PL1", &[("a", "1"), ("b", "2"), ("c", "5")]);
    for source in [
        page("PL1", &[("a", "1")]),
        page("PL1", &[("b", "2"), ("a", "1")]),
        page("PL1", &[("a", "1"), ("b", "2"), ("b", "6")]),
        page("PL1", &[("a", "1"), ("b", "2")]),
    ] {
        // The source changes while the target is being fetched.
        let (yt, server) = signed(&[&source, &target, &source, &target, &target, &changed]).await;
        let plan = yt.plan_playlist_sync("PL1", "PL2").await.unwrap();
        assert!(matches!(
            yt.sync_playlists(&plan).await,
            Err(Error::Invalid("stale playlist plan"))
        ));
        let calls = server.await.unwrap();
        assert!(calls.iter().all(|(_, body)| body.get("actions").is_none()));
        assert_eq!(calls[5].1["browseId"], "VLPL1");
    }
}

#[tokio::test]
async fn source_change_during_reorder_requires_a_new_plan() {
    let source = page("PL1", &[("b", "1"), ("a", "2")]);
    let changed = page("PL1", &[("b", "1"), ("a", "2"), ("c", "5")]);
    let before = page("PL2", &[("a", "3"), ("b", "4")]);
    let after = page("PL2", &[("b", "4"), ("a", "3")]);
    let (yt, server) = signed(&[
        &source, &before, &source, &before, &before, &source, OK, &after, &changed,
    ])
    .await;
    let plan = yt.plan_playlist_sync("PL1", "PL2").await.unwrap();
    assert!(!yt.sync_playlists(&plan).await.unwrap());
    let calls = server.await.unwrap();
    assert_eq!(
        calls[6].1["actions"][0]["action"],
        "ACTION_MOVE_VIDEO_BEFORE"
    );
    assert_eq!(calls[8].1["browseId"], "VLPL1");
}

#[tokio::test]
async fn absent_track_rows_cannot_hide_a_nonempty_playlist() {
    let mut data: Value = serde_json::from_str(&page("PL1", &[("a", "1")])).unwrap();
    *data.pointer_mut(SHELF).unwrap() = json!({});
    let bad = data.to_string();
    let mut empty: Value = serde_json::from_str(&page("PL1", &[])).unwrap();
    *empty.pointer_mut(SHELF).unwrap() = json!({});
    let (yt, server) = signed(&[&bad, &bad, &bad, &bad, &empty.to_string()]).await;
    assert!(matches!(
        yt.get_playlist("PL1", Default::default()).await,
        Err(Error::Format(_))
    ));
    assert!(matches!(
        yt.get_playlist_page("PL1").await,
        Err(Error::Format(_))
    ));
    assert!(matches!(
        yt.get_playlist_with_report("PL1", Default::default()).await,
        Err(Error::Format(_))
    ));
    assert!(matches!(
        yt.plan_playlist_sync("PL1", "PL2").await,
        Err(Error::Format(_))
    ));
    assert!(
        yt.get_playlist("PL1", Default::default())
            .await
            .unwrap()
            .tracks
            .is_empty()
    );
    server.await.unwrap();
}

#[tokio::test]
async fn prepend_preserves_the_old_occurrences_and_the_requested_batch() {
    let old = page("PL", &[("a", "1"), ("a", "2")]);
    for (entries, ok) in [
        ([("b", "3"), ("c", "4"), ("a", "1"), ("a", "2")], true),
        ([("b", "3"), ("c", "4"), ("a", "2"), ("a", "1")], false),
        ([("b", "3"), ("c", "4"), ("a", "1"), ("a", "5")], false),
        ([("b", "3"), ("a", "1"), ("a", "2"), ("c", "4")], false),
        ([("b", "3"), ("b", "4"), ("a", "1"), ("a", "2")], false),
    ] {
        let (yt, server) = signed(&[&old, &old, OK, &page("PL", &entries)]).await;
        let result = yt.add_missing_playlist_items("PL", &["b", "c"]).await;
        if ok {
            assert_eq!(result.unwrap(), ["b", "c"])
        } else {
            assert!(matches!(result, Err(Error::UnknownOutcome)))
        }
        assert_eq!(
            server
                .await
                .unwrap()
                .iter()
                .filter(|(url, _)| url.contains("edit_playlist"))
                .count(),
            1
        );
    }
}
#[tokio::test]
async fn checked_add_merge_and_sync_accept_either_end_without_replay() {
    for top in [true, false] {
        let a = page("PL1", &[("b", "s1"), ("a", "s2")]);
        let old = page("PL2", &[("a", "1")]);
        let after = if top {
            page("PL2", &[("b", "2"), ("a", "1")])
        } else {
            page("PL2", &[("a", "1"), ("b", "2")])
        };
        let (yt, server) = signed(&[&old, &old, OK, &after, &after]).await;
        let add = yt.add_missing_playlist_items("PL2", &["b"]).await;
        assert_eq!(add.unwrap(), ["b"]);
        assert!(
            yt.add_missing_playlist_items("PL2", &["b"])
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            server
                .await
                .unwrap()
                .iter()
                .filter(|(url, _)| url.contains("edit_playlist"))
                .count(),
            1
        );
        let (yt, server) = signed(&[&a, &old, &old, &a, OK, &after]).await;
        let merge = yt.merge_playlists("PL1", "PL2").await;
        assert_eq!(merge.unwrap(), ["b"]);
        assert_eq!(
            server
                .await
                .unwrap()
                .iter()
                .filter(|(url, _)| url.contains("edit_playlist"))
                .count(),
            1
        );
        let (yt, server) = signed(&[&a, &old, &a, &old, &old, &a, OK, &after]).await;
        let plan = yt.plan_playlist_sync("PL1", "PL2").await.unwrap();
        let sync = yt.sync_playlists(&plan).await;
        assert!(!sync.unwrap());
        assert_eq!(
            server
                .await
                .unwrap()
                .iter()
                .filter(|(url, _)| url.contains("edit_playlist"))
                .count(),
            1
        );
    }
}

#[tokio::test]
async fn verification_waits_for_the_playlist_count_without_repeating_the_edit() {
    let old = page("PL1", &[("a", "1")]);
    let after = page("PL1", &[("a", "1"), ("b", "2")]);
    let lag = after.replace("2 songs", "1 song");
    assert_ne!(lag, after);
    let (yt, server) = signed(&[&old, &old, OK, &lag, &after]).await;
    assert_eq!(
        yt.add_missing_playlist_items("PL1", &["b"]).await.unwrap(),
        ["b"]
    );
    let calls = server.await.unwrap();
    assert_eq!(
        calls
            .iter()
            .filter(|(url, _)| url.contains("edit_playlist"))
            .count(),
        1
    );
    assert_eq!(calls.len(), 5);
}

#[tokio::test]
async fn verification_rejects_swapped_occurrences_during_count_lag() {
    let old = page("PL1", &[("a", "1")]);
    let lag = page("PL1", &[("a", "1"), ("b", "2")]).replace("2 songs", "1 song");
    let changed = page("PL1", &[("a", "new"), ("b", "2")]);
    let (yt, server) = signed(&[&old, &old, OK, &lag, &changed]).await;
    assert!(matches!(
        yt.add_missing_playlist_items("PL1", &["b"]).await,
        Err(Error::UnknownOutcome)
    ));
    assert_eq!(server.await.unwrap().len(), 5);
}

#[tokio::test]
async fn duplicate_removal_waits_for_matching_rows_and_count_after_an_old_snapshot() {
    let old = page("PL1", &[("a", "1"), ("b", "2"), ("a", "3")]);
    let after = page("PL1", &[("a", "1"), ("b", "2")]);
    let lag = after.replace("2 songs", "3 songs");
    assert_ne!(lag, after);
    let (yt, server) = signed(&[&old, &old, OK, &lag, &old, &after]).await;
    yt.remove_playlist_duplicates("PL1", &[entry("a", "3")])
        .await
        .unwrap();
    let calls = server.await.unwrap();
    assert_eq!(calls.len(), 6);
    assert_eq!(
        calls
            .iter()
            .filter(|(url, _)| url.contains("edit_playlist"))
            .count(),
        1
    );
    assert_eq!(calls[2].1["actions"][0]["setVideoId"], "3");
}

#[tokio::test]
async fn duplicate_removal_never_confirms_a_stale_or_incomplete_last_snapshot() {
    let old = page("PL1", &[("a", "1"), ("b", "2"), ("a", "3")]);
    let after = page("PL1", &[("a", "1"), ("b", "2")]);
    let lag = after.replace("2 songs", "3 songs");
    let missing = after.replace("2 songs", "");
    let swapped = page("PL1", &[("a", "3"), ("b", "2")]);
    for last in [&old, &missing, &swapped] {
        let (yt, server) = signed(&[&old, &old, OK, &lag, &old, last]).await;
        assert!(matches!(
            yt.remove_playlist_duplicates("PL1", &[entry("a", "3")])
                .await,
            Err(Error::UnknownOutcome)
        ));
        let calls = server.await.unwrap();
        assert_eq!(calls.len(), 6);
        assert_eq!(
            calls
                .iter()
                .filter(|(url, _)| url.contains("edit_playlist"))
                .count(),
            1
        );
    }
}

#[tokio::test]
async fn sync_target_changed_after_replanning_blocks_the_write() {
    let source = page("PL1", &[("a", "1"), ("b", "2")]);
    let target = page("PL2", &[("b", "4"), ("a", "3")]);
    for changed in [
        page("PL2", &[("a", "3"), ("b", "4")]),
        page("PL2", &[("b", "4"), ("a", "5")]),
    ] {
        let (yt, server) = signed(&[&source, &target, &source, &target, &changed]).await;
        let plan = yt.plan_playlist_sync("PL1", "PL2").await.unwrap();
        assert_eq!(plan.changes.order, [Some(1), Some(0)]);
        assert!(matches!(
            yt.sync_playlists(&plan).await,
            Err(Error::Invalid("stale playlist target"))
        ));
        let calls = server.await.unwrap();
        assert_eq!(calls.len(), 5);
        assert!(
            calls
                .iter()
                .all(|(path, body)| path.starts_with("/youtubei/v1/browse?")
                    && body.get("actions").is_none())
        );
        assert_eq!(calls[4].1["browseId"], "VLPL2");
    }
}
