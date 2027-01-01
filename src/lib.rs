//! Asynchronous Rust client for YouTube Music.
//!
//! Reuse one [`YTMusic`] client across requests. Public searches work without signing in.
//! Supply a [`Session`] in [`ClientOptions`] for access to a personal library.
//!
//! Results own their data. Search returns [`Card`] values, playlists contain [`Track`] values,
//! and the player and queue endpoints return [`SongDetails`] and [`Queue`].
//!
//! ## Search and home feed
//!
//! Run independent requests concurrently. Limit the displayed items after loading each page.
//!
//! ```no_run
//! use ytmusicapi::{Filter, Result, SearchOptions, YTMusic};
//!
//! #[tokio::main(flavor = "current_thread")]
//! async fn main() -> Result<()> {
//!     let yt = YTMusic::new()?;
//!     let options = SearchOptions {
//!         filter: Some(Filter::Songs),
//!         ..Default::default()
//!     };
//!     let (songs, home) = tokio::try_join!(
//!         yt.search("Portishead", options),
//!         yt.get_home(3)
//!     )?;
//!     for title in songs.iter().filter_map(|hit| hit.track()?.title.as_deref()).take(5) {
//!         println!("{title}");
//!     }
//!     for section in home.iter().take(3) {
//!         if let Some(title) = &section.title {
//!             println!("{title}");
//!         }
//!     }
//!     Ok(())
//! }
//! ```
//!
//! ## Create a playlist
//!
//! Pass the session file path as the first argument. Each run creates a new private playlist.
//!
//! ```no_run
//! use ytmusicapi::{ClientOptions, Result, Session, YTMusic};
//!
//! #[tokio::main(flavor = "current_thread")]
//! async fn main() -> Result<()> {
//!     let Some(path) = std::env::args_os().nth(1) else {
//!         return Ok(());
//!     };
//!     let yt = YTMusic::with_options(ClientOptions {
//!         session: Some(Session::from_file(path, None)?),
//!         ..Default::default()
//!     })?;
//!     let playlist = yt.create_playlist("Road trip", "", Default::default()).await?;
//!     println!("{playlist}");
//!     Ok(())
//! }
//! ```
//!
//! ## HTTP diagnostics
//!
//! Enable the `diagnostics` Cargo feature to observe individual requests with
//! `HTTP_EVENTS.scope(observer, future)`. The observer receives `HttpEvent` values
//! in the current task. The feature is off by default. For aggregate JSON read
//! counters, use [`YTMusic::read_stats`] with any feature set.
//!
//! See also [`SearchOptions`], [`PlaylistOptions`] and [`Error`].

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// The crate root exposes YTMusic, session setup, request options, and result
// types so applications can use the API without importing internal modules.

#![forbid(unsafe_code)]

mod api;
mod auth;
mod cards;
mod client;
mod content;
mod decode;
#[cfg(feature = "diagnostics")]
mod diagnostics;
#[cfg(feature = "diagnostics")]
pub use diagnostics::{HTTP_EVENTS, HttpEvent};
mod error;
mod http;
mod locale;
mod page;
mod reads;
mod status;
pub use reads::{ReadPolicy, ReadStats};

pub use api::*;
pub use auth::{DeviceCode, HeaderImportError, OAuthCredentials, Session, setup};
pub use cards::*;
pub use client::{ClientOptions, YTMusic};
pub use content::{Section, SectionContents};
pub use error::{Error, Result};
pub use page::Pager;
pub use status::*;
