//! Actions on messages, twenty per request, against a fake Microsoft Graph that answers a batch as
//! Microsoft documents it: each request on its own, in any order.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{FakeTokens, client, client_with, config, fixture, json, query};
use my_mail_graph::{
    ActionOutcome, ErrorKind, FlagChange, FolderId, GraphClient, GraphError, MessageAction,
    MessageId, WellKnownFolder,
};
use my_mail_model::Timestamp;
use serde_json::{Value, json as value};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

fn id(name: &str) -> MessageId {
    MessageId::from_stored(name).unwrap()
}

fn ids(count: usize) -> Vec<MessageId> {
    (0..count).map(|number| id(&format!("m{number}"))).collect()
}

/// The requests in a batch.
fn parts(request: &Request) -> Vec<Value> {
    let body: Value = serde_json::from_slice(&request.body).unwrap();
    body["requests"].as_array().unwrap().clone()
}

/// Answers every batch, each request in it with `answer` (status, headers, body), in reverse
/// order.
async fn answer_batches(
    server: &MockServer,
    answer: impl Fn(&Value) -> (u16, Value, Value) + Send + Sync + 'static,
) {
    Mock::given(method("POST"))
        .and(path("/v1.0/$batch"))
        .respond_with(move |request: &Request| {
            let responses: Vec<Value> = parts(request)
                .iter()
                .rev()
                .map(|part| {
                    let (status, headers, body) = answer(part);
                    value!({"id": part["id"], "status": status, "headers": headers, "body": body})
                })
                .collect();
            json(200, value!({ "responses": responses }).to_string())
        })
        .mount(server)
        .await;
}

async fn batches(server: &MockServer) -> Vec<Vec<Value>> {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|request| request.url.path().ends_with("/$batch"))
        .map(parts)
        .collect()
}

fn refusal(code: &str) -> Value {
    value!({"error": {"code": code, "message": "SECRET person@example.com"}})
}

fn ok() -> (u16, Value, Value) {
    (200, value!({}), value!({}))
}

#[tokio::test]
async fn many_messages_go_twenty_at_a_time() {
    let server = MockServer::start().await;
    answer_batches(&server, |_| (204, value!({}), Value::Null)).await;
    let report = client(&server)
        .act_on_all(&ids(45), &MessageAction::SetRead(true))
        .await;
    assert!(report.all_done() && report.stopped.is_none());
    assert_eq!(report.outcomes.len(), 45);
    let batches = batches(&server).await;
    assert_eq!(
        batches.iter().map(Vec::len).collect::<Vec<_>>(),
        [20, 20, 5]
    );
    assert_eq!(
        batches[0][3],
        value!({
            "id": "3",
            "method": "PATCH",
            "url": "/me/messages/m3",
            "headers": {
                "Content-Type": "application/json",
                "Prefer": "IdType=\"ImmutableId\", return=minimal"
            },
            "body": {"isRead": true}
        })
    );
}

#[tokio::test]
async fn nothing_to_do_asks_nothing() {
    let server = MockServer::start().await;
    let report = client(&server).act(&[]).await;
    assert!(report.all_done());
    assert_eq!(server.received_requests().await.unwrap().len(), 0);
}

#[tokio::test]
async fn each_message_has_its_own_outcome() {
    let server = MockServer::start().await;
    answer_batches(&server, |part| match part["url"].as_str().unwrap() {
        "/me/messages/gone/move" | "/me/messages/gone2/permanentDelete" => {
            (404, value!({}), refusal("ErrorItemNotFound"))
        }
        "/me/messages/theirs/move" => (403, value!({}), refusal("ErrorAccessDenied")),
        "/me/messages/copied/copy" => (201, value!({}), value!({"id": "the-copy"})),
        _ => (201, value!({}), value!({"id": "x"})),
    })
    .await;
    let archive = FolderId::from_stored("folder-a").unwrap();
    let report = client(&server)
        .act(&[
            (id("fine"), MessageAction::delete()),
            (id("gone"), MessageAction::Move(archive.clone().into())),
            (
                id("nameless"),
                MessageAction::SetCategories(vec![" ".into()]),
            ),
            (id("gone2"), MessageAction::DeleteForever),
            (id("theirs"), MessageAction::archive()),
            (id("copied"), MessageAction::Copy(archive.into())),
            (id("spam"), MessageAction::junk()),
        ])
        .await;
    assert!(report.stopped.is_none() && !report.all_done());
    let kinds: Vec<String> = report
        .outcomes
        .iter()
        .map(|outcome| match outcome {
            ActionOutcome::Failed(error) => {
                assert!(!format!("{error} {error:?}").contains("SECRET"));
                format!("{:?}", error.kind())
            }
            ActionOutcome::Copied(id) => format!("copy {}", id.as_ref().unwrap().as_str()),
            other => format!("{other:?}"),
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "Done",
            "NotFound",
            "Other",
            "Done",
            "AccessDenied",
            "copy the-copy",
            "Done"
        ]
    );
    // The unusable one was not sent.
    assert_eq!(batches(&server).await[0].len(), 6);
}

#[tokio::test]
async fn actions_on_one_message_keep_their_order() {
    let server = MockServer::start().await;
    answer_batches(&server, |_| ok()).await;
    let report = client(&server)
        .act(&[
            (id("a"), MessageAction::SetFlag(FlagChange::Clear)),
            (id("b"), MessageAction::SetRead(true)),
            (id("a"), MessageAction::SetFlag(FlagChange::Flag)),
        ])
        .await;
    assert!(report.all_done());
    let batches = batches(&server).await;
    assert_eq!(batches.iter().map(Vec::len).collect::<Vec<_>>(), [2, 1]);
    assert_eq!(
        batches[1][0]["body"],
        value!({"flag": {"flagStatus": "flagged"}})
    );
}

#[tokio::test]
async fn throttled_requests_wait_and_go_again_alone() {
    let server = MockServer::start().await;
    let turned_away = Mutex::new(HashSet::new());
    answer_batches(&server, move |part| {
        let url = part["url"].as_str().unwrap().to_owned();
        let copy = url.ends_with("m1/copy");
        // A copy too: a throttled request was not done.
        if (copy || url.ends_with("m2/copy")) && turned_away.lock().unwrap().insert(url) {
            let wait = if copy { "1" } else { "0" };
            return (
                429,
                value!({"Retry-After": wait}),
                refusal("TooManyRequests"),
            );
        }
        ok()
    })
    .await;
    let started = Instant::now();
    let report = client(&server)
        .act_on_all(
            &ids(4),
            &MessageAction::Copy(WellKnownFolder::Archive.into()),
        )
        .await;
    assert!(report.all_done(), "{report:?}");
    assert!(started.elapsed() >= Duration::from_secs(1));
    let sent: Vec<Vec<String>> = batches(&server)
        .await
        .iter()
        .map(|batch| {
            batch
                .iter()
                .map(|part| part["id"].as_str().unwrap().to_owned())
                .collect()
        })
        .collect();
    assert_eq!(sent, [vec!["0", "1", "2", "3"], vec!["1", "2"]]);
}

#[tokio::test]
async fn a_long_wait_stops_the_run_and_leaves_the_rest_to_do() {
    let server = MockServer::start().await;
    answer_batches(&server, |part| {
        if part["url"].as_str().unwrap().ends_with("/m1") {
            (
                429,
                value!({"Retry-After": "600"}),
                refusal("TooManyRequests"),
            )
        } else {
            ok()
        }
    })
    .await;
    let report = client(&server)
        .act_on_all(&ids(25), &MessageAction::SetRead(true))
        .await;
    let stopped = report.stopped.unwrap();
    assert_eq!(stopped.kind(), ErrorKind::Throttled);
    assert_eq!(stopped.retry_after(), Some(Duration::from_mins(10)));
    assert!(matches!(report.outcomes[0], ActionOutcome::Done));
    assert!(matches!(report.outcomes[1], ActionOutcome::Pending));
    assert!(matches!(report.outcomes[24], ActionOutcome::Pending));
    assert_eq!(batches(&server).await.len(), 1);
}

#[tokio::test]
async fn a_server_failure_is_repeated_for_a_move_and_never_for_a_copy() {
    let server = MockServer::start().await;
    answer_batches(&server, |part| {
        if part["url"].as_str().unwrap().contains("/ok/") {
            ok()
        } else {
            (503, value!({}), refusal("ErrorServerBusy"))
        }
    })
    .await;
    let report = client(&server)
        .act(&[
            (id("moved"), MessageAction::archive()),
            (
                id("copied"),
                MessageAction::Copy(WellKnownFolder::Archive.into()),
            ),
            (id("ok"), MessageAction::archive()),
        ])
        .await;
    assert!(report.stopped.is_none());
    let ActionOutcome::Failed(moved) = &report.outcomes[0] else {
        panic!("{report:?}")
    };
    assert_eq!(moved.kind(), ErrorKind::ServiceUnavailable);
    let ActionOutcome::Failed(copied) = &report.outcomes[1] else {
        panic!("{report:?}")
    };
    assert_eq!(copied.kind(), ErrorKind::OutcomeUnknown);
    assert_eq!(copied.underlying().kind(), ErrorKind::ServiceUnavailable);
    assert!(matches!(report.outcomes[2], ActionOutcome::Done));
    let mut sent: Vec<String> = batches(&server)
        .await
        .iter()
        .flatten()
        .map(|part| part["url"].as_str().unwrap().to_owned())
        .collect();
    sent.sort();
    // The first try and three retries; the copy once.
    assert_eq!(sent.iter().filter(|url| url.contains("/moved/")).count(), 4);
    assert_eq!(
        sent.iter().filter(|url| url.contains("/copied/")).count(),
        1
    );
}

#[tokio::test]
async fn an_answer_left_out_is_an_error_of_its_own() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(json(
            200,
            r#"{"responses":[{"id":"0","status":200}]}"#.into(),
        ))
        .expect(1)
        .mount(&server)
        .await;
    let report = client(&server)
        .act(&[
            (id("a"), MessageAction::SetRead(true)),
            (id("b"), MessageAction::SetRead(true)),
            (
                id("c"),
                MessageAction::Copy(WellKnownFolder::Archive.into()),
            ),
        ])
        .await;
    assert!(matches!(report.outcomes[0], ActionOutcome::Done));
    assert!(matches!(
        &report.outcomes[1],
        ActionOutcome::Failed(GraphError::UnexpectedResponse { .. })
    ));
    assert!(matches!(
        &report.outcomes[2],
        ActionOutcome::Failed(GraphError::OutcomeUnknown(_))
    ));
}

#[tokio::test]
async fn a_token_refused_inside_a_batch_is_replaced_once() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(header("authorization", "Bearer token-1"))
        .respond_with(json(
            200,
            value!({"responses": [
                {"id": "0", "status": 204},
                {"id": "1", "status": 401, "body": refusal("InvalidAuthenticationToken")}
            ]})
            .to_string(),
        ))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(header("authorization", "Bearer token-2"))
        .respond_with(json(
            200,
            r#"{"responses":[{"id":"1","status":401}]}"#.into(),
        ))
        .expect(1)
        .mount(&server)
        .await;
    let tokens = Arc::new(FakeTokens::default());
    let report = client_with(&server, tokens.clone())
        .act_on_all(&ids(2), &MessageAction::SetRead(true))
        .await;
    assert_eq!(tokens.rejected(), ["token-1"]);
    assert_eq!(report.stopped.unwrap().kind(), ErrorKind::SignInAgain);
    assert!(matches!(report.outcomes[0], ActionOutcome::Done));
    assert!(matches!(report.outcomes[1], ActionOutcome::Pending));
}

#[tokio::test]
async fn a_claims_challenge_inside_a_batch_is_not_refreshed() {
    let server = MockServer::start().await;
    answer_batches(&server, |_| {
        (
            401,
            value!({"WWW-Authenticate": "Bearer error=\"insufficient_claims\", claims=\"eyJ9\""}),
            Value::Null,
        )
    })
    .await;
    let tokens = Arc::new(FakeTokens::default());
    let report = client_with(&server, tokens.clone())
        .act_on_all(&ids(1), &MessageAction::SetRead(true))
        .await;
    assert_eq!(report.stopped.unwrap().claims(), Some("eyJ9"));
    assert_eq!(tokens.rejected(), Vec::<String>::new());
    assert_eq!(batches(&server).await.len(), 1);
}

#[tokio::test]
async fn a_batch_whose_answer_is_lost_leaves_copies_in_doubt_and_the_rest_to_do() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_raw("<html>", "text/html"))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(json(504, String::new()))
        .mount(&server)
        .await;
    let copy = || MessageAction::Copy(WellKnownFolder::Archive.into());
    let graph = client(&server);
    // An answer that is no batch answer.
    let report = graph.act(&[(id("a"), MessageAction::SetRead(true))]).await;
    assert!(matches!(
        report.stopped,
        Some(GraphError::UnexpectedResponse { .. })
    ));
    assert!(matches!(report.outcomes[0], ActionOutcome::Pending));
    server.reset().await;
    Mock::given(method("POST"))
        .respond_with(json(504, String::new()))
        .expect(1)
        .mount(&server)
        .await;
    let report = graph
        .act(&[(id("a"), MessageAction::SetRead(true)), (id("b"), copy())])
        .await;
    assert_eq!(
        report.stopped.unwrap().underlying().kind(),
        ErrorKind::ServiceUnavailable
    );
    assert!(matches!(report.outcomes[0], ActionOutcome::Pending));
    assert!(matches!(
        &report.outcomes[1],
        ActionOutcome::Failed(GraphError::OutcomeUnknown(_))
    ));
}

#[tokio::test]
async fn a_batch_takes_the_whole_mailbox_and_leaves_room_for_downloads() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(|request: &Request| {
            let responses: Vec<Value> = parts(request)
                .iter()
                .map(|part| value!({"id": part["id"], "status": 204}))
                .collect();
            json(200, value!({ "responses": responses }).to_string())
                .set_delay(Duration::from_millis(100))
        })
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_bytes(vec![7; 10])
                .set_delay(Duration::from_secs(2)),
        )
        .mount(&server)
        .await;
    let graph = client(&server);
    // Two batches at once run one after the other: each may use all four slots.
    let (four, read) = (ids(4), MessageAction::SetRead(true));
    let started = Instant::now();
    tokio::join!(
        graph.act_on_all(&four, &read),
        graph.act_on_all(&four, &read)
    );
    assert!(started.elapsed() >= Duration::from_millis(200));
    // While a download holds a slot, batches are small and do not wait for it.
    let download = {
        let graph = graph.clone();
        tokio::spawn(async move {
            let mut file = Vec::new();
            graph
                .download_message(&id("big"), &mut file, 100, |_| {})
                .await
                .unwrap()
        })
    };
    tokio::time::sleep(Duration::from_millis(200)).await;
    let started = Instant::now();
    assert!(graph.act_on_all(&four, &read).await.all_done());
    assert!(started.elapsed() < Duration::from_secs(1));
    assert_eq!(download.await.unwrap(), 10);
    let sizes: Vec<usize> = batches(&server).await.iter().map(Vec::len).collect();
    assert_eq!(sizes, [4, 4, 2, 2]);
}

/// A folder of the fake Graph whose unread messages are listed two per page.
async fn unread_folder(server: &MockServer, unread: Arc<Mutex<Vec<String>>>) {
    let base = common::base(server);
    let listed = Arc::clone(&unread);
    Mock::given(method("GET"))
        .and(path("/v1.0/me/mailFolders/inbox-id/messages"))
        .respond_with(move |request: &Request| {
            let skip: usize = query(request)
                .iter()
                .find(|(key, _)| key == "$skip")
                .map_or(0, |(_, skip)| skip.parse().unwrap());
            let unread = listed.lock().unwrap();
            let items: Vec<Value> = unread
                .iter()
                .skip(skip)
                .take(2)
                .map(|id| value!({ "id": id }))
                .collect();
            let mut page = value!({ "value": items });
            if unread.len() > skip + 2 {
                page["@odata.nextLink"] = value!(format!(
                    "{base}/me/mailFolders/inbox-id/messages?$skip={}",
                    skip + 2
                ));
            }
            json(200, page.to_string())
        })
        .mount(server)
        .await;
}

#[tokio::test]
async fn mark_all_read_marks_what_is_listed_until_nothing_new_is() {
    let server = MockServer::start().await;
    let unread = Arc::new(Mutex::new(
        ["a", "b", "stuck", "gone", "c"].map(str::to_owned).to_vec(),
    ));
    unread_folder(&server, Arc::clone(&unread)).await;
    let late = AtomicUsize::new(0);
    let list = Arc::clone(&unread);
    answer_batches(&server, move |part| {
        let url = part["url"].as_str().unwrap();
        let name = url.rsplit('/').next().unwrap().to_owned();
        if name == "stuck" {
            return (403, value!({}), refusal("ErrorAccessDenied"));
        }
        let mut list = list.lock().unwrap();
        list.retain(|id| *id != name);
        // One more turns up while the first are marked.
        if late.fetch_add(1, Ordering::SeqCst) == 0 {
            list.push("d".into());
        }
        if name == "gone" {
            return (404, value!({}), refusal("ErrorItemNotFound"));
        }
        ok()
    })
    .await;
    let until = Timestamp::from_unix_millis(1_766_397_600_000);
    let folder = FolderId::from_stored("inbox-id").unwrap();
    let marked = client(&server).mark_all_read(&folder, until).await;
    assert!(marked.stopped.is_none());
    let mut read: Vec<&str> = marked.read.iter().map(MessageId::as_str).collect();
    read.sort_unstable();
    assert_eq!(read, ["a", "b", "c", "d"]);
    assert_eq!(marked.failed.len(), 1);
    assert_eq!(marked.failed[0].0, id("stuck"));
    assert_eq!(*unread.lock().unwrap(), ["stuck"]);
    let first = &server.received_requests().await.unwrap()[0];
    assert_eq!(
        query(first),
        [
            ("$select".into(), "id".into()),
            ("$top".into(), "1000".into()),
            (
                "$filter".into(),
                "isRead eq false and receivedDateTime le 2025-12-22T10:00:00Z".into()
            ),
        ]
    );
}

#[tokio::test]
async fn mark_all_read_says_what_stopped_it() {
    let server = MockServer::start().await;
    let unread = Arc::new(Mutex::new(vec!["a".to_owned()]));
    unread_folder(&server, unread).await;
    Mock::given(method("POST"))
        .respond_with(
            json(429, fixture("error-throttled.json", &server)).insert_header("Retry-After", "600"),
        )
        .mount(&server)
        .await;
    let folder = FolderId::from_stored("inbox-id").unwrap();
    let graph: GraphClient<_> =
        GraphClient::new(config(&server), Arc::new(FakeTokens::default())).unwrap();
    let marked = graph
        .mark_all_read(&folder, Timestamp::from_unix_millis(0))
        .await;
    assert_eq!(marked.stopped.unwrap().kind(), ErrorKind::Throttled);
    assert!(marked.read.is_empty() && marked.failed.is_empty());
    // The mailbox is held back: the next one does not even list.
    let again = graph
        .mark_all_read(&folder, Timestamp::from_unix_millis(0))
        .await;
    assert!(matches!(
        again.stopped,
        Some(GraphError::MailboxPaused { .. })
    ));
}

#[tokio::test]
async fn a_copy_in_a_batch_whose_answer_cannot_be_read_is_in_doubt() {
    for answer in [r#"{"responses":[{"#, "{}"] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(json(200, answer.into()))
            .expect(1)
            .mount(&server)
            .await;
        let report = client(&server)
            .act(&[
                (
                    id("a"),
                    MessageAction::Copy(WellKnownFolder::Archive.into()),
                ),
                (id("b"), MessageAction::SetRead(true)),
            ])
            .await;
        assert!(
            matches!(
                &report.outcomes[0],
                ActionOutcome::Failed(GraphError::OutcomeUnknown(_))
            ),
            "{report:?}"
        );
        assert!(matches!(report.outcomes[1], ActionOutcome::Pending));
    }
}

#[tokio::test]
async fn nothing_follows_an_action_that_failed_on_its_message() {
    for status in [404, 408, 503, 507] {
        let server = MockServer::start().await;
        answer_batches(&server, move |part| {
            if part["url"].as_str().unwrap().ends_with("/copy") {
                (status, value!({}), refusal("ErrorX"))
            } else {
                ok()
            }
        })
        .await;
        let copy = || MessageAction::Copy(WellKnownFolder::Archive.into());
        let report = client(&server)
            .act(&[
                (id("a"), copy()),
                (id("a"), MessageAction::DeleteForever),
                (id("b"), MessageAction::SetCategories(vec![String::new()])),
                (id("b"), MessageAction::DeleteForever),
                (id("c"), MessageAction::SetRead(true)),
                (id("c"), MessageAction::DeleteForever),
            ])
            .await;
        let ActionOutcome::Failed(error) = &report.outcomes[0] else {
            panic!("{report:?}")
        };
        assert_eq!(
            error.kind() == ErrorKind::OutcomeUnknown,
            status != 404,
            "{error:?}"
        );
        let sent: Vec<String> = batches(&server)
            .await
            .iter()
            .flatten()
            .map(|part| part["url"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            sent,
            [
                "/me/messages/a/copy",
                "/me/messages/c",
                "/me/messages/c/permanentDelete"
            ]
        );
        assert!(matches!(report.outcomes[1], ActionOutcome::Skipped));
        assert!(matches!(report.outcomes[2], ActionOutcome::Failed(_)));
        assert!(matches!(report.outcomes[3], ActionOutcome::Skipped));
        assert!(matches!(report.outcomes[4], ActionOutcome::Done));
        assert!(matches!(report.outcomes[5], ActionOutcome::Done));
    }
}
