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
    let header = json!({"musicEditablePlaylistDetailHeaderRenderer":{"playlistId":id,"header":{"musicResponsiveHeaderRenderer":{"title":{"runs":[{"text":"List"}]}}}}});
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
    let (yt, server) = signed(&[&first, OK, &last, &last]).await;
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
    assert_eq!(req[1].1["actions"].as_array().unwrap().len(), 70);
    assert_eq!(req[1].1["actions"][0]["addedVideoId"], "v30");
}
#[tokio::test]
async fn missing_items_stop_on_unknown_rejected_or_partial_write() {
    let first = page("PL1", &[("a", "1")]);
    let (yt, server) = signed(&[
        &first,
        "500",
        &first,
        r#"{"status":"STATUS_FAILED"}"#,
        &first,
        OK,
        &first,
        &first,
        &first,
    ])
    .await;
    let add = || yt.add_missing_playlist_items("PL1", &["b"]);
    assert!(matches!(add().await, Err(Error::UnknownOutcome)));
    assert!(matches!(add().await, Err(Error::Rejected)));
    assert!(matches!(add().await, Err(Error::UnknownOutcome)));
    let calls = server.await.unwrap();
    assert_eq!(calls.len(), 9);
    assert_eq!(
        calls
            .iter()
            .filter(|(path, _)| path.contains("edit_playlist"))
            .count(),
        3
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
    let (yt, server) = signed(&[&first, &first, OK, &last, &last, OK, &reversed]).await;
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
    assert_eq!(calls[2].1["actions"][0]["setVideoId"], "2");
    assert_eq!(calls[5].1["actions"][0]["movedSetVideoIdSuccessor"], "1");
}
#[tokio::test]
async fn copy_is_private_and_merge_preserves_repeats() {
    let a = page("PL1", &[("a", "1"), ("a", "2")]);
    let b = page("PL2", &[("a", "3")]);
    let c = page("PL2", &[("a", "3"), ("a", "4")]);
    let (yt, server) = signed(&[r#"{"playlistId":"PLnew"}"#, &a, &b, &b, OK, &c]).await;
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
        &source, &before, &source, &before, &before, OK, &added, &source, &added, &source, &added,
        OK, &removed, &source, &removed, &source, &removed, OK, &ordered, &source, &ordered,
        &source, &ordered,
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
    let (yt, server) = signed(&[&before, OK, &before, &after, &before, OK, &conflict]).await;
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
    assert_eq!(writes, [1, 5]);
}
