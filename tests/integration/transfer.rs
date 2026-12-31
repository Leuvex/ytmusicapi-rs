use super::*;

#[test]
fn playlist_json_round_trip_excludes_account_state() {
    let name = |s: &str| MusicRef {
        name: Some(s.into()),
        id: None,
    };
    let song = Track {
        video_id: Some("video_1".into()),
        title: Some("Снег, \"ночь\"\n雪 🎵".into()),
        artists: vec![name("Artist A"), name("Б & В")],
        album: Some(name("Album")),
        is_explicit: Some(false),
        duration_seconds: Some(181),
        video_type: Some("MUSIC_VIDEO_TYPE_ATV".into()),
        ..Default::default()
    };
    let private = Track {
        feedback_token: Some("private".into()),
        set_video_id: Some("private".into()),
        playlist_id: Some("private".into()),
        in_library: Some(true),
        counterpart: Some(Box::new(Track {
            title: Some("private".into()),
            ..Default::default()
        })),
        ..song.clone()
    };
    let other = Track {
        title: Some("No ID".into()),
        ..Default::default()
    };
    let data = YTMusic::export_playlist_json(&[private, other.clone(), song.clone()]).unwrap();
    assert!(!data.contains("private") && !data.contains("in_library"));
    let preview = YTMusic::import_playlist_json(&format!("\u{feff}{data}")).unwrap();
    assert!(preview.skipped.is_empty());
    assert_eq!(preview.tracks, [song.clone(), other, song]);
}

#[test]
fn playlist_json_reports_original_positions_and_refuses_unknown_schemas() {
    let preview=YTMusic::import_playlist_json(r#"{"version":1,"tracks":[{},{"video_id":"v"},{"video_id":"bad/id","title":"T"},{"title":" "},{"title":"T"}]}"#).unwrap();
    assert_eq!(preview.skipped, [0, 2, 3]);
    assert_eq!(preview.tracks.len(), 2);
    assert_eq!(preview.tracks[0].video_id.as_deref(), Some("v"));
    assert_eq!(preview.tracks[1].title.as_deref(), Some("T"));
    assert!(
        YTMusic::import_playlist_json(&YTMusic::export_playlist_json(&[]).unwrap())
            .unwrap()
            .tracks
            .is_empty()
    );
    for data in [
        r#"{"version":2,"tracks":[]}"#,
        r#"{"version":1,"tracks":[{"title":"T","feedback_token":"private"}]}"#,
        r#"{"version":1,"tracks":[{"title":"T"},null]}"#,
        "[]",
        "{",
    ] {
        assert!(YTMusic::import_playlist_json(data).is_err());
    }
}
