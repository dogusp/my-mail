//! Reading a message against a fake Microsoft Graph: its body, its attachments and their content,
//! and the failures of each.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use common::{FakeTokens, client, fixture, header_values, json, preferences, query};
use my_mail_graph::{
    AttachedItem, AttachmentId, AttachmentKind, BodyContent, DownloadError, DownloadProgress,
    ErrorKind, GraphClient, GraphConfig, GraphEndpoint, GraphError, MessageId,
};
use my_mail_model::Timestamp;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use url::Url;
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const MESSAGE: &str = "AAkALgAAFAKEmessage0001AAA=";
const PLAIN: &str = "AAkALgAAFAKEmessage0002AAA=";
const FILE: &str = "AAkALgAAFAKEmessage0001AAABEgAQAFAKEfile0001=";
const SELECT: &str = "body,replyTo,bccRecipients,hasAttachments,webLink,lastModifiedDateTime,\
internetMessageHeaders";
const NO_LIMIT: u64 = u64::MAX;

fn message(id: &str) -> MessageId {
    MessageId::from_stored(id).unwrap()
}

fn file() -> AttachmentId {
    AttachmentId::from_stored(FILE).unwrap()
}

fn value_path() -> String {
    format!("/v1.0/me/messages/{MESSAGE}/attachments/{FILE}/$value")
}

#[tokio::test]
async fn a_message_opens_with_its_body_and_what_comes_with_it() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/v1.0/me/messages/{MESSAGE}")))
        .respond_with(json(200, fixture("message-body.json", &server)))
        .expect(1)
        .mount(&server)
        .await;
    let body = client(&server)
        .message_body(&message(MESSAGE))
        .await
        .unwrap()
        .unwrap();
    let BodyContent::Html(html) = &body.content else {
        panic!("not HTML")
    };
    assert!(html.contains("cid:image001.png@01DB4F00.00000001"));
    assert_eq!(body.reply_to[0].address, "design@example.com");
    assert_eq!(body.bcc[0].name, "Sam Lee");
    assert!(body.has_attachments);
    assert_eq!(
        body.web_link.as_ref().and_then(Url::host_str),
        Some("outlook.office365.com")
    );
    assert_eq!(
        body.modified_at,
        Some(Timestamp::from_unix_millis(1_797_328_770_000))
    );
    assert!(
        !format!("{body:?}").contains("notes"),
        "no content in Debug"
    );

    let requests = server.received_requests().await.unwrap();
    assert_eq!(
        query(&requests[0]),
        [("$select".to_owned(), SELECT.to_owned())]
    );
    assert_eq!(preferences(&requests[0]), ["IdType=\"ImmutableId\""]);
}

#[tokio::test]
async fn a_mail_written_as_plain_text_is_read_as_its_text() {
    let server = MockServer::start().await;
    let place = format!("/v1.0/me/messages/{PLAIN}");
    Mock::given(method("GET"))
        .and(path(place.clone()))
        .and(query_param("$select", SELECT))
        .respond_with(json(200, fixture("message-body-plain.json", &server)))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(place))
        .and(query_param("$select", "body"))
        .respond_with(json(200, fixture("message-body-text.json", &server)))
        .expect(1)
        .mount(&server)
        .await;
    let body = client(&server)
        .message_body(&message(PLAIN))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        body.content,
        BodyContent::Text("Hi,\r\n> Shall we?\r\nYes.\r\n".into())
    );
    let requests = server.received_requests().await.unwrap();
    assert_eq!(
        preferences(&requests[1]),
        [
            "IdType=\"ImmutableId\"",
            "outlook.body-content-type=\"text\""
        ]
    );
}

#[tokio::test]
async fn a_message_that_is_gone_is_none_and_every_other_failure_an_error() {
    for (status, body, kind) in [
        (404, "error-item-not-found.json", None),
        (
            404,
            "error-mailbox-not-enabled.json",
            Some(ErrorKind::MailboxUnavailable),
        ),
        (
            403,
            "error-access-denied.json",
            Some(ErrorKind::AccessDenied),
        ),
        (
            503,
            "error-service-unavailable.json",
            Some(ErrorKind::ServiceUnavailable),
        ),
        // Not a message at all.
        (200, "mailfolder-id.json", Some(ErrorKind::Other)),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(json(status, fixture(body, &server)))
            .mount(&server)
            .await;
        match (client(&server).message_body(&message(MESSAGE)).await, kind) {
            (Ok(None), None) => {}
            (Err(error), Some(kind)) => assert_eq!(error.kind(), kind, "{body}"),
            (other, _) => panic!("{body}: {other:?}"),
        }
    }
}

#[tokio::test]
async fn a_plain_text_message_deleted_between_the_two_requests_is_gone() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(query_param("$select", SELECT))
        .respond_with(json(200, fixture("message-body-plain.json", &server)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(query_param("$select", "body"))
        .respond_with(json(404, fixture("error-item-not-found.json", &server)))
        .mount(&server)
        .await;
    let body = client(&server).message_body(&message(PLAIN)).await;
    assert_eq!(body.unwrap(), None);
}

#[tokio::test]
async fn attachments_are_listed_to_the_last_page_without_their_content() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/v1.0/me/messages/{MESSAGE}/attachments")))
        .and(query_param(
            "$select",
            "id,name,contentType,size,isInline,microsoft.graph.fileAttachment/contentId",
        ))
        .respond_with(json(200, fixture("attachments-1.json", &server)))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(query_param("$skip", "2"))
        .respond_with(json(200, fixture("attachments-2.json", &server)))
        .expect(1)
        .mount(&server)
        .await;
    let attachments = client(&server)
        .attachments(&message(MESSAGE))
        .await
        .unwrap();
    let seen: Vec<_> = attachments
        .iter()
        .map(|a| (a.kind, a.name.as_str(), a.size, a.is_inline))
        .collect();
    assert_eq!(
        seen,
        [
            (AttachmentKind::File, "notes-tuesday.pdf", 217_088, false),
            (AttachmentKind::File, "image001.png", 5_120, true),
            (
                AttachmentKind::Item,
                "Reminder: bring the plans",
                32_005,
                false
            ),
            (AttachmentKind::Link, "budget-2027.xlsx", 382, false),
        ]
    );
    assert_eq!(attachments[0].id, file());
    assert_eq!(attachments[0].media_type, "application/pdf");
    assert_eq!(attachments[0].content_id, None);
    assert_eq!(
        attachments[1].content_id.as_deref(),
        Some("image001.png@01DB4F00.00000001")
    );
    assert_eq!(
        attachments[2].file_name().as_str(),
        "Reminder_ bring the plans.eml"
    );
    for request in server.received_requests().await.unwrap() {
        assert_eq!(preferences(&request), ["IdType=\"ImmutableId\""]);
    }
}

#[tokio::test]
async fn a_list_that_leads_elsewhere_or_never_ends_is_refused() {
    let lists = |next: String| format!(r#"{{"value":[{{"id":"a"}}],"@odata.nextLink":"{next}"}}"#);
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(json(200, lists("https://evil.example/v1.0/me/x".into())))
        .expect(1)
        .mount(&server)
        .await;
    let error = client(&server)
        .attachments(&message(MESSAGE))
        .await
        .unwrap_err();
    assert!(matches!(error, GraphError::ForeignLink), "{error:?}");

    let server = MockServer::start().await;
    let again = format!("{}/me/again", common::base(&server));
    Mock::given(method("GET"))
        .respond_with(json(200, lists(again)))
        .expect(2)
        .mount(&server)
        .await;
    let error = client(&server)
        .attachments(&message(MESSAGE))
        .await
        .unwrap_err();
    assert!(matches!(error, GraphError::EndlessRound), "{error:?}");

    // More than any message can have.
    let server = MockServer::start().await;
    let many = vec![r#"{"id":"a"}"#; 1_001].join(",");
    Mock::given(method("GET"))
        .respond_with(json(200, format!(r#"{{"value":[{many}]}}"#)))
        .mount(&server)
        .await;
    let error = client(&server)
        .attachments(&message(MESSAGE))
        .await
        .unwrap_err();
    assert!(
        matches!(error, GraphError::UnexpectedResponse { status: 200, .. }),
        "{error:?}"
    );
}

#[tokio::test]
async fn an_attached_message_is_read_in_place() {
    let server = MockServer::start().await;
    let item = "AAkALgAAFAKEmessage0001AAABEgAQAFAKEitem0001=";
    Mock::given(method("GET"))
        .and(path(format!(
            "/v1.0/me/messages/{MESSAGE}/attachments/{item}"
        )))
        .and(query_param(
            "$expand",
            "microsoft.graph.itemattachment/item",
        ))
        .respond_with(json(200, fixture("attachment-item-message.json", &server)))
        .expect(1)
        .mount(&server)
        .await;
    let item = AttachmentId::from_stored(item).unwrap();
    let graph = client(&server);
    let read = graph
        .attached_item(&message(MESSAGE), &item)
        .await
        .unwrap()
        .unwrap();
    let AttachedItem::Message(attached) = read else {
        panic!("not a message")
    };
    assert_eq!(attached.subject, "Reminder: bring the plans");
    assert_eq!(attached.from.unwrap().address, "aiko@example.com");
    assert_eq!(attached.to[0].name, "Priya Raman");
    assert_eq!(attached.cc, []);
    assert_eq!(
        attached.sent_at,
        Some(Timestamp::from_unix_millis(1_797_235_192_000))
    );
    assert!(matches!(attached.body.content, BodyContent::Html(_)));

    server.reset().await;
    Mock::given(method("GET"))
        .respond_with(json(404, fixture("error-item-not-found.json", &server)))
        .mount(&server)
        .await;
    let gone = graph.attached_item(&message(MESSAGE), &item).await;
    assert_eq!(gone.unwrap(), None);
}

#[tokio::test]
async fn content_goes_to_the_writer_with_its_progress() {
    let server = MockServer::start().await;
    let content: Vec<u8> = (0..=255).cycle().take(300_000).collect();
    Mock::given(method("GET"))
        .and(path(value_path()))
        .and(header("accept", "*/*"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(content.clone(), "application/pdf"))
        .expect(1)
        .mount(&server)
        .await;
    let mut written = Vec::new();
    let mut told = Vec::new();
    let length = client(&server)
        .download_attachment(
            &message(MESSAGE),
            &file(),
            &mut written,
            300_000,
            |progress| told.push(progress),
        )
        .await
        .unwrap();
    assert_eq!(length, 300_000);
    assert_eq!(written, content);
    assert_eq!(
        told.last(),
        Some(&DownloadProgress {
            received: 300_000,
            total: Some(300_000)
        })
    );
    assert!(told.windows(2).all(|two| two[0].received < two[1].received));
    let request = &server.received_requests().await.unwrap()[0];
    assert_eq!(header_values(request, "authorization"), ["Bearer token-1"]);
    assert_eq!(preferences(request), ["IdType=\"ImmutableId\""]);
}

#[tokio::test]
async fn a_message_is_saved_as_it_is_on_the_wire() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/v1.0/me/messages/{MESSAGE}/$value")))
        .respond_with(ResponseTemplate::new(200).set_body_string("MIME-Version: 1.0\r\n\r\nHi"))
        .mount(&server)
        .await;
    let mut written = Vec::new();
    client(&server)
        .download_message(&message(MESSAGE), &mut written, NO_LIMIT, |_| {})
        .await
        .unwrap();
    assert_eq!(written, b"MIME-Version: 1.0\r\n\r\nHi");
}

#[tokio::test]
async fn a_file_over_the_limit_is_not_written() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![7; 1_001]))
        .mount(&server)
        .await;
    let mut written = Vec::new();
    let error = client(&server)
        .download_attachment(&message(MESSAGE), &file(), &mut written, 1_000, |_| {})
        .await
        .unwrap_err();
    assert!(
        matches!(error, DownloadError::TooLarge { limit: 1_000 }),
        "{error:?}"
    );
    assert_eq!(
        written, b"",
        "known from the length, before anything is written"
    );
}

#[tokio::test]
async fn a_download_follows_the_contracts_of_every_request() {
    let server = MockServer::start().await;
    let asked = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&asked);
    let refused = fixture("error-invalid-token.json", &server);
    let throttled = fixture("error-throttled.json", &server);
    Mock::given(method("GET"))
        .respond_with(
            move |_: &wiremock::Request| match seen.fetch_add(1, Ordering::SeqCst) {
                0 => json(401, refused.clone()),
                1 => json(429, throttled.clone()).insert_header("Retry-After", "1"),
                _ => ResponseTemplate::new(200).set_body_string("content"),
            },
        )
        .mount(&server)
        .await;
    let tokens = Arc::new(FakeTokens::default());
    let graph = common::client_with(&server, Arc::clone(&tokens));
    let started = Instant::now();
    let mut written = Vec::new();
    graph
        .download_attachment(&message(MESSAGE), &file(), &mut written, NO_LIMIT, |_| {})
        .await
        .unwrap();
    assert_eq!(written, b"content");
    assert_eq!(tokens.rejected(), ["token-1"]);
    assert_eq!(asked.load(Ordering::SeqCst), 3);
    assert!(started.elapsed() >= Duration::from_secs(1));
}

#[tokio::test]
async fn a_link_or_a_missing_file_is_told() {
    // Microsoft: "Attempting to get the `$value` of a reference attachment returns HTTP 405."
    for (status, body, kind) in [
        (405, "error-bad-request.json", ErrorKind::Other),
        (404, "error-item-not-found.json", ErrorKind::NotFound),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(json(status, fixture(body, &server)))
            .expect(1)
            .mount(&server)
            .await;
        let error = client(&server)
            .download_attachment(
                &message(MESSAGE),
                &file(),
                &mut Vec::new(),
                NO_LIMIT,
                |_| {},
            )
            .await
            .unwrap_err();
        let DownloadError::Graph(error) = error else {
            panic!("{error:?}")
        };
        assert_eq!(error.kind(), kind);
    }
}

/// A writer on a full disk.
struct Full;

impl tokio::io::AsyncWrite for Full {
    fn poll_write(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
        _: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        std::task::Poll::Ready(Err(std::io::ErrorKind::StorageFull.into()))
    }

    fn poll_flush(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::task::Poll::Ready(Ok(()))
    }

    fn poll_shutdown(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::task::Poll::Ready(Ok(()))
    }
}

#[tokio::test]
async fn a_full_disk_is_not_microsofts_fault() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string("content"))
        .mount(&server)
        .await;
    let error = client(&server)
        .download_attachment(&message(MESSAGE), &file(), &mut Full, NO_LIMIT, |_| {})
        .await
        .unwrap_err();
    assert!(
        matches!(&error, DownloadError::Write(io) if io.kind() == std::io::ErrorKind::StorageFull),
        "{error:?}"
    );
}

/// What a hand-made server does after the first bytes of an answer.
#[derive(Clone, Copy)]
enum Then {
    /// Ends the connection.
    Break,
    /// Sends nothing more, and says when the client has gone.
    Hang,
    /// Sends the rest slowly, a byte at a time.
    Drip,
}

/// A server that answers every request with `chunked` content starting with "first", and then
/// does `then`. Returns its Graph address and how many connections the client has ended.
async fn odd_server(then: Then) -> (String, Arc<AtomicUsize>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1.0", listener.local_addr().unwrap());
    let ended = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&ended);
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let count = Arc::clone(&count);
            tokio::spawn(async move {
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    let Ok(byte) = stream.read_u8().await else {
                        return;
                    };
                    request.push(byte);
                }
                let start = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nfirst\r\n";
                stream.write_all(start).await.unwrap();
                match then {
                    Then::Break => {}
                    Then::Hang => {
                        let mut rest = Vec::new();
                        let _ = stream.read_to_end(&mut rest).await;
                        count.fetch_add(1, Ordering::SeqCst);
                    }
                    Then::Drip => {
                        for _ in 0..8 {
                            tokio::time::sleep(Duration::from_millis(100)).await;
                            stream.write_all(b"1\r\nx\r\n").await.unwrap();
                        }
                        stream.write_all(b"0\r\n\r\n").await.unwrap();
                    }
                }
            });
        }
    });
    (base, ended)
}

fn graph_at(base: &str, request_timeout: Duration) -> GraphClient<Arc<FakeTokens>> {
    let config = GraphConfig::default()
        .with_endpoint(GraphEndpoint::at(Url::parse(base).unwrap()).unwrap())
        .with_retry(common::quick_retry())
        .with_timeouts(Duration::from_secs(2), request_timeout);
    GraphClient::new(config, Arc::new(FakeTokens::default())).unwrap()
}

#[tokio::test]
async fn a_download_may_take_longer_than_a_request() {
    let (base, _) = odd_server(Then::Drip).await;
    let mut written = Vec::new();
    let mut totals = Vec::new();
    graph_at(&base, Duration::from_millis(400))
        .download_attachment(
            &message(MESSAGE),
            &file(),
            &mut written,
            NO_LIMIT,
            |progress| totals.push(progress.total),
        )
        .await
        .unwrap();
    assert_eq!(written, b"firstxxxxxxxx");
    assert!(totals.iter().all(Option::is_none), "no length was sent");
}

#[tokio::test]
async fn a_length_not_told_is_still_limited() {
    let (base, _) = odd_server(Then::Drip).await;
    let mut written = Vec::new();
    let error = graph_at(&base, Duration::from_secs(5))
        .download_attachment(&message(MESSAGE), &file(), &mut written, 7, |_| {})
        .await
        .unwrap_err();
    assert!(
        matches!(error, DownloadError::TooLarge { limit: 7 }),
        "{error:?}"
    );
    assert_eq!(written, b"firstxx");
}

#[tokio::test]
async fn a_download_that_breaks_or_stalls_ends() {
    for (then, kind) in [
        (Then::Break, ErrorKind::Offline),
        (Then::Hang, ErrorKind::ServiceUnavailable),
    ] {
        let (base, _) = odd_server(then).await;
        let error = graph_at(&base, Duration::from_millis(300))
            .download_attachment(
                &message(MESSAGE),
                &file(),
                &mut Vec::new(),
                NO_LIMIT,
                |_| {},
            )
            .await
            .unwrap_err();
        let DownloadError::Graph(error) = error else {
            panic!("{error:?}")
        };
        assert_eq!(error.kind(), kind, "{error:?}");
        assert!(!format!("{error:?}").contains("FAKE"), "{error:?}");
    }
}

#[tokio::test]
async fn dropping_a_download_ends_it_and_frees_its_place() {
    let (base, ended) = odd_server(Then::Hang).await;
    let graph = graph_at(&base, Duration::from_secs(30));
    // Two at once is what the mailbox allows; both hang, and a third waits for its turn.
    let start = || {
        let graph = graph.clone();
        let (tell, told) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            let mut tell = Some(tell);
            graph
                .download_attachment(
                    &message(MESSAGE),
                    &file(),
                    &mut Vec::new(),
                    NO_LIMIT,
                    |_| {
                        if let Some(tell) = tell.take() {
                            let _ = tell.send(());
                        }
                    },
                )
                .await
        });
        (task, told)
    };
    let (first, first_began) = start();
    let (second, second_began) = start();
    first_began.await.unwrap();
    second_began.await.unwrap();
    let (third, mut third_began) = start();
    assert!(
        tokio::time::timeout(Duration::from_millis(200), &mut third_began)
            .await
            .is_err(),
        "only two downloads at once"
    );
    first.abort();
    assert!(first.await.unwrap_err().is_cancelled());
    tokio::time::timeout(Duration::from_secs(5), third_began)
        .await
        .expect("the third takes the place of the first")
        .unwrap();
    assert_eq!(ended.load(Ordering::SeqCst), 1, "its connection is closed");
    for task in [second, third] {
        task.abort();
        let _ = task.await;
    }
}
