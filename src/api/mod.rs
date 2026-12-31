//! YouTube Music API modules and public request types.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// Each module implements a group of YTMusic methods. Re-exporting their options
// and result types here keeps the module layout private to the crate.

mod access;
pub use access::{AccessKind, Capabilities};
mod account;
mod albums;
mod artists;
mod explore;
mod history;
mod home;
mod landing;
mod library;
pub use landing::{LibraryChanges, LibraryFilter, LibrarySort, LibraryStats};
mod links;
mod matching;
pub use matching::TrackMatch;
mod playlists;
mod podcasts;
mod profiles;
mod recap;
mod report;
pub use report::ReadReport;
use report::Reading;
mod search;
mod tracks;
mod transfer;
pub use transfer::{PlaylistFormat, PlaylistPreview};
mod uploads;
mod watch;
pub use home::HomeFilter;
pub use library::LibraryOrder;
pub use playlists::{
    CreatePlaylist, EditPlaylist, PlaylistDiff, PlaylistMove, PlaylistOptions, PlaylistSortOrder,
    PlaylistStats, PlaylistSync, PlaylistVoteEditOptions, PrivacyStatus,
};
pub use search::{Filter, Scope, SearchOptions};
pub use tracks::{LikeStatus, SongMetadata};
pub use uploads::UploadResult;
pub use watch::{RadioFilter, RadioQueue, WatchOptions};
