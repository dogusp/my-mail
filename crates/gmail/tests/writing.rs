//! Drafts, uploads, sending exactly once, and putting old mail in.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::pin::Pin;
use std::sync::{Arc, Mutex, Weak};

use common::{config, count, mailbox};
use my_mail_gmail::fake::{FakeGmail, FakeTokens, Fault, Listener};
use my_mail_gmail::{
    DraftId, ErrorKind, GmailClient, GmailError, Insertion, LabelId, MAX_DRAFT_BYTES, RetryPolicy,
    SendAttempt, Settled, SystemLabel,
};
use my_mail_model::Timestamp;
use std::time::Duration;

fn quiet(_: u64) {}

fn letter(subject: &str) -> Vec<u8> {
    format!(
        "From: ada@example.com\r\nTo: bob@example.com\r\nSubject: {subject}\r\n\
         Date: Mon, 01 Dec 2025 10:00:00 +0000\r\nMessage-ID: <ours@example.com>\r\n\r\nHello\r\n"
    )
    .into_bytes()
}

/// A draft that is ready to be sent.
async fn attempt(client: &GmailClient<FakeTokens>) -> SendAttempt {
    let draft = client
        .create_draft(letter("Hello"), None, &quiet)
        .await
        .unwrap();
    SendAttempt {
        draft,
        since: client.profile().await.unwrap().history_id,
        at: Timestamp::now(),
        message_id_header: Some("<ours@example.com>".to_owned()),
    }
}

fn sent(gmail: &FakeGmail) -> usize {
    gmail
        .messages()
        .iter()
        .filter(|message| message.labels.contains("SENT"))
        .count()
}

#[tokio::test]
async fn a_draft_is_made_changed_and_sent_once() {
    let (gmail, client) = mailbox().await;
    let draft = client
        .create_draft(letter("1"), None, &quiet)
        .await
        .unwrap();
    let second = client
        .update_draft(&draft, letter("2"), &quiet)
        .await
        .unwrap();
    assert_eq!(second.id, draft.id);
    assert_ne!(second.message_id, draft.message_id);
    assert_eq!(second.thread_id, draft.thread_id);
    assert_eq!(gmail.message(&second.message_id).unwrap().raw, letter("2"));
    // Whoever still has the old one does not write over the new one.
    let error = client
        .update_draft(&draft, letter("3"), &quiet)
        .await
        .unwrap_err();
    assert!(matches!(error, GmailError::DraftChanged));
    assert_eq!(client.draft(&draft.id).await.unwrap(), Some(second.clone()));
    assert_eq!(
        client.all_drafts().await.unwrap(),
        std::slice::from_ref(&second)
    );

    let attempt = SendAttempt {
        draft: second.clone(),
        since: client.profile().await.unwrap().history_id,
        at: Timestamp::now(),
        message_id_header: None,
    };
    let message = client.send_draft(&attempt).await.unwrap();
    assert!(gmail.message(&message.id).unwrap().labels.contains("SENT"));
    assert_eq!(message.thread_id, second.thread_id);
    assert_eq!(gmail.drafts(), []);
    assert_eq!(client.draft(&second.id).await.unwrap(), None);
    // There is nothing left to send twice.
    let again = client.send_draft(&attempt).await.unwrap_err();
    assert_eq!(again.kind(), ErrorKind::NotFound);
    let gone = client
        .update_draft(&second, letter("4"), &quiet)
        .await
        .unwrap_err();
    assert_eq!(gone.kind(), ErrorKind::NotFound);
    assert_eq!(sent(&gmail), 1);
}

#[tokio::test]
async fn an_answer_stays_in_its_conversation() {
    let (gmail, client) = mailbox().await;
    let first = gmail.deliver_text("bob@example.com", "Lunch", "x");
    let first = client.message_labels(&[first]).await.unwrap()[0]
        .clone()
        .unwrap();
    let draft = client
        .create_draft(letter("Re: Lunch"), first.thread_id.as_ref(), &quiet)
        .await
        .unwrap();
    assert_eq!(draft.thread_id, first.thread_id);
}

#[tokio::test]
async fn a_draft_changed_elsewhere_is_not_sent() {
    let (gmail, client) = mailbox().await;
    let attempt = attempt(&client).await;
    client
        .update_draft(&attempt.draft, letter("Changed"), &quiet)
        .await
        .unwrap();
    let error = client.send_draft(&attempt).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Changed);
    assert_eq!(count(&gmail, "drafts/send"), 0);
}

#[tokio::test]
async fn a_lost_answer_is_settled_by_the_message_id_or_the_candidates() {
    for keeps in [true, false] {
        let (gmail, client) = mailbox().await;
        gmail.keep_message_ids(keeps);
        let attempt = attempt(&client).await;
        gmail.deliver_text("bob@example.com", "Unrelated", "x");
        gmail.fail("drafts/send", 1, Fault::LostAnswer);
        let error = client.send_draft(&attempt).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
        // It was not sent again by itself.
        assert_eq!(sent(&gmail), 1);
        match client.settle_send(&attempt).await.unwrap() {
            Settled::Sent(message) if keeps => {
                assert!(gmail.message(&message.id).unwrap().labels.contains("SENT"));
            }
            Settled::Gone(found) if !keeps => {
                assert_eq!(found.len(), 1);
                assert_eq!(found[0].headers.get("Subject"), Some("Hello"));
                assert_eq!(found[0].headers.get("To"), Some("bob@example.com"));
            }
            other => panic!("{keeps}: {other:?}"),
        }
        // Even when the history has gone meanwhile.
        gmail.expire_history();
        assert!(matches!(
            client.settle_send(&attempt).await.unwrap(),
            Settled::Sent(_) | Settled::Gone(_)
        ));
    }
}

#[tokio::test]
async fn a_lost_request_leaves_the_draft() {
    let (gmail, client) = mailbox().await;
    let attempt = attempt(&client).await;
    gmail.fail("drafts/send", 1, Fault::LostRequest);
    let error = client.send_draft(&attempt).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
    let settled = client.settle_send(&attempt).await.unwrap();
    assert_eq!(settled, Settled::StillDraft(attempt.draft.clone()));
    // A draft that was deleted elsewhere is gone, and nothing was sent.
    gmail.delete(&attempt.draft.message_id);
    assert_eq!(
        client.settle_send(&attempt).await.unwrap(),
        Settled::Gone(Vec::new())
    );
}

#[tokio::test]
async fn sending_is_only_repeated_when_nothing_was_done() {
    let (gmail, client) = mailbox().await;
    // Turned away: sent again.
    let one = attempt(&client).await;
    gmail.fail("drafts/send", 1, Fault::throttled(0));
    client.send_draft(&one).await.unwrap();
    let two = attempt(&client).await;
    gmail.fail("drafts/send", 1, Fault::status(401, "authError"));
    client.send_draft(&two).await.unwrap();
    assert_eq!(sent(&gmail), 2);
    // In doubt: never.
    let three = attempt(&client).await;
    for fault in [
        Fault::status(500, "backendError"),
        Fault::status(503, "backendError"),
        Fault::Body("<html>".to_owned()),
        Fault::Body("{}".to_owned()),
    ] {
        let _ = gmail.take_asked();
        gmail.fail("drafts/send", 1, fault);
        let error = client.send_draft(&three).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::OutcomeUnknown, "{error}");
        assert_eq!(count(&gmail, "drafts/send"), 0);
    }
    // A rate reported as 403 is not repeated for sending, and it was not sent.
    gmail.fail(
        "drafts/send",
        1,
        Fault::status(403, "userRateLimitExceeded"),
    );
    let error = client.send_draft(&three).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Throttled);
    assert_eq!(sent(&gmail), 2);
}

#[tokio::test]
async fn the_limit_of_sending_does_not_stop_reading() {
    let (gmail, client) = mailbox().await;
    let attempt = attempt(&client).await;
    gmail.fail(
        "drafts/send",
        1,
        Fault::Answer {
            status: 429,
            reason: "rateLimitExceeded",
            message: "User-rate limit exceeded (Mail sending)".to_owned(),
            retry_after: Some(3600),
        },
    );
    let error = client.send_draft(&attempt).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SendingLimit);
    assert_eq!(error.retry_after(), Some(Duration::from_hours(1)));
    client.profile().await.unwrap();
}

#[tokio::test]
async fn a_send_that_would_leave_late_does_not_leave() {
    let (gmail, _) = mailbox().await;
    let patient = RetryPolicy::new(3, Duration::from_secs(1), Duration::from_mins(1));
    let client = GmailClient::new(config(&gmail).with_retry(patient), gmail.tokens()).unwrap();
    let attempt = attempt(&client).await;
    gmail.fail("drafts/send", 1, Fault::throttled(4));
    let error = client.send_draft(&attempt).await.unwrap_err();
    assert!(matches!(error, GmailError::CheckAgain), "{error}");
    assert_eq!(count(&gmail, "drafts/send"), 0);
}

#[tokio::test]
async fn a_large_message_goes_in_pieces_and_continues_where_it_broke() {
    let (gmail, client) = mailbox().await;
    let mut large = letter("Large");
    large.resize(20 * 1024 * 1024 + 5, b'x');
    let steps = Mutex::new(Vec::new());
    let progress = |arrived| steps.lock().unwrap().push(arrived);
    // The second piece arrives, but nobody says so.
    gmail.fail(
        "PUT upload/gmail/v1/sessions",
        1,
        Fault::Slow(Duration::ZERO),
    );
    gmail.fail("PUT upload/gmail/v1/sessions", 1, Fault::LostAnswer);
    let draft = client
        .create_draft(large.clone(), None, &progress)
        .await
        .unwrap();
    assert!(gmail.message(&draft.message_id).unwrap().raw == large);
    let size = large.len() as u64;
    let piece = 8 * 1024 * 1024;
    assert_eq!(*steps.lock().unwrap(), [piece, 2 * piece, size]);
    let asked: Vec<String> = gmail
        .asked()
        .into_iter()
        .filter(|asked| asked.path.starts_with("session"))
        .map(|asked| asked.path)
        .collect();
    assert_eq!(asked.len(), 4);
    assert_eq!(asked[2], format!("session bytes */{size}"));
    assert_eq!(gmail.drafts().len(), 1);
}

#[tokio::test]
async fn a_lost_answer_to_the_last_piece_makes_no_second_draft() {
    let (gmail, client) = mailbox().await;
    gmail.fail("PUT upload/gmail/v1/sessions", 1, Fault::LostAnswer);
    let draft = client
        .create_draft(letter("x"), None, &quiet)
        .await
        .unwrap();
    assert_eq!(gmail.drafts(), [(draft.id, draft.message_id)]);
    // The first request too: a session alone is no draft.
    gmail.fail("POST upload/", 1, Fault::LostRequest);
    let error = client
        .create_draft(letter("y"), None, &quiet)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Offline);
    assert_eq!(gmail.drafts().len(), 1);
}

#[tokio::test]
async fn a_session_lost_after_its_last_piece_leaves_it_open() {
    let (gmail, client) = mailbox().await;
    let since = gmail.history_id();
    gmail.fail("PUT upload/gmail/v1/sessions", 1, Fault::LostAnswer);
    gmail.fail(
        "PUT upload/gmail/v1/sessions",
        1,
        Fault::status(404, "notFound"),
    );
    let error = client
        .create_draft(letter("x"), None, &quiet)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
    let found = client.drafts_made_since(since).await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(
        client.drafts_made_since(gmail.history_id()).await.unwrap(),
        []
    );
    // Changing one may be done twice, so there the client begins again by itself.
    gmail.fail(
        "PUT upload/gmail/v1/sessions",
        1,
        Fault::status(410, "gone"),
    );
    client
        .update_draft(&found[0], letter("y"), &quiet)
        .await
        .unwrap();
    // And a session that was lost before anything came of it.
    gmail.fail(
        "PUT upload/gmail/v1/sessions",
        1,
        Fault::status(404, "notFound"),
    );
    client
        .create_draft(letter("z"), None, &quiet)
        .await
        .unwrap();
    assert_eq!(gmail.drafts().len(), 2);
}

/// The draft holds the new message, and nobody said so: that is not the same as not done.
#[tokio::test]
async fn an_update_nobody_answers_for_is_open() {
    let (gmail, client) = mailbox().await;
    let draft = client
        .create_draft(letter("1"), None, &quiet)
        .await
        .unwrap();
    gmail.fail("PUT upload/gmail/v1/sessions", 1, Fault::LostAnswer);
    gmail.fail(
        "PUT upload/gmail/v1/sessions",
        9,
        Fault::status(503, "backendError"),
    );
    let error = client
        .update_draft(&draft, letter("2"), &quiet)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
    let there = client.draft(&draft.id).await.unwrap().unwrap();
    assert_ne!(there.message_id, draft.message_id);
    assert_eq!(gmail.message(&there.message_id).unwrap().raw, letter("2"));
}

/// Another device sends the draft while its new text is on the way: nothing takes its place, and it is said to be gone.
#[tokio::test]
async fn a_draft_sent_during_its_update_is_gone() {
    let (gmail, client) = mailbox().await;
    let draft = client
        .create_draft(letter("1"), None, &quiet)
        .await
        .unwrap();
    // More than one piece.
    let mut large = letter("2");
    large.resize(9 * 1024 * 1024, b'x');
    let send = |_| {
        gmail.send_draft(&draft.id);
    };
    let error = client.update_draft(&draft, large, &send).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert_eq!(gmail.drafts().len(), 0);
}

/// Between a request that failed and the same one again another device writes into the draft. That stays, and nothing takes its place.
#[tokio::test]
async fn a_draft_changed_while_a_request_waits_to_be_repeated_stays() {
    struct Other {
        gmail: Weak<FakeGmail>,
        draft: DraftId,
        what: &'static str,
        turns: Mutex<u8>,
    }
    impl Listener for Other {
        fn comes<'a>(
            &'a self,
            request: &'a str,
        ) -> Pin<Box<dyn Future<Output = Option<Fault>> + Send + 'a>> {
            Box::pin(async move {
                if !request.starts_with(self.what) {
                    return None;
                }
                let mut turns = self.turns.lock().unwrap();
                *turns += 1;
                (*turns == 1).then(|| {
                    let gmail = self.gmail.upgrade().unwrap();
                    gmail.rewrite_draft(&self.draft, &letter("theirs"));
                    Fault::status(503, "backendError")
                })
            })
        }

        fn goes<'a>(&'a self, _: &'a str) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
            Box::pin(async {})
        }
    }
    for what in ["DELETE", "PUT /upload/gmail/v1/sessions"] {
        let (gmail, client) = mailbox().await;
        let gmail = Arc::new(gmail);
        let draft = client
            .create_draft(letter("1"), None, &quiet)
            .await
            .unwrap();
        gmail.listen(Arc::new(Other {
            gmail: Arc::downgrade(&gmail),
            draft: draft.id.clone(),
            what,
            turns: Mutex::new(0),
        }));
        if what == "DELETE" {
            let error = client.delete_draft(&draft).await.unwrap_err();
            assert!(matches!(error, GmailError::DraftChanged), "{error}");
        } else {
            let error = client
                .update_draft(&draft, letter("2"), &quiet)
                .await
                .unwrap_err();
            // The piece had no clear answer, and may still have been ours.
            assert_eq!(error.kind(), ErrorKind::OutcomeUnknown, "{error}");
        }
        let now = gmail.drafts();
        assert_eq!(now.len(), 1, "{what}");
        assert_eq!(gmail.message(&now[0].1).unwrap().raw, letter("theirs"));
    }
}

/// What nobody touched is deleted and replaced all the same, when Gmail fails once or a message takes several pieces.
#[tokio::test]
async fn a_draft_nobody_touched_is_looked_at_again_and_done_with() {
    let (gmail, client) = mailbox().await;
    let draft = client
        .create_draft(letter("1"), None, &quiet)
        .await
        .unwrap();
    let mut large = letter("2");
    large.resize(9 * 1024 * 1024, b'x');
    let looks = count(&gmail, "GET drafts/");
    let draft = client.update_draft(&draft, large, &quiet).await.unwrap();
    assert_eq!(count(&gmail, "GET drafts/"), looks + 2);
    // One piece right after the look needs no other.
    let draft = client
        .update_draft(&draft, letter("3"), &quiet)
        .await
        .unwrap();
    assert_eq!(count(&gmail, "GET drafts/"), looks + 3);
    gmail.fail("DELETE drafts", 1, Fault::status(503, "backendError"));
    assert!(client.delete_draft(&draft).await.unwrap());
    assert_eq!(count(&gmail, "GET drafts/"), looks + 5);
    assert_eq!(gmail.drafts().len(), 0);
}

/// A service that goes on failing is asked as often as the policy says, and the draft stays.
#[tokio::test]
async fn a_deletion_that_goes_on_failing_ends() {
    let (gmail, client) = mailbox().await;
    let draft = client
        .create_draft(letter("1"), None, &quiet)
        .await
        .unwrap();
    gmail.fail("DELETE drafts", 99, Fault::status(503, "backendError"));
    let error = client.delete_draft(&draft).await.unwrap_err();
    assert!(
        matches!(error, GmailError::ServiceUnavailable { .. }),
        "{error}"
    );
    // Once, and three times more.
    assert_eq!(count(&gmail, "GET drafts/"), 4);
    assert_eq!(gmail.drafts().len(), 1);
}

#[tokio::test]
async fn sessions_that_are_always_lost_end() {
    let (gmail, client) = mailbox().await;
    gmail.fail(
        "PUT upload/gmail/v1/sessions",
        9,
        Fault::status(404, "notFound"),
    );
    let error = client
        .create_draft(letter("x"), None, &quiet)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert_eq!(count(&gmail, "POST upload/drafts"), 3);
}

#[tokio::test]
async fn an_upload_that_makes_no_progress_ends() {
    let (gmail, client) = mailbox().await;
    gmail.fail(
        "PUT upload/gmail/v1/sessions",
        99,
        Fault::status(503, "backendError"),
    );
    let error = client
        .create_draft(letter("x"), None, &quiet)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
    let (gmail, client) = mailbox().await;
    gmail.fail(
        "PUT upload/gmail/v1/sessions",
        99,
        Fault::status(400, "badRequest"),
    );
    let error = client
        .create_draft(letter("x"), None, &quiet)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Other);
    // No token was sent to the session, so its refusal is not the account's.
    let (gmail, client) = mailbox().await;
    gmail.fail(
        "PUT upload/gmail/v1/sessions",
        1,
        Fault::status(401, "authError"),
    );
    let error = client
        .create_draft(letter("x"), None, &quiet)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AccessDenied);
}

#[tokio::test]
async fn what_cannot_be_uploaded_is_not_tried() {
    let (gmail, client) = mailbox().await;
    let too_large = vec![b'x'; usize::try_from(MAX_DRAFT_BYTES).unwrap() + 1];
    let error = client
        .create_draft(too_large, None, &quiet)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::TooLarge);
    let error = client
        .create_draft(Vec::new(), None, &quiet)
        .await
        .unwrap_err();
    assert!(matches!(error, GmailError::InvalidInput(_)));
    assert_eq!(gmail.asked(), []);
    // Gmail's own word on the size.
    gmail.fail("POST upload/", 1, Fault::status(413, "uploadTooLarge"));
    let error = client
        .create_draft(letter("x"), None, &quiet)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::TooLarge);
    // An answer without an address for the upload.
    gmail.fail("POST upload/", 1, Fault::Body(String::new()));
    let error = client
        .create_draft(letter("x"), None, &quiet)
        .await
        .unwrap_err();
    assert!(matches!(error, GmailError::UnexpectedResponse { .. }));
}

#[tokio::test]
async fn old_mail_is_put_in_with_its_date_and_labels() {
    let (gmail, client) = mailbox().await;
    let work = gmail.add_label("Work");
    let mut how = Insertion::default();
    how.labels = vec![work.clone(), SystemLabel::Unread.id()];
    let message = client
        .insert_message(letter("Old"), &how, &quiet)
        .await
        .unwrap();
    assert_eq!(message.labels.len(), 2);
    assert_eq!(
        message.received_at.unwrap().unix_millis(),
        1_764_583_200_000
    );
    assert_eq!(gmail.message(&message.id).unwrap().raw, letter("Old"));
    how.as_if_received = true;
    client
        .insert_message(letter("Old"), &how, &quiet)
        .await
        .unwrap();
    assert_eq!(count(&gmail, "POST upload/messages/import"), 1);
    how.labels = vec![LabelId::from(SystemLabel::Draft)];
    assert!(
        client
            .insert_message(letter("Old"), &how, &quiet)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_file_is_put_in_a_piece_at_a_time() {
    let (gmail, client) = mailbox().await;
    let mut long = letter("Long");
    // Two pieces of 8 MiB and a rest, with a line's number in each line.
    while long.len() < 17 * 1024 * 1024 {
        let line = format!("{:>70}\r\n", long.len());
        long.extend_from_slice(line.as_bytes());
    }
    let size = long.len() as u64;
    // One piece does not arrive and is read again; the answer to another gets lost.
    gmail.fail("PUT upload/gmail/v1/sessions", 1, Fault::LostRequest);
    gmail.fail("PUT upload/gmail/v1/sessions", 1, Fault::LostAnswer);
    let mut file = std::io::Cursor::new(long.clone());
    let message = client
        .insert_file(&mut file, size, &Insertion::default(), &quiet)
        .await
        .unwrap();
    assert!(gmail.message(&message.id).unwrap().raw == long);

    // A file that is shorter than was said gives no message.
    let before = gmail.messages().len();
    let mut file = std::io::Cursor::new(long);
    let error = client
        .insert_file(&mut file, size + 1, &Insertion::default(), &quiet)
        .await
        .unwrap_err();
    assert!(matches!(error, GmailError::Source(_)), "{error}");
    assert_eq!(gmail.messages().len(), before);
}

#[tokio::test]
async fn a_draft_is_deleted_for_good_when_it_is_the_one_last_seen() {
    let (gmail, client) = mailbox().await;
    let draft = client
        .create_draft(letter("1"), None, &quiet)
        .await
        .unwrap();
    let there = client
        .update_draft(&draft, letter("2"), &quiet)
        .await
        .unwrap();
    // Somebody else wrote it anew: it is not the one that was to go.
    let error = client.delete_draft(&draft).await.unwrap_err();
    assert!(matches!(error, GmailError::DraftChanged));
    assert_eq!(count(&gmail, "DELETE"), 0);
    assert_eq!(gmail.drafts().len(), 1);
    // The answer is lost. That it is gone when it is asked for again is no error.
    gmail.fail("DELETE drafts", 1, Fault::LostAnswer);
    let error = client.delete_draft(&there).await.unwrap_err();
    assert!(matches!(error, GmailError::Network(_)), "{error}");
    assert_eq!((gmail.drafts(), gmail.messages().len()), (vec![], 0));
    let is_by_this = client.delete_draft(&there).await.unwrap();
    assert!(!is_by_this, "somebody else may have sent it");
    // Anything else is one.
    let draft = client
        .create_draft(letter("3"), None, &quiet)
        .await
        .unwrap();
    gmail.fail("DELETE drafts", 1, Fault::status(403, "forbidden"));
    let error = client.delete_draft(&draft).await.unwrap_err();
    assert_ne!(error.kind(), ErrorKind::NotFound);
    assert_eq!(gmail.drafts().len(), 1);
    assert!(client.delete_draft(&draft).await.unwrap());
    assert_eq!(gmail.drafts().len(), 0);
}
