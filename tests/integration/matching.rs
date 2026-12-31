use super::*;
fn title(name: &str) -> Track {
    let credit = |s: &str| MusicRef {
        name: Some(s.into()),
        id: None,
    };
    Track {
        title: Some(name.into()),
        artists: vec![credit("АртИст")],
        album: Some(credit("album")),
        duration_seconds: Some(211),
        is_explicit: Some(false),
        video_type: Some("MUSIC_VIDEO_TYPE_ATV".into()),
        ..Default::default()
    }
}

#[test]
fn score_distinguishes_versions_unknown_evidence_and_conflicts() {
    let song = title("Song: Title");
    let score = |candidate: &Track| YTMusic::score_track(&song, candidate);
    let mut other = title("song title");
    assert_eq!(score(&other).score, 100);
    other.duration_seconds = Some(215);
    assert_eq!(score(&other).score, 93);
    other.artists.clear();
    assert_eq!(score(&other).same_artist, None);
    other.is_explicit = Some(true);
    assert!(score(&other).explicit_conflict);
    other.video_type = Some("MUSIC_VIDEO_TYPE_OMV".into());
    assert!(score(&other).media_conflict);
    assert_eq!(
        YTMusic::score_track(&Track::default(), &Track::default()).score,
        0
    );
    for tag in [
        "Live",
        "Remix",
        "Cover",
        "Acoustic",
        "кавер",
        "ремикс",
        "instrumental",
    ] {
        let v = score(&title(&format!("Song Title ({tag})")));
        assert!(v.version_conflict && v.score < 50 && !v.same_title);
    }
}

#[tokio::test]
async fn candidates_are_ranked_deduplicated_and_grouped() {
    let item = |name: &str, id: &str| {
        let mut data = track(name);
        let row = &mut data["musicResponsiveListItemRenderer"];
        row["flexColumns"][0]["musicResponsiveListItemFlexColumnRenderer"]["text"]["runs"][0]["navigationEndpoint"] = json!({"watchEndpoint":{"videoId":id,"watchEndpointMusicSupportedConfigs":{"watchEndpointMusicConfig":{"musicVideoType":"MUSIC_VIDEO_TYPE_ATV"}}}});
        row["flexColumns"].as_array_mut().unwrap().push(json!({"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"артист"}]}}}));
        data
    };
    let rows = json!([
        item("Song (Live)", "b"),
        item("Song", "a"),
        item("Song", "a")
    ]);
    let page=json!({"contents":{"sectionListRenderer":{"contents":[{"musicShelfRenderer":{"title":{"simpleText":"Songs"},"contents":rows}}]}}}).to_string();
    let (yt, server) = mock(&[&page, &page]).await;
    assert!(yt.match_track(&Track::default()).await.is_err());
    let found = yt
        .match_tracks(&[title("Song"), title("Song (live)")])
        .await
        .unwrap();
    assert_eq!(found[0].len(), 2);
    assert_eq!(found[0][0].track.video_id.as_deref(), Some("a"));
    assert_eq!(found[1][0].track.video_id.as_deref(), Some("b"));
    assert_eq!(server.await.unwrap().len(), 2);
}

#[test]
fn snapshot_changes_report_unidentified_and_repetitions_separately() {
    let song = Card::Song(Track {
        video_id: Some("same".into()),
        ..Default::default()
    });
    let unknown = Card::Unknown(json!({}));
    let album = Card::Album(Album {
        browse_id: Some("same".into()),
        ..Default::default()
    });
    let from = [song.clone(), unknown.clone(), song.clone()];
    let to = [album, song, unknown];
    let diff = YTMusic::get_library_changes(&from, &to);
    assert_eq!(diff.added, [0]);
    assert_eq!(diff.removed, [2]);
    assert_eq!(diff.unidentified_before, [1]);
    assert_eq!(diff.unidentified_after, [2]);
}
