//! Integration tests for the public YouTube Music client.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// Group API scenarios into a single test binary so they share the HTTPS
// server implementation and exercise the same library build as applications.

use serde_json::{Value, json};
use support::*;
use ytmusicapi::*;

mod access;
mod account;
mod albums;
mod artists;
mod auth;
mod cards;
mod explore;
mod home;
mod landing;
mod matching;
mod playlists;
mod podcasts;
mod profiles;
mod reads;
mod recap;
mod search;
mod support;
mod sync;
mod tracks;
mod transfer;
mod watch;
