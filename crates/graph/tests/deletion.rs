//! Deleting for good, against a fake Microsoft Graph that answers a batch as Microsoft documents it: one
//! request after the other, and `424` for each that depends on one that failed.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{FakeTokens, client, client_with, config, json};
use my_mail_graph::{Erased, ErrorKind, FolderId, GraphClient, GraphError, MessageId, RetryPolicy};
use serde_json::{Value, json as value};
use tokio::time::Instant;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

fn message() -> MessageId {
    MessageId::from_stored("a/b=").unwrap()
}

fn way(names: &[&str]) -> Vec<FolderId> {
    names
        .iter()
        .map(|name| FolderId::from_stored(name).unwrap())
        .collect()
}

fn soon() -> Instant {
    Instant::now() + Duration::from_secs(5)
}

fn refusal() -> Value {
    value!({"error": {"code": "ErrorX", "message": "SECRET person@example.com"}})
}

/// Answers each request with `answer` (status and headers), but what depends on a failed one.
async fn answer_in_turn(
    server: &MockServer,
    answer: impl Fn(&str) -> (u16, Value) + Send + Sync + 'static,
) {
    Mock::given(method("POST"))
        .and(path("/v1.0/$batch"))
        .respond_with(move |request: &Request| {
            let mut failed = false;
            let mut responses = Vec::new();
            for part in parts(request) {
                let (status, headers) = if failed && part["dependsOn"].is_array() {
                    (424, value!({}))
                } else {
                    answer(part["url"].as_str().unwrap())
                };
                failed = status >= 300;
                let body = if failed { refusal() } else { Value::Null };
                responses.push(value!({
                    "id": part["id"], "status": status, "headers": headers, "body": body,
                }));
            }
            responses.reverse();
            json(200, value!({ "responses": responses }).to_string())
        })
        .mount(server)
        .await;
}

fn parts(request: &Request) -> Vec<Value> {
    let body: Value = serde_json::from_slice(&request.body).unwrap();
    body["requests"].as_array().unwrap().clone()
}

async fn batches(server: &MockServer) -> Vec<Vec<Value>> {
    let received = server.received_requests().await.unwrap();
    received.iter().map(parts).collect()
}

fn part(id: &str, verb: &str, url: &str) -> Value {
    let mut part = value!({
        "id": id,
        "method": verb,
        "url": url,
        "headers": {"Prefer": "IdType=\"ImmutableId\", return=minimal"},
    });
    if let Some(before) = id.parse::<usize>().unwrap().checked_sub(1) {
        part["dependsOn"] = value!([before.to_string()]);
    }
    part
}

#[tokio::test]
async fn the_way_is_walked_down_before_anything_is_deleted() {
    let server = MockServer::start().await;
    answer_in_turn(&server, |_| (200, value!({}))).await;
    let graph = client(&server);
    let erased = graph
        .delete_message_forever(&message(), &way(&["inner", "outer", "bin"]), soon())
        .await
        .unwrap();
    assert_eq!(erased, Erased::Done);
    let folder = FolderId::from_stored("inner").unwrap();
    let erased = graph
        .delete_folder_forever(&folder, &way(&["bin"]), soon())
        .await
        .unwrap();
    assert_eq!(erased, Erased::Done);
    assert_eq!(
        batches(&server).await,
        [
            vec![
                part(
                    "0",
                    "GET",
                    "/me/mailFolders/bin/childFolders/outer?$select=id"
                ),
                part(
                    "1",
                    "GET",
                    "/me/mailFolders/outer/childFolders/inner?$select=id"
                ),
                part(
                    "2",
                    "GET",
                    "/me/mailFolders/inner/messages/a%2Fb=?$select=id"
                ),
                part(
                    "3",
                    "POST",
                    "/me/mailFolders/inner/messages/a%2Fb=/permanentDelete"
                ),
            ],
            vec![
                part(
                    "0",
                    "GET",
                    "/me/mailFolders/bin/childFolders/inner?$select=id"
                ),
                part(
                    "1",
                    "POST",
                    "/me/mailFolders/bin/childFolders/inner/permanentDelete"
                ),
            ],
        ]
    );
}

#[tokio::test]
async fn a_long_way_keeps_the_steps_nearest_to_the_message() {
    let server = MockServer::start().await;
    answer_in_turn(&server, |_| (200, value!({}))).await;
    let names: Vec<String> = (0..60).map(|number| format!("f{number}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    client(&server)
        .delete_message_forever(&message(), &way(&names), soon())
        .await
        .unwrap();
    let batch = batches(&server).await.remove(0);
    assert_eq!(batch.len(), 20);
    assert_eq!(
        batch[0]["url"],
        "/me/mailFolders/f18/childFolders/f17?$select=id"
    );
    assert_eq!(
        batch[17]["url"],
        "/me/mailFolders/f1/childFolders/f0?$select=id"
    );
}

#[tokio::test]
async fn what_is_not_there_is_not_deleted() {
    // A folder above, the message at the look, the message at its deletion.
    for missing in ["childFolders/inner", "messages/a%2Fb=?", "permanentDelete"] {
        let server = MockServer::start().await;
        answer_in_turn(&server, move |url| {
            (if url.contains(missing) { 404 } else { 200 }, value!({}))
        })
        .await;
        let erased = client(&server)
            .delete_message_forever(&message(), &way(&["inner", "bin"]), soon())
            .await
            .unwrap();
        assert_eq!(erased, Erased::NotThere, "{missing}");
    }
}

#[tokio::test]
async fn the_first_request_that_failed_says_why() {
    for (at, status, kind) in [
        ("messages/a%2Fb=?", 500, ErrorKind::ServiceUnavailable),
        ("permanentDelete", 500, ErrorKind::ServiceUnavailable),
        ("permanentDelete", 403, ErrorKind::AccessDenied),
        ("messages/a%2Fb=?", 429, ErrorKind::Throttled),
        ("permanentDelete", 429, ErrorKind::Throttled),
        ("permanentDelete", 401, ErrorKind::Throttled),
    ] {
        let server = MockServer::start().await;
        answer_in_turn(&server, move |url| {
            (if url.contains(at) { status } else { 200 }, value!({}))
        })
        .await;
        let tokens = Arc::new(FakeTokens::default());
        let error = client_with(&server, Arc::clone(&tokens))
            .delete_message_forever(&message(), &way(&["bin"]), soon())
            .await
            .unwrap_err();
        assert_eq!(error.kind(), kind, "{at} {status}: {error:?}");
        assert!(!format!("{error} {error:?}").contains("SECRET"));
        assert_eq!(batches(&server).await.len(), 1, "{at} {status}");
        // The next look has a new token.
        assert_eq!(tokens.rejected().len(), usize::from(status == 401));
    }
}

#[tokio::test]
async fn more_claims_need_the_user() {
    let server = MockServer::start().await;
    answer_in_turn(&server, |_| {
        let challenge = r#"Bearer error="insufficient_claims", claims="eyJhIjoxfQ==""#;
        (401, value!({"WWW-Authenticate": challenge}))
    })
    .await;
    let error = client(&server)
        .delete_message_forever(&message(), &way(&["bin"]), soon())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SignInAgain, "{error:?}");
    assert!(error.claims().is_some());
}

/// The whole batch is turned away.
#[tokio::test]
async fn it_is_never_sent_again() {
    for (status, kind) in [
        (429, ErrorKind::Throttled),
        (503, ErrorKind::ServiceUnavailable),
        (401, ErrorKind::Throttled),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(json(status, refusal().to_string()).insert_header("Retry-After", "1"))
            .expect(1)
            .mount(&server)
            .await;
        let error = client(&server)
            .delete_message_forever(&message(), &way(&["bin"]), soon())
            .await
            .unwrap_err();
        assert_eq!(error.kind(), kind, "{status}: {error:?}");
    }
}

#[tokio::test]
async fn answers_that_make_no_sense_are_no_deletion() {
    let looked = value!({"id": "0", "status": 200});
    for body in [
        "<html>".to_owned(),
        value!({"responses": []}).to_string(),
        value!({"responses": [looked]}).to_string(),
        value!({"responses": [{"id": "0", "status": 200}, {"id": "1", "status": 302}]}).to_string(),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(json(200, body.clone()))
            .expect(1)
            .mount(&server)
            .await;
        let answer = client(&server)
            .delete_message_forever(&message(), &way(&["bin"]), soon())
            .await;
        assert!(answer.is_err(), "{body}: {answer:?}");
    }
    let nowhere = client(&MockServer::start().await)
        .delete_message_forever(&message(), &[], soon())
        .await;
    assert!(matches!(nowhere, Err(GraphError::InvalidInput(_))));
}

/// Too late is not sent, whether the mailbox is paused or the moment has passed; and an answer that does
/// not come by then is not waited for.
#[tokio::test]
async fn nothing_is_sent_or_waited_for_after_its_moment() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(10)))
        .expect(1)
        .mount(&server)
        .await;
    let graph = client(&server);
    let late = graph
        .delete_message_forever(
            &message(),
            &way(&["bin"]),
            Instant::now()
                .checked_sub(Duration::from_millis(1))
                .unwrap(),
        )
        .await;
    assert!(matches!(late, Err(GraphError::CheckAgain)), "{late:?}");
    let asked = Instant::now();
    let slow = graph
        .delete_message_forever(
            &message(),
            &way(&["bin"]),
            asked + Duration::from_millis(500),
        )
        .await;
    // Whichever clock notices first: the connection's or ours.
    assert!(
        matches!(slow, Err(GraphError::Stalled | GraphError::Timeout(_))),
        "{slow:?}"
    );
    assert!(asked.elapsed() < Duration::from_secs(5));

    let server = MockServer::start().await;
    answer_in_turn(&server, |_| (429, value!({"Retry-After": "40"}))).await;
    let patient = RetryPolicy::new(4, Duration::from_millis(10), Duration::from_mins(1));
    let graph: GraphClient<_> = GraphClient::new(
        config(&server).with_retry(patient),
        Arc::new(FakeTokens::default()),
    )
    .unwrap();
    let bin = way(&["bin"]);
    let first = graph.delete_message_forever(&message(), &bin, soon()).await;
    assert!(
        matches!(first, Err(GraphError::Throttled { .. })),
        "{first:?}"
    );
    let asked = Instant::now();
    let second = graph.delete_message_forever(&message(), &bin, soon()).await;
    assert!(
        matches!(second, Err(GraphError::MailboxPaused { .. })),
        "{second:?}"
    );
    assert!(asked.elapsed() < Duration::from_secs(4));
    assert_eq!(batches(&server).await.len(), 1);
}

/// Sending a draft and throwing one away rest on a look as well: they do not wait out a pause and then go.
#[tokio::test]
async fn what_else_rests_on_a_look_is_not_sent_late() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(json(429, refusal().to_string()).insert_header("Retry-After", "40"))
        .expect(1)
        .mount(&server)
        .await;
    let patient = RetryPolicy::new(4, Duration::from_millis(10), Duration::from_mins(1));
    let graph: GraphClient<_> = GraphClient::new(
        config(&server).with_retry(patient),
        Arc::new(FakeTokens::default()),
    )
    .unwrap();
    let first = graph.discard_draft(&message()).await;
    assert!(
        matches!(first, Err(GraphError::Throttled { .. })),
        "{first:?}"
    );
    for paused in [
        graph.discard_draft(&message()).await,
        graph.send_draft(&message()).await,
    ] {
        assert!(
            matches!(paused, Err(GraphError::MailboxPaused { .. })),
            "{paused:?}"
        );
    }
}
