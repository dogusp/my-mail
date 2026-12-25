//! Drafts, answers, sending and attachments, against a fake Microsoft Graph. Above all: a send, a
//! copy or a creation whose answer is lost is never sent a second time.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::future::pending;
use std::io::Cursor;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use common::{FakeTokens, client, client_with, config, fixture, json, preferences, query};
use my_mail_graph::{
    AnswerKind, AttachmentId, AttachmentUpload, BodyContent, Draft, DraftKey, ErrorKind,
    GraphClient, GraphConfig, GraphEndpoint, GraphError, Importance, LARGEST_WHOLE, Mailbox,
    MessageField, MessageId, NewAttachment, SendState, TokenProblem,
};
use serde_json::{Value, json as value};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::sync::Notify;
use tokio::time::Instant;
use url::Url;
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const DRAFT: &str = "/v1.0/me/messages/AAkALgAAFAKE-draft=";
const SESSION: &str = "/api/v2.0/AttachmentSessions('AAkAFAKE')";

fn draft_id() -> MessageId {
    MessageId::from_stored("AAkALgAAFAKE-draft=").unwrap()
}

/// As if it had been compared just now.
fn soon() -> Instant {
    Instant::now() + my_mail_graph::CHECK_HOLDS
}

fn written() -> Draft {
    Draft {
        subject: "Lunch on Friday".into(),
        body: BodyContent::Html("<p>One o'clock?</p>".into()),
        to: vec![Mailbox {
            name: "Alex Example".into(),
            address: "alex@example.com".into(),
        }],
        cc: vec![],
        bcc: vec![],
        reply_to: vec![],
        importance: Importance::Normal,
        read_receipt: false,
    }
}

fn body(request: &Request) -> Value {
    serde_json::from_slice(&request.body).unwrap()
}

/// A server that takes each request whole and closes the connection without an answer.
async fn server_that_never_answers() -> (GraphClient<Arc<FakeTokens>>, Arc<AtomicUsize>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1.0", listener.local_addr().unwrap());
    let requests = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&requests);
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut read = Vec::new();
            let mut buffer = [0; 4096];
            while !read.windows(4).any(|end| end == b"\r\n\r\n") {
                let count = stream.read(&mut buffer).await.unwrap();
                assert_ne!(count, 0, "the request ended early");
                read.extend_from_slice(&buffer[..count]);
            }
            counted.fetch_add(1, Ordering::SeqCst);
            stream.shutdown().await.unwrap();
        }
    });
    let config = GraphConfig::default()
        .with_endpoint(GraphEndpoint::at(Url::parse(&base).unwrap()).unwrap())
        .with_retry(common::quick_retry());
    (
        GraphClient::new(config, Arc::new(FakeTokens::default())).unwrap(),
        requests,
    )
}

#[tokio::test]
async fn a_draft_is_created_with_its_key_and_an_id_that_stays() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1.0/me/messages"))
        .respond_with(json(201, fixture("draft-created.json", &server)))
        .expect(1)
        .mount(&server)
        .await;
    let key = DraftKey::new([1; 16]);
    let saved = client(&server)
        .create_draft(&key, &written())
        .await
        .unwrap();
    assert_eq!(saved.message.id, draft_id());
    assert!(saved.message.is_draft);
    // As in Microsoft's example, a new draft comes without its sender.
    assert!(saved.message.fields.contains(MessageField::Folder));
    assert!(!saved.message.fields.contains(MessageField::From));
    assert_eq!(saved.body.bcc[0].address, "sam@example.com");
    assert!(saved.internet_message_id.unwrap().starts_with("<FAKE0001@"));
    let request = &server.received_requests().await.unwrap()[0];
    assert_eq!(preferences(request), ["IdType=\"ImmutableId\""]);
    let sent = body(request);
    assert_eq!(sent["subject"], "Lunch on Friday");
    assert_eq!(
        sent["singleValueExtendedProperties"][0]["value"],
        key.as_str()
    );
    assert!(
        sent["singleValueExtendedProperties"][0]["id"]
            .as_str()
            .unwrap()
            .starts_with("String {")
    );
}

#[tokio::test]
async fn an_empty_page_does_not_say_that_a_draft_is_not_there() {
    let server = MockServer::start().await;
    let list = |items: &str, next: &str| {
        let next = format!("{}/me/messages?$skip={next}", common::base(&server));
        json(
            200,
            format!(r#"{{"value":[{items}],"@odata.nextLink":"{next}"}}"#),
        )
    };
    let key = DraftKey::new([3; 16]);
    let there = fixture("draft-created.json", &server);
    for (skip, answer) in [("1", list("", "2")), ("2", list(&there, "3"))] {
        Mock::given(method("GET"))
            .and(query_param("$skip", skip))
            .respond_with(answer)
            .with_priority(1)
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .respond_with(list("", "1"))
        .mount(&server)
        .await;
    // A creation whose answer is lost finds it the same way, and makes no second one.
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(504))
        .expect(1)
        .mount(&server)
        .await;
    let client = client(&server);
    let found = client.find_draft(&key).await.unwrap().unwrap();
    assert!(found.message.id == draft_id() && found.is_looked_up);
    let made = client.create_draft(&key, &written()).await.unwrap();
    assert_eq!(made.message.id, draft_id());
    for request in server.received_requests().await.unwrap() {
        assert_eq!(preferences(&request), ["IdType=\"ImmutableId\""]);
    }
}

#[tokio::test]
async fn pages_that_go_in_circles_do_not_say_that_a_draft_is_not_there() {
    let server = MockServer::start().await;
    let next = format!("{}/me/messages?$skip=1", common::base(&server));
    let empty = format!(r#"{{"value":[],"@odata.nextLink":"{next}"}}"#);
    Mock::given(method("GET"))
        .respond_with(json(200, empty))
        .mount(&server)
        .await;
    let client = client(&server);
    let key = DraftKey::new([4; 16]);
    let error = common::in_time(client.find_draft(&key)).await.unwrap_err();
    assert!(matches!(error, GraphError::EndlessRound));
}

#[tokio::test]
async fn a_draft_whose_answer_was_lost_is_found_by_its_key() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(504))
        .expect(1)
        .mount(&server)
        .await;
    let found = format!(
        r#"{{"value":[{}]}}"#,
        fixture("draft-created.json", &server)
    );
    let looked = AtomicUsize::new(0);
    // Not there at the first look.
    Mock::given(method("GET"))
        .and(path("/v1.0/me/messages"))
        .respond_with(move |_: &Request| {
            json(
                200,
                if looked.fetch_add(1, Ordering::SeqCst) == 0 {
                    r#"{"value":[]}"#.to_owned()
                } else {
                    found.clone()
                },
            )
        })
        .expect(2)
        .mount(&server)
        .await;
    let key = DraftKey::new([2; 16]);
    let saved = client(&server)
        .create_draft(&key, &written())
        .await
        .unwrap();
    assert_eq!(saved.message.id, draft_id());
    let requests = server.received_requests().await.unwrap();
    let (_, filter) = query(&requests[1])
        .into_iter()
        .find(|(name, _)| name == "$filter")
        .unwrap();
    let property = body(&requests[0])["singleValueExtendedProperties"][0]["id"].clone();
    assert_eq!(
        filter,
        format!(
            "singleValueExtendedProperties/Any(ep: ep/id eq '{}' and ep/value eq '{}')",
            property.as_str().unwrap(),
            key.as_str()
        )
    );
}

#[tokio::test]
async fn a_draft_that_is_not_found_stays_in_doubt() {
    for look in [
        json(200, r#"{"value":[]}"#.into()),
        ResponseTemplate::new(403),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(500))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .respond_with(look)
            .mount(&server)
            .await;
        let error = client(&server)
            .create_draft(&DraftKey::new([3; 16]), &written())
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
    }
}

#[tokio::test]
async fn answers_and_forwards_come_with_the_quoted_original() {
    let server = MockServer::start().await;
    for verb in ["createReply", "createReplyAll", "createForward"] {
        Mock::given(method("POST"))
            .and(path(format!("/v1.0/me/messages/original/{verb}")))
            .and(header("content-length", "0"))
            .respond_with(json(201, fixture("draft-created.json", &server)))
            .expect(1)
            .mount(&server)
            .await;
    }
    let graph = client(&server);
    let original = MessageId::from_stored("original").unwrap();
    for kind in [AnswerKind::Reply, AnswerKind::ReplyAll, AnswerKind::Forward] {
        let saved = graph.create_answer(&original, kind).await.unwrap();
        assert!(matches!(&saved.body.content, BodyContent::Html(html) if html.contains("One")));
    }
    assert_eq!(
        preferences(&server.received_requests().await.unwrap()[0]),
        [
            "IdType=\"ImmutableId\"",
            "outlook.body-content-type=\"html\""
        ]
    );
}

#[tokio::test]
async fn a_draft_is_updated_and_thrown_away() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(DRAFT))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{DRAFT}/move")))
        .respond_with(json(404, fixture("error-item-not-found.json", &server)))
        .expect(1)
        .mount(&server)
        .await;
    let graph = client(&server);
    graph.update_draft(&draft_id(), &written()).await.unwrap();
    graph.discard_draft(&draft_id()).await.unwrap();
    let requests = server.received_requests().await.unwrap();
    assert_eq!(body(&requests[0])["body"]["contentType"], "html");
    assert_eq!(
        body(&requests[1]),
        value!({"destinationId": "deleteditems"})
    );
}

#[tokio::test]
async fn sending_is_accepted_or_refused() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("{DRAFT}/send")))
        .and(header("content-length", "0"))
        .respond_with(ResponseTemplate::new(202))
        .expect(1)
        .mount(&server)
        .await;
    client(&server)
        .send_draft(&draft_id(), soon())
        .await
        .unwrap();
    for (status, code, kind) in [
        (400, "ErrorInvalidRecipients", ErrorKind::InvalidRecipients),
        (400, "ErrorMessageSizeExceeded", ErrorKind::TooLarge),
        (413, "", ErrorKind::TooLarge),
        (403, "ErrorSubmissionQuotaExceeded", ErrorKind::SendingLimit),
        (403, "ErrorSendAsDenied", ErrorKind::AccessDenied),
        (404, "ErrorItemNotFound", ErrorKind::NotFound),
        (507, "ErrorQuotaExceeded", ErrorKind::OutcomeUnknown),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(json(
                status,
                value!({"error": {"code": code, "message": "SECRET alex@example.com"}}).to_string(),
            ))
            .expect(1)
            .mount(&server)
            .await;
        let error = client(&server)
            .send_draft(&draft_id(), soon())
            .await
            .unwrap_err();
        assert_eq!(error.kind(), kind, "{code}");
        assert!(!format!("{error} {error:?}").contains("SECRET"));
    }
}

/// The wait, or a new sign-in, may have been long: whoever asked compares the draft again first.
#[tokio::test]
async fn a_send_or_move_that_was_turned_away_is_not_repeated() {
    for verb in ["send", "move"] {
        for (answer, kind) in [
            (429, ErrorKind::Throttled),
            (509, ErrorKind::Throttled),
            (401, ErrorKind::Throttled),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("POST"))
                .and(path(format!("{DRAFT}/{verb}")))
                .respond_with(ResponseTemplate::new(answer).insert_header("Retry-After", "0"))
                .expect(1)
                .mount(&server)
                .await;
            let tokens = Arc::new(FakeTokens::default());
            let graph = client_with(&server, tokens.clone());
            let error = match verb {
                "send" => graph.send_draft(&draft_id(), soon()).await,
                _ => graph.discard_draft(&draft_id()).await,
            }
            .unwrap_err();
            assert_eq!(error.kind(), kind, "{verb} {answer}: {error:?}");
            // The next one has another token.
            assert_eq!(tokens.rejected().len(), usize::from(answer == 401));
        }
    }
}

/// During the wait another device may have written on it: whoever repeats it compares it first.
#[tokio::test]
async fn writing_a_draft_is_not_repeated() {
    for answer in [429, 509, 401, 408, 500, 502, 503, 504] {
        let server = MockServer::start().await;
        Mock::given(method("PATCH"))
            .and(path(DRAFT))
            .respond_with(ResponseTemplate::new(answer).insert_header("Retry-After", "0"))
            .expect(1)
            .mount(&server)
            .await;
        let written = client(&server).update_draft(&draft_id(), &written()).await;
        assert!(written.is_err(), "{answer}");
    }
}

/// What the answer says is how the draft was after this request, whatever happens to it later.
#[tokio::test]
async fn writing_a_draft_tells_how_it_left_it() {
    let saved = r#"{"id":"AAMkAFAKE-draft=","isDraft":true,"subject":"S",
        "body":{"contentType":"html","content":"<html>as kept</html>"},
        "bccRecipients":[{"emailAddress":{"address":"b@example.com"}}]}"#;
    for (answer, told) in [
        (json(200, saved.into()), true),
        (json(200, r#"{"id":"AAMkAFAKE-draft="}"#.into()), false),
        (json(200, "<html>".into()), false),
        (ResponseTemplate::new(204), false),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("PATCH"))
            .and(path(DRAFT))
            .respond_with(answer)
            .expect(1)
            .mount(&server)
            .await;
        let left = client(&server)
            .update_draft(&draft_id(), &written())
            .await
            .unwrap();
        assert_eq!(left.is_some(), told);
        if let Some(left) = left {
            assert_eq!(
                left.body.content,
                BodyContent::Html("<html>as kept</html>".into())
            );
            assert_eq!(left.body.bcc.len(), 1);
            assert!(!left.is_looked_up);
        }
    }
}

/// What a sending needs is there before the draft is compared: a token that takes long to renew, and requests
/// that take all the mailbox has, come before that and not in between.
/// The text and the addresses are two requests. Another device adds a recipient in between.
#[tokio::test]
async fn a_message_is_read_as_it_was_at_one_moment() {
    let server = MockServer::start().await;
    let whole = |minute: u32, people: usize| {
        let draft = fixture("draft-created.json", &server);
        let mut message: Value = serde_json::from_str(&draft).unwrap();
        message["lastModifiedDateTime"] = value!(format!("2026-12-22T10:{minute:02}:00Z"));
        let one = message["toRecipients"][0].clone();
        message["toRecipients"] = vec![one; people].into();
        message
    };
    let (before, after) = (whole(1, 1), whole(2, 2));
    // How often the addresses are behind the text: once, always; or the message is gone.
    for (behind, is_gone) in [(1, false), (usize::MAX, false), (0, true)] {
        server.reset().await;
        let asked = Arc::new(AtomicUsize::new(0));
        let (count, before, after) = (Arc::clone(&asked), before.clone(), after.clone());
        Mock::given(method("GET"))
            .and(path(DRAFT))
            .respond_with(move |request: &Request| {
                if is_gone {
                    return ResponseTemplate::new(404);
                }
                let is_text = query(request)
                    .iter()
                    .any(|(_, all)| all.starts_with("body,"));
                let is_behind = !is_text && count.fetch_add(1, Ordering::SeqCst) < behind;
                ResponseTemplate::new(200).set_body_json(if is_behind { &before } else { &after })
            })
            .mount(&server)
            .await;
        let read = client(&server).whole_message(&draft_id()).await;
        match (behind, read) {
            (0, read) => assert!(read.unwrap().is_none()),
            (1, read) => {
                let (record, body) = read.unwrap().unwrap();
                assert_eq!(record.modified_at, body.modified_at);
                assert_eq!(record.to.len(), 2);
                assert_eq!(asked.load(Ordering::SeqCst), 2);
            }
            (_, read) => {
                assert!(matches!(read, Err(GraphError::CheckAgain)), "{read:?}");
                assert_eq!(asked.load(Ordering::SeqCst), 3);
            }
        }
    }
}

#[tokio::test]
async fn what_is_in_hand_waits_for_nothing() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("{DRAFT}/slow")))
        .respond_with(json(200, "{}".into()).set_delay(Duration::from_secs(5)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(json(200, r#"{"id":"x","isDraft":true}"#.into()))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(202))
        .expect(1)
        .mount(&server)
        .await;
    let tokens = Arc::new(FakeTokens::default());
    let config = config(&server).with_max_concurrent_requests(2);
    let graph = GraphClient::new(config, tokens.clone()).unwrap();
    let ready = graph.in_hand().await.unwrap();
    assert_eq!(tokens.asked(), 1);
    // Another one takes the only slot that is left, and none would get a token.
    let slow = MessageId::from_stored("AAkALgAAFAKE-draft=/slow").unwrap();
    let other = tokio::spawn({
        let graph = graph.clone();
        async move { graph.send_state(&slow).await }
    });
    while server.received_requests().await.unwrap().is_empty() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    *tokens.fail.lock().unwrap() = Some(TokenProblem::Offline);
    let began = Instant::now();
    // Its own requests may be asked for at once; they go one after the other.
    let id = draft_id();
    let looks = tokio::try_join!(ready.send_state(&id), ready.send_state(&id));
    assert_eq!(
        looks.unwrap(),
        (SendState::StillDraft, SendState::StillDraft)
    );
    ready.send_draft(&id, soon()).await.unwrap();
    assert!(began.elapsed() < Duration::from_secs(3));
    other.abort();
    // The slot is free again when it is dropped: one more would never get its turn.
    drop(ready);
    *tokens.fail.lock().unwrap() = None;
    let _ = other.await;
    let both = tokio::join!(graph.in_hand(), graph.in_hand());
    assert!(both.0.is_ok() && both.1.is_ok());
}

/// The one in hand was revoked: the look takes another, and what rests on a look is not repeated.
#[tokio::test]
async fn a_refused_token_in_hand_is_replaced() {
    let server = MockServer::start().await;
    Mock::given(header("authorization", "Bearer token-1"))
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(header("authorization", "Bearer token-2"))
        .and(method("GET"))
        .respond_with(json(200, r#"{"id":"x","isDraft":true}"#.into()))
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(header("authorization", "Bearer token-2"))
        .and(method("POST"))
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&server)
        .await;
    let tokens = Arc::new(FakeTokens::default());
    let ready = client_with(&server, tokens.clone())
        .in_hand()
        .await
        .unwrap();
    for _ in 0..2 {
        let state = ready.send_state(&draft_id()).await.unwrap();
        assert_eq!(state, SendState::StillDraft);
    }
    let error = ready.send_draft(&draft_id(), soon()).await.unwrap_err();
    assert!(matches!(error, GraphError::CheckAgain), "{error:?}");
    assert_eq!(tokens.rejected(), ["token-1", "token-2"]);
}

/// Nothing is in hand without a token, or while Microsoft asks for a long wait.
#[tokio::test]
async fn nothing_is_in_hand_when_something_is_missing() {
    let server = MockServer::start().await;
    let tokens = Arc::new(FakeTokens::failing(TokenProblem::SignInAgain));
    let missing = client_with(&server, tokens).in_hand().await.unwrap_err();
    assert_eq!(missing.kind(), ErrorKind::SignInAgain);
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "60"))
        .expect(1)
        .mount(&server)
        .await;
    let graph = client(&server);
    let ready = graph.in_hand().await.unwrap();
    graph.send_draft(&draft_id(), soon()).await.unwrap_err();
    for paused in [
        graph.in_hand().await.map(drop),
        ready.send_draft(&draft_id(), soon()).await,
    ] {
        let paused = paused.unwrap_err();
        assert!(
            matches!(paused, GraphError::MailboxPaused { .. }),
            "{paused:?}"
        );
    }
}

/// The look was too long ago: nothing goes.
#[tokio::test]
async fn a_send_after_its_moment_does_not_go() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(202))
        .expect(0)
        .mount(&server)
        .await;
    let graph = client(&server);
    let late = Instant::now() - Duration::from_millis(1);
    let error = graph.send_draft(&draft_id(), late).await.unwrap_err();
    assert!(matches!(error, GraphError::CheckAgain), "{error:?}");
}

#[tokio::test]
async fn a_send_in_doubt_is_never_sent_again() {
    for status in [408, 500, 501, 502, 503, 504, 507, 520, 598] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(status).insert_header("Retry-After", "0"))
            .expect(1)
            .mount(&server)
            .await;
        let error = client(&server)
            .send_draft(&draft_id(), soon())
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::OutcomeUnknown, "{status}");
        assert_eq!(error.service_error().unwrap().status(), status);
    }
    // The connection breaks after the request.
    let (graph, requests) = server_that_never_answers().await;
    let error = graph.send_draft(&draft_id(), soon()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
    assert_eq!(error.underlying().kind(), ErrorKind::Offline, "{error:?}");
    assert_eq!(requests.load(Ordering::SeqCst), 1);
    // No answer in time.
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(202).set_delay(Duration::from_secs(5)))
        .expect(1)
        .mount(&server)
        .await;
    let config = config(&server).with_timeouts(Duration::from_secs(1), Duration::from_millis(200));
    let graph = GraphClient::new(config, Arc::new(FakeTokens::default())).unwrap();
    let error = graph.send_draft(&draft_id(), soon()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
}

#[tokio::test]
async fn a_send_without_a_connection_was_not_sent() {
    let closed = tokio::net::TcpSocket::new_v4().unwrap();
    closed.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let base = format!("http://{}/v1.0", closed.local_addr().unwrap());
    let config = GraphConfig::default()
        .with_endpoint(GraphEndpoint::at(Url::parse(&base).unwrap()).unwrap());
    let graph = GraphClient::new(config, Arc::new(FakeTokens::default())).unwrap();
    let error = graph.send_draft(&draft_id(), soon()).await.unwrap_err();
    assert!(matches!(error, GraphError::Offline(_)), "{error:?}");
}

#[tokio::test]
async fn a_send_in_doubt_is_settled_by_looking() {
    let draft = || json(200, r#"{"id":"x","isDraft":true}"#.into());
    let sent = || json(200, r#"{"id":"x","isDraft":false}"#.into());
    let server = MockServer::start().await;
    let gone = || json(404, fixture("error-item-not-found.json", &server));
    for (looks, state) in [
        (vec![sent()], SendState::Sent),
        (vec![draft(), gone(), sent()], SendState::Sent),
        (vec![draft()], SendState::StillDraft),
        (vec![gone()], SendState::Gone),
    ] {
        let server = MockServer::start().await;
        let count = AtomicUsize::new(0);
        Mock::given(method("GET"))
            .and(path(DRAFT))
            .respond_with(move |_: &Request| {
                let look = count.fetch_add(1, Ordering::SeqCst);
                looks[look.min(looks.len() - 1)].clone()
            })
            .mount(&server)
            .await;
        let settled = client(&server)
            .settle_send(&draft_id(), Duration::from_millis(200))
            .await
            .unwrap();
        assert_eq!(settled, state);
    }
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(json(200, r#"{"id":"x"}"#.into()))
        .mount(&server)
        .await;
    assert!(matches!(
        client(&server).send_state(&draft_id()).await,
        Err(GraphError::UnexpectedResponse { .. })
    ));
}

// Attachments.

/// The message is a draft whenever that is asked.
async fn is_a_draft(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path(DRAFT))
        .and(query_param("$select", "isDraft"))
        .respond_with(json(200, r#"{"isDraft":true}"#.into()))
        .mount(server)
        .await;
}

async fn drafts() -> MockServer {
    let server = MockServer::start().await;
    is_a_draft(&server).await;
    server
}

/// The requests that do something.
async fn done(server: &MockServer) -> Vec<Request> {
    let mut requests = server.received_requests().await.unwrap();
    requests.retain(|request| request.method.as_str() != "GET");
    requests
}

fn upload(size: usize) -> (AttachmentUpload, Cursor<Vec<u8>>) {
    let content: Vec<u8> = (0..size)
        .map(|index| u8::try_from(index % 251).unwrap())
        .collect();
    let file = NewAttachment {
        name: "Plan.pdf".into(),
        media_type: Some("application/pdf".into()),
        size: u64::try_from(size).unwrap(),
        content_id: None,
    };
    (
        AttachmentUpload::new(draft_id(), file).unwrap(),
        Cursor::new(content),
    )
}

#[tokio::test]
async fn a_small_file_goes_in_one_request() {
    let server = drafts().await;
    Mock::given(method("POST"))
        .and(path(format!("{DRAFT}/attachments")))
        .respond_with(json(201, r#"{"id":"AAkAFAKE-attachment="}"#.into()))
        .expect(1)
        .mount(&server)
        .await;
    let file = NewAttachment {
        name: "logo.png".into(),
        media_type: Some("image/png".into()),
        size: 3,
        content_id: Some("logo@my-mail".into()),
    };
    let mut upload = AttachmentUpload::new(draft_id(), file).unwrap();
    let mut told = Vec::new();
    let id = client(&server)
        .attach(
            &mut upload,
            &mut Cursor::new(b"abc".to_vec()),
            |sent| told.push(sent),
            pending(),
        )
        .await
        .unwrap();
    assert_eq!(id.unwrap().as_str(), "AAkAFAKE-attachment=");
    assert_eq!(told, [3]);
    assert_eq!(
        body(&done(&server).await[0]),
        value!({
            "@odata.type": "#microsoft.graph.fileAttachment",
            "name": "logo.png",
            "contentType": "image/png",
            "contentBytes": "YWJj",
            "isInline": true,
            "contentId": "logo@my-mail"
        })
    );
}

#[tokio::test]
async fn a_small_file_whose_answer_is_lost_is_not_attached_twice() {
    let server = drafts().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(502))
        .expect(1)
        .mount(&server)
        .await;
    let (mut upload, mut source) = upload(10);
    let error = client(&server)
        .attach(&mut upload, &mut source, |_| {}, pending())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
}

/// The server upload sessions lead to: it keeps what it is sent, and can be told how to answer
/// the next ranges.
struct Uploads {
    server: MockServer,
    kept: Arc<Mutex<Vec<u8>>>,
    /// Answers given before the usual ones, and whether what came with them is kept.
    script: Arc<Mutex<Vec<(ResponseTemplate, bool)>>>,
}

impl Uploads {
    async fn start(sessions: u64) -> Self {
        let server = drafts().await;
        let session = fixture("upload-session.json", &server).replace(
            "{{upload}}",
            &format!("{}{SESSION}?authtoken=SECRET", server.uri()),
        );
        Mock::given(method("POST"))
            .and(path(format!("{DRAFT}/attachments/createUploadSession")))
            .and(header("authorization", "Bearer token-1"))
            .respond_with(json(201, session))
            .expect(sessions)
            .mount(&server)
            .await;
        let uploads = Self {
            server,
            kept: Arc::default(),
            script: Arc::default(),
        };
        let (kept, script) = (Arc::clone(&uploads.kept), Arc::clone(&uploads.script));
        Mock::given(method("PUT"))
            .and(path(SESSION))
            .respond_with(move |request: &Request| {
                let mut script = script.lock().unwrap();
                let scripted = if script.is_empty() {
                    None
                } else {
                    Some(script.remove(0))
                };
                let mut kept = kept.lock().unwrap();
                let range = request.headers["content-range"]
                    .to_str()
                    .unwrap()
                    .to_owned();
                let (range, size) = range
                    .strip_prefix("bytes ")
                    .and_then(|range| range.split_once('/'))
                    .unwrap();
                let (start, end) = range.split_once('-').unwrap();
                let (start, end): (usize, usize) = (start.parse().unwrap(), end.parse().unwrap());
                assert_eq!(request.body.len(), end - start + 1);
                assert_eq!(request.headers["content-type"], "application/octet-stream");
                let taken = scripted.as_ref().is_none_or(|(_, keep)| *keep);
                if taken && start <= kept.len() {
                    kept.truncate(start);
                    kept.extend_from_slice(&request.body);
                }
                if let Some((answer, _)) = scripted {
                    return answer;
                }
                if kept.len() == size.parse::<usize>().unwrap() {
                    ResponseTemplate::new(201).insert_header(
                        "Location",
                        "https://outlook.example/Messages('m')/Attachments('AAkAFAKE-big%3D')",
                    )
                } else {
                    json(
                        200,
                        value!({"nextExpectedRanges": [kept.len().to_string()]}).to_string(),
                    )
                }
            })
            .mount(&uploads.server)
            .await;
        uploads
    }

    fn answer_first(&self, answers: impl IntoIterator<Item = (ResponseTemplate, bool)>) {
        *self.script.lock().unwrap() = answers.into_iter().collect();
    }

    async fn count(&self, verb: &str) -> usize {
        self.server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|request| request.method.as_str() == verb)
            .count()
    }
}

const FIVE_MB: usize = 5 * 1024 * 1024;

#[tokio::test]
async fn a_large_file_goes_up_in_ranges_without_the_token() {
    let uploads = Uploads::start(1).await;
    let (mut upload, mut source) = upload(FIVE_MB);
    let mut told = Vec::new();
    let id = client(&uploads.server)
        .attach(&mut upload, &mut source, |sent| told.push(sent), pending())
        .await
        .unwrap();
    assert_eq!(
        id, None,
        "the id in Location may have another form than the list's"
    );
    assert_eq!(told, [2_097_152, 4_194_304, 5_242_880]);
    assert_eq!(*uploads.kept.lock().unwrap(), *source.get_ref());
    let requests = done(&uploads.server).await;
    assert_eq!(
        body(&requests[0]),
        value!({"AttachmentItem": {
            "attachmentType": "file",
            "name": "Plan.pdf",
            "size": FIVE_MB,
            "contentType": "application/pdf"
        }})
    );
    for range in &requests[1..] {
        assert_eq!(range.method.as_str(), "PUT");
        assert!(!range.headers.contains_key("authorization"));
    }
}

#[tokio::test]
async fn a_broken_range_is_sent_again_from_where_the_server_says() {
    let uploads = Uploads::start(1).await;
    uploads.answer_first([
        // Kept, but the answer is lost; then throttled; then a server that has less than it said.
        (ResponseTemplate::new(502), true),
        (
            ResponseTemplate::new(429).insert_header("Retry-After", "0"),
            false,
        ),
        (
            json(200, r#"{"nextExpectedRanges":["1048576"]}"#.into()),
            true,
        ),
    ]);
    let (mut upload, mut source) = upload(FIVE_MB);
    client(&uploads.server)
        .attach(&mut upload, &mut source, |_| {}, pending())
        .await
        .unwrap();
    assert_eq!(*uploads.kept.lock().unwrap(), *source.get_ref());
}

#[tokio::test]
async fn an_upload_goes_on_after_a_failure() {
    let uploads = Uploads::start(1).await;
    let busy = || (ResponseTemplate::new(503), false);
    let first = (
        json(200, r#"{"nextExpectedRanges":["2097152"]}"#.into()),
        true,
    );
    uploads.answer_first([first, busy(), busy(), busy(), busy()]);
    let (mut upload, mut source) = upload(FIVE_MB);
    let graph = client(&uploads.server);
    let error = graph
        .attach(&mut upload, &mut source, |_| {}, pending())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ServiceUnavailable);
    assert_eq!(upload.sent(), 2_097_152);
    assert!(!format!("{upload:?} {error:?}").contains("SECRET"));
    let mut told = Vec::new();
    graph
        .attach(&mut upload, &mut source, |sent| told.push(sent), pending())
        .await
        .unwrap();
    assert_eq!(told, [4_194_304, 5_242_880]);
    assert_eq!(*uploads.kept.lock().unwrap(), *source.get_ref());
}

#[tokio::test]
async fn a_session_that_ended_is_opened_again_but_not_for_ever() {
    let uploads = Uploads::start(2).await;
    let first = (
        json(200, r#"{"nextExpectedRanges":["2097152"]}"#.into()),
        true,
    );
    uploads.answer_first([first, (ResponseTemplate::new(404), false)]);
    let (mut large, mut source) = upload(FIVE_MB);
    client(&uploads.server)
        .attach(&mut large, &mut source, |_| {}, pending())
        .await
        .unwrap();
    assert_eq!(*uploads.kept.lock().unwrap(), *source.get_ref());

    let uploads = Uploads::start(3).await;
    uploads.answer_first((0..3).map(|_| (ResponseTemplate::new(401), false)));
    let (mut large, mut source) = upload(FIVE_MB);
    let error = client(&uploads.server)
        .attach(&mut large, &mut source, |_| {}, pending())
        .await
        .unwrap_err();
    assert!(matches!(error, GraphError::Rejected(_)), "{error:?}");
}

#[tokio::test]
async fn a_last_range_in_doubt_never_attaches_twice() {
    let uploads = Uploads::start(1).await;
    let next = |at: &str| {
        (
            json(200, value!({ "nextExpectedRanges": [at] }).to_string()),
            true,
        )
    };
    // Attached, the answer lost, and the session gone with it.
    uploads.answer_first([
        next("2097152"),
        next("4194304"),
        (ResponseTemplate::new(504), true),
        (ResponseTemplate::new(404), false),
        // Asked again later.
        (ResponseTemplate::new(404), false),
    ]);
    let (mut upload, mut source) = upload(FIVE_MB);
    let graph = client(&uploads.server);
    for _ in 0..2 {
        let error = graph
            .attach(&mut upload, &mut source, |_| {}, pending())
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::OutcomeUnknown, "{error:?}");
    }
    assert_eq!(uploads.count("PUT").await, 5);
}

#[tokio::test]
async fn an_upload_that_does_not_get_on_ends() {
    let uploads = Uploads::start(1).await;
    uploads.answer_first(
        (0..10).map(|_| (json(200, r#"{"nextExpectedRanges":["0"]}"#.into()), false)),
    );
    let (mut large, mut source) = upload(FIVE_MB);
    let error = client(&uploads.server)
        .attach(&mut large, &mut source, |_| {}, pending())
        .await
        .unwrap_err();
    assert!(matches!(error, GraphError::UnexpectedResponse { .. }));
    assert_eq!(uploads.count("PUT").await, 4);
}

#[tokio::test]
async fn a_file_over_the_mailboxs_limit_is_said() {
    let server = drafts().await;
    Mock::given(method("POST"))
        .respond_with(json(
            400,
            r#"{"error":{"code":"ErrorAttachmentSizeLimitExceeded","message":"x"}}"#.into(),
        ))
        .expect(1)
        .mount(&server)
        .await;
    let (mut large, mut source) = upload(FIVE_MB);
    let error = client(&server)
        .attach(&mut large, &mut source, |_| {}, pending())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::TooLarge);
}

#[tokio::test]
async fn a_file_between_the_two_megabytes_goes_the_way_graph_takes_it() {
    let server = drafts().await;
    Mock::given(method("POST"))
        .and(path(format!("{DRAFT}/attachments/createUploadSession")))
        .respond_with(json(
            400,
            fixture("error-attachment-too-small.json", &server),
        ))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{DRAFT}/attachments")))
        .respond_with(json(201, r#"{"id":"a-1"}"#.into()))
        .expect(1)
        .mount(&server)
        .await;
    let (mut upload, mut source) = upload(3_000_000);
    client(&server)
        .attach(&mut upload, &mut source, |_| {}, pending())
        .await
        .unwrap();
}

#[tokio::test]
async fn an_upload_address_that_is_not_safe_is_not_used() {
    for address in [
        "ftp://127.0.0.1/x",
        "https://user:pw@outlook.example/x",
        "not an address",
    ] {
        let server = drafts().await;
        Mock::given(method("POST"))
            .respond_with(json(
                201,
                fixture("upload-session.json", &server).replace("{{upload}}", address),
            ))
            .mount(&server)
            .await;
        let (mut upload, mut source) = upload(FIVE_MB);
        let error = client(&server)
            .attach(&mut upload, &mut source, |_| {}, pending())
            .await
            .unwrap_err();
        assert!(
            matches!(
                error,
                GraphError::ForeignLink | GraphError::UnexpectedResponse { .. }
            ),
            "{error:?}"
        );
    }
}

#[tokio::test]
async fn a_cancelled_upload_deletes_its_session() {
    let uploads = Uploads::start(1).await;
    Mock::given(method("DELETE"))
        .and(path(SESSION))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&uploads.server)
        .await;
    let (mut upload, mut source) = upload(FIVE_MB);
    let cancel = Notify::new();
    let error = client(&uploads.server)
        .attach(
            &mut upload,
            &mut source,
            |_| cancel.notify_one(),
            cancel.notified(),
        )
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert_eq!(uploads.count("PUT").await, 1);
    assert_eq!(upload.sent(), 0);
}

#[tokio::test]
async fn cancelling_at_the_last_moment_removes_the_attachment() {
    let server = drafts().await;
    let arrived = Arc::new(Notify::new());
    let seen = Arc::clone(&arrived);
    Mock::given(method("POST"))
        .respond_with(move |_: &Request| {
            seen.notify_one();
            json(201, r#"{"id":"a-1"}"#.into()).set_delay(Duration::from_millis(200))
        })
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path(format!("{DRAFT}/attachments/a-1")))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let (mut upload, mut source) = upload(100);
    let error = client(&server)
        .attach(&mut upload, &mut source, |_| {}, arrived.notified())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
}

#[tokio::test]
async fn a_file_that_shrank_is_not_attached() {
    let server = drafts().await;
    let (mut upload, _) = upload(100);
    let error = client(&server)
        .attach(
            &mut upload,
            &mut Cursor::new(vec![0; 50]),
            |_| {},
            pending(),
        )
        .await
        .unwrap_err();
    assert!(matches!(error, GraphError::AttachmentRead(_)));
    assert_eq!(server.received_requests().await.unwrap().len(), 0);
}

/// A small file whose `POST` is answered late, so that `cancel` ends while it is on its way, and a
/// clean-up that is answered with `clean_up`.
async fn cancelled_too_late(clean_up: u16) -> (MockServer, Arc<Notify>) {
    let server = drafts().await;
    let arrived = Arc::new(Notify::new());
    let seen = Arc::clone(&arrived);
    Mock::given(method("POST"))
        .respond_with(move |_: &Request| {
            seen.notify_one();
            json(201, r#"{"id":"a-1"}"#.into()).set_delay(Duration::from_millis(200))
        })
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .respond_with(ResponseTemplate::new(clean_up))
        .mount(&server)
        .await;
    (server, arrived)
}

async fn count(server: &MockServer, verb: &str) -> usize {
    let requests = server.received_requests().await.unwrap();
    requests
        .iter()
        .filter(|request| request.method.as_str() == verb)
        .count()
}

#[tokio::test]
async fn a_failed_clean_up_never_attaches_a_second_copy() {
    let (server, arrived) = cancelled_too_late(503).await;
    let graph = client(&server);
    let (mut upload, mut source) = upload(100);
    let error = graph
        .attach(&mut upload, &mut source, |_| {}, arrived.notified())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown, "{error:?}");
    // The first copy has to go before the file is sent again, and it does not.
    let error = graph
        .attach(&mut upload, &mut source, |_| {}, pending())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown, "{error:?}");
    assert_eq!(count(&server, "POST").await, 1);
    assert_eq!(upload.leftover().unwrap().as_str(), "a-1");
    // Then it does, and the file is sent once more.
    server.reset().await;
    is_a_draft(&server).await;
    Mock::given(method("DELETE"))
        .and(path(format!("{DRAFT}/attachments/a-1")))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(json(201, r#"{"id":"a-2"}"#.into()))
        .expect(1)
        .mount(&server)
        .await;
    let id = graph
        .attach(&mut upload, &mut source, |_| {}, pending())
        .await
        .unwrap();
    assert_eq!(id, AttachmentId::from_stored("a-2"));
    assert_eq!(upload.leftover(), None);
}

#[tokio::test]
async fn a_large_file_with_a_failed_clean_up_opens_no_second_session() {
    let uploads = Uploads::start(1).await;
    let last = Arc::new(Notify::new());
    let attached = ResponseTemplate::new(201)
        .insert_header("Location", "https://x/Attachments('big')")
        .set_delay(Duration::from_millis(200));
    let next = |at: &str| {
        (
            json(200, value!({ "nextExpectedRanges": [at] }).to_string()),
            true,
        )
    };
    uploads.answer_first([next("2097152"), next("4194304"), (attached, true)]);
    Mock::given(method("DELETE"))
        .respond_with(json(
            409,
            r#"{"error":{"code":"ErrorIrresolvableConflict"}}"#.into(),
        ))
        .mount(&uploads.server)
        .await;
    let (mut large, mut source) = upload(FIVE_MB);
    let ended = Arc::clone(&last);
    // An async block, which may not be polled after it ended.
    let cancel = async move {
        ended.notified().await;
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let error = client(&uploads.server)
        .attach(
            &mut large,
            &mut source,
            |sent| {
                if sent == 4_194_304 {
                    last.notify_one();
                }
            },
            cancel,
        )
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown, "{error:?}");
    assert_eq!(uploads.count("PUT").await, 3);
}

#[tokio::test]
async fn an_attachment_in_doubt_is_not_sent_again_unchecked() {
    let server = drafts().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(502))
        .mount(&server)
        .await;
    let (mut upload, mut source) = upload(10);
    let graph = client(&server);
    for _ in 0..2 {
        let error = graph
            .attach(&mut upload, &mut source, |_| {}, pending())
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
        assert_eq!(error.service_error().unwrap().status(), 502);
    }
    // Cancelling it now does not make it certain.
    let error = graph
        .attach(&mut upload, &mut source, |_| {}, async {})
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
    assert_eq!(count(&server, "POST").await, 1);
    // Looked: it is not there.
    upload.is_not_attached();
    server.reset().await;
    is_a_draft(&server).await;
    Mock::given(method("POST"))
        .respond_with(json(201, r#"{"id":"a-1"}"#.into()))
        .expect(1)
        .mount(&server)
        .await;
    graph
        .attach(&mut upload, &mut source, |_| {}, pending())
        .await
        .unwrap();
}

#[tokio::test]
async fn an_attach_that_was_dropped_is_in_doubt() {
    let (server, arrived) = cancelled_too_late(204).await;
    let graph = client(&server);
    let (mut upload, mut source) = upload(10);
    tokio::select! {
        _ = graph.attach(&mut upload, &mut source, |_| {}, pending()) => panic!("answered"),
        () = arrived.notified() => {}
    }
    let error = graph
        .attach(&mut upload, &mut source, |_| {}, pending())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
    assert_eq!(count(&server, "POST").await, 1);
}

#[tokio::test]
async fn cancelled_before_the_start_sends_nothing() {
    for size in [100, FIVE_MB] {
        let server = drafts().await;
        let (mut upload, mut source) = upload(size);
        let error = client(&server)
            .attach(&mut upload, &mut source, |_| {}, async {})
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Cancelled);
        assert_eq!(server.received_requests().await.unwrap().len(), 0);
    }
}

/// The answers to "is it still a draft?", one after the other; the last one again and again.
async fn becomes(server: &MockServer, answers: &'static [bool]) {
    let asked = Mutex::new(0);
    Mock::given(method("GET"))
        .and(path(DRAFT))
        .respond_with(move |_: &Request| {
            let mut asked = asked.lock().unwrap();
            let is_draft = answers[(*asked).min(answers.len() - 1)];
            *asked += 1;
            json(200, value!({ "isDraft": is_draft }).to_string())
        })
        .with_priority(1)
        .mount(server)
        .await;
}

/// The message was sent from another device: Sent Items goes on saying what was sent.
#[tokio::test]
async fn no_file_is_added_to_or_taken_from_a_message_that_was_sent() {
    let server = MockServer::start().await;
    becomes(&server, &[false]).await;
    let graph = client(&server);
    for size in [10, FIVE_MB] {
        let (mut file, mut source) = upload(size);
        let error = graph
            .attach(&mut file, &mut source, |_| {}, pending())
            .await
            .unwrap_err();
        assert!(matches!(error, GraphError::NotADraft), "{error:?}");
    }
    let error = graph
        .remove_attachment(&draft_id(), &AttachmentId::from_stored("a-1").unwrap())
        .await
        .unwrap_err();
    assert!(matches!(error, GraphError::NotADraft), "{error:?}");
    assert!(done(&server).await.is_empty());
}

/// A large file takes minutes, and its last range makes the attachment.
#[tokio::test]
async fn a_message_sent_during_an_upload_does_not_get_the_file() {
    // Turned away once, the last range is looked at again, too.
    for turned_away in [false, true] {
        let uploads = Uploads::start(1).await;
        let next = |at: &str| {
            let next = value!({ "nextExpectedRanges": [at] });
            (json(200, next.to_string()), true)
        };
        if turned_away {
            becomes(&uploads.server, &[true, true, false]).await;
            let busy = ResponseTemplate::new(429).insert_header("Retry-After", "0");
            uploads.answer_first([next("2097152"), next("4194304"), (busy, false)]);
        } else {
            becomes(&uploads.server, &[true, false]).await;
        }
        let (mut large, mut source) = upload(FIVE_MB);
        let error = client(&uploads.server)
            .attach(&mut large, &mut source, |_| {}, pending())
            .await
            .unwrap_err();
        assert!(matches!(error, GraphError::NotADraft), "{error:?}");
        assert!(uploads.kept.lock().unwrap().len() < FIVE_MB);
    }
}

/// Turned away, a file is not sent again by itself: the message may be out by then.
#[tokio::test]
async fn a_small_file_that_was_turned_away_is_looked_at_again_first() {
    let server = drafts().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "0"))
        .expect(1)
        .mount(&server)
        .await;
    let (mut upload, mut source) = upload(10);
    let error = client(&server)
        .attach(&mut upload, &mut source, |_| {}, pending())
        .await
        .unwrap_err();
    assert!(matches!(error, GraphError::Throttled { .. }), "{error:?}");
}

// ----- Messages that are given whole -----

const WHOLE: &[u8] =
    b"Message-ID: <one@example.com>\r\nContent-Type: multipart/encrypted\r\n\r\nclosed\xff\r\n";

/// What is signed or encrypted reaches Microsoft byte for byte.
#[tokio::test]
async fn a_whole_message_travels_as_it_is() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1.0/me/messages"))
        .and(header("content-type", "text/plain"))
        .respond_with(json(201, fixture("draft-created.json", &server)))
        .expect(1)
        .mount(&server)
        .await;
    let made = client(&server).create_whole(WHOLE).await.unwrap();
    assert_eq!(made, draft_id());
    let request = server.received_requests().await.unwrap().remove(0);
    assert_eq!(preferences(&request), ["IdType=\"ImmutableId\""]);
    let sent = base64::engine::general_purpose::STANDARD.decode(&request.body);
    assert_eq!(sent.unwrap(), WHOLE);
}

/// Another one might be made, so it is asked for by its `Message-ID` first.
#[tokio::test]
async fn a_whole_message_is_never_made_a_second_time() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(504))
        .expect(1)
        .mount(&server)
        .await;
    let error = client(&server).create_whole(WHOLE).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown, "{error:?}");
}

#[tokio::test]
async fn a_whole_message_that_is_too_large_is_not_tried() {
    let server = MockServer::start().await;
    let graph = client(&server);
    let error = graph
        .create_whole(&vec![b'a'; LARGEST_WHOLE + 1])
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::TooLarge);
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_whole_message_is_found_by_its_message_id() {
    let found = |id: &str| format!(r#"{{"value":[{{"id":"{id}"}}]}}"#);
    for (answer, expected) in [
        (found("AAkALgAAFAKE-draft="), Some(draft_id())),
        (r#"{"value":[]}"#.to_owned(), None),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1.0/me/messages"))
            // A quote in it ends no text of the question.
            .and(query_param(
                "$filter",
                "internetMessageId eq '<o''ne@example.com>'",
            ))
            .and(query_param("$select", "id"))
            .respond_with(json(200, answer))
            .expect(1)
            .mount(&server)
            .await;
        let looked = client(&server).find_whole("o'ne@example.com").await;
        assert_eq!(looked.unwrap(), expected);
        let request = server.received_requests().await.unwrap().remove(0);
        assert_eq!(preferences(&request), ["IdType=\"ImmutableId\""]);
    }
}

/// What must not stay readable at the server goes for good, not to Deleted Items.
#[tokio::test]
async fn a_draft_is_erased_for_good() {
    for status in [204, 404] {
        let server = MockServer::start().await;
        let answer = if status == 404 {
            json(404, fixture("error-item-not-found.json", &server))
        } else {
            ResponseTemplate::new(status)
        };
        Mock::given(method("POST"))
            .and(path(format!("{DRAFT}/permanentDelete")))
            .respond_with(answer)
            .expect(1)
            .mount(&server)
            .await;
        client(&server).erase_draft(&draft_id()).await.unwrap();
    }
}
