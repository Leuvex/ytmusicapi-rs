use super::*;
use std::time::Duration;

fn policy() -> ReadPolicy {
    ReadPolicy {
        max_attempts: 2,
        parallelism: 2,
        album_ttl: Duration::from_secs(30),
    }
}

#[tokio::test]
async fn simultaneous_album_reads_share_one_request_and_drop_errors() {
    let page = albums::album_page(track("A"));
    let (yt, server) = mock(&[&page, "{}", &page]).await;
    let read = || yt.get_album("MPRE1");
    let (a, b, c, d, e) = tokio::join!(read(), read(), read(), read(), read());
    for album in [a, b, c, d, e] {
        assert_eq!(album.unwrap().title.as_deref(), Some("Album"));
    }
    assert_eq!(yt.read_stats().shared, 4);
    assert!(read().await.is_err());
    read().await.unwrap();
    assert_eq!(server.await.unwrap().len(), 3);
}
#[tokio::test]
async fn cache_keys_expiry_and_manual_clear() {
    let page = albums::album_page(track("A"));
    let (yt, server) = mock(&[&page, &page, &page, &page]).await;
    let yt = yt
        .with_read_policy(ReadPolicy {
            album_ttl: Duration::from_millis(100),
            ..policy()
        })
        .unwrap();
    yt.get_album("MPRE1").await.unwrap();
    yt.get_album("MPRE1").await.unwrap();
    yt.get_album("MPRE2").await.unwrap();
    yt.clear_cache();
    yt.get_album("MPRE2").await.unwrap();
    tokio::time::sleep(Duration::from_millis(105)).await;
    yt.get_album("MPRE2").await.unwrap();
    assert_eq!(yt.read_stats().cache_hits, 1);
    assert_eq!(server.await.unwrap().len(), 4);
}
#[tokio::test]
async fn writes_are_never_replayed_and_invalidate_even_on_ambiguity() {
    let page = albums::album_page(track("A"));
    let (yt, server) = signed(&[&page, "500", &page, "429", "{}"]).await;
    let yt = yt.with_read_policy(policy()).unwrap();
    yt.get_album("MPRE1").await.unwrap();
    assert!(matches!(
        yt.delete_playlist("PLtest").await,
        Err(Error::UnknownOutcome)
    ));
    yt.get_album("MPRE1").await.unwrap();
    assert!(matches!(
        yt.delete_playlist("PLtest").await,
        Err(Error::Http(429))
    ));
    assert_eq!(yt.read_stats().requests, 2);
    yt.get_search_suggestions("q").await.unwrap();
    assert_eq!(server.await.unwrap().len(), 5);
}
#[tokio::test]
async fn retry_budget_handles_dates_seconds_and_permanent_errors() {
    let (yt, server) = mock(&["429-date", "{}", "429-long", "400", "500", "500", "429-bad"]).await;
    let yt = yt.with_read_policy(policy()).unwrap();
    let read = || yt.get_search_suggestions("q");
    read().await.unwrap();
    assert_eq!(yt.read_stats().retry_after_seconds, Some(0));
    assert!(matches!(read().await, Err(Error::Http(429))));
    assert_eq!(yt.read_stats().retry_after_seconds, Some(3600));
    assert!(matches!(read().await, Err(Error::Http(400))));
    assert!(matches!(read().await, Err(Error::Http(500))));
    assert!(matches!(read().await, Err(Error::Http(429))));
    let stats = yt.read_stats();
    assert_eq!(stats.retry_after_seconds, Some(3600));
    assert_eq!(
        (stats.requests, stats.retries, stats.rate_limits),
        (7, 2, 3)
    );
    assert_eq!(server.await.unwrap().len(), 7);
}
#[tokio::test]
async fn each_client_owns_its_cache() {
    let page = albums::album_page(track("A"));
    let (addr, server) = serve(&[&page, &page], "ru", Some("SAPISIDHASH")).await;
    for user in ["a", "b"] {
        let yt = client(addr, "ru", Some(browser()), Some(user))
            .with_read_policy(policy())
            .unwrap();
        yt.get_album("MPRE1").await.unwrap();
    }
    assert_eq!(server.await.unwrap().len(), 2);
}
#[test]
fn invalid_read_limits_are_rejected() {
    for max_attempts in [0, 6] {
        assert!(
            YTMusic::new()
                .unwrap()
                .with_read_policy(ReadPolicy {
                    max_attempts,
                    ..policy()
                })
                .is_err()
        );
    }
    assert!(
        YTMusic::new()
            .unwrap()
            .with_read_policy(ReadPolicy {
                parallelism: usize::MAX,
                ..policy()
            })
            .is_err()
    );
}

#[tokio::test]
async fn cancelled_waiter_leaves_the_album_request_running() {
    use std::{future::poll_fn, task::Poll};
    let page = albums::album_page(track("A"));
    let (yt, server) = mock(&[&page]).await;
    let mut leader = std::pin::pin!(yt.get_album("MPRE1"));
    assert!(matches!(
        poll_fn(|cx| Poll::Ready(std::future::Future::poll(leader.as_mut(), cx))).await,
        Poll::Pending
    ));
    {
        let mut waiter = std::pin::pin!(yt.get_album("MPRE1"));
        assert!(matches!(
            poll_fn(|cx| Poll::Ready(std::future::Future::poll(waiter.as_mut(), cx))).await,
            Poll::Pending
        ));
    }
    leader.await.unwrap();
    assert_eq!(yt.read_stats().shared, 1);
    assert_eq!(server.await.unwrap().len(), 1);
}

#[tokio::test]
async fn concurrent_rate_limits_do_not_multiply_attempts_or_poison_cache() {
    let page = albums::album_page(track("A"));
    let (yt, server) = mock(&["429-long", &page]).await;
    let yt = yt.with_read_policy(policy()).unwrap();
    let read = || yt.get_album("MPRE1");
    let (a, b, c) = tokio::join!(read(), read(), read());
    for r in [a, b, c] {
        assert!(matches!(r, Err(Error::Http(429))))
    }
    assert_eq!(yt.read_stats().requests, 1);
    read().await.unwrap();
    assert_eq!(server.await.unwrap().len(), 2);
}

#[tokio::test]
async fn concurrent_album_timeouts_are_shared() {
    let expired = Error::Io(std::io::ErrorKind::TimedOut.into());
    assert!(expired.hint().contains("timeout") && !expired.hint().contains("path"));
    assert!(
        Error::Io(std::io::ErrorKind::NotFound.into())
            .hint()
            .contains("path")
    );
    let valid = albums::album_page(track("A"));
    let (addr, server) = serve(&["stall", "{}", &valid], "ru", None).await;
    let yt = YTMusic::builder()
        .language("ru")
        .region("RU")
        .http(http(addr))
        .timeout(Duration::from_millis(500))
        .build()
        .unwrap();
    let read = || yt.get_album("MPRE1");
    let (a, b, c, d, e) = tokio::join!(read(), read(), read(), read(), read());
    for result in [a, b, c, d, e] {
        let err = result.unwrap_err();
        assert!(err.hint().contains("timeout"));
        assert!(match err {
            Error::Io(e) => e.kind() == std::io::ErrorKind::TimedOut,
            Error::Network(e) => e.is_timeout(),
            _ => false,
        });
    }
    assert_eq!(yt.read_stats().requests, 1);
    let (a, b) = tokio::join!(read(), read());
    assert!(matches!(a, Err(Error::Format(_))) && matches!(b, Err(Error::Format(_))));
    assert_eq!(yt.read_stats().requests, 2);
    read().await.unwrap();
    assert_eq!(server.await.unwrap().len(), 3);
}

#[tokio::test]
async fn cancelled_album_leader_releases_waiters() {
    let valid = albums::album_page(track("A"));
    let (yt, server) = mock(&["stall", &valid]).await;
    let first = tokio::time::timeout(Duration::from_millis(350), yt.get_album("MPRE1"));
    let (leader, waiter) = tokio::join!(biased; first, yt.get_album("MPRE1"));
    assert!(leader.is_err());
    waiter.unwrap();
    assert_eq!(yt.read_stats().shared, 1);
    assert_eq!(server.await.unwrap().len(), 2);
}

#[tokio::test]
async fn in_flight_album_loads_are_shared_beyond_the_cache_limit() {
    use std::{
        future::{Future, poll_fn},
        task::Poll,
    };
    for (n, duplicate) in [(16, 15), (17, 0), (17, 16)] {
        let reply = albums::album_page(track("Song"));
        let (yt, server) = mock(&vec![reply.as_str(); n]).await;
        let ids = (0..n)
            .chain([duplicate])
            .map(|i| format!("MPRE{i}"))
            .collect::<Vec<_>>();
        let mut tasks = ids
            .iter()
            .map(|id| Box::pin(yt.get_album(id)))
            .collect::<Vec<_>>();
        for task in &mut tasks {
            assert!(
                poll_fn(|cx| Poll::Ready(task.as_mut().poll(cx)))
                    .await
                    .is_pending()
            );
        }
        assert_eq!(yt.read_stats().shared, 1);
        for (task, id) in tasks.into_iter().zip(&ids) {
            assert_eq!(task.await.unwrap().browse_id.as_ref(), Some(id));
        }
        assert_eq!(yt.read_stats().requests, n as u64);
        let calls = server.await.unwrap();
        assert_eq!(calls.len(), n);
        assert_eq!(
            calls
                .iter()
                .filter(|(_, b)| b["browseId"] == ids[n])
                .count(),
            1
        );
    }
}

#[tokio::test]
async fn only_completed_albums_count_against_the_cache_limit() {
    let page = albums::album_page(track("Song"));
    let (yt, server) = mock(&[page.as_str(); 18]).await;
    let yt = yt.with_read_policy(policy()).unwrap();
    for i in 0..17 {
        yt.get_album(&format!("MPRE{i}")).await.unwrap();
    }
    for i in 1..17 {
        yt.get_album(&format!("MPRE{i}")).await.unwrap();
    }
    assert_eq!(yt.read_stats().cache_hits, 16);
    yt.get_album("MPRE0").await.unwrap();
    assert_eq!(server.await.unwrap().len(), 18);
}

#[cfg(feature = "diagnostics")]
#[tokio::test]
async fn diagnostics_observe_only_scoped_http_metadata_and_count_real_retries() {
    use ytmusicapi::{HTTP_EVENTS, HttpEvent};
    thread_local! {static EVENTS: std::cell::RefCell<Vec<HttpEvent>> =const {std::cell::RefCell::new(vec![])};}
    let body = r#"{"contents":[],"private_name":"secret-value"}"#;
    let (yt, server) = mock(&["429-date", body, "{}"]).await;
    let yt = yt.with_read_policy(policy()).unwrap();
    HTTP_EVENTS
        .scope(
            |event| EVENTS.with_borrow_mut(|events| events.push(event)),
            yt.get_search_suggestions("private-query"),
        )
        .await
        .unwrap();
    yt.get_search_suggestions("outside").await.unwrap();
    let calls = server.await.unwrap();
    let events = EVENTS.take();
    let debug = format!("{events:?}");
    assert!(!debug.contains("private") && !debug.contains("secret") && !debug.contains('?'));
    let requests: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            HttpEvent::Request {
                id,
                method: "POST",
                bytes,
                retry,
                ..
            } => Some((*id, *bytes, *retry)),
            _ => None,
        })
        .collect();
    assert_eq!(requests.len(), 2);
    let (id, size, retry) = requests[1];
    assert!(retry && !requests[0].2 && id != requests[0].0);
    assert_eq!(size, serde_json::to_vec(&calls[1].1).unwrap().len() as u64);
    assert!(
        events
            .iter()
            .any(|e| matches!(e,HttpEvent::Status{id:n,status:200} if *n==id))
    );
    let received: u64 = events
        .iter()
        .filter_map(|e| match e {
            HttpEvent::Received { id: n, bytes } if *n == id => Some(bytes),
            _ => None,
        })
        .sum();
    assert_eq!(received, body.len() as u64);
    assert!(
        events.iter().any(
            |e| matches!(e,HttpEvent::Json{id:n,fields} if *n==id && fields==&[("contents",0)])
        )
    );
}
