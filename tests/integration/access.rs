use super::*;

fn device(addr: std::net::SocketAddr, user: Option<&str>) -> YTMusic {
    let cred = OAuthCredentials::with_http("test", "test", http(addr)).unwrap();
    let s = Session::from_json(
        r#"{"access_token":"temporary","expires_at":4102444800,"refresh_token":"test"}"#,
        Some(cred),
    )
    .unwrap();
    client(addr, "ru", Some(s), user)
}
fn tv_grid() -> Value {
    let tile = json!({"tileRenderer":{"onSelectCommand":{"browseEndpoint":{"browseId":"VLPLone"}},"metadata":{"tileMetadataRenderer":{"title":{"simpleText":"Mix"}}}}});
    let items = json!([tile,{"tileRenderer":{"onSelectCommand":{"browseEndpoint":{"browseId":"UCartist"}}}},{"continuationItemRenderer":{"continuationEndpoint":{"continuationCommand":{"token":"next"}}}}]);
    let tab = json!({"tabRenderer":{"selected":true,"content":{"tvSurfaceContentRenderer":{"content":{"gridRenderer":{"items":items}}}}}});
    let section =
        json!({"tvSecondaryNavSectionRenderer":{"tabs":[{"tabRenderer":{"selected":false}},tab]}});
    json!({"contents":{"tvBrowseRenderer":{"content":{"tvSecondaryNavRenderer":{"sections":[section]}}}}})
}
#[tokio::test]
async fn tv_scope_is_separate_from_web_and_data() {
    let first = tv_grid().to_string();
    let last = json!({"continuationContents":{"gridContinuation":{"items":[]}}}).to_string();
    let (addr, server) = serve(&[&first, &last, "400"], "ru", Some("Bearer")).await;
    let yt = device(addr, None);
    assert!(yt.get_capabilities().tv_playlists);
    let items = yt.get_tv_playlists(None).await.unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].playlist_id.as_deref(), Some("PLone"));
    assert_eq!(items[0].title.as_deref(), Some("Mix"));
    assert!(matches!(yt.get_account_info().await, Err(Error::Http(400))));
    let calls = server.await.unwrap();
    assert_eq!(calls[1].1["continuation"], "next");
    assert_eq!(calls[2].1["context"]["client"]["clientName"], "WEB_REMIX");
}
#[tokio::test]
async fn data_api_has_its_own_scope_and_page_tokens() {
    let channel = r#"{"pageInfo":{"totalResults":0}}"#;
    let first = r#"{"items":[{"id":"PLone","snippet":{"title":"Title"},"contentDetails":{"itemCount":2},"status":{"privacyStatus":"private"}}],"nextPageToken":"s&b"}"#;
    let (addr, server) = serve(&[channel, first, r#"{"items":[]}"#], "ru", Some("Bearer")).await;
    let yt = device(addr, None);
    assert_eq!(yt.check_session().await.unwrap(), AccessKind::OAuth);
    let v = yt.get_youtube_playlists(None).await.unwrap();
    assert_eq!(v[0].track_count, Some(2));
    assert_eq!(v[0].privacy.as_deref(), Some("PRIVATE"));
    let calls = server.await.unwrap();
    assert!(calls[2].0.contains("pageToken=s%26b"));
}
#[tokio::test]
async fn scoped_or_browser_sessions_cannot_silently_target_a_different_account() {
    let (addr, done) = watch_connections();
    let guest = client(addr, "ru", None, None);
    assert!(matches!(
        guest.check_session().await,
        Err(Error::AuthenticationRequired)
    ));
    let browser = client(addr, "ru", Some(browser()), None);
    assert_eq!(browser.get_capabilities().kind, AccessKind::Browser);
    for yt in [guest, browser, device(addr, Some("profile"))] {
        assert!(yt.get_tv_playlists(None).await.is_err());
        assert!(yt.get_youtube_playlists(None).await.is_err());
    }
    done()
}
#[tokio::test]
async fn data_probe_rejects_malformed_content_and_repeated_tokens() {
    let dup = r#"{"items":[],"nextPageToken":"again"}"#;
    let (addr, server) = serve(&["{}", "{}", dup, dup], "ru", Some("Bearer")).await;
    let yt = device(addr, None);
    assert!(matches!(yt.check_session().await, Err(Error::Format(_))));
    assert!(matches!(
        yt.get_tv_playlists(None).await,
        Err(Error::Format(_))
    ));
    assert!(matches!(
        yt.get_youtube_playlists(None).await,
        Err(Error::PaginationLoop)
    ));
    server.await.unwrap();
}

#[tokio::test]
async fn tv_rejects_unrecognized_and_bad_playlist_tiles() {
    let mut bad = tv_grid();
    let grid=bad.pointer_mut("/contents/tvBrowseRenderer/content/tvSecondaryNavRenderer/sections/0/tvSecondaryNavSectionRenderer/tabs/1/tabRenderer/content/tvSurfaceContentRenderer/content/gridRenderer").unwrap();
    grid["items"] = json!([{"newTile":{}}]);
    let unknown = bad.to_string();
    let mut invalid = tv_grid();
    *invalid.pointer_mut("/contents/tvBrowseRenderer/content/tvSecondaryNavRenderer/sections/0/tvSecondaryNavSectionRenderer/tabs/1/tabRenderer/content/tvSurfaceContentRenderer/content/gridRenderer/items/0/tileRenderer/onSelectCommand/browseEndpoint/browseId").unwrap()=json!("VL!");
    let (addr, server) = serve(&[&unknown, &invalid.to_string()], "ru", Some("Bearer")).await;
    let yt = device(addr, None);
    for _ in 0..2 {
        assert!(matches!(
            yt.get_tv_playlists(Some(0)).await,
            Err(Error::Format(_))
        ))
    }
    server.await.unwrap();
}

#[tokio::test]
async fn tv_checks_grid_and_inline_continuations_on_every_page() {
    let mut data = tv_grid();
    let key = "/contents/tvBrowseRenderer/content/tvSecondaryNavRenderer/sections/0/tvSecondaryNavSectionRenderer/tabs/1/tabRenderer/content/tvSurfaceContentRenderer/content/gridRenderer";
    let grid = data.pointer_mut(key).unwrap();
    grid["items"].as_array_mut().unwrap().truncate(1);
    let last = json!({"continuationContents":{"gridContinuation":grid}}).to_string();
    let mut pages = Vec::new();
    for bad in [json!({}), json!({"continuation":" "})] {
        data.pointer_mut(key).unwrap()["continuations"] = json!([{"nextContinuationData":bad}]);
        pages.push(data.to_string());
    }
    let mut inline = tv_grid();
    inline.pointer_mut(key).unwrap()["items"][2] = more_rows("");
    pages.push(inline.to_string());
    let grid = data.pointer_mut(key).unwrap();
    let broken = json!({"continuationContents":{"gridContinuation":grid}}).to_string();
    grid["continuations"] = json!([{"nextContinuationData":{"continuation":"next"}}]);
    let valid = data.to_string();
    let (addr, server) = serve(
        &[
            &pages[0], &pages[1], &pages[2], &valid, &broken, &valid, &last,
        ],
        "ru",
        Some("Bearer"),
    )
    .await;
    let yt = device(addr, None);
    for _ in 0..4 {
        assert!(matches!(
            yt.get_tv_playlists(None).await,
            Err(Error::Format("pagination.continuation"))
        ));
    }
    assert_eq!(yt.get_tv_playlists(None).await.unwrap().len(), 2);
    let calls = server.await.unwrap();
    for i in [4, 6] {
        assert_eq!(calls[i].1["continuation"], "next");
    }
}
