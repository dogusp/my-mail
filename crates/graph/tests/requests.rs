//! How requests are sent, against a fake Microsoft Graph: auth's contract for a refused token,
//! throttling and transient failures, four requests at a time per mailbox, and no connection.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use common::{FakeTokens, client, client_with, fixture, json};
use my_mail_graph::{
    DeltaLink, ErrorKind, GraphClient, GraphConfig, GraphEndpoint, GraphError, MessageDelta,
    RetryPolicy, TokenProblem, WellKnownFolder,
};
use url::Url;
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

fn folder_answer(server: &MockServer) -> ResponseTemplate {
    json(
        200,
        fixture("mailfolder-id.json", server).replace("{{id}}", "AAMkAGFAKE-inbox="),
    )
}

async fn inbox(graph: &GraphClient<Arc<FakeTokens>>) -> Result<(), GraphError> {
    graph
        .well_known_folder(WellKnownFolder::Inbox)
        .await
        .map(|id| assert_eq!(id.unwrap().as_str(), "AAMkAGFAKE-inbox="))
}

#[tokio::test]
async fn a_refused_token_is_rejected_refreshed_and_the_request_sent_once_more() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(header("authorization", "Bearer token-1"))
        .respond_with(json(401, fixture("error-invalid-token.json", &server)))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(header("authorization", "Bearer token-2"))
        .respond_with(folder_answer(&server))
        .expect(1)
        .mount(&server)
        .await;
    let tokens = Arc::new(FakeTokens::default());
    let graph = client_with(&server, tokens.clone());
    inbox(&graph).await.unwrap();
    assert_eq!(tokens.rejected(), ["token-1"]);
    assert_eq!(tokens.asked(), 2);
}

#[tokio::test]
async fn a_second_refusal_is_reported_without_another_try() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(json(401, fixture("error-invalid-token.json", &server)))
        .expect(2)
        .mount(&server)
        .await;
    let tokens = Arc::new(FakeTokens::default());
    let graph = client_with(&server, tokens.clone());
    let error = inbox(&graph).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SignInAgain);
    let GraphError::Unauthorized {
        error: service,
        claims: None,
    } = &error
    else {
        panic!("{error:?}")
    };
    assert_eq!(service.codes(), ["InvalidAuthenticationToken"]);
    // Only the first token is rejected: the fresh one is not refreshed again.
    assert_eq!(tokens.rejected(), ["token-1"]);
    assert_eq!(
        error.to_string(),
        "Microsoft Graph refused the access token (HTTP 401, InvalidAuthenticationToken, \
         request id 00000000-0000-4000-8000-000000000001, 2026-12-15T09:58:00)"
    );
}

#[tokio::test]
async fn no_token_means_no_request() {
    for (problem, kind) in [
        (TokenProblem::SignInAgain, ErrorKind::SignInAgain),
        (TokenProblem::Offline, ErrorKind::Offline),
        (TokenProblem::Other, ErrorKind::Other),
    ] {
        let server = MockServer::start().await;
        let graph = client_with(&server, Arc::new(FakeTokens::failing(problem)));
        let error = inbox(&graph).await.unwrap_err();
        assert_eq!(error.kind(), kind);
        assert!(matches!(error, GraphError::Token(_)));
        assert_eq!(server.received_requests().await.unwrap().len(), 0);
    }
}

#[tokio::test]
async fn throttling_waits_for_retry_after_then_tries_again() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            json(429, fixture("error-throttled.json", &server)).insert_header("Retry-After", "1"),
        )
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(folder_answer(&server))
        .expect(1)
        .mount(&server)
        .await;
    let graph = client(&server);
    let started = Instant::now();
    inbox(&graph).await.unwrap();
    // Never sooner than asked, and only a little later (the spread adds up to a tenth).
    let waited = started.elapsed();
    assert!(waited >= Duration::from_secs(1), "{waited:?}");
    assert!(waited < Duration::from_secs(3), "{waited:?}");
}

#[tokio::test]
async fn a_wait_longer_than_the_client_sits_through_is_reported() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            json(429, fixture("error-throttled.json", &server)).insert_header("Retry-After", "120"),
        )
        .expect(1)
        .mount(&server)
        .await;
    let graph = client(&server);
    let started = Instant::now();
    let error = inbox(&graph).await.unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(1));
    assert_eq!(error.kind(), ErrorKind::Throttled);
    assert_eq!(error.retry_after(), Some(Duration::from_secs(120)));
    assert_eq!(
        error.service_error().unwrap().codes(),
        ["TooManyRequests", "429"]
    );

    // The mailbox is paused for the rest of the wait: the next call (a clone's too) is not
    // sent, and returns at once with what is left.
    let other = graph.clone();
    let started = Instant::now();
    let error = other
        .well_known_folder(WellKnownFolder::Drafts)
        .await
        .unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(
        matches!(error, GraphError::MailboxPaused { .. }),
        "{error:?}"
    );
    assert_eq!(error.kind(), ErrorKind::Throttled);
    let left = error.retry_after().unwrap();
    assert!(
        left > Duration::from_secs(115) && left <= Duration::from_secs(120),
        "{left:?}"
    );
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_busy_service_that_says_when_is_waited_for() {
    let server = MockServer::start().await;
    // A 503 is not throttling, but its Retry-After is obeyed all the same.
    Mock::given(method("GET"))
        .respond_with(
            json(503, fixture("error-service-unavailable.json", &server))
                .insert_header("Retry-After", "1"),
        )
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(folder_answer(&server))
        .expect(1)
        .mount(&server)
        .await;
    let started = Instant::now();
    inbox(&client(&server)).await.unwrap();
    assert!(started.elapsed() >= Duration::from_secs(1));
}

#[tokio::test]
async fn a_busy_service_asking_for_minutes_is_reported_and_holds_the_mailbox() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            json(503, fixture("error-service-unavailable.json", &server))
                .insert_header("Retry-After", "120"),
        )
        .expect(1)
        .mount(&server)
        .await;
    let graph = client(&server);
    let started = Instant::now();
    let error = inbox(&graph).await.unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(
        matches!(error, GraphError::ServiceUnavailable { .. }),
        "{error:?}"
    );
    assert_eq!(error.kind(), ErrorKind::ServiceUnavailable);
    assert_eq!(error.retry_after(), Some(Duration::from_secs(120)));
    let error = inbox(&graph).await.unwrap_err();
    assert!(
        matches!(error, GraphError::MailboxPaused { .. }),
        "{error:?}"
    );
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn an_error_answer_too_large_to_read_is_still_an_error() {
    let server = MockServer::start().await;
    let huge = format!(
        r#"{{"error":{{"code":"ErrorItemNotFound","message":"{}"}}}}"#,
        "x".repeat(70 * 1024)
    );
    Mock::given(method("GET"))
        .respond_with(json(400, huge))
        .expect(1)
        .mount(&server)
        .await;
    let error = inbox(&client(&server)).await.unwrap_err();
    // Its codes were not read, so only the status speaks.
    assert!(matches!(error, GraphError::Rejected(_)), "{error:?}");
    let service = error.service_error().unwrap();
    assert_eq!(service.status(), 400);
    assert_eq!(service.codes(), &[] as &[String]);
}

#[tokio::test]
async fn a_claims_challenge_is_reported_without_spending_a_refresh() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            json(401, fixture("error-invalid-token.json", &server)).insert_header(
                "WWW-Authenticate",
                r#"Bearer realm="", authorization_uri="https://login.microsoftonline.com/common/oauth2/authorize", client_id="00000003-0000-0000-c000-000000000000", error="insufficient_claims", claims="eyJhY2Nlc3NfdG9rZW4iOnsibmJmIjp7ImVzc2VudGlhbCI6dHJ1ZX19fQ==""#,
            ),
        )
        .expect(1)
        .mount(&server)
        .await;
    let tokens = Arc::new(FakeTokens::default());
    let error = inbox(&client_with(&server, tokens.clone()))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SignInAgain);
    assert_eq!(
        error.claims(),
        Some("eyJhY2Nlc3NfdG9rZW4iOnsibmJmIjp7ImVzc2VudGlhbCI6dHJ1ZX19fQ==")
    );
    assert_eq!(tokens.rejected(), Vec::<String>::new());
    assert_eq!(tokens.asked(), 1);
    // The claims are kept, not shown in the sentence.
    assert!(!error.to_string().contains("eyJ"));
}

#[tokio::test]
async fn no_token_on_the_refresh_after_a_refusal_is_reported() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(json(401, fixture("error-invalid-token.json", &server)))
        .expect(1)
        .mount(&server)
        .await;
    let tokens = Arc::new(FakeTokens::failing_after(1, TokenProblem::SignInAgain));
    let error = inbox(&client_with(&server, tokens.clone()))
        .await
        .unwrap_err();
    assert!(matches!(error, GraphError::Token(_)), "{error:?}");
    assert_eq!(error.kind(), ErrorKind::SignInAgain);
    assert_eq!(tokens.rejected(), ["token-1"]);
    assert_eq!(tokens.asked(), 2);
}

#[tokio::test]
async fn transient_failures_back_off_and_give_up_after_the_retries() {
    let server = MockServer::start().await;
    // Without Retry-After: 10, 20, 40 ms, then the answer is reported.
    Mock::given(method("GET"))
        .respond_with(json(
            503,
            fixture("error-service-unavailable.json", &server),
        ))
        .expect(4)
        .mount(&server)
        .await;
    let graph = client(&server);
    let error = inbox(&graph).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ServiceUnavailable);
    assert_eq!(error.retry_after(), None);
    assert_eq!(server.received_requests().await.unwrap().len(), 4);
}

#[tokio::test]
async fn a_failure_that_passes_is_retried_into_success() {
    for status in [500, 502, 503, 504, 509, 429] {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(status))
            .up_to_n_times(2)
            .expect(2)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .respond_with(folder_answer(&server))
            .expect(1)
            .mount(&server)
            .await;
        inbox(&client(&server)).await.unwrap();
    }
}

#[tokio::test]
async fn refusals_are_not_retried() {
    for status in [400, 403, 404, 405, 409, 501, 507] {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(status))
            .expect(1)
            .mount(&server)
            .await;
        let result = client(&server)
            .well_known_folder(WellKnownFolder::Inbox)
            .await;
        // 404 is "the mailbox has no such folder"; the rest are errors.
        if status == 404 {
            assert_eq!(result.unwrap(), None);
        } else {
            let error = result.unwrap_err();
            assert_eq!(error.service_error().unwrap().status(), status);
        }
    }
}

#[tokio::test]
async fn no_more_than_four_requests_reach_a_mailbox_at_once() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(folder_answer(&server).set_delay(Duration::from_millis(1500)))
        .mount(&server)
        .await;
    let graph = client(&server);
    let tasks: Vec<_> = (0..10)
        .map(|_| {
            let graph = graph.clone();
            tokio::spawn(async move { inbox(&graph).await })
        })
        .collect();
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(server.received_requests().await.unwrap().len(), 4);
    for task in tasks {
        task.await.unwrap().unwrap();
    }
    assert_eq!(server.received_requests().await.unwrap().len(), 10);
}

#[tokio::test]
async fn a_throttled_answer_holds_back_the_mailboxs_other_requests() {
    let server = MockServer::start().await;
    let count = Arc::new(AtomicUsize::new(0));
    let seen = count.clone();
    let throttled = fixture("error-throttled.json", &server);
    let ok = folder_answer(&server);
    Mock::given(method("GET"))
        .respond_with(move |_: &Request| {
            if seen.fetch_add(1, Ordering::SeqCst) == 0 {
                json(429, throttled.clone()).insert_header("Retry-After", "1")
            } else {
                ok.clone()
            }
        })
        .mount(&server)
        .await;
    let graph = client(&server);
    let first = {
        let graph = graph.clone();
        tokio::spawn(async move { inbox(&graph).await })
    };
    while count.load(Ordering::SeqCst) == 0 {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    // Another request of the same mailbox waits for the pause too.
    let started = Instant::now();
    let second = {
        let graph = graph.clone();
        tokio::spawn(async move { inbox(&graph).await })
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        count.load(Ordering::SeqCst),
        1,
        "nothing was sent during the pause"
    );
    second.await.unwrap().unwrap();
    first.await.unwrap().unwrap();
    assert!(started.elapsed() >= Duration::from_millis(700));
    assert_eq!(count.load(Ordering::SeqCst), 3);
}

/// What an error shows, its whole source chain included.
fn everything_shown(error: &GraphError) -> String {
    use std::fmt::Write as _;
    let mut shown = format!("{error} {error:?}");
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        write!(shown, " | {cause} {cause:?}").expect("writing to a String never fails");
        source = cause.source();
    }
    shown
}

/// Reads a stored message delta link under `base`, whose delta token must never be shown.
async fn resume_secret(graph: &GraphClient<Arc<FakeTokens>>, base: &str) -> GraphError {
    let link = DeltaLink::from_stored(&format!(
        "{base}/me/mailFolders('AAMkAGFAKEinbox0000000AAA%3D')/messages/delta?$deltatoken=SECRET-delta-token"
    ))
    .unwrap();
    graph
        .message_delta(MessageDelta::Resume(&link))
        .await
        .unwrap_err()
}

fn assert_no_address(error: &GraphError) {
    let shown = everything_shown(error);
    assert!(!shown.contains("SECRET"), "{shown}");
    assert!(!shown.contains("AAMkAGFAKEinbox"), "{shown}");
}

fn graph_at(base: &str, request_timeout: Duration) -> GraphClient<Arc<FakeTokens>> {
    let config = GraphConfig::default()
        .with_endpoint(GraphEndpoint::at(Url::parse(base).unwrap()).unwrap())
        .with_retry(common::quick_retry())
        .with_timeouts(Duration::from_secs(2), request_timeout);
    GraphClient::new(config, Arc::new(FakeTokens::default())).unwrap()
}

#[tokio::test]
async fn no_connection_is_offline() {
    // A port that is held and that nothing listens on.
    let closed = tokio::net::TcpSocket::new_v4().unwrap();
    closed.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let address = closed.local_addr().unwrap();
    let base = format!("http://{address}/v1.0");
    let graph = graph_at(&base, Duration::from_secs(5));
    let error = inbox(&graph).await.unwrap_err();
    assert!(matches!(error, GraphError::Offline(_)), "{error:?}");
    assert_eq!(error.kind(), ErrorKind::Offline);
    assert_eq!(error.to_string(), "Microsoft Graph could not be reached");
    assert_no_address(&resume_secret(&graph, &base).await);
}

#[tokio::test]
async fn an_answer_that_never_comes_times_out() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(folder_answer(&server).set_delay(Duration::from_secs(5)))
        .mount(&server)
        .await;
    let graph = graph_at(&common::base(&server), Duration::from_millis(300));
    let error = inbox(&graph).await.unwrap_err();
    assert!(matches!(error, GraphError::Timeout(_)), "{error:?}");
    // Connected, but slow: Microsoft's side, not the network's.
    assert_eq!(error.kind(), ErrorKind::ServiceUnavailable);
    assert_eq!(error.to_string(), "Microsoft Graph did not answer in time");
    let error = resume_secret(&graph, &common::base(&server)).await;
    assert!(matches!(error, GraphError::Timeout(_)), "{error:?}");
    assert_no_address(&error);
}

/// Reads the whole first record of a TLS connection. With a part of it unread, Windows ends the connection by a reset, and the
/// client may never see the answer.
async fn read_hello(stream: &mut tokio::net::TcpStream) {
    use tokio::io::AsyncReadExt as _;

    let mut head = [0_u8; 5];
    stream.read_exact(&mut head).await.unwrap();
    let mut hello = vec![0; usize::from(u16::from_be_bytes([head[3], head[4]]))];
    stream.read_exact(&mut hello).await.unwrap();
}

#[tokio::test]
async fn a_failed_tls_handshake_is_not_offline() {
    // A server that answers the TLS handshake with plain text.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                read_hello(&mut stream).await;
                let _ = tokio::io::AsyncWriteExt::write_all(
                    &mut stream,
                    b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n",
                )
                .await;
            });
        }
    });
    let base = format!("https://{address}/v1.0");
    let graph = graph_at(&base, Duration::from_secs(5));
    let error = inbox(&graph).await.unwrap_err();
    assert!(matches!(error, GraphError::Tls(_)), "{error:?}");
    assert_eq!(error.kind(), ErrorKind::Other);
    assert_eq!(
        error.to_string(),
        "a secure connection to Microsoft Graph could not be made"
    );
    let error = resume_secret(&graph, &base).await;
    assert!(matches!(error, GraphError::Tls(_)), "{error:?}");
    assert_no_address(&error);
}

#[tokio::test]
async fn an_answer_that_cannot_be_decoded_is_reported() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("Content-Encoding", "gzip")
                .set_body_raw(b"not gzip at all".to_vec(), "application/json"),
        )
        .mount(&server)
        .await;
    let graph = client(&server);
    let error = inbox(&graph).await.unwrap_err();
    assert!(matches!(error, GraphError::Decode(_)), "{error:?}");
    assert_eq!(error.kind(), ErrorKind::Other);
    let error = resume_secret(&graph, &common::base(&server)).await;
    assert!(matches!(error, GraphError::Decode(_)), "{error:?}");
    assert_no_address(&error);
}

#[tokio::test]
async fn the_app_never_talks_plain_http_to_microsoft() {
    // The default configuration is Microsoft's HTTPS address, and the client refuses to follow a
    // redirect.
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(302).insert_header("Location", "https://attacker.example/"),
        )
        .expect(1)
        .mount(&server)
        .await;
    let error = inbox(&client(&server)).await.unwrap_err();
    assert_eq!(error.service_error().unwrap().status(), 302);
    assert_eq!(GraphConfig::default().endpoint.base().scheme(), "https");
    // Retry settings of the defaults.
    assert_eq!(
        GraphConfig::default().retry,
        RetryPolicy::new(4, Duration::from_secs(1), Duration::from_secs(60))
    );
}

#[tokio::test]
async fn the_clients_debug_shows_no_token() {
    let server = MockServer::start().await;
    let graph = client(&server);
    let debug = format!("{graph:?}");
    assert!(debug.contains("[token source]"), "{debug}");
    assert!(!debug.contains("token-1"), "{debug}");
}

#[tokio::test]
async fn the_mailboxs_addresses_come_from_the_users_profile() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1.0/me"))
        .and(query_param("$select", "mail,proxyAddresses"))
        .respond_with(json(
            200,
            r#"{"mail": "person@example.com", "proxyAddresses": ["SMTP:person@example.com", "smtp:alias@example.com"]}"#
                .to_owned(),
        ))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    let graph = client(&server);
    assert_eq!(
        graph.mailbox_addresses().await.unwrap(),
        ["person@example.com", "alias@example.com"]
    );
    Mock::given(path("/v1.0/me"))
        .respond_with(json(200, "[]".to_owned()))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    assert_eq!(
        graph.mailbox_addresses().await.unwrap_err().kind(),
        ErrorKind::Other
    );
    Mock::given(path("/v1.0/me"))
        .respond_with(json(403, fixture("error-access-denied.json", &server)))
        .mount(&server)
        .await;
    assert_eq!(
        graph.mailbox_addresses().await.unwrap_err().kind(),
        ErrorKind::AccessDenied
    );
}

/// The tests' guard, from the outside: this test runs itself again as a process of its own,
/// which asks a real address (one kept for documentation, which nothing answers) and must not live to tell.
#[tokio::test]
async fn a_test_that_asks_a_real_server_ends_with_an_error() {
    const PROBE: &str = "MY_MAIL_GUARD_PROBE";
    if std::env::var_os(PROBE).is_some() {
        let graph = graph_at("https://192.0.2.1/v1.0", Duration::from_secs(5));
        let _ = inbox(&graph).await;
        return;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "a_test_that_asks_a_real_server_ends_with_an_error",
        ])
        .env(PROBE, "1")
        .env_remove("MY_MAIL_LIVE")
        .output()
        .unwrap();
    let (out, err) = (
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    assert_eq!(output.status.code(), Some(101), "{out}{err}");
    assert!(err.contains("a test build asked 192.0.2.1"), "{err}");
}
