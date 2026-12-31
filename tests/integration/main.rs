//! Integration tests for the public YouTube Music client.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// Group API scenarios into a single test binary so they share the HTTPS
// server implementation and exercise the same library build as applications.

use serde_json::{Value, json};
use support::*;
use ytmusicapi::*;

mod account;
mod albums;
mod artists;
mod auth;
mod cards;
mod explore;
mod home;
mod playlists;
mod podcasts;
mod profiles;
mod recap;
mod search;
mod support;
mod tracks;
mod watch;
