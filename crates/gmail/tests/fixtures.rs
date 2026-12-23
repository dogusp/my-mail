//! The answers of `tests/fixtures`, through the client: their shapes are those of Google's
//! documentation and discovery document, written by hand. The live run has to replace them by
//! recorded ones, with everything private taken out.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::quick;
use my_mail_gmail::fake::FakeGmail;
use my_mail_gmail::sign_in::{ClientError, GoogleClient};
use my_mail_gmail::{
    ErrorKind, FilterSize, GmailClient, GmailConfig, GmailEndpoint, HistoryId, Label, LabelChange,
    LabelVisibility, ListQuery, MessageChange, MessageId, PartBody, SendAttempt, ThreadId,
};
use my_mail_model::Timestamp;
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!("fixtures/", $name))
    };
}

const ME: &str = "/gmail/v1/users/me";

struct Server {
    google: MockServer,
    /// Only for its tokens.
    _fake: FakeGmail,
    client: GmailClient<my_mail_gmail::fake::FakeTokens>,
}

impl Server {
    async fn start() -> Self {
        let google = MockServer::start().await;
        let fake = FakeGmail::start().await;
        let endpoint = GmailEndpoint::at(google.uri().parse().unwrap()).unwrap();
        let config = GmailConfig::default()
            .with_endpoint(endpoint)
            .with_retry(quick());
        let client = GmailClient::new(config, fake.tokens()).unwrap();
        Self {
            google,
            _fake: fake,
            client,
        }
    }

    async fn gives(&self, verb: &str, at: &str, status: u16, body: &str) {
        Mock::given(method(verb))
            .and(path(format!("{ME}/{at}")))
            .respond_with(
                ResponseTemplate::new(status)
                    .set_body_raw(body.to_owned(), "application/json; charset=UTF-8"),
            )
            .mount(&self.google)
            .await;
    }
}

fn message(id: &str) -> MessageId {
    MessageId::new(id).unwrap()
}

#[tokio::test]
async fn the_mailbox_and_its_labels() {
    let server = Server::start().await;
    server
        .gives("GET", "profile", 200, fixture!("profile.json"))
        .await;
    server
        .gives("GET", "labels", 200, fixture!("labels.json"))
        .await;
    let profile = server.client.profile().await.unwrap();
    assert_eq!(profile.history_id, HistoryId::new(987_654_321_012));
    assert_eq!(profile.messages, Some(10_432));
    let labels = server.client.labels().await.unwrap();
    // One my-mail does not know is still Gmail's own.
    assert!(labels[2].is_system && labels[2].system().is_none());
    let Label {
        name,
        visibility,
        color,
        ..
    } = &labels[3];
    assert_eq!(name, "Work/Plans");
    assert_eq!(*visibility, LabelVisibility::ShownIfUnread);
    assert_eq!(color.unwrap().background(), 0x16_a766);
    // What Google asks for before it compresses an answer.
    let asked = server.google.received_requests().await.unwrap();
    assert!(
        asked[0].headers["accept-encoding"]
            .to_str()
            .unwrap()
            .contains("gzip")
    );
    assert!(
        asked[0].headers["user-agent"]
            .to_str()
            .unwrap()
            .contains("gzip")
    );
}

#[tokio::test]
async fn a_list_and_its_rows() {
    let server = Server::start().await;
    server
        .gives("GET", "messages", 200, fixture!("messages-page.json"))
        .await;
    Mock::given(method("POST"))
        .and(path("/batch/gmail/v1"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture!("batch.txt").replace('\n', "\r\n"),
            "multipart/mixed; boundary=batch_madeUp-1_x",
        ))
        .mount(&server.google)
        .await;
    let page = server
        .client
        .message_page(&ListQuery::all(), None)
        .await
        .unwrap();
    assert_eq!(page.items.len(), 2);
    assert_eq!(page.next.unwrap().as_str(), "09876543210987654321");
    let ids = [message("19b4000000000001"), message("19b4000000000002")];
    let rows = server.client.message_summaries(&ids).await.unwrap();
    let row = rows[0].as_ref().unwrap();
    assert_eq!(row.snippet, "Hi Ada, here's the plan & the budget.");
    assert_eq!(
        row.received_at,
        Some(Timestamp::from_unix_millis(1_764_583_200_000))
    );
    // Google decodes nothing in a header; crates/mime does.
    let header = my_mail_mime::Mime::read(row.headers.to_message_header()).unwrap();
    let from = header.message().from().unwrap();
    assert_eq!(from.address.as_str(), "jose@example.com");
    assert_eq!(
        header.message().header("Subject").unwrap(),
        "Plan for Monday"
    );
    assert_eq!(rows[1], None);
    let asked = server.google.received_requests().await.unwrap();
    let sent = String::from_utf8(asked[1].body.clone()).unwrap();
    assert!(sent.contains(
        "GET /gmail/v1/users/me/messages/19b4000000000001?format=metadata&metadataHeaders=From"
    ));
}

#[tokio::test]
async fn a_message_its_file_and_its_conversation() {
    let server = Server::start().await;
    let at = "messages/19b4000000000001";
    Mock::given(method("GET"))
        .and(path(format!("{ME}/{at}")))
        .and(query_param("format", "raw"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(fixture!("message-raw.json"), "application/json"),
        )
        .mount(&server.google)
        .await;
    server
        .gives("GET", at, 200, fixture!("message-full.json"))
        .await;
    let file = format!("{at}/attachments/ANGjdJ9made-up_attachment-id");
    server
        .gives("GET", &file, 200, fixture!("attachment.json"))
        .await;
    let thread = "threads/19b4000000000001";
    server
        .gives("GET", thread, 200, fixture!("thread.json"))
        .await;

    let id = message("19b4000000000001");
    let full = server.client.full_message(&id).await.unwrap().unwrap();
    let parts: Vec<_> = full.content.as_ref().unwrap().all().collect();
    assert_eq!(parts.len(), 5);
    assert_eq!(parts[2].body, PartBody::Here("Hi Ada, \u{1f600}".into()));
    let PartBody::Apart(attachment) = &parts[4].body else {
        panic!("{:?}", parts[4])
    };
    let mut out = Vec::new();
    server
        .client
        .download_attachment(&id, attachment, &mut out)
        .await
        .unwrap();
    assert_eq!(out, b"%PDF-1.7\n");
    let raw = server.client.raw_message(&id).await.unwrap().unwrap();
    assert!(raw.bytes.ends_with(b"\r\n\r\nHello\r\n"));
    let thread = ThreadId::new("19b4000000000001").unwrap();
    let thread = server.client.thread(&thread).await.unwrap().unwrap();
    assert_eq!(thread.messages[0].id, id);
}

#[tokio::test]
async fn the_history_and_its_end() {
    let server = Server::start().await;
    Mock::given(method("GET"))
        .and(path(format!("{ME}/history")))
        .and(query_param("startHistoryId", "1"))
        .respond_with(
            ResponseTemplate::new(404)
                .set_body_raw(fixture!("error-not-found.json"), "application/json"),
        )
        .mount(&server.google)
        .await;
    server
        .gives("GET", "history", 200, fixture!("history.json"))
        .await;
    let changes = server
        .client
        .changes_since(HistoryId::new(987_654_320_099))
        .await
        .unwrap();
    assert_eq!(changes.cursor, HistoryId::new(987_654_320_200));
    let kinds: Vec<&MessageChange> = changes.messages.iter().map(|(_, change)| change).collect();
    assert!(matches!(
        kinds.as_slice(),
        [
            MessageChange::Arrived,
            MessageChange::Labels { .. },
            MessageChange::Gone
        ]
    ));
    let error = server
        .client
        .changes_since(HistoryId::new(1))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::HistoryExpired);
}

#[tokio::test]
async fn drafts_and_sending() {
    let server = Server::start().await;
    server
        .gives("GET", "drafts", 200, fixture!("drafts-page.json"))
        .await;
    server
        .gives(
            "GET",
            "drafts/r-6543210987654321",
            200,
            fixture!("draft.json"),
        )
        .await;
    server
        .gives("POST", "drafts/send", 200, fixture!("sent.json"))
        .await;
    let draft = server.client.all_drafts().await.unwrap().remove(0);
    let attempt = SendAttempt {
        draft,
        since: HistoryId::new(1),
        at: Timestamp::now(),
        message_id_header: None,
    };
    let sent = server.client.send_draft(&attempt).await.unwrap();
    assert_eq!(sent.id, message("19b4000000000011"));
    let asked = server.google.received_requests().await.unwrap();
    assert_eq!(asked[2].body, br#"{"id":"r-6543210987654321"}"#);
}

#[tokio::test]
async fn an_upload_as_the_guide_shows_it() {
    let server = Server::start().await;
    let session = format!(
        "{}/upload/gmail/v1/users/me/drafts?uploadType=resumable&upload_id=made-up",
        server.google.uri()
    );
    Mock::given(method("POST"))
        .and(path("/upload/gmail/v1/users/me/drafts"))
        .and(query_param("uploadType", "resumable"))
        .and(header("x-upload-content-type", "message/rfc822"))
        .and(header("x-upload-content-length", "14"))
        .respond_with(ResponseTemplate::new(200).insert_header("location", session.as_str()))
        .mount(&server.google)
        .await;
    Mock::given(method("PUT"))
        .and(query_param("upload_id", "made-up"))
        .and(header("content-range", "bytes 0-13/14"))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(fixture!("draft.json"), "application/json"),
        )
        .mount(&server.google)
        .await;
    let draft = server
        .client
        .create_draft(&b"Subject: x\r\n\r\n"[..], None, &|_| {})
        .await
        .unwrap();
    assert_eq!(draft.id.as_str(), "r-6543210987654321");
}

/// The session has every byte, does not say what it made of them, and is gone: there may be a draft.
#[tokio::test]
async fn an_upload_that_arrived_whole_is_not_sent_again() {
    let letter = &b"Subject: x\r\n\r\n"[..];
    let server = Server::start().await;
    let session = format!("{}/upload/gmail/v1/s?upload_id=1", server.google.uri());
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).insert_header("location", session.as_str()))
        .mount(&server.google)
        .await;
    Mock::given(method("PUT"))
        .and(header("content-range", "bytes 0-13/14"))
        .respond_with(ResponseTemplate::new(308).insert_header("range", "bytes=0-13"))
        .mount(&server.google)
        .await;
    Mock::given(method("PUT"))
        .and(header("content-range", "bytes */14"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server.google)
        .await;
    let error = server
        .client
        .create_draft(letter, None, &|_| {})
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
    let asked = server.google.received_requests().await.unwrap();
    let begun = asked.iter().filter(|asked| asked.method == "POST");
    assert_eq!(begun.count(), 1);
}

/// The token goes to the address my-mail knows and is carried nowhere else.
#[tokio::test]
async fn no_redirect_is_followed() {
    let server = Server::start().await;
    let elsewhere = format!("{}/elsewhere", server.google.uri());
    Mock::given(path(format!("{ME}/profile")))
        .respond_with(ResponseTemplate::new(307).insert_header("location", elsewhere.as_str()))
        .mount(&server.google)
        .await;
    assert!(server.client.profile().await.is_err());
    let asked = server.google.received_requests().await.unwrap();
    assert_eq!(asked.len(), 1);
}

#[tokio::test]
async fn an_upload_is_sent_nowhere_else() {
    let server = Server::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("location", "https://upload.example/upload/gmail/v1/x"),
        )
        .mount(&server.google)
        .await;
    let error = server
        .client
        .create_draft(&b"Subject: x\r\n\r\n"[..], None, &|_| {})
        .await
        .unwrap_err();
    assert!(matches!(error, my_mail_gmail::GmailError::ForeignLink));
}

#[tokio::test]
async fn settings_kept_by_gmail() {
    let server = Server::start().await;
    server
        .gives("GET", "settings/vacation", 200, fixture!("vacation.json"))
        .await;
    server
        .gives("GET", "settings/filters", 200, fixture!("filters.json"))
        .await;
    server
        .gives("GET", "settings/sendAs", 200, fixture!("send-as.json"))
        .await;
    let vacation = server.client.vacation().await.unwrap();
    assert!(vacation.is_on && vacation.only_contacts && !vacation.only_domain);
    assert_eq!(
        vacation.until,
        Some(Timestamp::from_unix_millis(1_765_152_000_000))
    );
    let filters = server.client.filters().await.unwrap();
    assert_eq!(filters[0].criteria.size, Some(FilterSize::Larger(5000)));
    assert_eq!(filters[0].action.remove[0].as_str(), "INBOX");
    let addresses = server.client.send_as().await.unwrap();
    assert!(addresses[0].is_default && addresses[0].is_usable);
}

#[tokio::test]
async fn googles_refusals_are_told_apart() {
    for (status, body, kind) in [
        (
            403,
            fixture!("error-daily-limit.json"),
            ErrorKind::Throttled,
        ),
        (403, fixture!("error-user-rate.json"), ErrorKind::Throttled),
        (
            403,
            fixture!("error-domain-policy.json"),
            ErrorKind::BlockedByAdmin,
        ),
        (
            403,
            fixture!("error-api-disabled.json"),
            ErrorKind::ApiDisabled,
        ),
        (
            403,
            fixture!("error-scope.json"),
            ErrorKind::PermissionMissing,
        ),
        (
            429,
            fixture!("error-sending-limit.json"),
            ErrorKind::SendingLimit,
        ),
    ] {
        let server = Server::start().await;
        server.gives("GET", "profile", status, body).await;
        let error = server.client.profile().await.unwrap_err();
        assert_eq!(error.kind(), kind, "{error}");
        assert_eq!(
            error.retry_after().is_some(),
            kind == ErrorKind::SendingLimit
        );
        assert!(!format!("{error:?}").contains("123456789012"));
    }
}

#[tokio::test]
async fn a_changed_label_is_asked_for_as_documented() {
    let server = Server::start().await;
    server.gives("POST", "messages/batchModify", 204, "").await;
    let ids: Vec<MessageId> = (0..11).map(|n| message(&format!("{n:x}"))).collect();
    server
        .client
        .change_labels(&ids, &LabelChange::read(true))
        .await
        .unwrap();
    let asked = server.google.received_requests().await.unwrap();
    let body: serde_json::Value = asked[0].body_json().unwrap();
    assert_eq!(body["removeLabelIds"], serde_json::json!(["UNREAD"]));
    assert_eq!(body["ids"].as_array().unwrap().len(), 11);
}

#[test]
fn the_file_of_a_client() {
    let desktop = GoogleClient::from_json(fixture!("client-desktop.json").as_bytes()).unwrap();
    assert!(desktop.id().starts_with("123456789012-"));
    let web = GoogleClient::from_json(fixture!("client-web.json").as_bytes());
    assert_eq!(web.unwrap_err(), ClientError::WebClient);
}
