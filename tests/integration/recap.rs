//! Public Recap calls against the local HTTPS server.
// SPDX-License-Identifier: MIT

use super::*;

fn card(id: &str, title: &str) -> Value {
    json!({"lockupViewModel": {
        "contentType":"LOCKUP_CONTENT_TYPE_ALBUM", "contentId":id,
        "metadata":{"lockupMetadataViewModel":{"title":{"content":title}}},
        "itemPlayback":{"inlinePlayerData":{"onSelect":{"innertubeCommand":{
            "watchEndpoint":{"playlistId":id}
        }}}}
    }})
}

fn page(rows: Value) -> String {
    json!({"contents":{"twoColumnBrowseResultsRenderer":{"tabs":[{"tabRenderer":{
        "content":{"sectionListRenderer":{"contents":[{"itemSectionRenderer":{"contents":rows}}]}}
    }}]}}})
    .to_string()
}

#[tokio::test]
async fn recap_keeps_music_lists_even_when_the_summary_is_unavailable() {
    let mut other = card("OTHER", "Recap");
    other["lockupViewModel"]["contentType"] = "LOCKUP_CONTENT_TYPE_PLAYLIST".into();
    let data = page(json!([
        {"linearLayoutViewModel":{"items":[{"basicContentViewModel":{"paragraphs":[
            {"text":{"content":"Recap недоступен"}}
        ]}}]}},
        {"horizontalShelfViewModel":{"items":[
            card("YEAR-1","Итоги года"), {"lockupViewModel":{"contentType":"LOCKUP_CONTENT_TYPE_VIDEO"}},
            card("SEASON_2","Sommer 2026")
        ]}},
        {"gridShelfViewModel":{"contents":[card("other","Recap")]}},
        {"horizontalShelfViewModel":{"items":[other,{"buttonViewModel":{}}]}}
    ]));
    let (addr, server) = serve(&[&data], "ru", Some("SAPISIDHASH")).await;
    let yt = client(addr, "ru", Some(browser()), Some("brand1"));
    let lists: Vec<RecapPlaylist> = yt.get_recap().await.unwrap();
    assert_eq!(lists.len(), 2);
    assert_eq!(lists[0].title, "Итоги года");
    assert_eq!(lists[0].playlist_id, "YEAR-1");
    assert_eq!(lists[1].title, "Sommer 2026");
    assert_eq!(
        lists[1].url,
        "https://music.youtube.com/playlist?list=SEASON_2"
    );
    let calls = server.await.unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "/youtubei/v1/browse?alt=json");
    assert_eq!(calls[0].1["browseId"], "FErecap_landing");
    assert_eq!(calls[0].1["context"]["user"]["onBehalfOfUser"], "brand1");
}

#[tokio::test]
async fn recap_rejects_invalid_music_cards_without_returning_a_partial_list() {
    let mut mismatch = card("list", "Title");
    mismatch["lockupViewModel"]["contentId"] = "different".into();
    let mut missing = card("list", "Title");
    missing["lockupViewModel"]["itemPlayback"] = Value::Null;
    for invalid in [
        mismatch,
        missing,
        card("bad&v=x", "Invalid"),
        card("list", " "),
    ] {
        let data =
            page(json!([{"horizontalShelfViewModel":{"items":[card("first","Year"), invalid]}}]));
        let (yt, server) = signed(&[&data]).await;
        assert!(matches!(yt.get_recap().await, Err(Error::Format(_))));
        assert_eq!(server.await.unwrap().len(), 1);
    }
}

#[tokio::test]
async fn recap_distinguishes_empty_results_from_invalid_data_and_expired_sessions() {
    let (addr, assert_offline) = watch_connections();
    let guest = client(addr, "ru", None, None);
    assert!(matches!(
        guest.get_recap().await,
        Err(Error::AuthenticationRequired)
    ));
    assert_offline();
    let empty = page(json!([{"horizontalShelfViewModel":{"items":[]}}]));
    let message = page(json!([{"messageRenderer":{"text":{"simpleText":"Update the app"}}}]));
    let malformed = page(json!([{"horizontalShelfViewModel":{"items":false}}]));
    let expired = r#"{"responseContext":{"mainAppWebResponseContext":{"loggedOut":true}}}"#;
    let responses: [&str; 7] = [&empty, &message, &malformed, "{}", expired, "401", "403"];
    let (addr, server) = serve(&responses, "en", Some("Bearer")).await;
    let session = Session::from_json(r#"{"Authorization":"Bearer example"}"#, None).unwrap();
    let yt = client(addr, "en", Some(session), None);
    for _ in 0..2 {
        assert!(yt.get_recap().await.unwrap().is_empty());
    }
    for _ in 0..2 {
        assert!(matches!(yt.get_recap().await, Err(Error::Format(_))));
    }
    for _ in 0..2 {
        assert!(matches!(yt.get_recap().await, Err(Error::SessionExpired)));
    }
    assert!(matches!(yt.get_recap().await, Err(Error::Http(403))));
    assert_eq!(server.await.unwrap().len(), responses.len());
}

#[tokio::test]
async fn recap_details_keep_localized_notices_and_direct_music_shelves_in_one_read() {
    let data = sections(json!([
        {"extraSectionRenderer":{}},
        {"messageRenderer":{"text":{"runs":[{"text":"One "},{"text":"notice"}]}}},
        {"itemSectionRenderer":{"contents":[
            {"linearLayoutViewModel":{"items":[{"basicContentViewModel":{"paragraphs":[
                {"text":{"content":"Zwei"}},{"text":{"simpleText":"三"}},{"text":{"content":" "}}
            ]}}]}},
            {"gridShelfViewModel":{"contents":[card("skip","Recommendation")]}}
        ]}},
        {"horizontalShelfViewModel":{"items":[card("annual","Year")]}}
    ]))
    .to_string();
    let (yt, server) = signed(&[&data]).await;
    let recap = yt.get_recap_details().await.unwrap();
    assert_eq!(recap.messages, ["One notice", "Zwei", "三"]);
    assert_eq!(recap.playlists.len(), 1);
    assert_eq!(recap.playlists[0].playlist_id, "annual");
    assert_eq!(server.await.unwrap().len(), 1);
}
