//! Asynchronous Rust client for YouTube Music.
//!
//! Создай один [`YTMusic`] для нескольких запросов. Поиск по каталогу доступен
//! без входа. Для работы со своей медиатекой передай [`Session`] в [`ClientOptions`].
//!
//! Поиск возвращает список [`Card`], плейлисты содержат [`Track`], а плеер и очередь
//! возвращают [`SongDetails`] и [`Queue`]. Результаты владеют своими данными.
//!
//! ## Поиск и главная страница
//!
//! Независимые запросы можно запустить одновременно. Если нужны только названия
//! нескольких разделов, ограничь вывод после получения страницы.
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
//! ## Создание плейлиста
//!
//! Передай путь к файлу сессии первым аргументом. При каждом запуске пример
//! создает новый закрытый плейлист.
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
//!     let playlist = yt.create_playlist("В дорогу", "", Default::default()).await?;
//!     println!("{playlist}");
//!     Ok(())
//! }
//! ```
//!
//! См. также [`SearchOptions`], [`PlaylistOptions`] и [`Error`].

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
mod error;
mod http;
mod locale;
mod page;
mod status;

pub use api::*;
pub use auth::{DeviceCode, OAuthCredentials, Session, setup};
pub use cards::*;
pub use client::{ClientOptions, YTMusic};
pub use content::{Section, SectionContents};
pub use error::{Error, Result};
pub use page::Pager;
pub use status::*;
