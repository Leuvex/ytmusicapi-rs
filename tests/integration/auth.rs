//! Browser and OAuth session tests.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// Check credential handling, refresh, persistence, and device sign-in.
// Use loopback HTTPS for token requests and temporary files for sessions.

use super::*;

use reqwest::header::{AUTHORIZATION, COOKIE};
use std::net::SocketAddr;

fn credentials(addr: SocketAddr) -> OAuthCredentials {
    OAuthCredentials::with_http("client", "secret", http(addr)).unwrap()
}

#[tokio::test]
async fn header_modes_are_isolated_and_redacted() {
    let browser = setup(":method: POST\nCookie:\n__Secure-3PAPISID=fake=one\nX-Goog-AuthUser\n2\nHost: example.org\nX-Goog-Visitor-Id: guest").unwrap();
    let bearer = Session::from_json(
        r#"{"Authorization":"Bearer fake-two","Cookie":"other=fake","X-Goog-Visitor-Id":"guest"}"#,
        None,
    )
    .unwrap();
    let (addr, requests) = serve(&["{}"], "ru", Some("SAPISIDHASH")).await;
    let a = client(addr, "ru", Some(browser), Some("brand"));
    let (other, bearer_requests) = serve(&["{}"], "en", Some("Bearer")).await;
    let b = client(other, "en", Some(bearer), None);
    let (left, right) = tokio::join!(a.headers(), b.headers());
    let (left, right) = (left.unwrap(), right.unwrap());
    assert!(
        left[AUTHORIZATION]
            .to_str()
            .unwrap()
            .starts_with("SAPISIDHASH ")
    );
    assert_eq!(right[AUTHORIZATION], "Bearer fake-two");
    assert_eq!(left["x-goog-authuser"], "2");
    assert_eq!(right[COOKIE], "SOCS=CAI");
    assert!(!left.contains_key("host"));
    assert!(!format!("{left:?}{right:?}").contains("fake"));
    let (left_search, right_search) = tokio::join!(
        a.search("test", Default::default()),
        b.search("test", Default::default())
    );
    left_search.unwrap();
    right_search.unwrap();
    let left_calls = requests.await.unwrap();
    let right_calls = bearer_requests.await.unwrap();
    assert_eq!(
        left_calls[0].1["context"]["user"]["onBehalfOfUser"],
        "brand"
    );
    assert_eq!(right_calls[0].1["context"]["user"], json!({}));

    assert!(matches!(
        setup("Cookie: bad\nX-Goog-AuthUser: 0"),
        Err(Error::Invalid("browser cookie"))
    ));
    assert!(matches!(
        setup("Cookie: __Secure-3PAPISID=fake"),
        Err(Error::Invalid("x-goog-authuser"))
    ));
    assert!(matches!(
        Session::from_json(r#"{"authorization":"Bearer token\r\nhost: bad"}"#, None),
        Err(Error::Invalid("session header"))
    ));
}

#[tokio::test]
async fn imported_headers_discard_untrusted_origin_and_stale_signature() {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(COOKIE, "__Secure-3PAPISID=example".parse().unwrap());
    headers.insert("x-goog-authuser", "0".parse().unwrap());
    headers.insert("origin", "https://example.invalid".parse().unwrap());
    headers.insert(AUTHORIZATION, "SAPISIDHASH stale".parse().unwrap());

    let session = Session::from_headers(headers).unwrap();
    let (addr, server) = serve(&["{}"], "ru", Some("SAPISIDHASH")).await;
    let yt = client(addr, "ru", Some(session), None);
    let base = yt.base_headers().await.unwrap();
    assert_eq!(base["origin"], "https://music.youtube.com");
    assert_eq!(base["x-goog-visitor-id"], "guest");
    assert!(!base.contains_key(AUTHORIZATION));
    yt.search("test", Default::default()).await.unwrap();
    server.await.unwrap();
}

#[test]
fn oauth_requires_both_client_credentials() {
    for (id, secret) in [("", "secret"), ("client", "")] {
        assert!(matches!(
            OAuthCredentials::new(id, secret),
            Err(Error::Invalid("OAuth credentials"))
        ));
    }
}

#[tokio::test]
async fn oauth_refresh_is_shared_and_save_is_explicit() {
    let (addr, server) = serve(&[r#"{"access_token":"new","expires_in":3600}"#], "ru", None).await;
    let session = Session::from_json(
        r#"{"access_token":"old","refresh_token":"refresh","expires_at":1}"#,
        Some(credentials(addr)),
    )
    .unwrap();
    let yt = client(addr, "ru", Some(session), None);
    let (a, b) = tokio::join!(yt.headers(), yt.headers());
    for headers in [a, b] {
        assert_eq!(headers.unwrap()[AUTHORIZATION], "Bearer new");
    }
    let requests = server.await.unwrap();
    assert_eq!(requests.len(), 1);
    assert!(
        requests[0]
            .1
            .as_str()
            .unwrap()
            .contains("grant_type=refresh_token")
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("token");
    yt.session().unwrap().save(&path).await.unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }
    let data: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(data["refresh_token"], "refresh");
    assert_eq!(data["access_token"], "new");
    assert!(data.get("client_secret").is_none());
}

#[tokio::test]
async fn failed_refresh_is_throttled_across_clients_and_recovers() {
    let (addr, server) = serve(
        &[
            r#"{"error":"invalid_grant"}"#,
            r#"{"access_token":"new","expires_in":3600}"#,
        ],
        "ru",
        None,
    )
    .await;
    let session = Session::from_json(
        r#"{"access_token":"old","refresh_token":"refresh","expires_at":1}"#,
        Some(credentials(addr)),
    )
    .unwrap();
    let yt = client(addr, "ru", Some(session), None);
    let (music, data, tv) = tokio::join!(
        yt.headers(),
        yt.check_session(),
        yt.get_tv_playlists(Some(0))
    );
    for result in [music.map(drop), data.map(drop), tv.map(drop)] {
        assert!(matches!(result, Err(Error::OAuth("invalid_grant"))));
    }
    tokio::time::pause();
    tokio::time::advance(std::time::Duration::from_secs(6)).await;
    tokio::time::resume();
    assert_eq!(yt.headers().await.unwrap()[AUTHORIZATION], "Bearer new");
    assert_eq!(server.await.unwrap().len(), 2);
}

#[tokio::test]
async fn invalid_refresh_keeps_the_saved_session_usable() {
    let (addr, server) = serve(
        &[
            r#"{"access_token":"new","expires_in":3600,"refresh_token":null}"#,
            r#"{"access_token":"new","expires_in":3600,"refresh_token":""}"#,
            r#"{"access_token":"new","expires_in":3600,"refresh_token":"rotated"}"#,
        ],
        "ru",
        None,
    )
    .await;
    let old = json!({"access_token":"old","refresh_token":"original","expires_at":1});
    let mut yt = client(
        addr,
        "ru",
        Some(Session::from_json(&old.to_string(), Some(credentials(addr))).unwrap()),
        None,
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("token");
    for _ in 0..2 {
        assert!(matches!(yt.headers().await, Err(Error::OAuth(_))));
        yt.session().unwrap().save(&path).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&std::fs::read(&path).unwrap()).unwrap(),
            old
        );
        yt = client(
            addr,
            "ru",
            Some(Session::from_file(&path, Some(credentials(addr))).unwrap()),
            None,
        );
    }
    assert_eq!(yt.headers().await.unwrap()[AUTHORIZATION], "Bearer new");
    yt.session().unwrap().save(&path).await.unwrap();
    let saved: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(saved["refresh_token"], "rotated");
    assert_eq!(server.await.unwrap().len(), 3);
}

#[tokio::test]
async fn expired_and_cancelled_device_codes_stop_before_polling() {
    let code = |seconds| {
        serde_json::from_value(json!({
            "device_code":"test", "user_code":"TEST", "verification_url":"https://example.invalid",
            "expires_in":seconds, "interval":5
        }))
        .unwrap()
    };
    let (addr, assert_offline) = watch_connections();
    assert!(matches!(
        credentials(addr).setup_oauth(code(0)).await,
        Err(Error::OAuth("expired_token"))
    ));
    let pending = credentials(addr).setup_oauth(code(60));
    assert!(
        tokio::time::timeout(std::time::Duration::ZERO, pending)
            .await
            .is_err()
    );
    assert_offline();
}

#[tokio::test]
async fn device_code_errors_keep_known_codes_and_hide_unrecognized_messages() {
    let responses = [
        r#"{"error":"invalid_client"}"#,
        r#"{"error":"unauthorized_client"}"#,
        r#"{"error":"invalid_grant"}"#,
        r#"{"error":"expired_token"}"#,
        r#"{"error":"private-message"}"#,
        "{",
        "{}",
        "500",
    ];
    let (addr, server) = serve(&responses, "ru", None).await;
    let oauth = credentials(addr);
    for expected in [
        "invalid_client",
        "unauthorized_client",
        "invalid_grant",
        "expired_token",
        "authorization failed",
        "invalid response",
        "invalid device code",
    ] {
        assert!(matches!(oauth.get_code().await, Err(Error::OAuth(code)) if code == expected));
    }
    assert!(matches!(oauth.get_code().await, Err(Error::Http(500))));
    server.await.unwrap();
}

#[tokio::test]
async fn slow_down_adds_five_seconds_before_the_next_poll() {
    let (addr, server) = serve(
        &[r#"{"error":"slow_down"}"#, r#"{"error":"access_denied"}"#],
        "ru",
        None,
    )
    .await;
    let code = serde_json::from_value(json!({
        "device_code":"test","user_code":"TEST","verification_url":"https://example.invalid",
        "expires_in":30,"interval":1
    }))
    .unwrap();
    let start = tokio::time::Instant::now();
    assert!(matches!(
        credentials(addr).setup_oauth(code).await,
        Err(Error::OAuth("access_denied"))
    ));
    assert!(start.elapsed() >= std::time::Duration::from_secs(7));
    let requests = server.await.unwrap();
    assert!(requests.iter().all(|(path, _)| path == "/token"));
}

#[tokio::test]
async fn oauth_device_flow_and_decline() {
    let code = r#"{"device_code":"test","user_code":"TEST","verification_url":"https://example.invalid","expires_in":30,"interval":1}"#;
    let (addr, server) = serve(
        &[
            code,
            r#"{"error":"authorization_pending"}"#,
            r#"{"access_token":"access","refresh_token":"r","expires_in":3600}"#,
            code,
            r#"{"error":"access_denied"}"#,
        ],
        "ru",
        None,
    )
    .await;
    for ok in [true, false] {
        let credentials = credentials(addr);
        let code = credentials.get_code().await.unwrap();
        assert_eq!(code.user_code, "TEST");
        let result = credentials.setup_oauth(code).await;
        if ok {
            assert!(result.is_ok())
        } else {
            assert!(matches!(result, Err(Error::OAuth("access_denied"))))
        }
    }
    let calls = server.await.unwrap();
    assert_eq!(calls.len(), 5);
    assert!(!calls[0].1.as_str().unwrap().contains("secret"));
    assert!(calls[1].1.as_str().unwrap().contains("code=test"));
}

#[tokio::test]
async fn reliability_invalid_session_and_paths_stay_out_of_errors() {
    let invalid = r#"{"cookie":"private-cookie","authorization":42}"#;
    let err = Session::from_json(invalid, None).err().unwrap();
    assert!(!format!("{err} {err:?}").contains("private-cookie"));
    let (addr, assert_offline) = watch_connections();
    let yt = client(addr, "ru", Some(browser()), None);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("private-filename.jpg");
    let error = yt.set_playlist_thumbnail("PL", &path).await.unwrap_err();
    assert_offline();
    assert!(matches!(error, Error::Io(_)));
    let display = format!("{error:?} {error}");
    assert!(
        !display.contains("private-filename") && !display.contains(dir.path().to_str().unwrap())
    );
}

#[tokio::test]
async fn split_browser_cookies_survive_http2_pseudo_headers() {
    let session = setup(":authority\nmusic.youtube.com\n:method: POST\nCookie: __Secure-3PAPISID=test\n:scheme:\nhttps\ncookie\nother=value\nX-Goog-AuthUser: 0\nX-Goog-Visitor-Id: guest").unwrap();
    let (addr, check) = watch_connections();
    let headers = client(addr, "ru", Some(session), None)
        .headers()
        .await
        .unwrap();
    assert!(headers[COOKIE].is_sensitive());
    assert!(headers[COOKIE] == "__Secure-3PAPISID=test; other=value");
    check();
}

#[tokio::test]
async fn oauth_limits_the_received_body() {
    let mut data = r#"{"error":"invalid_client"}"#.to_owned();
    data.push_str(&" ".repeat(1024 * 1024 - data.len()));
    let (addr, server) = serve(&[&data, &format!("{data} ")], "ru", None).await;
    let oauth = credentials(addr);
    assert!(matches!(
        oauth.get_code().await,
        Err(Error::OAuth("invalid_client"))
    ));
    assert!(matches!(
        oauth.get_code().await,
        Err(Error::OAuth("response too large"))
    ));
    server.await.unwrap();
}

#[test]
fn header_diagnostics_never_expose_values() {
    for (raw, line) in [
        ("\nCookie:\nX-Goog-AuthUser: 0", Some(2)),
        ("Cookie\nX-Goog-AuthUser\n0", Some(1)),
        ("Cookie: private\nX-Goog-AuthUser: 0", Some(1)),
        (
            "Cookie: __Secure-3PAPISID=private\nX-Goog-AuthUser",
            Some(2),
        ),
        (
            "Cookie: __Secure-3PAPISID=private\nX-Goog-AuthUser\nbad\0value",
            Some(3),
        ),
        ("Cookie: __Secure-3PAPISID=private", None),
    ] {
        let err = Session::from_browser_headers(raw).err().unwrap();
        assert_eq!(err.line, line);
        assert!(!format!("{err} {err:?}").contains("private"));
        assert!(setup(raw).is_err());
    }
    assert!(
        Session::from_browser_headers(
            "Origin\nhttps://music.youtube.com\nCookie\n__Secure-3PAPISID=test\nX-Goog-AuthUser\n0"
        )
        .is_ok()
    );
}

#[tokio::test]
async fn device_poll_recovers_from_transient_failures() {
    let code = |expires| {
        serde_json::from_value(json!({
            "device_code":"test","user_code":"TEST","verification_url":"https://example.invalid",
            "expires_in":expires,"interval":1
        }))
        .unwrap()
    };
    let (addr, server) = serve(
        &[
            "drop",
            "500",
            r#"{"access_token":"access","refresh_token":"r","expires_in":3600}"#,
        ],
        "ru",
        None,
    )
    .await;
    let start = tokio::time::Instant::now();
    credentials(addr).setup_oauth(code(30)).await.unwrap();
    assert!(start.elapsed() >= std::time::Duration::from_secs(7));
    assert_eq!(server.await.unwrap().len(), 3);
    let (addr, server) = serve(&["drop"], "ru", None).await;
    assert!(matches!(
        credentials(addr).setup_oauth(code(2)).await,
        Err(Error::OAuth("expired_token"))
    ));
    assert_eq!(server.await.unwrap().len(), 1);
}

#[tokio::test]
async fn bearer_scheme_never_falls_back_to_browser_credentials() {
    let (addr, offline) = watch_connections();
    for scheme in ["Bearer", "bearer", "BEARER"] {
        let auth = format!("{scheme} external");
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(AUTHORIZATION, auth.parse().unwrap());
        headers.insert(COOKIE, "__Secure-3PAPISID=demo".parse().unwrap());
        headers.insert("x-goog-authuser", "0".parse().unwrap());
        headers.insert("x-goog-visitor-id", "guest".parse().unwrap());
        let data = json!({"Authorization":auth,"X-Goog-Visitor-Id":"guest"});
        for session in [
            Session::from_headers(headers).unwrap(),
            Session::from_json(&data.to_string(), None).unwrap(),
            setup(&format!("Authorization: {auth}\nCookie: __Secure-3PAPISID=demo\nX-Goog-AuthUser: 0\nX-Goog-Visitor-Id: guest")).unwrap(),
        ] {
            let yt=client(addr,"ru",Some(session),None);
            assert_eq!(yt.get_capabilities().kind,AccessKind::ExternalBearer);
            let h=yt.headers().await.unwrap();
            assert!(h[AUTHORIZATION]=="Bearer external");
            assert!(h[COOKIE]=="SOCS=CAI");
        }
    }
    assert!(
        setup("Authorization: bearer\nCookie: __Secure-3PAPISID=demo\nX-Goog-AuthUser: 0").is_err()
    );
    assert!(
        setup("Authorization: bearer invalidé\nCookie: __Secure-3PAPISID=demo\nX-Goog-AuthUser: 0")
            .is_err()
    );
    assert!(matches!(
        Session::from_json(r#"{"refresh_token":null}"#, None),
        Err(Error::Invalid("refresh_token"))
    ));
    offline();
}
