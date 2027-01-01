<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/readme/cover-dark.webp">
    <img src=".github/readme/cover-light.webp" width="100%" alt="ytmusicapi-rs · YouTube Music API for Rust">
  </picture>
</h1>

<p align="center">
  <a href="https://leuvex.github.io/ytmusicapi-rs/en/changelog"><img src=".github/readme/version.svg" alt="Library version"></a>
  <a href="Cargo.toml"><img src=".github/readme/rust.svg" alt="Rust edition 2024"></a>
  <a href="LICENSE"><img src=".github/readme/mit.svg" alt="MIT license"></a>
  <a href="https://github.com/Leuvex/ytmusicapi-rs/actions/workflows/rust.yml?query=branch%3Amain"><img src="https://github.com/Leuvex/ytmusicapi-rs/actions/workflows/rust.yml/badge.svg?branch=main" alt="Rust checks"></a>
</p>

<p align="center">
  Tested on&nbsp;
  <img src=".github/readme/linux.svg" width="20" height="20" alt="">&nbsp;Linux &nbsp;·&nbsp;
  <img src=".github/readme/windows.svg" width="18" height="18" alt="">&nbsp;Windows &nbsp;·&nbsp;
  <img src=".github/readme/macos.svg" width="19" height="19" alt="" title="macOS Intel and Apple silicon">&nbsp;macOS &nbsp;·&nbsp;
  <a href="https://github.com/Leuvex/ytmusicapi-rs/actions/workflows/mobile.yml?query=branch%3Amain"><img src=".github/readme/android.svg" width="23" height="23" alt="" title="ARM64 build, x86_64 emulator">&nbsp;Android Emulator</a> &nbsp;·&nbsp;
  <a href="https://github.com/Leuvex/ytmusicapi-rs/actions/workflows/mobile.yml?query=branch%3Amain"><img src=".github/readme/ios.svg" width="19" height="19" alt="" title="ARM64 build and simulator">&nbsp;iOS Simulator</a> &nbsp;|&nbsp;
  <a href="https://github.com/Leuvex/ytmusicapi-rs/actions">View checks ↗</a>
</p>

<p align="center">
  <a href="https://leuvex.github.io/ytmusicapi-rs/en/"><img src=".github/readme/docs.svg" alt="Documentation"></a>
  <a href="https://leuvex.github.io/ytmusicapi-rs/en/guide/start"><img src=".github/readme/start.svg" alt="Quick start"></a>
  <a href="https://leuvex.github.io/ytmusicapi-rs/en/api"><img src=".github/readme/api.svg" alt="API reference"></a>
  <a href="https://leuvex.github.io/ytmusicapi-rs/en/examples"><img src=".github/readme/examples.svg" alt="Examples"></a>
  <a href="https://leuvex.github.io/ytmusicapi-rs/en/changelog"><img src=".github/readme/changes.svg" alt="Changelog"></a>
</p>

<p align="center">
  <a href="https://leuvex.github.io/ytmusicapi-rs/en/llms.txt"><img src="https://leuvex.github.io/ytmusicapi-rs/assets/readme/ai-index.svg" alt="AI Docs · llms.txt"></a>
  <a href="https://leuvex.github.io/ytmusicapi-rs/en/llms-full.txt"><img src="https://leuvex.github.io/ytmusicapi-rs/assets/readme/ai-full.svg" alt="AI Docs · Full reference"></a>
</p>

**ytmusicapi-rs** is an unofficial async YouTube Music client for Rust. It runs on Tokio and requires no Python runtime or media player.

- Search for songs, artists, albums, videos and podcasts. [Page through results](https://leuvex.github.io/ytmusicapi-rs/en/examples/demo-pages) or [fetch tracks in batches](https://leuvex.github.io/ytmusicapi-rs/en/examples/demo-batch).
- Read playback queues, fetch time-synced lyrics and discover related music.
- Browse your library, [personal mixes](https://leuvex.github.io/ytmusicapi-rs/en/api/get-personal-mixes) and [annual or seasonal Recap playlists](https://leuvex.github.io/ytmusicapi-rs/en/api/get-recap).
- [Compare playlists](https://leuvex.github.io/ytmusicapi-rs/en/api/compare-playlists), review changes before syncing and [match songs](https://leuvex.github.io/ytmusicapi-rs/en/api/match-track) across collections.
- Create and edit playlists, change their covers and upload audio files.

## Install

Use **Rust 1.89 or newer**. The Cargo package is `ytmusic-client`; import it as `ytmusicapi` in Rust.

Add the crates.io package and Tokio to your app's `Cargo.toml`:

```toml
[dependencies]
ytmusic-client = "1.5.0"
tokio = { version = "1", features = ["macros", "rt"] }
```

To use the Git tag instead, replace the `ytmusic-client` line with:

```toml
ytmusic-client = { git = "https://github.com/Leuvex/ytmusicapi-rs.git", tag = "v1.5.0" }
```

For a local checkout next to your app, use `ytmusic-client = { path = "../ytmusicapi-rs" }`.

**Optional HTTP diagnostics:** enable `ytmusic-client = { version = "1.5.0", features = ["diagnostics"] }` to [observe requests and retries](https://leuvex.github.io/ytmusicapi-rs/en/api/read-stats) in a Tokio task. The observer receives metadata only. No observer is installed by default.

**Android:** [set up the platform certificate verifier](https://docs.rs/rustls-platform-verifier/0.7.1/rustls_platform_verifier/#android) before making HTTPS requests. See [what the mobile tests cover](https://leuvex.github.io/ytmusicapi-rs/en/guide/architecture).

## Find a song

Save this as `src/main.rs` and run `cargo run`. Public catalog searches work without signing in. You can reuse the same client for concurrent requests.

```rust
use ytmusicapi::{Card, Filter, Result, SearchOptions, YTMusic};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let yt = YTMusic::new()?;
    let options = SearchOptions {
        filter: Some(Filter::Songs),
        ..Default::default()
    };
    let results = yt.search("Massive Attack", options).await?;

    for track in results.iter().filter_map(Card::track).take(5) {
        if let (Some(title), Some(id)) = (&track.title, &track.video_id) {
            println!("{title} ({id})");
        }
    }
    Ok(())
}
```

`search` returns a `Vec<Card>`. `Card::track()` borrows a `Track` from `Card::Song`, `Card::Video` or `Card::Track`. It returns `None` for other variants. You can also [match on the card](https://leuvex.github.io/ytmusicapi-rs/en/examples/demo-typed) to handle each result type. Albums, playlists and queues own their `Vec<Track>` lists.

For [lyrics](https://leuvex.github.io/ytmusicapi-rs/en/examples/demo-lyrics), use the track's `video_id` to [load the playback queue](https://leuvex.github.io/ytmusicapi-rs/en/api/get-watch-playlist). If `queue.lyrics` is `Some(lyrics_id)`, call [`yt.get_lyrics(&lyrics_id, true).await?`](https://leuvex.github.io/ytmusicapi-rs/en/api/get-lyrics) to request timestamps.

## Read large collections

Use `get_library_songs_page` or `get_history_page` with a signed-in client. Process each page before advancing to keep earlier tracks out of memory. For a stream, use `into_stream()` with `futures-util`. To move a pager into a task, create the client in an `Arc` and call `page.into_owned(&client)?` with that same instance.

```rust
use ytmusicapi::{ReadPolicy, Result, YTMusic};

async fn count_saved(yt: YTMusic) -> Result<usize> {
    let yt = yt.with_page_limit(2_000)?.with_read_policy(ReadPolicy {
        parallelism: 4,
        ..Default::default()
    })?;
    let mut page = yt.get_library_songs_page(None).await?;
    let mut count = page.items.len();
    while page.next_page().await? {
        count += page.items.len();
        println!("{} pages", page.pages_loaded());
    }
    Ok(count)
}
```

`parallelism` overlaps independent requests in `get_song_summaries` and `match_tracks` while preserving input order. The default is sequential. Page continuations depend on earlier responses and are fetched in order. The default limit is 1,000 continuations. More pages require `with_page_limit` (1–100,000). Repeated tokens still stop the read.

## Preview a playlist file

```rust
use ytmusicapi::{PlaylistFormat, Result, YTMusic};

fn main() -> Result<()> {
    let input = "Artist - Title\nhttps://youtu.be/abc";
    let preview = YTMusic::import_playlist(input, PlaylistFormat::Txt)?;
    assert!(preview.skipped.is_empty());
    let csv = YTMusic::export_playlist(&preview.tracks, PlaylistFormat::Csv)?;
    let restored = YTMusic::import_playlist(&csv, PlaylistFormat::Csv)?;
    assert_eq!(restored.tracks, preview.tracks);
    Ok(())
}
```

These methods work offline with UTF-8 JSON, CSV, TXT, M3U, M3U8 and PLS. They never open paths or fetch links. Check `preview.skipped` (zero-based entry positions) and review tracks without a `video_id` before writing. M3U and PLS use YouTube page URLs. Keep the `#YTMUSIC:` comments or `X-YTMusicN` fields to preserve artist names, album, duration, explicit flag and video type. No account tokens are exported.

For display, `search_with_report`, `get_playlist_with_report`, `get_library_with_report`, `get_library_songs_with_report` and `get_library_artists_with_report` return usable data in `value`. Check `skipped` and `first_issue` for damaged rows and `extras_error` for an optional recommendation failure. Use the regular sync planner for edits.

## Working with your account

Use a [browser session](https://leuvex.github.io/ytmusicapi-rs/en/guide/login) to access your Music library and edit playlists. [OAuth device sign-in](https://leuvex.github.io/ytmusicapi-rs/en/examples/google) grants access to specific clients. A successful Google login does not guarantee access to the Music account menu or playlist edits.

Uploading audio and [setting a custom playlist cover](https://leuvex.github.io/ytmusicapi-rs/en/api/set-playlist-thumbnail) require a browser session. YouTube may ask you to [verify your phone number](https://www.youtube.com/verify) for the playlist owner's channel before you can upload a cover.

[English documentation](https://leuvex.github.io/ytmusicapi-rs/en/) · [Документация на русском](https://leuvex.github.io/ytmusicapi-rs/) · [MIT license](LICENSE)
