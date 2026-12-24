//! What every request has in common: tokens, limits, failures, batches, and nothing private in a
//! log.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::time::{Duration, Instant};

use common::{config, count, mailbox, quick};
use my_mail_gmail::fake::{FakeGmail, Fault};
use my_mail_gmail::{
    ErrorKind, GmailClient, GmailConfig, GmailEndpoint, GmailError, MessageId, QuotaBudget,
};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};

#[tokio::test]
async fn a_refused_token_is_replaced_once() {
    let (gmail, client) = mailbox().await;
    client.profile().await.unwrap();
    gmail.end_access_tokens();
    client.profile().await.unwrap();
    gmail.fail("GET profile", 2, Fault::status(401, "authError"));
    let error = client.profile().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SignInAgain);
    gmail.end_sign_in();
    let error = client.profile().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SignInAgain);
    assert!(error.service_error().is_none());
}

#[tokio::test]
async fn throttling_and_failures_are_waited_out() {
    let (gmail, client) = mailbox().await;
    for fault in [
        Fault::throttled(0),
        Fault::status(403, "rateLimitExceeded"),
        Fault::status(403, "userRateLimitExceeded"),
        Fault::status(500, "backendError"),
        Fault::status(502, ""),
        Fault::status(503, "backendError"),
        Fault::status(504, ""),
    ] {
        gmail.fail("GET profile", 3, fault);
        client.profile().await.unwrap();
    }
    for (fault, kind) in [
        (Fault::throttled(0), ErrorKind::Throttled),
        (Fault::status(503, ""), ErrorKind::ServiceUnavailable),
    ] {
        gmail.fail("GET profile", 4, fault);
        assert_eq!(client.profile().await.unwrap_err().kind(), kind);
    }
    // What another try cannot help is reported at once.
    for (fault, kind) in [
        (
            Fault::status(403, "dailyLimitExceeded"),
            ErrorKind::Throttled,
        ),
        (
            Fault::status(403, "domainPolicy"),
            ErrorKind::BlockedByAdmin,
        ),
        (
            Fault::status(403, "accessNotConfigured"),
            ErrorKind::ApiDisabled,
        ),
        (Fault::status(400, "failedPrecondition"), ErrorKind::Other),
        (Fault::status(302, ""), ErrorKind::Other),
    ] {
        gmail.fail("GET profile", 1, fault);
        assert_eq!(client.profile().await.unwrap_err().kind(), kind);
        client.profile().await.unwrap();
    }
}

#[tokio::test]
async fn a_wait_holds_the_whole_mailbox() {
    let (gmail, client) = mailbox().await;
    gmail.fail("GET profile", 1, Fault::throttled(1));
    let start = Instant::now();
    let (profile, labels) = tokio::join!(client.profile(), async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        client.labels().await
    });
    assert!(profile.is_ok() && labels.is_ok());
    assert!(start.elapsed() >= Duration::from_secs(1));
    // A wait too long to sit through is reported, also to those who did not cause it.
    gmail.fail("GET profile", 1, Fault::throttled(90));
    let error = client.profile().await.unwrap_err();
    assert_eq!(error.retry_after(), Some(Duration::from_secs(90)));
    let error = client.labels().await.unwrap_err();
    assert!(matches!(error, GmailError::Paused { .. }));
    assert_eq!(error.kind(), ErrorKind::Throttled);
}

#[tokio::test]
async fn no_answer_and_no_server_are_told_apart() {
    let gmail = FakeGmail::start().await;
    let hurried = config(&gmail).with_timeouts(Duration::from_secs(5), Duration::from_millis(200));
    let client = GmailClient::new(hurried, gmail.tokens()).unwrap();
    gmail.fail("GET profile", 1, Fault::Slow(Duration::from_secs(2)));
    let error = client.profile().await.unwrap_err();
    assert!(matches!(error, GmailError::Timeout), "{error}");
    gmail.fail("GET profile", 1, Fault::LostRequest);
    let error = client.profile().await.unwrap_err();
    assert!(matches!(error, GmailError::Network(_)), "{error}");

    let nobody = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}/", nobody.local_addr().unwrap());
    drop(nobody);
    let endpoint = GmailEndpoint::at(address.parse().unwrap()).unwrap();
    let away = GmailConfig::default()
        .with_endpoint(endpoint)
        .with_retry(quick());
    let client = GmailClient::new(away, gmail.tokens()).unwrap();
    let error = client.profile().await.unwrap_err();
    assert!(matches!(error, GmailError::Offline(_)), "{error}");
    assert_eq!(error.kind(), ErrorKind::Offline);
}

/// Reads the whole first record of a TLS connection. With a part of it unread, Windows ends the connection by a reset, and the
/// client may never see the answer.
async fn read_hello(stream: &mut TcpStream) {
    let mut head = [0_u8; 5];
    stream.read_exact(&mut head).await.unwrap();
    let mut hello = vec![0; usize::from(u16::from_be_bytes([head[3], head[4]]))];
    stream.read_exact(&mut hello).await.unwrap();
}

/// A server that speaks no TLS where TLS is asked for.
#[tokio::test]
async fn a_connection_that_cannot_be_secured_is_not_called_offline() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("https://{}/", listener.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            read_hello(&mut stream).await;
            let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n").await;
        }
    });
    let gmail = FakeGmail::start().await;
    let endpoint = GmailEndpoint::at(address.parse().unwrap()).unwrap();
    let config = GmailConfig::default().with_endpoint(endpoint);
    let client = GmailClient::new(config, gmail.tokens()).unwrap();
    let error = client.profile().await.unwrap_err();
    assert!(matches!(error, GmailError::Tls(_)), "{error}");
}

#[tokio::test]
async fn answers_that_are_not_googles_are_refused() {
    let (gmail, client) = mailbox().await;
    for body in [
        "",
        "<html>Sign in to the hotel's network</html>",
        "[]",
        "{}",
    ] {
        gmail.fail("GET profile", 1, Fault::Body(body.to_owned()));
        let error = client.profile().await.unwrap_err();
        assert!(
            matches!(error, GmailError::UnexpectedResponse { status: 200, .. }),
            "{body}: {error}"
        );
    }
}

fn mails(gmail: &FakeGmail, count: usize) -> Vec<MessageId> {
    (0..count)
        .map(|n| gmail.deliver_text("bob@example.com", &n.to_string(), "x"))
        .collect()
}

#[tokio::test]
async fn only_what_failed_in_a_batch_is_asked_again() {
    let (gmail, client) = mailbox().await;
    let ids = mails(&gmail, 60);
    for (at, fault) in [
        (3, Fault::throttled(0)),
        (4, Fault::status(403, "userRateLimitExceeded")),
        (5, Fault::status(500, "backendError")),
        (6, Fault::LeftOut),
        (7, Fault::status(401, "authError")),
    ] {
        gmail.fail(ids[at].as_str(), 1, fault);
    }
    let rows = client.message_summaries(&ids).await.unwrap();
    for (row, id) in rows.iter().zip(&ids) {
        assert_eq!(&row.as_ref().unwrap().id, id);
    }
    // Batches of 25, 25 and 10, and one more for the five.
    assert_eq!(count(&gmail, "POST batch"), 4);
    assert_eq!(count(&gmail, "GET messages/"), 60);
}

#[tokio::test]
async fn a_batch_fails_with_what_its_part_failed_with() {
    let (gmail, client) = mailbox().await;
    let ids = mails(&gmail, 3);
    for (times, fault, kind) in [
        (2, Fault::status(401, "authError"), ErrorKind::SignInAgain),
        (4, Fault::throttled(0), ErrorKind::Throttled),
        (4, Fault::LeftOut, ErrorKind::ServiceUnavailable),
        (
            1,
            Fault::status(403, "domainPolicy"),
            ErrorKind::BlockedByAdmin,
        ),
        (1, Fault::Body("<html>".to_owned()), ErrorKind::Other),
        // An answer about another message.
        (1, Fault::Body(r#"{"id":"1"}"#.to_owned()), ErrorKind::Other),
    ] {
        gmail.fail(ids[1].as_str(), times, fault);
        let error = client.message_summaries(&ids).await.unwrap_err();
        assert_eq!(error.kind(), kind, "{error}");
    }
    for body in ["{}", ""] {
        gmail.fail("POST batch", 1, Fault::Body(body.to_owned()));
        let error = client.message_summaries(&ids).await.unwrap_err();
        assert!(matches!(error, GmailError::UnexpectedResponse { .. }));
    }
    // The batch as a whole is as harmless to repeat as its parts.
    gmail.fail("POST batch", 1, Fault::status(503, "backendError"));
    client.message_summaries(&ids).await.unwrap();
    assert_eq!(client.message_summaries(&[]).await.unwrap(), []);
}

#[tokio::test(start_paused = true)]
async fn the_background_leaves_room_for_the_user() {
    let gmail = FakeGmail::start().await;
    let config = config(&gmail)
        .with_budget(QuotaBudget::new(110, 50))
        .with_batch_size(1);
    let client = GmailClient::new(config, gmail.tokens()).unwrap();
    let ids = mails(&gmail, 4);
    let start = tokio::time::Instant::now();
    let background = client.in_background();
    background.message_summaries(&ids[..3]).await.unwrap();
    // The background has used its sixty units; the user still has fifty.
    client.message_summaries(&ids[..2]).await.unwrap();
    assert!(start.elapsed() < Duration::from_secs(30));
    // While the background waits for its budget, it holds back no batch of the user's.
    let (_, user_waited) = tokio::join!(
        async { background.message_summaries(&ids[3..]).await.unwrap() },
        async {
            tokio::time::sleep(Duration::from_millis(1)).await;
            let label = [my_mail_gmail::SystemLabel::Inbox.id()];
            client.label_counts(&label).await.unwrap();
            start.elapsed()
        }
    );
    assert!(user_waited < start.elapsed(), "{user_waited:?}");
    assert!(start.elapsed() >= Duration::from_mins(1));
}
