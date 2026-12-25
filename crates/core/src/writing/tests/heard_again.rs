//! What is said while a mail is written in the outbox, which a slow disk draws out: the window is still there, so it
//! counts. The mail is taken out again and goes with it, and never without. The write waits for the test, not for a time.

use std::sync::Arc;
use std::time::Duration;

use my_mail_compose::{PictureSource, UndoWindow};
use my_mail_sync::Connectivity;

use super::super::*;
use super::support::{Bench, PNG, Tokens};

/// Presses Send on a mail that is stored, and returns while it is held on its way into the outbox; so are the next
/// `times` - 1 times.
async fn sending(bench: &mut Bench, times: usize) -> ComposeId {
    let compose = bench.written("first").await;
    bench.saved(compose).await;
    presses_send(bench, compose, times).await;
    compose
}

async fn presses_send(bench: &mut Bench, compose: ComposeId, times: usize) {
    bench.hold_outbox(times);
    bench.send(WritingCommand::Send {
        compose,
        anyway: false,
    });
    bench.outbox_is_held().await;
}

/// Lets it be written, and waits until it is sent.
async fn goes(bench: &mut Bench, compose: ComposeId) -> DraftId {
    bench.outbox_goes_on();
    let Closed::Sending(draft) = bench.closed(compose).await else {
        panic!("it is not sent");
    };
    bench.notice(|told| *told == Notice::Sent { draft }).await;
    draft
}

/// What was sent, which is one message only.
fn only_one(bench: &Bench) -> super::support::Mail {
    let mut sent = bench.graph.sent();
    assert_eq!((sent.len(), bench.graph.count("/send")), (1, 1));
    assert!(bench.graph.drafts().is_empty());
    sent.remove(0)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_is_typed_while_it_is_put_in_the_outbox_goes_along() {
    let mut bench = Bench::new().await;
    let compose = sending(&mut bench, 1).await;
    bench.write(compose, "first and last");
    bench.subject(compose, "Dinner");
    bench.address(compose, "kim@example.com");
    goes(&mut bench, compose).await;
    let sent = only_one(&bench);
    assert!(sent.html.contains("first and last"), "{}", sent.html);
    assert_eq!(sent.subject, "Dinner");
    assert_eq!(sent.to, ["sam@example.com", "kim@example.com"]);
    bench.stop().await;
}

/// Each of these is enough on its own, without a word typed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_change_goes_along_on_its_own() {
    for what in 0..3 {
        let mut bench = Bench::new().await;
        let compose = bench.written("first").await;
        bench.address(compose, "kim@example.com");
        bench.saved(compose).await;
        presses_send(&mut bench, compose, 1).await;
        match what {
            0 => bench.subject(compose, "Dinner"),
            1 => bench.address(compose, "lee@example.com"),
            _ => bench.send(WritingCommand::RemoveRecipient {
                compose,
                field: Field::To,
                index: 1,
            }),
        }
        goes(&mut bench, compose).await;
        let sent = only_one(&bench);
        let (subject, to) = match what {
            0 => ("Dinner", vec!["sam@example.com", "kim@example.com"]),
            1 => (
                "Lunch",
                vec!["sam@example.com", "kim@example.com", "lee@example.com"],
            ),
            _ => ("Lunch", vec!["sam@example.com"]),
        };
        assert_eq!(
            (sent.subject.as_str(), sent.to),
            (subject, to.iter().map(ToString::to_string).collect())
        );
        bench.stop().await;
    }
}

/// The words are asked for when only that something was typed is known.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn words_that_are_not_given_yet_are_asked_for_and_go_along() {
    let mut bench = Bench::new().await;
    let compose = sending(&mut bench, 1).await;
    bench.heard.clear();
    bench.send(WritingCommand::Edited { compose });
    bench.outbox_goes_on();
    bench
        .find(|event| matches!(event, WritingEvent::ContentWanted { .. }).then_some(()))
        .await;
    assert!(bench.graph.sent().is_empty());
    bench.send(WritingCommand::Content {
        compose,
        body: "<p>first and last</p>".to_owned(),
        signature: None,
        quote: None,
    });
    goes(&mut bench, compose).await;
    assert!(only_one(&bench).html.contains("first and last"));
    bench.stop().await;
}

/// Each write is slow and something is typed in each: it goes once nothing came during one, with all of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn it_comes_to_an_end_when_every_write_is_slow() {
    let mut bench = Bench::new().await;
    let compose = sending(&mut bench, 4).await;
    let mut text = "first".to_owned();
    for word in ["second", "third", "fourth"] {
        text = format!("{text} {word}");
        bench.write(compose, &text);
        bench.outbox_goes_on();
        bench.outbox_is_held().await;
        assert!(bench.graph.sent().is_empty(), "it left between the two");
    }
    goes(&mut bench, compose).await;
    assert!(only_one(&bench).html.contains("first second third fourth"));
    assert_eq!(bench.holds_left(), 0);
    bench.stop().await;
}

/// Send twice (a double click) and Close change nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn send_and_close_once_more_do_not_take_it_out() {
    let mut bench = Bench::new().await;
    let compose = sending(&mut bench, 2).await;
    bench.send(WritingCommand::Send {
        compose,
        anyway: false,
    });
    bench.send(WritingCommand::Close {
        compose,
        lose: false,
    });
    goes(&mut bench, compose).await;
    only_one(&bench);
    assert_eq!(bench.holds_left(), 1, "it was put in once");
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn quitting_while_it_is_put_in_the_outbox_keeps_the_last_words() {
    for is_typed in [true, false] {
        let mut bench = Bench::new().await;
        let compose = sending(&mut bench, 1).await;
        if is_typed {
            bench.write(compose, "first and last");
        }
        let gate = Arc::clone(&bench.config.outbox_gate);
        // The hub hears of the end before it goes on.
        tokio::join!(biased; bench.stop(), async { gate.open() });
        bench.start();
        bench
            .until("it goes, now or at the next start", async || {
                bench.graph.sent().len() == 1
            })
            .await;
        let sent = only_one(&bench);
        assert_eq!(sent.html.contains("first and last"), is_typed);
        bench.stop().await;
    }
}

/// Discard is the last word: before, the mail went although it was thrown away.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_mail_that_is_discarded_while_it_is_put_in_the_outbox_does_not_go() {
    let mut bench = Bench::new().await;
    let compose = sending(&mut bench, 1).await;
    bench.send(WritingCommand::Discard { compose });
    bench.outbox_goes_on();
    let how = bench.closed(compose).await;
    assert!(matches!(how, Closed::Discarded(_)), "{how:?}");
    bench
        .until("it is thrown away", async || {
            bench.graph.drafts().is_empty()
        })
        .await;
    bench.outbox_is_empty().await;
    assert_eq!(bench.graph.count("/send"), 0);
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_account_chosen_while_it_is_put_in_the_outbox_sends_it() {
    let mut bench = Bench::new().await;
    let second = bench.second_account().await;
    bench.mailboxes.send_modify(|all| all[1].1 = Tokens::of(2));
    let compose = sending(&mut bench, 1).await;
    bench.send(WritingCommand::SetAccount {
        compose,
        account: second,
    });
    goes(&mut bench, compose).await;
    let sent = bench.graph.sent();
    assert_eq!((sent.len(), sent[0].owner), (1, 2));
    bench
        .until("the first account's copy goes", async || {
            bench.graph.drafts().is_empty()
        })
        .await;
    bench.stop().await;
}

/// The mail changes accounts at the very moment at which a save of it learns what the first account has. What the
/// save still writes down is about the message that stays behind, which my-mail deletes itself.
async fn a_save_that_ends_late(is_sending: bool) {
    let mut bench = Bench::new().await;
    let second = bench.second_account().await;
    bench.mailboxes.send_modify(|all| all[1].1 = Tokens::of(2));
    // It waits there until the save has ended, so that is what it goes by.
    bench
        .settings
        .send_modify(|all| all.undo_send = UndoWindow::Seconds5);
    let compose = bench.written("first").await;
    bench.saved(compose).await;
    bench.config.save_gate.hold();
    bench.write(compose, "first and last");
    bench.config.save_gate.is_reached().await;
    if is_sending {
        presses_send(&mut bench, compose, 1).await;
    }
    bench.send(WritingCommand::SetAccount {
        compose,
        account: second,
    });
    if is_sending {
        bench.outbox_goes_on();
    }
    // Long enough for the mail to be in the other account, if nobody waited for the save.
    tokio::time::sleep(Duration::from_millis(500)).await;
    bench.config.save_gate.open();
    let draft = if is_sending {
        let Closed::Sending(draft) = bench.closed(compose).await else {
            panic!("it is not sent");
        };
        draft
    } else {
        bench.sends(compose).await
    };
    let became = bench
        .notice(|told| !matches!(told, Notice::Sending { .. }))
        .await;
    assert_eq!(became, Notice::Sent { draft });
    let sent = bench.graph.sent();
    assert_eq!((sent.len(), sent[0].owner), (1, 2));
    assert!(sent[0].html.contains("first and last"));
    bench
        .until("the first account's copy goes", async || {
            bench.graph.drafts().is_empty()
        })
        .await;
    bench.outbox_is_empty().await;
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_account_chosen_while_a_save_ends_and_it_is_put_in_the_outbox_sends_it() {
    a_save_that_ends_late(true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_account_chosen_while_a_save_ends_sends_it() {
    a_save_that_ends_late(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_that_is_added_while_it_is_put_in_the_outbox_goes_along() {
    let mut bench = Bench::new().await;
    let compose = sending(&mut bench, 1).await;
    bench.attach(compose, "plan.txt", b"the plan");
    goes(&mut bench, compose).await;
    let sent = only_one(&bench);
    assert_eq!(sent.files.len(), 1);
    assert_eq!(sent.files[0].bytes, b"the plan");
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_that_is_taken_out_while_it_is_put_in_the_outbox_does_not_go() {
    let mut bench = Bench::new().await;
    let compose = bench.written("first").await;
    bench.attach(compose, "secret.txt", b"secret");
    bench.attach(compose, "plan.txt", b"the plan");
    let state = bench
        .state(compose, |state| {
            state.files.len() == 2
                && state
                    .files
                    .iter()
                    .all(|file| file.progress == FileProgress::Ready && file.id > 0)
        })
        .await;
    presses_send(&mut bench, compose, 1).await;
    bench.send(WritingCommand::RemoveFile {
        compose,
        file: state.files[0].id,
    });
    goes(&mut bench, compose).await;
    let sent = only_one(&bench);
    let names: Vec<_> = sent.files.iter().map(|file| file.name.as_str()).collect();
    assert_eq!(names, ["plan.txt"]);
    bench.stop().await;
}

/// The time to undo begins when the window goes, and the last words come back with the mail.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn undo_after_the_last_words_brings_them_back() {
    let mut bench = Bench::new().await;
    bench
        .settings
        .send_modify(|all| all.undo_send = UndoWindow::Seconds5);
    bench.stop().await;
    // Five of these: nothing here takes as long as one.
    bench.config.undo_second = Duration::from_secs(60);
    bench.start();
    let compose = sending(&mut bench, 1).await;
    bench.write(compose, "first and last");
    bench.outbox_goes_on();
    let Closed::Sending(draft) = bench.closed(compose).await else {
        panic!("it is not sent");
    };
    let told = bench
        .notice(|told| matches!(told, Notice::Sending { .. }))
        .await;
    assert!(
        matches!(told, Notice::Sending { left, .. } if left > 240),
        "{told:?}"
    );
    assert_eq!(bench.graph.count("/send"), 0);
    let compose = bench.next_compose();
    bench.send(WritingCommand::TakeBack { draft, compose });
    let body = bench
        .find(|event| match event {
            WritingEvent::Opened(content) => Some(content.body.clone()),
            _ => None,
        })
        .await;
    assert!(body.contains("first and last"), "{body}");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(bench.graph.count("/send"), 0);
    bench.stop().await;
}

/// A picture that the text shows no more is deleted only when the window is gone: brought back in the last moment,
/// it goes along.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_picture_that_is_brought_back_while_it_is_put_in_the_outbox_goes_along() {
    for is_back in [true, false] {
        let mut bench = Bench::new().await;
        let compose = bench.written("first").await;
        bench.send(WritingCommand::AttachPicture {
            compose,
            bytes: PNG.to_vec(),
        });
        let id = bench
            .find(|event| match event {
                WritingEvent::Picture { content_id, .. } => Some(content_id.clone()),
                _ => None,
            })
            .await;
        bench.write(compose, "no picture");
        bench.saved(compose).await;
        presses_send(&mut bench, compose, 1).await;
        if is_back {
            let shown = picture_name(&PictureSource::Inline(id.clone()));
            bench.write(compose, &format!("look <img src=\"{shown}\">"));
        }
        goes(&mut bench, compose).await;
        let sent = only_one(&bench);
        let ids: Vec<_> = sent
            .files
            .iter()
            .map(|one| one.content_id.clone())
            .collect();
        let wanted: Vec<_> = is_back.then_some(Some(id)).into_iter().collect();
        assert_eq!(ids, wanted);
        bench.stop().await;
    }
}

/// A stored mail with a picture that its text shows no more, for which Send is pressed without a connection while the
/// store refuses to delete anything of its files.
async fn with_an_unused_picture(bench: &mut Bench) -> DraftId {
    let compose = bench.written("first").await;
    bench.send(WritingCommand::AttachPicture {
        compose,
        bytes: PNG.to_vec(),
    });
    bench
        .find(|event| matches!(event, WritingEvent::Picture { .. }).then_some(()))
        .await;
    bench.write(compose, "no picture");
    bench.saved(compose).await;
    bench.network.send_replace(Connectivity::Offline);
    bench.execute(
        "CREATE TRIGGER files_stay BEFORE UPDATE OF dropped ON draft_files \
         BEGIN SELECT RAISE(FAIL, 'full'); END; \
         CREATE TRIGGER files_stay_too BEFORE DELETE ON draft_files \
         BEGIN SELECT RAISE(FAIL, 'full'); END;",
    );
    bench.sends(compose).await
}

const FILES_MAY_GO: &str = "DROP TRIGGER files_stay; DROP TRIGGER files_stay_too;";

/// A picture that is not in the text and cannot be deleted does not go along: the user is told, and "Send again" sends
/// the mail without it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_picture_that_cannot_be_deleted_does_not_go_along() {
    let mut bench = Bench::new().await;
    let draft = with_an_unused_picture(&mut bench).await;
    let message = bench
        .outbox(|state| matches!(state, OutboxState::Failed { .. }))
        .await;
    assert!(
        matches!(
            message.state,
            OutboxState::Failed {
                reason: FailureReason::NotAsAgreed,
                ..
            }
        ),
        "{:?}",
        message.state
    );
    bench.execute(FILES_MAY_GO);
    bench.network.send_replace(Connectivity::Online);
    bench.send(WritingCommand::SendAgain { draft });
    bench.notice(|told| *told == Notice::Sent { draft }).await;
    assert!(only_one(&bench).files.is_empty());
    bench.stop().await;
}

/// my-mail was killed after the mail was put in the outbox and before the picture was deleted: the next start does
/// that, and the mail goes without a question.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_picture_that_was_not_deleted_before_a_crash_is_so_at_the_next_start() {
    let mut bench = Bench::new().await;
    let draft = with_an_unused_picture(&mut bench).await;
    bench
        .outbox(|state| matches!(state, OutboxState::Failed { .. }))
        .await;
    bench.kill().await;
    // As the store was before the end of that was written down.
    bench.execute(FILES_MAY_GO);
    bench.execute("UPDATE outbox SET state = 'queued'");
    bench.heard.clear();
    bench.start();
    bench.network.send_replace(Connectivity::Online);
    bench.notice(|told| *told == Notice::Sent { draft }).await;
    assert!(only_one(&bench).files.is_empty());
    assert!(
        !bench
            .heard
            .iter()
            .any(|event| matches!(event, WritingEvent::Notice(Notice::Failed { .. })))
    );
    bench.stop().await;
}

const NO_WAY_OUT: &str = "CREATE TRIGGER no_way_out BEFORE DELETE ON outbox \
                          BEGIN SELECT RAISE(FAIL, 'full'); END;";

/// The store refuses to take it out again: the words go all the same, for it is written over.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_last_words_go_though_it_cannot_be_taken_out_again() {
    let mut bench = Bench::new().await;
    bench.execute(NO_WAY_OUT);
    let compose = sending(&mut bench, 1).await;
    bench.write(compose, "first and last");
    bench.outbox_goes_on();
    let how = bench.closed(compose).await;
    assert!(matches!(how, Closed::Sending(_)), "{how:?}");
    bench
        .until("it goes", async || bench.graph.sent().len() == 1)
        .await;
    assert!(bench.graph.sent()[0].html.contains("first and last"));
    assert_eq!(bench.graph.count("/send"), 1);
    bench.stop().await;
}

/// The same, and my-mail is killed before it is put in again: what the store says does not go out without the words.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_mail_that_could_not_be_taken_out_again_waits_for_the_user_after_a_restart() {
    let mut bench = Bench::new().await;
    bench.stop().await;
    bench.config.text_patience = Duration::from_secs(15);
    bench.start();
    bench.execute(NO_WAY_OUT);
    let compose = sending(&mut bench, 1).await;
    bench.heard.clear();
    bench.send(WritingCommand::Edited { compose });
    bench.outbox_goes_on();
    // Its words are asked for, and it is a draft until they come.
    bench
        .find(|event| matches!(event, WritingEvent::ContentWanted { .. }).then_some(()))
        .await;
    bench.kill().await;
    bench.start();
    bench
        .notice(|told| matches!(told, Notice::Failed { .. }))
        .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(bench.graph.count("/send"), 0);
    bench.stop().await;
}

/// What the list or the window says of the whole mail is heard, too: it does not go.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_mail_that_is_given_up_while_it_is_put_in_the_outbox_does_not_go() {
    for is_from_list in [true, false] {
        let mut bench = Bench::new().await;
        let compose = bench.written("first").await;
        let draft = bench.saved(compose).await.draft.unwrap();
        presses_send(&mut bench, compose, 1).await;
        let (command, wanted) = if is_from_list {
            let command = WritingCommand::DiscardDraft { draft };
            (command, Closed::Discarded(draft))
        } else {
            let command = WritingCommand::Close {
                compose,
                lose: true,
            };
            (command, Closed::Lost)
        };
        bench.send(command);
        bench.outbox_goes_on();
        assert_eq!(bench.closed(compose).await, wanted);
        bench.outbox_is_empty().await;
        bench
            .until("it is a draft or gone", async || {
                let row = bench.store.draft(draft).await.unwrap();
                row.map(|row| (row.dropped, row.outbox.is_none()))
                    == (!is_from_list).then_some((false, true))
            })
            .await;
        assert_eq!(bench.graph.count("/send"), 0);
        bench.stop().await;
    }
}

async fn picture_in(bench: &mut Bench, compose: ComposeId) -> String {
    bench.send(WritingCommand::AttachPicture {
        compose,
        bytes: PNG.to_vec(),
    });
    picture_told(bench).await
}

async fn picture_told(bench: &mut Bench) -> String {
    let id = bench.find(|event| match event {
        WritingEvent::Picture { content_id, .. } => Some(content_id.clone()),
        _ => None,
    });
    id.await
}

/// The interface puts a picture in the text once it is copied, which is another change and heard as well.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_picture_that_is_added_while_it_is_put_in_the_outbox_goes_along() {
    let mut bench = Bench::new().await;
    let compose = sending(&mut bench, 2).await;
    bench.send(WritingCommand::AttachPicture {
        compose,
        bytes: PNG.to_vec(),
    });
    bench.outbox_goes_on();
    let id = picture_told(&mut bench).await;
    bench.outbox_is_held().await;
    let shown = picture_name(&PictureSource::Inline(id.clone()));
    bench.write(compose, &format!("look <img src=\"{shown}\">"));
    goes(&mut bench, compose).await;
    let sent = only_one(&bench);
    assert_eq!(sent.files.len(), 1);
    assert_eq!(sent.files[0].content_id.as_ref(), Some(&id));
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_picture_made_a_file_while_it_is_put_in_the_outbox_goes_as_one() {
    let mut bench = Bench::new().await;
    let compose = bench.written("first").await;
    let content_id = picture_in(&mut bench, compose).await;
    bench.write(compose, "see the file");
    bench.saved(compose).await;
    presses_send(&mut bench, compose, 1).await;
    bench.send(WritingCommand::PictureAsFile {
        compose,
        content_id,
    });
    goes(&mut bench, compose).await;
    let sent = only_one(&bench);
    assert_eq!(sent.files.len(), 1);
    assert_eq!(sent.files[0].content_id, None);
    assert_eq!(sent.files[0].bytes, PNG);
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_signature_that_is_chosen_while_it_is_put_in_the_outbox_goes_along() {
    let mut bench = Bench::new().await;
    bench.send(WritingCommand::QuerySignatures);
    bench.send(WritingCommand::AddSignature {
        name: "Work".to_owned(),
    });
    let signature = bench
        .find(|event| match event {
            WritingEvent::Signatures(all) => all.all.first().map(|one| one.id),
            _ => None,
        })
        .await;
    bench.send(WritingCommand::ChangeSignature {
        signature,
        html: "<p>Mara, Example Ltd</p>".to_owned(),
    });
    let compose = sending(&mut bench, 1).await;
    bench.send(WritingCommand::SetSignature {
        compose,
        signature: Some(signature),
    });
    goes(&mut bench, compose).await;
    let sent = only_one(&bench);
    assert!(sent.html.contains("Example Ltd"), "{}", sent.html);
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_change_of_a_signature_that_fails_says_which_one_it_was() {
    let mut bench = Bench::new().await;
    let add = |name: &str| WritingCommand::AddSignature {
        name: name.to_owned(),
    };
    bench.send(add("Work"));
    let signature = bench
        .find(|event| match event {
            WritingEvent::Signatures(all) => all.all.first().map(|one| one.id),
            _ => None,
        })
        .await;
    bench.rename("signatures", "name", "gone");
    let rename = WritingCommand::RenameSignature {
        signature,
        name: "Desk".to_owned(),
    };
    let change = |html: String| WritingCommand::ChangeSignature { signature, html };
    for (command, wanted) in [
        (add("Home"), SignatureChange::Added("Home".to_owned())),
        (rename, SignatureChange::Renamed(signature)),
        (
            change("<p>x</p>".to_owned()),
            SignatureChange::Changed(signature),
        ),
    ] {
        bench.send(command);
        let failed = bench
            .find(|event| match event {
                WritingEvent::SignaturesFailed { change, .. } => Some(change.clone()),
                _ => None,
            })
            .await;
        assert_eq!(failed, wanted);
    }
    // The same can be asked for again.
    bench.rename("signatures", "gone", "name");
    bench.send(add("Home"));
    let names = bench
        .find(|event| match event {
            WritingEvent::Signatures(all) if all.all.len() == 2 => Some(
                all.all
                    .iter()
                    .map(|one| one.name.clone())
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .await;
    assert_eq!(names, ["Work", "Home"]);
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_quote_that_is_taken_out_while_it_is_put_in_the_outbox_does_not_go() {
    let mut bench = Bench::new().await;
    let message = bench.received("got", "<p>Old words</p>", &[], |_| {}).await;
    let kind = AnswerKind::Reply;
    let (compose, content) = bench.open(Start::Answer { message, kind }).await;
    assert!(content.quote.contains("Old words"));
    bench.address(compose, "sam@example.com");
    bench.send(WritingCommand::Edited { compose });
    bench.send(WritingCommand::Content {
        compose,
        body: "<p>mine</p>".to_owned(),
        signature: None,
        quote: Some(content.quote),
    });
    bench.saved(compose).await;
    assert!(bench.graph.drafts()[0].html.contains("Old words"));
    presses_send(&mut bench, compose, 1).await;
    bench.send(WritingCommand::RemoveQuote { compose });
    goes(&mut bench, compose).await;
    let sent = bench.graph.sent();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].html.contains("mine"), "{}", sent[0].html);
    assert!(!sent[0].html.contains("Old words"), "{}", sent[0].html);
    bench.stop().await;
}

/// The same as [`a_mail_that_could_not_be_taken_out_again_waits_for_the_user_after_a_restart`] before the drafts of the
/// last time could be read: nothing but the taking out itself notes it then.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn it_is_noted_before_the_store_was_read_that_a_mail_does_not_go() {
    let mut bench = Bench::new().await;
    bench.stop().await;
    bench.config.text_patience = Duration::from_secs(15);
    bench.config.retry_after = Duration::from_secs(600);
    bench.rename("drafts", "fields", "elsewhere");
    bench.start();
    let compose = bench.open_new().await;
    bench.rename("drafts", "elsewhere", "fields");
    bench.execute(NO_WAY_OUT);
    bench.address(compose, "sam@example.com");
    bench.subject(compose, "Lunch");
    bench.write(compose, "first");
    bench.saved(compose).await;
    presses_send(&mut bench, compose, 1).await;
    bench.heard.clear();
    bench.send(WritingCommand::Edited { compose });
    bench.outbox_goes_on();
    bench
        .find(|event| matches!(event, WritingEvent::ContentWanted { .. }).then_some(()))
        .await;
    bench.kill().await;
    bench.start();
    bench
        .notice(|told| matches!(told, Notice::Failed { .. }))
        .await;
    assert_eq!(bench.graph.count("/send"), 0);
    bench.stop().await;
}
