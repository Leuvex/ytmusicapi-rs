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

#[test]
fn text_formats_preserve_metadata_order_and_private_boundaries() {
    use PlaylistFormat::*;
    let song = Track {
        video_id: Some("one_1".into()),
        title: Some("=1+1,\"Тест\"\r\n#EXTINF:1,Hi\nFile2=https://example.org/".into()),
        artists: vec![
            MusicRef {
                name: Some("雪, 🎵".into()),
                id: None,
            },
            MusicRef {
                name: Some("Other - A".into()),
                id: None,
            },
        ],
        album: Some(MusicRef {
            name: Some("'Night".into()),
            id: None,
        }),
        duration_seconds: Some(0),
        is_explicit: Some(true),
        video_type: Some("MUSIC_VIDEO_TYPE_ATV".into()),
        ..Default::default()
    };
    let private = Track {
        feedback_token: Some("secret".into()),
        playlist_id: Some("secret".into()),
        set_video_id: Some("secret".into()),
        ..song.clone()
    };
    let other = Track {
        title: Some("Без ID".into()),
        ..Default::default()
    };
    let only_id = Track {
        video_id: Some("-two".into()),
        ..Default::default()
    };
    let source = [private, other.clone(), only_id.clone(), song.clone()];
    let expected = [song.clone(), other, only_id, song];
    for format in [Json, Csv, Txt, M3u, M3u8, Pls] {
        let data = YTMusic::export_playlist(&source, format).unwrap();
        assert!(!data.contains("secret"));
        if format == Csv {
            assert!(data.contains("\"'=1+1") && data.contains("\"'-two\""));
        }
        if matches!(format, Pls | Txt | M3u | M3u8) {
            assert!(!data.contains("\nFile2=https://example") && !data.contains("\n#EXTINF:1,Hi"));
        }
        let preview = YTMusic::import_playlist(&format!("\u{feff}{data}"), format).unwrap();
        assert!(preview.skipped.is_empty(), "{format:?}");
        assert_eq!(preview.tracks, expected, "{format:?}");
        let empty = YTMusic::export_playlist(&[], format).unwrap();
        let preview = YTMusic::import_playlist(&empty, format).unwrap();
        assert!(preview.tracks.is_empty() && preview.skipped.is_empty());
        if format != Json {
            let bad = Track {
                video_id: Some("bad\n#EXTINF".into()),
                ..Default::default()
            };
            assert!(YTMusic::export_playlist(&[bad], format).is_err());
        }
    }
}

#[test]
fn csv_import_validates_records_and_keeps_source_positions() {
    use PlaylistFormat::Csv;
    let text = "\u{feff}Artist;Track Name;Video URL;duration_seconds\r\n\
        A;\"День;\r\n\"\"Ночь\"\"\";https://youtu.be/One-1;42\r\n\
        B;Broken;https://invalid.example/?v=no;1\r\n\
        C;Short\r\nD;No ID;;\r\nE;Long;;abc\r\n";
    let p = YTMusic::import_playlist(text, Csv).unwrap();
    assert_eq!(p.skipped, [1, 2, 4]);
    assert_eq!(p.tracks.len(), 2);
    assert_eq!(p.tracks[0].title.as_deref(), Some("День;\r\n\"Ночь\""));
    assert_eq!(p.tracks[0].video_id.as_deref(), Some("One-1"));
    assert_eq!(p.tracks[0].artists[0].name.as_deref(), Some("A"));
    assert_eq!(p.tracks[0].duration_seconds, Some(42));
    assert_eq!(p.tracks[1].video_id, None);
    let p = YTMusic::import_playlist(
        "video_id,url\na,https://youtu.be/b\nc,https://youtu.be/c",
        Csv,
    )
    .unwrap();
    assert_eq!(p.skipped, [0]);
    assert_eq!(p.tracks[0].video_id.as_deref(), Some("c"));
    for damaged in [
        "",
        "unrelated\nhi",
        "title,track\nA,B",
        "title\n\"not closed",
        "title\n\"x\"tail",
        "title\nx\"z",
        "title\n\0x",
    ] {
        assert!(YTMusic::import_playlist(damaged, Csv).is_err());
    }
}

#[test]
fn text_import_never_resolves_urls_and_rejects_ambiguous_metadata() {
    use PlaylistFormat::*;
    let p=YTMusic::import_playlist("# note\r\nArtist - Song\r\nhttps://youtu.be/z\nTitle only\nhttps://youtube.com/@handle\nhttps://www.youtube.com/watch?v=z&list=b\nhttps://youtu.be.evil.com/x\nhttps://youtube.com/watch?v=x&v=y\nfile:///a", Txt).unwrap();
    assert_eq!(p.skipped, [3, 5, 6, 7]);
    assert_eq!(p.tracks.len(), 4);
    assert_eq!(p.tracks[0].artists[0].name.as_deref(), Some("Artist"));
    assert_eq!(p.tracks[0].title.as_deref(), Some("Song"));
    assert_eq!(p.tracks[1], p.tracks[3]);
    assert_eq!(p.tracks[2].title.as_deref(), Some("Title only"));
    for format in [M3u, M3u8] {
        let p=YTMusic::import_playlist("#EXTM3U\r\n#EXTINF:180,Artist - Song, part 2\r\nhttps://music.youtube.com/watch?v=v1\r\n#EXTINF:-1,Other\r\n/home/x.mp3\nhttps://youtu.be/v1\n#EXTINF:1,dangling",format).unwrap();
        assert_eq!(p.skipped, [1, 3]);
        assert_eq!(p.tracks.len(), 2);
        assert_eq!(p.tracks[0].title.as_deref(), Some("Song, part 2"));
        assert_eq!(p.tracks[0].duration_seconds, Some(180));
        assert_eq!(p.tracks[1].title, None);
        assert!(
            YTMusic::import_playlist("#EXTM3U\n#EXT-X-VERSION:3\nsegment1.ts", format).is_err()
        );
        let tampered = "#YTMUSIC:{\"video_id\":\"a\",\"title\":\"A\"}\nhttps://youtu.be/b";
        assert_eq!(
            YTMusic::import_playlist(tampered, format).unwrap().skipped,
            [0]
        );
    }
    let p=YTMusic::import_playlist("[Playlist]\r\nTitle2=Artist - Second\nFile2=https://youtube.com/shorts/second\nFile1=https://youtu.be/first\nLength2=91\nFile3=bad\nNumberOfEntries=3\nVersion=2",Pls).unwrap();
    assert_eq!(p.skipped, [2]);
    assert_eq!(p.tracks[0].video_id.as_deref(), Some("first"));
    assert_eq!(p.tracks[1].duration_seconds, Some(91));
    assert_eq!(p.tracks[1].title.as_deref(), Some("Second"));
    for bad in [
        "[other]",
        "[playlist]\nFile1=a\nFile1=b",
        "[playlist]\nfile0=a",
        "[playlist]\nFile999999999=a",
        "[playlist]\nNumberOfEntries=999999999",
        "[playlist]\nVersion=7",
    ] {
        assert!(YTMusic::import_playlist(bad, Pls).is_err());
    }
}

#[test]
fn csv_distinguishes_bracket_names_from_artist_arrays() {
    for col in ["artist", "artists", "artist_name"] {
        let csv = format!(
            "title,{col}\nSong,[Band]\nSong,\"[Band]\"\nSong,\"[\"\"A\"\",\"\"B\"\"]\"\nSong,\"[\"\"A\"\"\"\nSong,\"[1,2]\"\nSong,\"[Band, Live]\"\nSong,[invalid\n"
        );
        let p = YTMusic::import_playlist(&csv, PlaylistFormat::Csv).unwrap();
        assert_eq!(p.skipped, [3, 4, 6]);
        assert_eq!(p.tracks.len(), 4);
        assert_eq!(p.tracks[3].artists[0].name.as_deref(), Some("[Band, Live]"));
        for t in &p.tracks[..2] {
            assert_eq!(t.artists[0].name.as_deref(), Some("[Band]"));
        }
        assert_eq!(p.tracks[2].artists.len(), 2);
        let encoded = YTMusic::export_playlist(&p.tracks, PlaylistFormat::Csv).unwrap();
        assert_eq!(
            YTMusic::import_playlist(&encoded, PlaylistFormat::Csv)
                .unwrap()
                .tracks,
            p.tracks
        );
    }
}
