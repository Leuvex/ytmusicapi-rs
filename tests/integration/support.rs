//! Loopback HTTPS server for client integration tests.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// Test clients trust an ephemeral certificate and resolve every host locally.
// Record requests in order so tests can check headers, bodies, and retries.

use reqwest::{Certificate, Client, ClientBuilder, dns};
use serde_json::{Value, json};
use std::{net::SocketAddr, sync::LazyLock, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    task::JoinHandle,
    time::timeout,
};
use tokio_rustls::{TlsAcceptor, rustls, server::TlsStream};
use ytmusicapi::{ClientOptions, Session, YTMusic, setup};

pub const FIRST: &str = include_str!("../fixtures/home/first.json");
pub const NEXT: &str = include_str!("../fixtures/home/next.json");
const SITE: &str =
    r#"<script>ytcfg.set({"VISITOR_DATA":"guest","jsUrl":"/s/player/test/base.js"});</script>"#;
type Requests = JoinHandle<Vec<(String, Value)>>;

static TLS: LazyLock<(TlsAcceptor, rustls::pki_types::CertificateDer<'static>)> =
    LazyLock::new(|| {
        let names = [
            "music.youtube.com",
            "www.youtube.com",
            "s.youtube.com",
            "upload.youtube.com",
            "oauth2.googleapis.com",
            "www.googleapis.com",
        ];
        let key = rcgen::generate_simple_self_signed(names.map(String::from)).unwrap();
        let cert = key.cert.der().clone();
        let config = rustls::ServerConfig::builder_with_provider(
            rustls::crypto::aws_lc_rs::default_provider().into(),
        )
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![cert.clone()],
            key.signing_key.serialize_der().try_into().unwrap(),
        )
        .unwrap();
        (TlsAcceptor::from(std::sync::Arc::new(config)), cert)
    });

struct Local(SocketAddr);

impl dns::Resolve for Local {
    fn resolve(&self, _: dns::Name) -> dns::Resolving {
        let addr = self.0;
        Box::pin(async move { Ok(Box::new(std::iter::once(addr)) as dns::Addrs) })
    }
}

pub fn http(addr: SocketAddr) -> ClientBuilder {
    Client::builder()
        .no_proxy()
        .dns_resolver(std::sync::Arc::new(Local(addr)))
        .tls_certs_only([Certificate::from_der(&TLS.1).unwrap()])
}

pub fn client(
    addr: SocketAddr,
    language: &str,
    session: Option<Session>,
    user: Option<&str>,
) -> YTMusic {
    YTMusic::with_options(ClientOptions {
        language,
        region: Some("RU"),
        session,
        user,
        http: Some(http(addr)),
        timeout: Duration::from_secs(8),
        ..Default::default()
    })
    .unwrap()
}

pub fn sections(rows: Value) -> Value {
    json!({"contents":{"singleColumnBrowseResultsRenderer":{"tabs":[{"tabRenderer":{"content":{
        "sectionListRenderer":{"contents":rows}
    }}}]}}})
}

pub fn track(name: &str) -> Value {
    json!({"musicResponsiveListItemRenderer":{"flexColumns":[
        {"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":name,"navigationEndpoint":{"watchEndpoint":{"videoId":"v"}}}]}}}
    ]}})
}

pub fn browser() -> Session {
    setup("Cookie: __Secure-3PAPISID=example\nX-Goog-AuthUser: 0").unwrap()
}

pub fn watch_connections() -> (SocketAddr, impl FnOnce()) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    (listener.local_addr().unwrap(), move || {
        assert!(
            matches!(listener.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock),
            "unexpected connection to the test server"
        );
    })
}

pub async fn mock(responses: &[&str]) -> (YTMusic, Requests) {
    let (addr, server) = serve(responses, "ru", None).await;
    (client(addr, "ru", None, None), server)
}

pub async fn signed(responses: &[&str]) -> (YTMusic, Requests) {
    let (addr, server) = serve(responses, "ru", Some("SAPISIDHASH")).await;
    (client(addr, "ru", Some(browser()), None), server)
}

async fn accept(listener: &TcpListener) -> BufReader<TlsStream<TcpStream>> {
    let (socket, _) = timeout(Duration::from_secs(10), listener.accept())
        .await
        .unwrap()
        .unwrap();
    #[cfg(target_os = "linux")]
    let socket = {
        let mut first = [0];
        socket.peek(&mut first).await.unwrap();
        if first[0] == b'C' {
            let mut request = BufReader::new(socket);
            let mut line = String::new();
            request.read_line(&mut line).await.unwrap();
            assert!(matches!(
                line.trim(),
                "CONNECT www.youtube.com:443 HTTP/1.1"
                    | "CONNECT oauth2.googleapis.com:443 HTTP/1.1"
            ));
            while line != "\r\n" {
                line.clear();
                assert_ne!(request.read_line(&mut line).await.unwrap(), 0);
            }
            let mut socket = request.into_inner();
            socket
                .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await
                .unwrap();
            socket
        } else {
            socket
        }
    };
    BufReader::new(TLS.0.accept(socket).await.unwrap())
}

pub async fn serve(
    responses: &[&str],
    language: &'static str,
    expected_auth: Option<&'static str>,
) -> (SocketAddr, Requests) {
    assert!(
        !responses.is_empty(),
        "use watch_connections for offline checks"
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let responses: Vec<_> = responses.iter().map(ToString::to_string).collect();
    let server = tokio::spawn(async move {
        let mut calls = Vec::new();
        while calls.len() < responses.len() {
            let mut socket = accept(&listener).await;
            let mut line = String::new();
            socket.read_line(&mut line).await.unwrap();
            let path = line.split_whitespace().nth(1).unwrap().to_owned();
            let mut content_length = None;
            let mut data_api = false;
            let mut cookie = false;
            let mut visitor = false;
            let mut web_host = false;
            let mut web_origin = false;
            let mut scheme = None;
            let mut guest_cookie = false;
            let mut upload = String::new();
            let (mut declared, mut offset, mut resumable) = (None, None, false);
            loop {
                line.clear();
                assert_ne!(socket.read_line(&mut line).await.unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
                let (key, val) = line.split_once(':').unwrap();
                if key.eq_ignore_ascii_case("host") {
                    data_api = val.trim() == "www.googleapis.com";
                    web_host = val.trim() == "www.youtube.com";
                }
                if key.eq_ignore_ascii_case("origin") {
                    web_origin = val.trim() == "https://www.youtube.com";
                }
                if key.eq_ignore_ascii_case("authorization") {
                    assert!(scheme.is_none());
                    let (name, value) = val.trim().split_once(' ').unwrap();
                    assert!(!value.is_empty());
                    scheme = Some(name.to_owned());
                }
                if key.eq_ignore_ascii_case("cookie") {
                    cookie = true;
                    guest_cookie = val.trim() == "SOCS=CAI";
                }
                if key.eq_ignore_ascii_case("x-goog-upload-command") {
                    upload = val.trim().to_owned();
                }
                if key.eq_ignore_ascii_case("x-goog-upload-header-content-length") {
                    declared = val.trim().parse::<usize>().ok();
                }
                if key.eq_ignore_ascii_case("x-goog-upload-offset") {
                    offset = val.trim().parse::<usize>().ok();
                }
                if key.eq_ignore_ascii_case("x-goog-upload-protocol") {
                    resumable = val.trim() == "resumable";
                }
                if key.eq_ignore_ascii_case("content-length") {
                    content_length = Some(val.trim().parse().unwrap());
                }
                if key.eq_ignore_ascii_case("x-goog-visitor-id") {
                    visitor = val.trim() == "guest";
                }
            }
            let response = if path == "/" {
                assert!(scheme.is_none() && guest_cookie);
                SITE
            } else {
                let response = &responses[calls.len()];
                let len = content_length.unwrap_or(0);
                let mut buf = vec![0; len];
                socket.read_exact(&mut buf).await.unwrap();
                if path.starts_with("/youtube/v3/") {
                    assert!(data_api && !cookie && !visitor && !web_origin);
                }
                let body = if path.starts_with("/youtubei/") {
                    assert!(visitor);
                    let data: Value = serde_json::from_slice(&buf).unwrap();
                    let web = path.starts_with("/youtubei/v1/account/accounts_list?")
                        || data["browseId"] == "FErecap_landing";
                    assert_eq!(web_host, web);
                    assert_eq!(web_origin, web);
                    let context = &data["context"]["client"];
                    assert_eq!(context["clientName"] == "WEB", web);
                    assert!(matches!(
                        context["clientName"].as_str(),
                        Some("WEB_REMIX" | "ANDROID_MUSIC" | "WEB" | "TVHTML5")
                    ));
                    let date = time::OffsetDateTime::now_utc()
                        .date()
                        .to_string()
                        .replace('-', "");
                    match context["clientName"].as_str() {
                        Some("TVHTML5") => assert_eq!(context["clientVersion"], "7.20250923.13.00"),
                        Some("WEB") => {
                            assert_eq!(context["clientVersion"], format!("2.{date}.00.00"))
                        }
                        Some("WEB_REMIX") => {
                            assert_eq!(context["clientVersion"], format!("1.{date}.01.00"))
                        }
                        _ => assert_eq!(context["clientVersion"], "7.21.50"),
                    }
                    assert_eq!(context["hl"], language);
                    assert_eq!(context["gl"], "RU");
                    data
                } else if path.starts_with("/playlist_image_upload/") {
                    assert!(visitor && !web_host && !web_origin);
                    if path.contains('?') {
                        assert_eq!(upload, "upload, finalize");
                        assert_eq!(offset, Some(0));
                        assert!(buf.starts_with(b"\x89PNG") || buf.starts_with(b"\xff\xd8\xff"));
                        len.into()
                    } else {
                        assert_eq!(upload, "start");
                        assert_eq!(content_length, Some(0));
                        assert!(resumable);
                        declared.unwrap().into()
                    }
                } else if path == "/finish" {
                    assert_eq!(upload, "upload, finalize");
                    assert!(buf.iter().all(|b| *b == 42));
                    len.into()
                } else {
                    if path.starts_with("/upload/") {
                        assert_eq!(upload, "start");
                    }
                    String::from_utf8(buf).unwrap().into()
                };
                if body["context"]["client"]["clientName"] == "ANDROID_MUSIC" {
                    assert!(scheme.is_none() && guest_cookie);
                } else {
                    assert_eq!(scheme.as_deref(), expected_auth);
                }
                calls.push((path, body));
                response.as_str()
            };
            if response == "drop" {
                continue;
            }
            let status = match response {
                "429" | "429-date" | "429-long" | "429-bad" => "429 Too Many Requests",
                "400" => "400 Bad Request",
                "401" => "401 Unauthorized",
                "403" => "403 Forbidden",
                "409" => "409 Conflict",
                "500" => "500 Internal Server Error",
                "204" => "204 No Content",
                _ => "200 OK",
            };
            let extra = match response {
                "429-date" => "Retry-After: Wed, 21 Oct 2015 07:28:00 GMT\r\n",
                "429-long" => "Retry-After: 3600\r\n",
                "429-bad" => "Retry-After: invalid\r\n",
                "image-slot" => "X-Goog-Upload-Id: a+/=\r\n",
                "image-alt" => "X-Guploader-Uploadid: alt\r\n",
                "image-url" => {
                    "X-Goog-Upload-URL: https://music.youtube.com/playlist_image_upload/playlist_custom_thumbnail?upload_id=url%2Bid&ignored=yes\r\n"
                }
                "image-wrong-path" => {
                    "X-Goog-Upload-URL: https://music.youtube.com/other?upload_id=x\r\n"
                }
                "start" => "X-Goog-Upload-URL: https://upload.youtube.com/finish\r\n",
                "foreign" => "X-Goog-Upload-URL: https://example.invalid/finish\r\n",
                _ => "",
            };
            let response = if response == "204" { "" } else { response };
            let msg = format!(
                "HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{response}",
                response.len()
            );
            socket.write_all(msg.as_bytes()).await.unwrap();
            socket.shutdown().await.unwrap();
        }
        calls
    });
    (addr, server)
}

#[tokio::test]
async fn cancelling_home_drops_the_pending_continuation() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let yt = client(listener.local_addr().unwrap(), "ru", None, None);
    let check = async {
        let task = tokio::spawn(async move { yt.get_home(20).await });
        for body in [SITE, FIRST] {
            let mut socket = accept(&listener).await;
            let mut buf = [0; 4096];
            assert!(socket.read(&mut buf).await.unwrap() > 0);
            let msg = format!(
                "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(msg.as_bytes()).await.unwrap();
            socket.shutdown().await.unwrap();
        }
        let mut socket = accept(&listener).await;
        let mut path = String::new();
        socket.read_line(&mut path).await.unwrap();
        assert!(path.contains("continuation="));
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        let mut buf = Vec::new();
        if let Err(e) = socket.read_to_end(&mut buf).await {
            assert!(matches!(
                e.kind(),
                std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::ConnectionReset
            ));
        }
    };
    timeout(Duration::from_secs(5), check).await.unwrap();
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn cli_oauth_saves_only_the_session_after_device_approval() {
    use base64::prelude::*;
    use std::{fs, os::unix::fs::PermissionsExt, process::Command};

    let code = r#"{"device_code":"device","user_code":"TEST","verification_url":"https://example.invalid","expires_in":20,"interval":1}"#;
    let approved = r#"{"access_token":"access","refresh_token":"refresh","expires_in":3600}"#;
    let (addr, server) = serve(&[code, approved], "en", None).await;
    let dir = tempfile::tempdir().unwrap();
    let cert = dir.path().join("local.pem");
    let der = BASE64_STANDARD.encode(&TLS.1);
    fs::write(
        &cert,
        format!("-----BEGIN CERTIFICATE-----\n{der}\n-----END CERTIFICATE-----\n"),
    )
    .unwrap();

    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ytmusicapi"));
    cmd.current_dir(dir.path())
        .arg("oauth")
        .env_clear()
        .env("SSL_CERT_FILE", cert)
        .env("HTTPS_PROXY", format!("http://{addr}"))
        .env("YTM_CLIENT_ID", "example")
        .env("YTM_CLIENT_SECRET", "test-secret");
    if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
        cmd.env("LLVM_PROFILE_FILE", profile);
    }
    let output = tokio::task::spawn_blocking(move || cmd.output().unwrap())
        .await
        .unwrap();
    assert!(output.status.success());
    assert!(output.stdout.is_empty());
    assert_eq!(
        String::from_utf8(output.stderr).unwrap().trim(),
        "Open https://example.invalid and enter TEST"
    );
    let path = dir.path().join("oauth.json");
    let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["refresh_token"], "refresh");
    assert!(saved.get("client_secret").is_none());
    assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    let calls = server.await.unwrap();
    assert_eq!(calls[0].0, "/o/oauth2/device/code");
    assert_eq!(calls[1].0, "/token");
}

#[tokio::test]
async fn missing_site_settings_are_retried_and_decoys_are_ignored() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let yt = client(listener.local_addr().unwrap(), "ru", None, None);
    let server = tokio::spawn(async move {
        for body in [
            r#"{"VISITOR_DATA":""}"#,
            &format!(r#"["VISITOR_DATA","jsUrl"]{SITE}"#),
        ] {
            let mut socket = accept(&listener).await;
            let mut buf = [0; 4096];
            assert!(socket.read(&mut buf).await.unwrap() > 0);
            let msg = format!(
                "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(msg.as_bytes()).await.unwrap();
            socket.shutdown().await.unwrap();
        }
    });
    assert!(matches!(
        yt.base_headers().await,
        Err(ytmusicapi::Error::Format("site.visitor"))
    ));
    assert!(yt.base_headers().await.unwrap()["x-goog-visitor-id"] == "guest");
    assert!(
        yt.get_basejs_url()
            .await
            .unwrap()
            .ends_with("/test/base.js")
    );
    server.await.unwrap();
}

#[tokio::test]
async fn oversized_chunked_api_response_stops_without_retrying_the_write() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let session = Session::from_json(
        r#"{"authorization":"Bearer test","x-goog-visitor-id":"guest"}"#,
        None,
    )
    .unwrap();
    let yt = client(listener.local_addr().unwrap(), "ru", Some(session), None);
    let server = tokio::spawn(async move {
        for _ in 0..2 {
            let mut socket = accept(&listener).await;
            let mut buf = [0; 4096];
            assert!(socket.read(&mut buf).await.unwrap() > 0);
            socket
                .write_all(
                    b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
                )
                .await
                .unwrap();
            let block = vec![b' '; 1024 * 1024];
            for _ in 0..32 {
                socket.write_all(b"100000\r\n").await.unwrap();
                socket.write_all(&block).await.unwrap();
                socket.write_all(b"\r\n").await.unwrap();
            }
            socket.write_all(b"2\r\n{}\r\n0\r\n\r\n").await.unwrap();
            // Flush the final TLS record containing the bytes over the limit before closing.
            socket.shutdown().await.unwrap();
        }
    });
    let error = yt.search("test", Default::default()).await.unwrap_err();
    assert!(
        matches!(error, ytmusicapi::Error::Format("response too large")),
        "{error:?}"
    );
    assert!(matches!(
        yt.edit_song_library_status(&["test"]).await,
        Err(ytmusicapi::Error::UnknownOutcome)
    ));
    server.await.unwrap();
}

#[tokio::test]
async fn cancelling_all_album_readers_releases_the_only_permit() {
    use std::sync::Arc;
    use ytmusicapi::ReadPolicy;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let yt = Arc::new(
        client(listener.local_addr().unwrap(), "ru", None, None)
            .with_read_policy(ReadPolicy {
                parallelism: 1,
                ..Default::default()
            })
            .unwrap(),
    );
    let check = async {
        let clone = yt.clone();
        let task = tokio::spawn(async move {
            tokio::join!(
                clone.get_album("MPRE1"),
                clone.get_album("MPRE1"),
                clone.get_album("MPRE2")
            )
        });
        let mut site = accept(&listener).await;
        let mut buf = [0; 4096];
        assert!(site.read(&mut buf).await.unwrap() > 0);
        site.write_all(
            format!(
                "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{SITE}",
                SITE.len()
            )
            .as_bytes(),
        )
        .await
        .unwrap();
        let mut active = accept(&listener).await;
        assert!(active.read(&mut buf).await.unwrap() > 0);
        assert_eq!(yt.read_stats().requests, 1);
        assert_eq!(yt.read_stats().shared, 1);
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        drop(active);
        let clone = yt.clone();
        let task = tokio::spawn(async move { clone.get_album("MPRE1").await });
        let mut next = accept(&listener).await;
        assert!(next.read(&mut buf).await.unwrap() > 0);
        next.write_all(
            b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        )
        .await
        .unwrap();
        assert!(matches!(
            task.await.unwrap(),
            Err(ytmusicapi::Error::Http(400))
        ));
        assert_eq!(yt.read_stats().requests, 2);
        assert_eq!(yt.read_stats().shared, 1);
    };
    timeout(Duration::from_secs(5), check).await.unwrap();
}
