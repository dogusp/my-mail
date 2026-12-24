//! The outbox: Undo, waiting, failing, not knowing, restarting.

use std::time::Duration;

use my_mail_sync::Connectivity;

use super::super::*;
use super::support::{Bench, Fault};

fn with_undo(bench: &Bench) {
    bench
        .settings
        .send_modify(|settings| settings.undo_send = UndoWindow::Seconds5);
}

#[tokio::test]
async fn a_message_is_held_for_undo_and_then_sent() {
    let mut bench = Bench::new().await;
    with_undo(&bench);
    let compose = bench.written("hello").await;
    let draft = bench.sends(compose).await;
    let first = bench.notice(|_| true).await;
    let subject = "Lunch".to_owned();
    assert_eq!(
        first,
        Notice::Sending {
            draft,
            subject: subject.clone(),
            left: 5
        }
    );
    let compose = bench.next_compose();
    bench.send(WritingCommand::TakeBack { draft, compose });
    assert!(bench.content(compose).await.body.contains("hello"));
    bench.outbox_is_empty().await;

    let began = tokio::time::Instant::now();
    let draft = bench.sends(compose).await;
    for left in (0..=5).rev() {
        let notice = bench.notice(|_| true).await;
        assert_eq!(
            notice,
            Notice::Sending {
                draft,
                subject: subject.clone(),
                left
            }
        );
        if left > 0 {
            assert!(bench.graph.sent().is_empty());
        }
    }
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    assert!(began.elapsed() >= Duration::from_secs(5));
    assert_eq!(bench.graph.sent().len(), 1);
    // Too late.
    let compose = bench.next_compose();
    bench.send(WritingCommand::TakeBack { draft, compose });
    bench
        .find(|event| matches!(event, WritingEvent::NotOpened { .. }).then_some(()))
        .await;
    bench.stop().await;
}

#[tokio::test]
async fn quitting_sends_what_is_held() {
    let mut bench = Bench::new().await;
    // It ends as soon as nothing is under way; how long that may take is not what this is about.
    bench.stop().await;
    bench.config.quit_patience = Duration::from_secs(15);
    bench.start();
    with_undo(&bench);
    let compose = bench.written("bye").await;
    bench.attach(compose, "a.txt", b"aaa");
    bench.sends(compose).await;
    bench.stop().await;
    assert_eq!(bench.graph.sent().len(), 1);
    assert_eq!(bench.graph.sent()[0].files.len(), 1);
    assert_eq!(bench.store.drafts().await.unwrap(), []);
}

#[tokio::test]
async fn quitting_keeps_what_is_open_and_does_not_wait_for_ever() {
    let mut bench = Bench::new().await;
    bench.config.quit_patience = Duration::from_millis(300);
    bench.stop().await;
    bench.start();
    let compose = bench.written("half a").await;
    bench.saved(compose).await;
    bench.write(compose, "half a sentence");
    bench.graph.fail("PATCH", Fault::Silent);
    bench.stop().await;
    bench.graph.forgive();
    let rows = bench.store.drafts().await.unwrap();
    let (_, body) = bench.store.whole_draft(rows[0].id).await.unwrap().unwrap();
    assert!(body.contains("half a sentence"));
    // A sending that is cut off is never begun again by itself.
    bench.start();
    let compose = bench.written("cut off").await;
    bench.saved(compose).await;
    bench.graph.fail("/send", Fault::DoneAndSilent);
    bench.sends(compose).await;
    bench.graph.struck("/send").await;
    bench.stop().await;
    assert_eq!(bench.store.drafts().await.unwrap().len(), 2);
    bench.start();
    bench
        .until("it is found to be sent", async || {
            bench.store.drafts().await.unwrap().len() == 1
        })
        .await;
    assert_eq!(bench.graph.count("/send"), 1);
    bench.stop().await;
}

#[tokio::test]
async fn the_time_to_undo_begins_when_the_files_are_there() {
    let mut bench = Bench::new().await;
    with_undo(&bench);
    bench.graph.fail("PUT", Fault::Silent);
    let compose = bench.written("with a file").await;
    bench.attach(compose, "large.bin", &vec![1_u8; 5 * 1024 * 1024]);
    let draft = bench.sends(compose).await;
    let notice = bench.notice(|_| true).await;
    assert!(matches!(notice, Notice::WaitsForFiles { files, .. } if files.len() == 1));
    let message = bench
        .outbox(|state| matches!(state, OutboxState::Files { .. }))
        .await;
    assert!(!message.needs_you());
    // Killed: the file goes on at the next start, and nothing is held any more.
    bench.graph.struck("PUT").await;
    bench.kill().await;
    bench.start();
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    assert_eq!(bench.graph.sent()[0].files.len(), 1);
    bench.stop().await;
}

#[tokio::test]
async fn offline_a_message_waits_and_can_be_taken_back() {
    let mut bench = Bench::new().await;
    bench.network.send_replace(Connectivity::Offline);
    let compose = bench.written("later").await;
    let draft = bench.sends(compose).await;
    bench
        .notice(|notice| *notice == Notice::WaitsForConnection { draft })
        .await;
    bench.outbox(|state| *state == OutboxState::Offline).await;
    let compose = bench.next_compose();
    bench.send(WritingCommand::TakeBack { draft, compose });
    bench.content(compose).await;
    let draft = bench.sends(compose).await;
    bench.stop().await;
    bench.start();
    bench.outbox(|state| *state == OutboxState::Offline).await;
    bench.network.send_replace(Connectivity::Online);
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    assert_eq!(bench.graph.sent().len(), 1);
    bench.stop().await;
}

/// A message whose sending got no answer, and that was not found among the sent ones.
pub(super) async fn unsure(bench: &mut Bench) -> DraftId {
    let compose = bench.written("did it go?").await;
    bench.saved(compose).await;
    bench.graph.fail("/send", Fault::NotDone);
    let draft = bench.sends(compose).await;
    bench
        .notice(|notice| matches!(notice, Notice::Unsure { .. }))
        .await;
    let message = bench.outbox(|state| *state == OutboxState::Unsure).await;
    assert!(message.needs_you());
    draft
}

#[tokio::test]
async fn nobody_knows_and_only_the_user_decides() {
    let mut bench = Bench::new().await;
    let draft = unsure(&mut bench).await;
    // However long it takes, whatever happens to the connection, and after a restart.
    bench.network.send_replace(Connectivity::Offline);
    bench.network.send_replace(Connectivity::Online);
    tokio::time::sleep(Duration::from_millis(300)).await;
    bench.stop().await;
    bench.start();
    bench.outbox(|state| *state == OutboxState::Unsure).await;
    bench.send(WritingCommand::Look { draft });
    bench
        .notice(|notice| matches!(notice, Notice::Unsure { .. }))
        .await;
    assert_eq!(bench.graph.count("/send"), 1);
    // It cannot be taken back: it may be out.
    let compose = bench.next_compose();
    bench.send(WritingCommand::TakeBack { draft, compose });
    bench
        .notice(|notice| *notice == Notice::TooLate { draft })
        .await;
    bench.send(WritingCommand::SendAgain { draft });
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    assert_eq!(
        (bench.graph.sent().len(), bench.graph.count("/send")),
        (1, 2)
    );

    let draft = unsure(&mut bench).await;
    bench.send(WritingCommand::WasSent { draft });
    bench.outbox_is_empty().await;
    assert_eq!(bench.graph.count("/send"), 3);

    let draft = unsure(&mut bench).await;
    bench.graph.elsewhere(|mails| {
        for mail in mails.values_mut() {
            mail.is_draft = false;
        }
    });
    bench.send(WritingCommand::Look { draft });
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    bench.stop().await;
}

#[tokio::test]
async fn an_answer_that_is_lost_is_found_among_the_sent() {
    let mut bench = Bench::new().await;
    let compose = bench.written("sent once").await;
    bench.graph.fail("/send", Fault::Lost);
    let draft = bench.sends(compose).await;
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    assert_eq!(
        (bench.graph.sent().len(), bench.graph.count("/send")),
        (1, 1)
    );
    assert!(
        !bench
            .heard
            .iter()
            .any(|event| { matches!(event, WritingEvent::Notice(Notice::Unsure { .. })) })
    );
    bench.stop().await;
}

#[tokio::test]
async fn sent_again_although_it_was_out_it_is_a_second_message() {
    let mut bench = Bench::new().await;
    let draft = unsure(&mut bench).await;
    // It arrived after all, and the user did not see it.
    bench.graph.elsewhere(|mails| {
        for mail in mails.values_mut() {
            mail.is_draft = false;
        }
    });
    bench.send(WritingCommand::SendAgain { draft });
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    assert_eq!(bench.graph.mails().len(), 2, "the user asked for it");
    bench.stop().await;
}

#[tokio::test]
async fn a_refused_message_says_why_and_can_be_put_right() {
    let mut bench = Bench::new().await;
    let compose = bench.written("hello").await;
    bench.saved(compose).await;
    bench
        .graph
        .fail("/send", Fault::Refused(400, "ErrorInvalidRecipients"));
    let draft = bench.sends(compose).await;
    let notice = bench
        .notice(|notice| matches!(notice, Notice::Failed { .. }))
        .await;
    assert!(matches!(
        notice,
        Notice::Failed {
            reason: FailureReason::RecipientRefused,
            ..
        }
    ));
    bench.stop().await;
    bench.start();
    let message = bench
        .outbox(|state| matches!(state, OutboxState::Failed { .. }))
        .await;
    assert_eq!((message.draft, message.needs_you()), (draft, true));
    assert_eq!(message.people.len(), 1);
    bench.send(WritingCommand::QueryOutboxText { draft });
    let text = bench
        .find(|event| match event {
            WritingEvent::OutboxText { text, .. } => Some(text.clone()),
            _ => None,
        })
        .await;
    assert_eq!(text.trim(), "hello");
    let compose = bench.next_compose();
    bench.send(WritingCommand::TakeBack { draft, compose });
    bench.content(compose).await;
    bench.send(WritingCommand::RemoveRecipient {
        compose,
        field: Field::To,
        index: 0,
    });
    bench.send(WritingCommand::Send {
        compose,
        anyway: false,
    });
    bench
        .find(|event| {
            matches!(
                event,
                WritingEvent::Blocked {
                    blocker: SendBlocker::NoRecipient,
                    ..
                }
            )
            .then_some(())
        })
        .await;
    bench.address(compose, "tom@example.com");
    let draft = bench.sends(compose).await;
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    assert_eq!(bench.graph.sent()[0].to, ["tom@example.com"]);
    bench.stop().await;
}

#[tokio::test]
async fn a_busy_server_is_asked_again_and_not_for_ever() {
    let mut bench = Bench::new().await;
    let compose = bench.written("busy").await;
    bench.saved(compose).await;
    // More than one request is tried with; the client asks twice by itself.
    for _ in 0..3 {
        bench
            .graph
            .fail("/send", Fault::Refused(429, "TooManyRequests"));
    }
    let draft = bench.sends(compose).await;
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    let compose = bench.written("busy for ever").await;
    bench.saved(compose).await;
    for _ in 0..40 {
        bench
            .graph
            .fail("/send", Fault::Refused(429, "TooManyRequests"));
    }
    bench.sends(compose).await;
    let notice = bench
        .notice(|notice| matches!(notice, Notice::Failed { .. }))
        .await;
    assert!(matches!(
        notice,
        Notice::Failed {
            reason: FailureReason::TriedTooOften,
            ..
        }
    ));
    bench.stop().await;
}

#[tokio::test]
async fn a_file_that_cannot_be_uploaded_holds_the_message_and_can_be_left_out() {
    let mut bench = Bench::new().await;
    bench.graph.fail(
        "/attachments",
        Fault::Refused(413, "ErrorMessageSizeExceeded"),
    );
    let compose = bench.written("with a file").await;
    bench.network.send_replace(Connectivity::Offline);
    bench.attach(compose, "a.txt", b"aaa");
    let draft = bench.sends(compose).await;
    bench.network.send_replace(Connectivity::Online);
    let message = bench
        .outbox(|state| matches!(state, OutboxState::Failed { .. }))
        .await;
    let OutboxState::Failed { reason, files } = message.state else {
        unreachable!()
    };
    assert_eq!((reason, files.len()), (FailureReason::TooLarge, 1));
    assert!(
        bench.graph.sent().is_empty(),
        "never without the file by itself"
    );
    bench.send(WritingCommand::SendWithoutFiles { draft, files });
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    assert!(bench.graph.sent()[0].files.is_empty());
    bench.stop().await;
}

#[tokio::test]
async fn a_message_deleted_from_the_outbox_comes_back_with_undo_or_goes() {
    let mut bench = Bench::new().await;
    bench.network.send_replace(Connectivity::Offline);
    let compose = bench.written("away").await;
    let draft = bench.sends(compose).await;
    bench.send(WritingCommand::DeleteUnsent { draft });
    bench.outbox_is_empty().await;
    bench.send(WritingCommand::UndoDiscard {
        draft,
        compose: None,
    });
    bench.outbox(|state| *state == OutboxState::Offline).await;
    bench.send(WritingCommand::DeleteUnsent { draft });
    bench.outbox_is_empty().await;
    bench.network.send_replace(Connectivity::Online);
    bench
        .until("it is gone", async || {
            bench.store.drafts().await.unwrap().is_empty()
        })
        .await;
    assert!(bench.graph.sent().is_empty() && bench.graph.drafts().is_empty());
    bench.stop().await;
}

#[tokio::test]
async fn a_message_of_a_removed_account_waits_for_it_to_come_back() {
    let mut bench = Bench::new().await;
    bench.network.send_replace(Connectivity::Offline);
    let compose = bench.written("whose?").await;
    let draft = bench.sends(compose).await;
    let all = bench.mailboxes.borrow().clone();
    bench.mailboxes.send_replace(Vec::new());
    bench.outbox_is_empty().await;
    bench.network.send_replace(Connectivity::Online);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(bench.graph.asked(), Vec::<String>::new());
    bench.mailboxes.send_replace(all);
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    bench.stop().await;
}

#[tokio::test]
async fn send_again_counts_while_the_text_is_still_on_its_way() {
    let mut bench = Bench::new().await;
    let compose = bench.written("first").await;
    bench.saved(compose).await;
    bench.attach(compose, "a.txt", b"aaa");
    bench
        .state(compose, |state| {
            matches!(state.save, SaveState::Saved { uploading: 0, .. }) && state.files.len() == 1
        })
        .await;
    bench
        .graph
        .fail("PATCH", Fault::Refused(400, "ErrorInvalidRequest"));
    // Stored before the connection is back, so that the text goes for the message in the outbox.
    bench.network.send_replace(Connectivity::Offline);
    bench.write(compose, "second");
    let draft = bench.sends(compose).await;
    bench.outbox(|state| *state == OutboxState::Offline).await;
    bench.network.send_replace(Connectivity::Online);
    bench
        .outbox(|state| matches!(state, OutboxState::Failed { .. }))
        .await;
    bench.graph.fail("PATCH", Fault::Silent);
    bench.send(WritingCommand::SendAgain { draft });
    bench.graph.struck("PATCH").await;
    // Pressed once more, it changes nothing.
    bench.send(WritingCommand::SendAgain { draft });
    bench
        .outbox(|state| !matches!(state, OutboxState::Failed { .. }))
        .await;
    bench.kill().await;
    bench.start();
    bench
        .until("it is sent", async || {
            bench.store.drafts().await.unwrap().is_empty()
        })
        .await;
    let sent = bench.graph.sent();
    assert_eq!((sent.len(), sent[0].files.len()), (1, 1));
    assert!(sent[0].html.contains("second"));
    bench.stop().await;
}

/// Puts a message in the outbox while there is no connection, and ends the hub.
async fn queued_and_stopped(bench: &mut Bench) -> DraftId {
    bench.network.send_replace(Connectivity::Offline);
    let compose = bench.written("cut off").await;
    let draft = bench.sends(compose).await;
    bench.outbox(|state| *state == OutboxState::Offline).await;
    bench.stop().await;
    bench.network.send_replace(Connectivity::Online);
    draft
}

/// Writes into the store that an attempt began, as it is when my-mail ends right after that.
async fn attempt_was_stored(bench: &Bench, draft: DraftId) {
    let row = bench.store.draft(draft).await.unwrap().unwrap();
    let mut outbox = row.outbox.unwrap();
    outbox.state = "sending:1".to_owned();
    outbox.attempts = 1;
    outbox.uploads_pending = false;
    assert!(bench.store.write_outbox(draft, outbox).await.unwrap());
}

#[tokio::test]
async fn stopped_before_the_attempt_was_stored_it_is_sent_at_the_next_start() {
    let mut bench = Bench::new().await;
    queued_and_stopped(&mut bench).await;
    assert_eq!(bench.graph.count("/send"), 0);
    // The first request to send it is made now, and is cut off in its turn.
    bench.graph.fail("/send", Fault::DoneAndSilent);
    bench.start();
    bench.graph.struck("/send").await;
    bench.kill().await;
    bench.start();
    bench
        .until("it is found to be sent", async || {
            bench.store.drafts().await.unwrap().is_empty()
        })
        .await;
    assert_eq!(
        (bench.graph.count("/send"), bench.graph.sent().len()),
        (1, 1)
    );
    bench.stop().await;
}

#[tokio::test]
async fn stopped_after_the_attempt_was_stored_it_is_looked_for_and_not_sent() {
    let mut bench = Bench::new().await;
    // Its draft is on the server, and the request to send it never left.
    let compose = bench.written("cut off").await;
    bench.saved(compose).await;
    bench.network.send_replace(Connectivity::Offline);
    let draft = bench.sends(compose).await;
    bench.stop().await;
    attempt_was_stored(&bench, draft).await;
    bench.network.send_replace(Connectivity::Online);
    let before = bench.graph.asked().len();
    bench.start();
    bench
        .notice(|notice| matches!(notice, Notice::Unsure { .. }))
        .await;
    let asked = bench.graph.asked().split_off(before);
    assert!(
        asked.iter().any(|line| line.starts_with("GET")),
        "{asked:?}"
    );
    assert_eq!(bench.graph.count("/send"), 0);
    // It was under way all the time and arrives after everybody looked: the next look finds it.
    bench.graph.elsewhere(|mails| {
        for mail in mails.values_mut() {
            mail.is_draft = false;
        }
    });
    bench.send(WritingCommand::Look { draft });
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    assert_eq!(bench.graph.count("/send"), 0);
    bench.stop().await;
}

/// Its draft was never known here to be with the server, so there is nothing to look at: the user is asked, and not after a wait.
#[tokio::test]
async fn cut_off_without_a_draft_on_the_server_it_is_asked_about() {
    let mut bench = Bench::new().await;
    let draft = queued_and_stopped(&mut bench).await;
    assert!(
        bench
            .store
            .draft(draft)
            .await
            .unwrap()
            .unwrap()
            .server
            .is_none()
    );
    attempt_was_stored(&bench, draft).await;
    bench.start();
    // What is put off is tried again for ever, and says something each time.
    let told = bench.notice(|notice| matches!(notice, Notice::Unsure { .. }));
    let told = tokio::time::timeout(Duration::from_secs(30), told);
    assert!(told.await.is_ok(), "the user is never asked");
    assert_eq!(bench.graph.count("/send"), 0);
    bench.stop().await;
}

#[tokio::test]
async fn a_store_that_cannot_be_read_at_the_start_is_read_again() {
    for (table, column) in [("accounts", "position"), ("drafts", "changed_at")] {
        let mut bench = Bench::new().await;
        let draft = queued_and_stopped(&mut bench).await;
        bench.rename(table, column, "elsewhere");
        bench.start();
        // More than one reading fails.
        tokio::time::sleep(Duration::from_millis(250)).await;
        assert_eq!(bench.graph.count("/send"), 0, "{table}");
        bench.rename(table, "elsewhere", column);
        bench
            .notice(|notice| *notice == Notice::Sent { draft })
            .await;
        bench.stop().await;
    }
}
