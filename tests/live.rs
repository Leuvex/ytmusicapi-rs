//! Manual read-only checks: cargo test --test live -- --ignored --test-threads=1 public_

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT

use std::env;
use ytmusicapi::*;

// A transport error can contain a private URL, and a JSON error can quote the response.
fn checked<T>(method: &str, result: Result<T>) -> T {
    match result {
        Ok(value) => value,
        Err(Error::Network(e)) if e.is_timeout() => panic!("{method}: timeout"),
        Err(Error::Network(e)) if e.is_connect() => panic!("{method}: connection failed"),
        Err(Error::Network(_)) => panic!("{method}: network error"),
        Err(Error::Io(_)) => panic!("{method}: local file error"),
        Err(Error::Json(_)) => panic!("{method}: invalid JSON"),
        Err(e) => panic!("{method}: {e}"),
    }
}

fn filtered(filter: Filter) -> SearchOptions {
    SearchOptions {
        filter: Some(filter),
        limit: 1,
        ..Default::default()
    }
}

#[tokio::test]
#[ignore = "live YouTube Music: public catalog"]
async fn public_catalog() {
    let yt = checked("client", YTMusic::new());
    let mut page = checked(
        "search_page",
        yt.search_page("Radiohead", filtered(Filter::Songs)).await,
    );
    let song = page
        .items
        .iter()
        .filter_map(Card::track)
        .find(|t| t.video_id.is_some())
        .expect("search: no song ID");
    let id = song.video_id.as_deref().unwrap();
    let details = checked("get_song", yt.get_song(id, None).await);
    assert!(
        details.video_id.as_deref() == Some(id) && details.title.is_some(),
        "get_song: missing or mismatched metadata"
    );
    assert!(
        !details.metadata().thumbnails.is_empty(),
        "get_song: no thumbnails"
    );
    let summaries = checked("get_song_summaries", yt.get_song_summaries(&[id]).await);
    assert!(
        matches!(summaries.as_slice(), [Some(t)] if t.video_id.as_deref() == Some(id)),
        "get_song_summaries: missing song"
    );
    let queue = checked(
        "get_watch_playlist",
        yt.get_watch_playlist(WatchOptions {
            video_id: Some(id),
            limit: 1,
            ..Default::default()
        })
        .await,
    );
    assert!(!queue.tracks.is_empty(), "empty queue");
    let artist_id = song
        .artists
        .iter()
        .find_map(|artist| artist.id.as_deref())
        .expect("no artist ID");
    let artist = checked("get_artist", yt.get_artist(artist_id).await);
    assert!(!artist.name.is_empty());
    let tracks = checked(
        "get_artist_songs",
        yt.get_artist_songs(&artist, Some(1)).await,
    );
    assert!(!tracks.is_empty(), "no artist songs");
    let album_id = song
        .album
        .as_ref()
        .and_then(|a| a.id.as_deref())
        .expect("no album ID");
    let album = checked("get_album", yt.get_album(album_id).await);
    assert!(!album.tracks.is_empty(), "empty album");
    // An album can be visible in search while its generated playlist is region-restricted.
    let playlists = checked(
        "playlist search",
        yt.search("Radiohead", filtered(Filter::Playlists)).await,
    );
    let ids = playlists.iter().filter_map(|card| match card {
        Card::Playlist(p) => p.playlist_id.as_deref(),
        _ => None,
    });
    let mut loaded = false;
    for id in album
        .audio_playlist_id
        .as_deref()
        .into_iter()
        .chain(ids)
        .take(3)
    {
        let tracks = match yt.get_playlist_page(id).await {
            Err(Error::PlaylistUnavailable) => continue,
            result => checked("get_playlist_page", result),
        };
        assert!(!tracks.items.is_empty(), "empty public playlist");
        loaded = true;
        break;
    }
    assert!(loaded, "no accessible public playlist");
    if page.has_next() {
        assert!(checked("search continuation", page.next_page().await));
        assert!(!page.items.is_empty());
    }
}

#[tokio::test]
#[ignore = "live YouTube Music: public pages"]
async fn public_discovery() {
    let yt = checked("client", YTMusic::new());
    let mut home = checked("get_home_page", yt.get_home_page().await);
    assert!(!home.items.is_empty(), "empty home");
    if home.has_next() {
        assert!(checked("home continuation", home.next_page().await));
    }
    let charts = checked("get_charts", yt.get_charts("ZZ").await);
    assert!(!charts.countries.options.is_empty(), "empty country list");
    let moods = checked("get_mood_categories", yt.get_mood_categories().await);
    assert!(!moods.is_empty(), "empty mood list");
    let _ = checked("get_explore", yt.get_explore().await);
    let releases = checked("get_new_albums", yt.get_new_albums(Some(1)).await);
    assert!(!releases.is_empty(), "empty releases");
}

#[tokio::test]
#[ignore = "live YouTube Music: localized search"]
async fn public_locales() {
    for lang in [
        "ar", "cs", "de", "en", "es", "fr", "hi", "it", "ja", "ko", "nl", "pt", "ru", "tr", "ur",
        "zh_CN", "zh_TW",
    ] {
        let yt = checked(
            lang,
            YTMusic::with_options(ClientOptions {
                language: lang,
                ..Default::default()
            }),
        );
        let results = checked(lang, yt.search("Radiohead", filtered(Filter::Songs)).await);
        assert!(
            results
                .iter()
                .any(|c| matches!(c, Card::Song(t) if t.video_id.is_some() && t.title.is_some())),
            "{lang}: no songs"
        );
        let albums = checked(lang, yt.search("Radiohead", filtered(Filter::Albums)).await);
        assert!(
            albums.iter().any(|c| matches!(c, Card::Album(a)
            if a.browse_id.is_some() && a.kind() == Some(AlbumKind::Album))),
            "{lang}: no albums"
        );
        let artist_id = results
            .iter()
            .filter_map(Card::track)
            .flat_map(|song| &song.artists)
            .find_map(|a| a.id.as_deref())
            .expect("no artist ID");
        let artist = checked(lang, yt.get_artist(artist_id).await);
        assert!(
            artist.albums.results.iter().any(|a| a.year.is_some()),
            "{lang}: no album years"
        );
        assert!(
            artist
                .singles
                .results
                .iter()
                .any(|a| matches!(a.kind(), Some(AlbumKind::Single | AlbumKind::Ep))),
            "{lang}: no singles or EPs"
        );
        assert!(
            !artist.related.results.is_empty(),
            "{lang}: no related artists"
        );
        assert!(!artist.videos.results.is_empty(), "{lang}: no videos");
        assert!(
            !artist.playlists.results.is_empty(),
            "{lang}: no artist playlists"
        );
        eprintln!("{lang}: {} songs, {} albums", results.len(), albums.len());
    }
}

#[tokio::test]
#[ignore = "live YouTube Music: requires YTMUSIC_LIVE_SESSION pointing to a browser session"]
async fn account_reads() {
    let path = env::var_os("YTMUSIC_LIVE_SESSION")
        .expect("set YTMUSIC_LIVE_SESSION to a browser session file");
    let session = checked("session", Session::from_file(path, None));
    let yt = checked(
        "client",
        YTMusic::with_options(ClientOptions {
            session: Some(session),
            ..Default::default()
        }),
    );
    let info = checked("get_account_info", yt.get_account_info().await);
    assert!(!info.account_name.is_empty(), "missing account name");
    let accounts = checked("get_accounts", yt.get_accounts().await);
    assert!(!accounts.is_empty(), "get_accounts: no profiles");
    let playlists = checked(
        "get_library_playlists",
        yt.get_library_playlists(Some(1)).await,
    );
    if let Some(id) = playlists.iter().find_map(|p| p.playlist_id.as_deref()) {
        let mut list = checked("get_playlist_page", yt.get_playlist_page(id).await);
        if list.has_next() {
            checked("library continuation", list.next_page().await);
        }
    }
    checked("get_tasteprofile", yt.get_tasteprofile().await);
    checked(
        "get_library_channels",
        yt.get_library_channels(Some(1), None).await,
    );
    checked(
        "get_library_podcasts",
        yt.get_library_podcasts(Some(1), None).await,
    );
    checked(
        "get_library_upload_albums",
        yt.get_library_upload_albums(Some(1), None).await,
    );
    checked(
        "get_library_upload_artists",
        yt.get_library_upload_artists(Some(1), None).await,
    );
    for scope in [Scope::Library, Scope::Uploads] {
        checked(
            "personal search",
            yt.search(
                "Radiohead",
                SearchOptions {
                    scope: Some(scope),
                    limit: 1,
                    ..Default::default()
                },
            )
            .await,
        );
    }
    let songs = checked(
        "get_library_songs",
        yt.get_library_songs(Some(1), false, None).await,
    );
    if let Some(id) = songs.iter().find_map(|t| t.video_id.as_deref()) {
        checked("get_playlist_choices", yt.get_playlist_choices(id).await);
    }
    checked(
        "get_library_artists",
        yt.get_library_artists(Some(1), None).await,
    );
    checked(
        "get_library_albums",
        yt.get_library_albums(Some(1), None).await,
    );
    checked(
        "get_library_subscriptions",
        yt.get_library_subscriptions(Some(1), None).await,
    );
    checked(
        "get_library_upload_songs",
        yt.get_library_upload_songs(Some(1), None).await,
    );
    checked("get_history", yt.get_history().await);
    checked("get_liked_songs", yt.get_liked_songs(Some(0)).await);
    checked("get_saved_episodes", yt.get_saved_episodes(Some(0)).await);
    checked("get_personal_mixes", yt.get_personal_mixes(Some(1)).await);
    checked("get_recap", yt.get_recap().await);
    match yt.get_episodes_playlist(None).await {
        Err(Error::PlaylistUnavailable) => eprintln!("get_episodes_playlist: unavailable"),
        result => {
            checked("get_episodes_playlist", result);
        }
    }
}
