//! Message lists against a fake Microsoft Graph: the first round of a folder, its pages, the next
//! round's changes and removals, the window, and the failures of a folder's delta.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use common::{client, fixture, json, preferences, query};
use my_mail_graph::{
    ConversationId, DeltaLink, ErrorKind, FlagStatus, FolderId, GraphError, Importance, Inference,
    ItemKind, MessageChange, MessageDelta, MessageField, MessageId, MessageRecord, MessageWindow,
    PageNext, RemovalReason,
};
use my_mail_model::Timestamp;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer};

/// The list's `$select`, as Microsoft's property names (DESIGN §3.1's row).
const SELECT: &str = "subject,bodyPreview,from,sender,toRecipients,ccRecipients,\
receivedDateTime,sentDateTime,lastModifiedDateTime,isRead,isDraft,hasAttachments,flag,importance,\
inferenceClassification,conversationId,categories,parentFolderId";
const INBOX: &str = "AAMkAGFAKEinbox0000000AAA=";
/// The path Graph's next links use for the Inbox.
const INBOX_LINK_PATH: &str = "/v1.0/me/mailFolders('AAMkAGFAKEinbox0000000AAA%3D')/messages/delta";

fn inbox() -> FolderId {
    FolderId::from_stored(INBOX).unwrap()
}

fn record(change: &MessageChange) -> &MessageRecord {
    match change {
        MessageChange::Upsert(record) => record,
        MessageChange::Removed { .. } => panic!("not an upsert"),
    }
}

async fn first_round(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path(format!("/v1.0/me/mailFolders/{INBOX}/messages/delta")))
        .and(query_param("$select", SELECT))
        .respond_with(json(200, fixture("messages-delta-1.json", server)))
        .expect(1)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(INBOX_LINK_PATH))
        .and(query_param("$skiptoken", "FAKEskipTOKEN-messages-2"))
        .respond_with(json(200, fixture("messages-delta-2.json", server)))
        .expect(1)
        .mount(server)
        .await;
}

#[tokio::test]
async fn the_first_round_asks_for_the_list_fields_newest_first() {
    let server = MockServer::start().await;
    first_round(&server).await;
    let graph = client(&server);
    let folder = inbox();

    let first = graph
        .message_delta(MessageDelta::Start {
            folder: &folder,
            window: MessageWindow::All,
        })
        .await
        .unwrap();
    assert_eq!(first.changes.len(), 2);

    let invitation = record(&first.changes[0]);
    assert_eq!(
        invitation.id,
        MessageId::from_stored("AAkALgAAFAKEmessage0001AAA=").unwrap()
    );
    assert_eq!(invitation.kind, ItemKind::MeetingRequest);
    assert_eq!(invitation.folder_id, Some(folder.clone()));
    assert_eq!(invitation.subject, "Invitation: Q1 planning");
    assert_eq!(
        invitation.preview,
        "Thursday 17 December, 14:00-15:00 Room 4 and online"
    );
    let from = invitation.from.as_ref().unwrap();
    assert_eq!(from.name, "Priya Raman");
    assert_eq!(from.address, "priya@example.com");
    assert_eq!(invitation.to.len(), 1);
    assert_eq!(invitation.cc[0].address, "sam@example.com");
    assert_eq!(
        invitation.received_at,
        Some(Timestamp::from_unix_millis(1_797_328_680_000))
    );
    assert!(!invitation.is_read && !invitation.is_draft && invitation.has_attachments);
    assert_eq!(invitation.flag, FlagStatus::NotFlagged);
    assert_eq!(invitation.importance, Importance::Normal);
    assert_eq!(invitation.inference, Inference::Focused);
    assert_eq!(
        invitation.conversation_id,
        ConversationId::from_stored("AAQkAGFAKEconversation01AAA=")
    );
    assert!(invitation.fields.is_complete());

    let reply = record(&first.changes[1]);
    assert_eq!(reply.kind, ItemKind::Message);
    assert!(reply.is_read);
    assert_eq!(reply.flag, FlagStatus::Flagged);
    assert_eq!(reply.importance, Importance::High);
    assert_eq!(reply.inference, Inference::Other);
    assert_eq!(reply.categories, ["Red category"]);

    let PageNext::More(next) = first.next else {
        panic!("more pages follow")
    };
    let second = graph
        .message_delta(MessageDelta::Next(&next))
        .await
        .unwrap();
    let only = record(&second.changes[0]);
    assert_eq!(only.flag, FlagStatus::Complete);
    assert_eq!(only.importance, Importance::Low);
    assert_eq!(only.preview, "");
    let PageNext::Done(delta_link) = second.next else {
        panic!("the round ends")
    };
    assert!(
        delta_link
            .as_str()
            .ends_with("$deltatoken=FAKEdeltaTOKEN-messages-1")
    );

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 2);
    for request in &requests {
        // Immutable ids: a message keeps its id when it moves.
        assert_eq!(
            preferences(request),
            ["odata.maxpagesize=100", "IdType=\"ImmutableId\""]
        );
        assert_eq!(
            common::header_values(request, "authorization"),
            ["Bearer token-1"]
        );
    }
    assert_eq!(
        query(&requests[0]),
        [
            ("$select".to_owned(), SELECT.to_owned()),
            ("$orderby".to_owned(), "receivedDateTime desc".to_owned()),
        ]
    );
}

#[tokio::test]
async fn a_window_filters_by_the_received_time() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(query_param(
            "$filter",
            "receivedDateTime ge 2026-11-15T00:00:00Z",
        ))
        .and(query_param("$orderby", "receivedDateTime desc"))
        .respond_with(json(200, fixture("messages-delta-2.json", &server)))
        .expect(1)
        .mount(&server)
        .await;
    let graph = client(&server);
    let folder = inbox();
    let page = graph
        .message_delta(MessageDelta::Start {
            folder: &folder,
            window: MessageWindow::ReceivedSince(Timestamp::from_unix_millis(1_794_700_800_000)),
        })
        .await
        .unwrap();
    assert_eq!(page.changes.len(), 1);
}

#[tokio::test]
async fn the_next_round_brings_removals_and_partial_updates() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(INBOX_LINK_PATH))
        .and(query_param("$deltatoken", "FAKEdeltaTOKEN-messages-1"))
        .respond_with(json(200, fixture("messages-delta-changes.json", &server)))
        .expect(1)
        .mount(&server)
        .await;
    let graph = client(&server);
    let link = DeltaLink::from_stored(&format!(
        "{}/me/mailFolders('AAMkAGFAKEinbox0000000AAA%3D')/messages/delta?$deltatoken=FAKEdeltaTOKEN-messages-1",
        common::base(&server)
    ))
    .unwrap();
    let page = graph
        .message_delta(MessageDelta::Resume(&link))
        .await
        .unwrap();
    assert_eq!(
        page.changes[0],
        MessageChange::Removed {
            id: MessageId::from_stored("AAkALgAAFAKEmessage0003AAA=").unwrap(),
            reason: RemovalReason::Deleted
        }
    );
    // Marked read elsewhere: only that field came, and the record says so.
    let update = record(&page.changes[1]);
    assert!(update.is_read);
    assert!(update.fields.contains(MessageField::IsRead));
    assert!(!update.fields.contains(MessageField::Subject));
    assert!(!update.fields.is_complete());
    assert!(matches!(page.next, PageNext::Done(_)));
    let requests = server.received_requests().await.unwrap();
    assert_eq!(
        preferences(&requests[0]),
        ["odata.maxpagesize=100", "IdType=\"ImmutableId\""]
    );
}

#[tokio::test]
async fn a_folder_id_is_one_path_segment() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(
            "/v1.0/me/mailFolders/AAMk%2F..%2Fdrafts=/messages/delta",
        ))
        .respond_with(json(200, fixture("messages-delta-2.json", &server)))
        .expect(1)
        .mount(&server)
        .await;
    let folder = FolderId::from_stored("AAMk/../drafts=").unwrap();
    client(&server)
        .message_delta(MessageDelta::Start {
            folder: &folder,
            window: MessageWindow::All,
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn a_folder_that_is_gone_or_an_expired_link_is_told_apart() {
    let cases = [
        (404, "error-item-not-found.json", ErrorKind::NotFound),
        (
            410,
            "error-sync-state-not-found.json",
            ErrorKind::DeltaExpired,
        ),
        (
            400,
            "error-invalid-sync-state.json",
            ErrorKind::DeltaExpired,
        ),
        (403, "error-quota-exceeded.json", ErrorKind::QuotaExceeded),
        (403, "error-access-denied.json", ErrorKind::AccessDenied),
        (400, "error-bad-request.json", ErrorKind::Other),
    ];
    for (status, body, kind) in cases {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(json(status, fixture(body, &server)))
            .expect(1)
            .mount(&server)
            .await;
        let folder = inbox();
        let error = client(&server)
            .message_delta(MessageDelta::Start {
                folder: &folder,
                window: MessageWindow::All,
            })
            .await
            .unwrap_err();
        assert_eq!(error.kind(), kind, "{status} {body}: {error}");
        let service = error.service_error().unwrap();
        assert_eq!(service.status(), status);
        assert_eq!(
            service.request_id(),
            Some("00000000-0000-4000-8000-000000000001")
        );
        assert_eq!(service.date(), Some("2026-12-15T09:58:00"));
        let shown = format!("{error} {error:?}");
        assert!(!shown.contains("example.com"), "{shown}");
        assert!(
            !shown.contains("store"),
            "Microsoft's message is not kept: {shown}"
        );
    }
}

#[tokio::test]
async fn a_page_with_a_message_without_an_id_is_refused() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(json(
            200,
            r#"{"@odata.deltaLink":"{{base}}/d","value":[{"subject":"no id"}]}"#
                .replace("{{base}}", &common::base(&server)),
        ))
        .mount(&server)
        .await;
    let folder = inbox();
    let error = client(&server)
        .message_delta(MessageDelta::Start {
            folder: &folder,
            window: MessageWindow::All,
        })
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        GraphError::UnexpectedResponse {
            problem: "a message in the answer has no usable id",
            ..
        }
    ));
}

#[tokio::test]
async fn an_answer_too_large_to_be_a_page_is_refused() {
    let server = MockServer::start().await;
    let huge = format!(
        r#"{{"@odata.deltaLink":"{}/d","value":[],"padding":"{}"}}"#,
        common::base(&server),
        "x".repeat(33 * 1024 * 1024)
    );
    Mock::given(method("GET"))
        .respond_with(json(200, huge))
        .mount(&server)
        .await;
    let folder = inbox();
    let error = client(&server)
        .message_delta(MessageDelta::Start {
            folder: &folder,
            window: MessageWindow::All,
        })
        .await
        .unwrap_err();
    assert!(
        matches!(
            error,
            GraphError::UnexpectedResponse {
                status: 200,
                problem: "the answer is too large"
            }
        ),
        "{error:?}"
    );
}

#[tokio::test]
async fn a_smaller_page_size_is_asked_for_when_configured() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(json(200, fixture("messages-delta-2.json", &server)))
        .mount(&server)
        .await;
    let graph = my_mail_graph::GraphClient::new(
        common::config(&server).with_page_size(5),
        std::sync::Arc::new(common::FakeTokens::default()),
    )
    .unwrap();
    let folder = inbox();
    graph
        .message_delta(MessageDelta::Start {
            folder: &folder,
            window: MessageWindow::All,
        })
        .await
        .unwrap();
    let requests = server.received_requests().await.unwrap();
    assert_eq!(
        preferences(&requests[0]),
        ["odata.maxpagesize=5", "IdType=\"ImmutableId\""]
    );
}

#[tokio::test]
async fn a_page_far_larger_than_asked_for_is_refused() {
    let server = MockServer::start().await;
    let items: Vec<serde_json::Value> = (0..1_001)
        .map(|n| serde_json::json!({"id": format!("AAkALgAAFAKEmessage{n}="), "isRead": true}))
        .collect();
    let page = serde_json::json!({
        "@odata.deltaLink": format!("{}/d", common::base(&server)),
        "value": items
    });
    Mock::given(method("GET"))
        .respond_with(json(200, page.to_string()))
        .mount(&server)
        .await;
    let folder = inbox();
    // Pages of 100 asked for: up to 1 000 items are read, 1 001 are not.
    let error = client(&server)
        .message_delta(MessageDelta::Start {
            folder: &folder,
            window: MessageWindow::All,
        })
        .await
        .unwrap_err();
    assert!(
        matches!(
            error,
            GraphError::UnexpectedResponse {
                status: 200,
                problem: "the page holds far more items than asked for"
            }
        ),
        "{error:?}"
    );
}

#[tokio::test]
async fn an_unexpected_answer_carries_its_own_status() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(json(203, "<html>".to_owned()))
        .mount(&server)
        .await;
    let folder = inbox();
    let error = client(&server)
        .message_delta(MessageDelta::Start {
            folder: &folder,
            window: MessageWindow::All,
        })
        .await
        .unwrap_err();
    assert!(
        matches!(
            error,
            GraphError::UnexpectedResponse {
                status: 203,
                problem: "the answer is not JSON"
            }
        ),
        "{error:?}"
    );
    assert_eq!(
        error.to_string(),
        "unexpected answer from Microsoft Graph (HTTP 203): the answer is not JSON"
    );
}

/// The first message of `messages-delta-1.json`, as `GET /me/messages/{id}` answers it.
fn single_message(server: &MockServer) -> String {
    let page: serde_json::Value =
        serde_json::from_str(&fixture("messages-delta-1.json", server)).unwrap();
    let mut message = page["value"][0].clone();
    message["@odata.context"] = serde_json::Value::String(format!(
        "{}/$metadata#users('00000000-0000-4000-8000-00000000000a')/messages/$entity",
        common::base(server)
    ));
    message.to_string()
}

#[tokio::test]
async fn a_message_is_fetched_whole_by_its_id() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1.0/me/messages/AAkALgAAFAKEmessage0001AAA="))
        .and(query_param("$select", SELECT))
        .respond_with(json(200, single_message(&server)))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1.0/me/messages/AAkALgAAFAKEgone=="))
        .respond_with(json(404, fixture("error-item-not-found.json", &server)))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1.0/me/messages/AAkALgAA%2FFAKE%3F=="))
        .respond_with(json(
            404,
            fixture("error-mailbox-not-enabled.json", &server),
        ))
        .expect(1)
        .mount(&server)
        .await;
    let graph = client(&server);
    let id = MessageId::from_stored("AAkALgAAFAKEmessage0001AAA=").unwrap();
    let message = graph.fetch_message(&id).await.unwrap().unwrap();
    assert_eq!(message.id, id);
    assert_eq!(message.kind, ItemKind::MeetingRequest);
    assert!(message.fields.is_complete());
    let requests = server.received_requests().await.unwrap();
    assert_eq!(
        preferences(&requests[0]),
        ["IdType=\"ImmutableId\""],
        "a message is asked for by its immutable id, without a page size"
    );

    // Gone meanwhile: nothing to store.
    let gone = MessageId::from_stored("AAkALgAAFAKEgone==").unwrap();
    assert_eq!(graph.fetch_message(&gone).await.unwrap(), None);
    // A mailbox Graph cannot reach is not "gone"; the id is one path segment.
    let odd = MessageId::from_stored("AAkALgAA/FAKE?==").unwrap();
    let error = graph.fetch_message(&odd).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::MailboxUnavailable);
}

#[tokio::test]
async fn a_fetched_message_that_is_not_one_is_refused() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1.0/me/messages/a"))
        .respond_with(json(200, r#"{"subject":"no id"}"#.to_owned()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1.0/me/messages/b"))
        .respond_with(json(200, "[".to_owned()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1.0/me/messages/c"))
        .respond_with(json(
            200,
            r#"{"id":"c","@removed":{"reason":"deleted"}}"#.to_owned(),
        ))
        .mount(&server)
        .await;
    let graph = client(&server);
    let fetch = |id: &str| {
        let graph = graph.clone();
        let id = MessageId::from_stored(id).unwrap();
        async move { graph.fetch_message(&id).await }
    };
    assert!(matches!(
        fetch("a").await,
        Err(GraphError::UnexpectedResponse {
            problem: "a message in the answer has no usable id",
            ..
        })
    ));
    assert!(matches!(
        fetch("b").await,
        Err(GraphError::UnexpectedResponse {
            problem: "the answer is not JSON",
            ..
        })
    ));
    assert_eq!(fetch("c").await.unwrap(), None);
}
