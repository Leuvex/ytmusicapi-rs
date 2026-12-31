<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/readme/cover-dark.webp">
    <img src=".github/readme/cover-light.webp" width="100%" alt="ytmusicapi-rs · YouTube Music API for Rust">
  </picture>
</h1>

<p align="center">
  <a href="https://leuvex.github.io/ytmusicapi-rs/en/changelog.html"><img src=".github/readme/version.svg" alt="Library version"></a>
  <a href="Cargo.toml"><img src=".github/readme/rust.svg" alt="Rust edition 2024"></a>
  <a href="LICENSE"><img src=".github/readme/mit.svg" alt="MIT license"></a>
  <a href="https://github.com/Leuvex/ytmusicapi-rs/actions/workflows/rust.yml"><img src="https://github.com/Leuvex/ytmusicapi-rs/actions/workflows/rust.yml/badge.svg?branch=main" alt="Rust checks"></a>
</p>

<p align="center">
  <a href="https://leuvex.github.io/ytmusicapi-rs/en/"><img src=".github/readme/docs.svg" alt="Documentation"></a>
  <a href="https://leuvex.github.io/ytmusicapi-rs/en/guide/start.html"><img src=".github/readme/start.svg" alt="Quick start"></a>
  <a href="https://leuvex.github.io/ytmusicapi-rs/en/api.html"><img src=".github/readme/api.svg" alt="API reference"></a>
  <a href="https://leuvex.github.io/ytmusicapi-rs/en/examples.html"><img src=".github/readme/examples.svg" alt="Examples"></a>
  <a href="https://leuvex.github.io/ytmusicapi-rs/en/changelog.html"><img src=".github/readme/changes.svg" alt="Changelog"></a>
</p>

**ytmusicapi-rs** is an unofficial async YouTube Music client for Rust. It runs on Tokio and requires no Python runtime or media player.

- Search for songs, artists, albums, videos and podcasts. [Page through results](https://leuvex.github.io/ytmusicapi-rs/en/examples/demo-pages.html) or [fetch tracks in batches](https://leuvex.github.io/ytmusicapi-rs/en/examples/demo-batch.html).
- Read playback queues, fetch time-synced lyrics and discover related music.
- Browse your library, [personal mixes](https://leuvex.github.io/ytmusicapi-rs/en/api/get-personal-mixes.html) and [annual or seasonal Recap playlists](https://leuvex.github.io/ytmusicapi-rs/en/api/get-recap.html).
- Create and edit playlists, change their covers and upload audio files.

## Install

Use **Rust 1.89 or newer**. The Cargo package is `ytmusic-client`; import it as `ytmusicapi` in Rust.

To use Git tag `v1.1.0`, add these dependencies to your app's `Cargo.toml`:

```toml
[dependencies]
ytmusic-client = { git = "https://github.com/Leuvex/ytmusicapi-rs.git", tag = "v1.1.0" }
tokio = { version = "1", features = ["macros", "rt"] }
```

Once 1.1.0 is available on crates.io, you can replace the `ytmusic-client` line with:

```toml
ytmusic-client = "1.1.0"
```

For a local checkout next to your app, use `ytmusic-client = { path = "../ytmusicapi-rs" }`.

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

`search` returns a `Vec<Card>`. `Card::track()` borrows a `Track` from `Card::Song`, `Card::Video` or `Card::Track`. It returns `None` for other variants. You can also [match on the card](https://leuvex.github.io/ytmusicapi-rs/en/examples/demo-typed.html) to handle each result type. Albums, playlists and queues own their `Vec<Track>` lists.

For [lyrics](https://leuvex.github.io/ytmusicapi-rs/en/examples/demo-lyrics.html), use the track's `video_id` to [load the playback queue](https://leuvex.github.io/ytmusicapi-rs/en/api/get-watch-playlist.html). If `queue.lyrics` is `Some(lyrics_id)`, call [`yt.get_lyrics(&lyrics_id, true).await?`](https://leuvex.github.io/ytmusicapi-rs/en/api/get-lyrics.html) to request timestamps.

## Working with your account

Use a [browser session](https://leuvex.github.io/ytmusicapi-rs/en/guide/login.html) or [OAuth device sign-in](https://leuvex.github.io/ytmusicapi-rs/en/examples/google.html) to access your library and edit playlists.

Uploading audio and [setting a custom playlist cover](https://leuvex.github.io/ytmusicapi-rs/en/api/set-playlist-thumbnail.html) require a browser session. YouTube may ask you to [verify your phone number](https://www.youtube.com/verify) for the playlist owner's channel before you can upload a cover.

[English documentation](https://leuvex.github.io/ytmusicapi-rs/en/) · [Документация на русском](https://leuvex.github.io/ytmusicapi-rs/) · [MIT license](LICENSE)
