//! Folders against a fake Microsoft Graph: the delta round, its pages and links, the well-known
//! folders, and an expired delta link.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use common::{client, fixture, json, preferences, query};
use my_mail_graph::{
    DeltaLink, ErrorKind, FolderChange, FolderDelta, FolderId, FolderKind, FolderRecord,
    GraphError, NextLink, PageNext, RemovalReason, WellKnownFolder,
};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, Request};

const SELECT: &str =
    "displayName,parentFolderId,childFolderCount,unreadItemCount,totalItemCount,isHidden";

fn id(text: &str) -> FolderId {
    FolderId::from_stored(text).unwrap()
}

/// Mounts the three pages of the first folder round.
async fn first_round(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/v1.0/me/mailFolders/delta"))
        .and(query_param("$select", SELECT))
        .respond_with(json(200, fixture("folders-delta-1.json", server)))
        .expect(1)
        .mount(server)
        .await;
    for (token, page) in [
        ("FAKEskipTOKEN-folders-2", "folders-delta-2.json"),
        ("FAKEskipTOKEN-folders-3", "folders-delta-3.json"),
    ] {
        Mock::given(method("GET"))
            .and(path("/v1.0/me/mailFolders/delta"))
            .and(query_param("$skiptoken", token))
            .respond_with(json(200, fixture(page, server)))
            .expect(1)
            .mount(server)
            .await;
    }
}

fn upserts(changes: &[FolderChange]) -> HashMap<String, FolderRecord> {
    changes
        .iter()
        .filter_map(|change| match change {
            FolderChange::Upsert(record) => Some((record.id.as_str().to_owned(), record.clone())),
            FolderChange::Removed { .. } => None,
        })
        .collect()
}

#[tokio::test]
async fn a_round_reads_every_page_and_ends_with_the_delta_link() {
    let server = MockServer::start().await;
    first_round(&server).await;
    let graph = client(&server);

    let round = graph.folder_round(None).await.unwrap();
    assert_eq!(
        round.delta_link.as_str(),
        format!(
            "{}/me/mailFolders/delta?$deltatoken=FAKEdeltaTOKEN-folders-1",
            common::base(&server)
        )
    );
    // Four folders on the first page, none on the second, three on the third.
    assert_eq!(round.changes.len(), 7);
    let folders = upserts(&round.changes);
    let inbox = &folders["AAMkAGFAKEinbox0000000AAA="];
    assert_eq!(inbox.display_name, "Inbox");
    assert_eq!(inbox.parent_id, Some(id("AAMkAGFAKEroot00000000AAA=")));
    assert_eq!(
        (
            inbox.child_folder_count,
            inbox.unread_count,
            inbox.total_count
        ),
        (1, 7, 214)
    );
    assert!(inbox.fields.is_complete());
    // The tree goes deeper than the top level: Inbox / Projects / 2026.
    let projects = &folders["AAMkAGFAKEprojects0000AAA="];
    assert_eq!(projects.parent_id, Some(inbox.id.clone()));
    assert_eq!(
        folders["AAMkAGFAKEproj2026000AAA="].parent_id,
        Some(projects.id.clone())
    );
    assert!(folders["AAMkAGFAKEhidden000000AAA="].hidden);
    assert_eq!(
        folders["AAMkAGFAKEsearch000000AAA="].kind,
        FolderKind::Search
    );
    assert_eq!(inbox.kind, FolderKind::Mail);

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 3);
    for request in &requests {
        assert_eq!(
            common::header_values(request, "authorization"),
            ["Bearer token-1"]
        );
        assert_eq!(
            common::header_values(request, "accept"),
            ["application/json"]
        );
        assert_eq!(preferences(request), ["odata.maxpagesize=100"]);
        assert!(
            common::header_values(request, "accept-encoding")
                .iter()
                .any(|value| value.contains("gzip")),
            "Graph's answers are asked compressed"
        );
    }
    // The first request carries the query; the next ones follow the links as they are.
    assert_eq!(
        query(&requests[0]),
        [("$select".to_owned(), SELECT.to_owned())]
    );
    assert_eq!(
        query(&requests[1]),
        [(
            "$skiptoken".to_owned(),
            "FAKEskipTOKEN-folders-2".to_owned()
        )]
    );
}

#[tokio::test]
async fn pages_can_be_read_one_at_a_time() {
    let server = MockServer::start().await;
    first_round(&server).await;
    let graph = client(&server);

    let first = graph.folder_delta(FolderDelta::Start).await.unwrap();
    assert_eq!(first.changes.len(), 4);
    let PageNext::More(next) = first.next else {
        panic!("the first page is followed by more")
    };
    // An empty page that still has a next link.
    let second = graph.folder_delta(FolderDelta::Next(&next)).await.unwrap();
    assert_eq!(second.changes, Vec::new());
    let PageNext::More(next) = second.next else {
        panic!("the empty page is followed by more")
    };
    let third = graph.folder_delta(FolderDelta::Next(&next)).await.unwrap();
    assert!(matches!(third.next, PageNext::Done(_)));
}

#[tokio::test]
async fn the_next_round_reads_only_changes_from_a_stored_link() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1.0/me/mailFolders/delta"))
        .and(query_param("$deltatoken", "FAKEdeltaTOKEN-folders-1"))
        .respond_with(json(200, fixture("folders-delta-changes.json", &server)))
        .expect(1)
        .mount(&server)
        .await;
    let graph = client(&server);
    let stored = format!(
        "{}/me/mailFolders/delta?$deltatoken=FAKEdeltaTOKEN-folders-1",
        common::base(&server)
    );
    let link = DeltaLink::from_stored(&stored).unwrap();
    let round = graph.folder_round(Some(&link)).await.unwrap();
    assert_eq!(round.changes.len(), 2);
    let FolderChange::Upsert(inbox) = &round.changes[0] else {
        panic!("the Inbox changed")
    };
    assert_eq!(inbox.unread_count, 8);
    assert_eq!(
        round.changes[1],
        FolderChange::Removed {
            id: id("AAMkAGFAKEproj2026000AAA="),
            reason: RemovalReason::Deleted
        }
    );
    assert!(
        round
            .delta_link
            .as_str()
            .ends_with("FAKEdeltaTOKEN-folders-2")
    );
    // Graph's own query is not repeated on a link.
    let requests = server.received_requests().await.unwrap();
    assert_eq!(
        query(&requests[0]),
        [(
            "$deltatoken".to_owned(),
            "FAKEdeltaTOKEN-folders-1".to_owned()
        )]
    );
}

#[tokio::test]
async fn an_expired_delta_link_asks_for_a_new_round() {
    for (status, body) in [
        (410, String::new()),
        (400, "error-sync-state-not-found.json".to_owned()),
        (400, "error-invalid-sync-state.json".to_owned()),
        (404, "error-sync-state-not-found.json".to_owned()),
    ] {
        let server = MockServer::start().await;
        let body = if body.is_empty() {
            String::new()
        } else {
            fixture(&body, &server)
        };
        Mock::given(method("GET"))
            .respond_with(json(status, body))
            .expect(1)
            .mount(&server)
            .await;
        let graph = client(&server);
        let link = DeltaLink::from_stored(&format!(
            "{}/me/mailFolders/delta?$deltatoken=old",
            common::base(&server)
        ))
        .unwrap();
        let error = graph.folder_round(Some(&link)).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::DeltaExpired, "{status}: {error}");
        assert!(matches!(error, GraphError::DeltaExpired(_)));
        // Microsoft's message names the account; it is never kept.
        assert!(!format!("{error} {error:?}").contains("example.com"));
    }
}

#[tokio::test]
async fn links_outside_graph_are_never_followed() {
    let server = MockServer::start().await;
    // A next link to another host: the round stops before sending the token there.
    let page = fixture("folders-delta-2.json", &server)
        .replace(&common::base(&server), "https://attacker.example/v1.0");
    Mock::given(method("GET"))
        .and(query_param("$select", SELECT))
        .respond_with(json(200, page))
        .expect(2)
        .mount(&server)
        .await;
    // A delta link to another host, at the end of a round.
    let last = fixture("folders-delta-3.json", &server)
        .replace(&common::base(&server), "https://attacker.example/v1.0");
    Mock::given(method("GET"))
        .and(query_param("$deltatoken", "FAKEdeltaTOKEN-folders-1"))
        .respond_with(json(200, last))
        .expect(1)
        .mount(&server)
        .await;
    let graph = client(&server);
    assert!(matches!(
        graph.folder_round(None).await,
        Err(GraphError::ForeignLink)
    ));
    // The page itself is refused: such a link is never handed out to be stored.
    assert!(matches!(
        graph.folder_delta(FolderDelta::Start).await,
        Err(GraphError::ForeignLink)
    ));
    let ours = DeltaLink::from_stored(&format!(
        "{}/me/mailFolders/delta?$deltatoken=FAKEdeltaTOKEN-folders-1",
        common::base(&server)
    ))
    .unwrap();
    let error = graph.folder_round(Some(&ours)).await.unwrap_err();
    assert!(matches!(error, GraphError::ForeignLink), "{error:?}");
    assert_eq!(error.kind(), ErrorKind::Other);
    assert_eq!(server.received_requests().await.unwrap().len(), 3);

    // A stored link for another address cannot be used: like an expired one, the round starts
    // again. Nothing is sent.
    for foreign in [
        "https://attacker.example/v1.0/me/mailFolders/delta?$deltatoken=x",
        "https://graph.microsoft.com/v1.0/me/mailFolders/delta?$deltatoken=x",
    ] {
        let link = DeltaLink::from_stored(foreign).unwrap();
        let error = graph.folder_round(Some(&link)).await.unwrap_err();
        assert!(matches!(error, GraphError::InvalidLink), "{error:?}");
        assert_eq!(error.kind(), ErrorKind::DeltaExpired);
        let next = NextLink::from_stored(foreign).unwrap();
        let error = graph
            .folder_delta(FolderDelta::Next(&next))
            .await
            .unwrap_err();
        assert!(matches!(error, GraphError::InvalidLink), "{error:?}");
    }
    assert_eq!(server.received_requests().await.unwrap().len(), 3);
}

#[tokio::test]
async fn a_round_that_comes_back_to_a_link_is_stopped() {
    let server = MockServer::start().await;
    // Start → page 2 → page 3 → page 2 again.
    Mock::given(method("GET"))
        .and(query_param("$select", SELECT))
        .respond_with(json(200, fixture("folders-delta-1.json", &server)))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(query_param("$skiptoken", "FAKEskipTOKEN-folders-2"))
        .respond_with(json(200, fixture("folders-delta-2.json", &server)))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(query_param("$skiptoken", "FAKEskipTOKEN-folders-3"))
        .respond_with(json(
            200,
            fixture("folders-delta-2.json", &server).replace("folders-3", "folders-2"),
        ))
        .expect(1)
        .mount(&server)
        .await;
    let error = client(&server).folder_round(None).await.unwrap_err();
    assert!(matches!(error, GraphError::EndlessRound), "{error:?}");
    assert_eq!(error.kind(), ErrorKind::Other);
    assert_eq!(
        error.to_string(),
        "the delta round from Microsoft Graph does not end"
    );
}

#[tokio::test]
async fn a_page_that_links_to_itself_is_stopped() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(query_param("$select", SELECT))
        .respond_with(json(200, fixture("folders-delta-2.json", &server)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(query_param("$skiptoken", "FAKEskipTOKEN-folders-3"))
        .respond_with(json(200, fixture("folders-delta-2.json", &server)))
        .expect(1)
        .mount(&server)
        .await;
    let error = client(&server).folder_round(None).await.unwrap_err();
    assert!(matches!(error, GraphError::EndlessRound), "{error:?}");
}

/// A fake Graph whose folder delta never ends: every page links to a new one.
async fn endless(server: &MockServer, folders_per_page: usize) -> Arc<AtomicUsize> {
    let pages = Arc::new(AtomicUsize::new(0));
    let count = pages.clone();
    let base = common::base(server);
    Mock::given(method("GET"))
        .respond_with(move |_: &Request| {
            let page = count.fetch_add(1, Ordering::SeqCst);
            let folders: Vec<serde_json::Value> = (0..folders_per_page)
                .map(|n| {
                    serde_json::json!({
                        "id": format!("AAMkAGFAKEfolder-{page}-{n}="),
                        "displayName": "x",
                        "parentFolderId": "AAMkAGFAKEroot=",
                        "childFolderCount": 0,
                        "unreadItemCount": 0,
                        "totalItemCount": 0,
                        "isHidden": false
                    })
                })
                .collect();
            json(
                200,
                serde_json::json!({
                    "@odata.nextLink": format!("{base}/me/mailFolders/delta?$skiptoken=page-{page}"),
                    "value": folders
                })
                .to_string(),
            )
        })
        .mount(server)
        .await;
    pages
}

#[tokio::test]
async fn a_round_with_more_changes_than_a_mailbox_has_is_stopped() {
    let server = MockServer::start().await;
    let pages = endless(&server, 10_000).await;
    let graph = my_mail_graph::GraphClient::new(
        common::config(&server).with_page_size(1_000),
        Arc::new(common::FakeTokens::default()),
    )
    .unwrap();
    let error = graph.folder_round(None).await.unwrap_err();
    assert!(matches!(error, GraphError::EndlessRound), "{error:?}");
    // 100 000 changes are allowed; the page that goes past them ends the round.
    assert_eq!(pages.load(Ordering::SeqCst), 11);
}

#[tokio::test]
async fn a_round_with_more_pages_than_a_mailbox_has_is_stopped() {
    let server = MockServer::start().await;
    let pages = endless(&server, 0).await;
    let error = client(&server).folder_round(None).await.unwrap_err();
    assert!(matches!(error, GraphError::EndlessRound), "{error:?}");
    assert_eq!(pages.load(Ordering::SeqCst), 2_000);
}

#[tokio::test]
async fn answers_that_are_not_a_delta_page_are_reported() {
    let cases: [(&str, &str); 5] = [
        ("not json", "the answer is not JSON"),
        (
            r#"{"value":[]}"#,
            "the answer has neither a next link nor a delta link",
        ),
        (
            r#"{"@odata.deltaLink":"{{base}}/d","value":[{"displayName":"no id"}]}"#,
            "a folder in the answer has no usable id",
        ),
        (
            r#"{"@odata.deltaLink":"{{base}}/d","value":["x"]}"#,
            "a folder in the answer is not a JSON object",
        ),
        (
            r#"{"@odata.deltaLink":"{{base}}/d","@odata.nextLink":"{{base}}/n","value":[]}"#,
            "the answer has both a next link and a delta link",
        ),
    ];
    for (body, problem) in cases {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(json(200, body.replace("{{base}}", &common::base(&server))))
            .mount(&server)
            .await;
        let error = client(&server).folder_round(None).await.unwrap_err();
        assert!(
            matches!(error, GraphError::UnexpectedResponse { status: 200, problem: p } if p == problem),
            "{error:?}"
        );
        assert_eq!(error.kind(), ErrorKind::Other);
    }
}

/// Answers `GET /me/mailFolders/{name}?$select=id` with an id made of the name, or 404 for the
/// names in `missing`.
fn well_known(
    server_base: String,
    missing: &'static [&'static str],
) -> impl Fn(&Request) -> wiremock::ResponseTemplate {
    move |request: &Request| {
        let name = request.url.path().rsplit('/').next().unwrap().to_owned();
        if missing.contains(&name.as_str()) {
            let body = std::fs::read_to_string(format!(
                "{}/tests/fixtures/error-item-not-found.json",
                env!("CARGO_MANIFEST_DIR")
            ))
            .unwrap();
            return json(404, body);
        }
        let body = std::fs::read_to_string(format!(
            "{}/tests/fixtures/mailfolder-id.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
        .replace("{{base}}", &server_base)
        .replace("{{id}}", &format!("AAMkAGFAKE-{name}="));
        json(200, body)
    }
}

#[tokio::test]
async fn well_known_folders_are_found_by_name() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(query_param("$select", "id"))
        .respond_with(well_known(common::base(&server), &["archive", "clutter"]))
        .mount(&server)
        .await;
    let graph = client(&server);

    let known = graph
        .well_known_folders(&WellKnownFolder::FOLDER_PANE)
        .await
        .unwrap();
    for folder in WellKnownFolder::FOLDER_PANE {
        if folder == WellKnownFolder::Archive {
            assert_eq!(known.get(folder), None);
        } else {
            let expected = id(&format!("AAMkAGFAKE-{}=", folder.graph_name()));
            assert_eq!(known.get(folder), Some(&expected), "{folder:?}");
            assert_eq!(known.which(&expected), Some(folder));
        }
    }
    assert_eq!(known.iter().count(), 6);
    assert_eq!(
        graph
            .well_known_folder(WellKnownFolder::Clutter)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        graph
            .well_known_folder(WellKnownFolder::Inbox)
            .await
            .unwrap(),
        Some(id("AAMkAGFAKE-inbox="))
    );
    // Each name in its own path segment, as Microsoft documents.
    let paths: Vec<String> = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|request| request.url.path().to_owned())
        .collect();
    for name in [
        "msgfolderroot",
        "inbox",
        "drafts",
        "sentitems",
        "archive",
        "deleteditems",
        "junkemail",
    ] {
        assert!(
            paths.contains(&format!("/v1.0/me/mailFolders/{name}")),
            "{name}"
        );
    }
}

#[tokio::test]
async fn a_well_known_folder_lookup_reports_other_failures() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1.0/me/mailFolders/inbox"))
        .respond_with(json(403, fixture("error-access-denied.json", &server)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1.0/me/mailFolders/drafts"))
        .respond_with(json(200, r#"{"id":""}"#.to_owned()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1.0/me/mailFolders/sentitems"))
        .respond_with(json(200, "<html>".to_owned()))
        .mount(&server)
        .await;
    // A mailbox Graph cannot reach answers 404 too, but it is not a missing folder.
    Mock::given(method("GET"))
        .and(path("/v1.0/me/mailFolders/archive"))
        .respond_with(json(
            404,
            fixture("error-mailbox-not-enabled.json", &server),
        ))
        .mount(&server)
        .await;
    let graph = client(&server);
    let error = graph
        .well_known_folders(&[WellKnownFolder::Inbox])
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AccessDenied);
    let error = graph
        .well_known_folder(WellKnownFolder::Archive)
        .await
        .unwrap_err();
    assert!(
        matches!(error, GraphError::MailboxUnavailable(_)),
        "{error:?}"
    );
    assert_eq!(error.kind(), ErrorKind::MailboxUnavailable);
    assert_eq!(
        error.to_string(),
        "this mailbox is not available through Microsoft Graph (HTTP 404, \
         MailboxNotEnabledForRESTAPI, request id 00000000-0000-4000-8000-000000000001, \
         2026-12-15T09:58:00)"
    );
    assert!(matches!(
        graph.well_known_folder(WellKnownFolder::Drafts).await,
        Err(GraphError::UnexpectedResponse {
            problem: "the folder in the answer has no usable id",
            ..
        })
    ));
    assert!(matches!(
        graph.well_known_folder(WellKnownFolder::SentItems).await,
        Err(GraphError::UnexpectedResponse {
            problem: "the answer is not JSON",
            ..
        })
    ));
}

#[tokio::test]
async fn a_folder_is_fetched_whole_by_its_id() {
    let server = MockServer::start().await;
    let page: serde_json::Value =
        serde_json::from_str(&fixture("folders-delta-1.json", &server)).unwrap();
    let folder = page["value"][0].clone();
    let folder_id = folder["id"].as_str().unwrap().to_owned();
    Mock::given(method("GET"))
        .and(path(format!("/v1.0/me/mailFolders/{folder_id}")))
        .and(query_param("$select", SELECT))
        .respond_with(json(200, folder.to_string()))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1.0/me/mailFolders/AAMkAGFAKEgone="))
        .respond_with(json(404, fixture("error-item-not-found.json", &server)))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1.0/me/mailFolders/AAMkAGFAKEodd="))
        .respond_with(json(200, r#"{"id":""}"#.to_owned()))
        .expect(1)
        .mount(&server)
        .await;
    let graph = client(&server);
    let record = graph.fetch_folder(&id(&folder_id)).await.unwrap().unwrap();
    assert_eq!(record.id, id(&folder_id));
    assert!(record.fields.is_complete());
    assert_eq!(
        graph.fetch_folder(&id("AAMkAGFAKEgone=")).await.unwrap(),
        None
    );
    assert!(matches!(
        graph.fetch_folder(&id("AAMkAGFAKEodd=")).await,
        Err(GraphError::UnexpectedResponse {
            problem: "a folder in the answer has no usable id",
            ..
        })
    ));
}
