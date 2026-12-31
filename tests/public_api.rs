//! Tests for the public Rust client interface.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// Compile as a library consumer to check that YTMusic is `Send` and `Sync`.
// Verify that invalid locales and conflicting filters fail before network I/O.

use ytmusicapi::{ClientOptions, Error, Filter, Scope, SearchOptions, YTMusic};

#[test]
fn validates_locale_and_proxy_before_network_io() {
    fn shareable<T: Send + Sync>() {}
    shareable::<YTMusic>();
    for lang in ["en", "ru", "zh_CN", "zh_TW"] {
        assert!(
            YTMusic::with_options(ClientOptions {
                language: lang,
                ..Default::default()
            })
            .is_ok()
        );
    }
    for opts in [
        ClientOptions {
            language: "unknown",
            ..Default::default()
        },
        ClientOptions {
            proxy: Some("http://["),
            ..Default::default()
        },
        ClientOptions {
            region: Some("XX"),
            ..Default::default()
        },
    ] {
        assert!(matches!(
            YTMusic::with_options(opts),
            Err(Error::Invalid(_))
        ));
    }
}

#[tokio::test]
async fn rejects_conflicting_filters_without_a_session() {
    let yt = YTMusic::new().unwrap();
    for (scope, filter) in [
        (Scope::Library, Filter::FeaturedPlaylists),
        (Scope::Uploads, Filter::Songs),
    ] {
        let options = SearchOptions {
            scope: Some(scope),
            filter: Some(filter),
            ..Default::default()
        };
        assert!(matches!(
            yt.search("test", options).await,
            Err(Error::Invalid(_))
        ));
    }
}
