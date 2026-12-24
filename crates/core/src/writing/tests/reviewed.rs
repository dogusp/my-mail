//! What the review of sending found: each of these did something else than the user was shown or agreed to.

use std::time::Duration;

use my_mail_model::{FolderRole, SafeFileName};
use my_mail_sync::Connectivity;

use super::super::*;
use super::support::{Act, Attached, Bench, Fault};

pub(super) fn body(compose: ComposeId, text: &str) -> WritingCommand {
    WritingCommand::Content {
        compose,
        body: format!("<p>{text}</p>"),
        signature: None,
        quote: None,
    }
}

/// The names of the files of the only message that went.
fn went_with(bench: &Bench) -> Vec<String> {
    let sent = bench.graph.sent();
    assert_eq!(sent.len(), 1, "{sent:#?}");
    sent[0].files.iter().map(|file| file.name.clone()).collect()
}

fn named(names: &[&str]) -> Vec<SafeFileName> {
    names.iter().map(|name| SafeFileName::new(name)).collect()
}

/// Attaches a file and waits until it is copied.
async fn attached(bench: &mut Bench, compose: ComposeId, name: &str, files: usize) {
    bench.attach(compose, name, name.as_bytes());
    bench
        .state(compose, |state| {
            state.files.len() == files
                && state.copying.is_empty()
                && state.files.iter().all(|file| file.id > 0)
        })
        .await;
}

async fn failed(bench: &mut Bench) -> (FailureReason, Vec<String>) {
    let message = bench
        .outbox(|state| matches!(state, OutboxState::Failed { .. }))
        .await;
    let OutboxState::Failed { reason, files } = message.state else {
        unreachable!()
    };
    let names = files.iter().map(|name| name.as_str().to_owned());
    (reason, names.collect())
}

// ----- "Send without the files" -----

#[tokio::test]
async fn it_goes_without_the_files_that_are_going_up() {
    let mut bench = Bench::new().await;
    let compose = bench.written("mine").await;
    attached(&mut bench, compose, "there.txt", 1).await;
    bench.saved(compose).await;
    bench.graph.slow("/attachments", Duration::from_millis(700));
    attached(&mut bench, compose, "secret.txt", 2).await;
    let draft = bench.sends(compose).await;
    bench
        .outbox(|state| matches!(state, OutboxState::Files { .. }))
        .await;
    bench.send(WritingCommand::SendWithoutFiles {
        draft,
        files: Vec::new(),
    });
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    assert_eq!(went_with(&bench), [""; 0]);
    bench.stop().await;
}

#[tokio::test]
async fn it_goes_without_a_refused_file_after_a_restart() {
    let mut bench = Bench::new().await;
    let compose = bench.written("mine").await;
    attached(&mut bench, compose, "there.txt", 1).await;
    bench.saved(compose).await;
    bench.network.send_replace(Connectivity::Offline);
    attached(&mut bench, compose, "secret.txt", 2).await;
    let draft = bench.sends(compose).await;
    bench.graph.fail(
        "POST /messages/m1/attachments",
        Fault::Refused(403, "ErrorAccessDenied"),
    );
    bench.network.send_replace(Connectivity::Online);
    let told = (
        FailureReason::AttachmentFailed,
        vec!["secret.txt".to_owned()],
    );
    assert_eq!(failed(&mut bench).await, told);
    bench.stop().await;
    bench.start();
    assert_eq!(failed(&mut bench).await, told, "it is still known which");
    bench.send(WritingCommand::SendWithoutFiles {
        draft,
        files: named(&["secret.txt"]),
    });
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    assert_eq!(went_with(&bench), ["there.txt"]);
    bench.stop().await;
}

/// my-mail's copy of a file is changed, cut short or gone before it goes up: nothing of it goes, the user hears which one it was, after a
/// restart too, and with the file attached again the mail goes.
#[tokio::test]
async fn a_damaged_copy_does_not_go_up_and_is_named() {
    for bytes in [Some(&b"evil notes"[..]), Some(b"some"), None] {
        let mut bench = Bench::new().await;
        let compose = bench.written("mine").await;
        bench.attach(compose, "there.txt", b"there");
        bench.saved(compose).await;
        bench.network.send_replace(Connectivity::Offline);
        bench.attach(compose, "notes.txt", b"some notes");
        let draft = bench.sends(compose).await;
        let row = bench.store.draft(draft).await.unwrap().unwrap();
        let notes = row
            .files
            .iter()
            .find(|file| file.name.as_str() == "notes.txt");
        let place = notes.unwrap().stored.clone().unwrap();
        let place = bench.data().join("drafts").join(place);
        match bytes {
            Some(bytes) => std::fs::write(&place, bytes).unwrap(),
            None => std::fs::remove_file(&place).unwrap(),
        }
        bench.network.send_replace(Connectivity::Online);
        let is_named = |files: &[SafeFileName]| files == named(&["notes.txt"]);
        bench
            .notice(|told| {
                matches!(told, Notice::Failed { reason: FailureReason::FileDamaged, files, .. }
                    if is_named(files))
            })
            .await;
        let told = (FailureReason::FileDamaged, vec!["notes.txt".to_owned()]);
        assert_eq!(failed(&mut bench).await, told);
        bench.stop().await;
        bench.start();
        bench
            .outbox(|state| {
                matches!(state, OutboxState::Failed { reason: FailureReason::FileDamaged, files }
                    if is_named(files))
            })
            .await;
        assert!(bench.graph.sent().is_empty());

        let compose = bench.next_compose();
        bench.send(WritingCommand::TakeBack { draft, compose });
        let is_told = |file: &FileRow| {
            file.name.as_str() == "notes.txt"
                && file.progress == FileProgress::Failed(FileFault::Damaged)
        };
        let state = bench
            .state(compose, |state| state.files.iter().any(is_told))
            .await;
        let file = state.files.iter().find(|file| is_told(file)).unwrap();
        bench.send(WritingCommand::RemoveFile {
            compose,
            file: file.id,
        });
        bench.attach(compose, "notes.txt", b"some notes");
        let draft = bench.sends(compose).await;
        bench
            .notice(|notice| *notice == Notice::Sent { draft })
            .await;
        assert_eq!(went_with(&bench).len(), 2);
        bench.stop().await;
    }
}

/// The message was refused as too large, with every file there: all of them are what it goes without.
#[tokio::test]
async fn it_goes_without_the_files_when_it_was_too_large_with_them() {
    let mut bench = Bench::new().await;
    let compose = bench.written("mine").await;
    attached(&mut bench, compose, "large.txt", 1).await;
    bench.saved(compose).await;
    bench
        .graph
        .fail("/send", Fault::Refused(413, "ErrorMessageSizeExceeded"));
    let draft = bench.sends(compose).await;
    assert_eq!(
        failed(&mut bench).await,
        (FailureReason::TooLarge, Vec::new())
    );
    bench.send(WritingCommand::SendWithoutFiles {
        draft,
        files: Vec::new(),
    });
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    assert_eq!(went_with(&bench), [""; 0]);
    bench.stop().await;
}

/// A file that cannot be taken off the server's draft would go along: then nothing goes.
#[tokio::test]
async fn nothing_goes_when_a_file_cannot_be_taken_off() {
    let mut bench = Bench::new().await;
    let compose = bench.written("mine").await;
    attached(&mut bench, compose, "there.txt", 1).await;
    bench.saved(compose).await;
    bench.graph.slow("/attachments", Duration::from_millis(500));
    attached(&mut bench, compose, "secret.txt", 2).await;
    let draft = bench.sends(compose).await;
    bench
        .outbox(|state| matches!(state, OutboxState::Files { .. }))
        .await;
    for _ in 0..3 {
        bench
            .graph
            .fail("DELETE", Fault::Refused(403, "ErrorAccessDenied"));
    }
    bench.send(WritingCommand::SendWithoutFiles {
        draft,
        files: Vec::new(),
    });
    let notice = bench
        .notice(|notice| matches!(notice, Notice::Failed { .. } | Notice::Sent { .. }))
        .await;
    assert!(
        matches!(
            notice,
            Notice::Failed {
                reason: FailureReason::Refused,
                ..
            }
        ),
        "{notice:?}"
    );
    assert!(bench.graph.sent().is_empty());
    // Tried again, it goes, and still without them.
    bench.graph.forgive();
    bench.send(WritingCommand::SendAgain { draft });
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    assert_eq!(went_with(&bench), [""; 0]);
    bench.stop().await;
}

/// This computer cannot write down that the files are left out.
#[tokio::test]
async fn nothing_goes_when_leaving_the_files_out_cannot_be_written_down() {
    let mut bench = Bench::new().await;
    let compose = bench.written("mine").await;
    bench.saved(compose).await;
    bench.graph.slow("/attachments", Duration::from_millis(700));
    attached(&mut bench, compose, "secret.txt", 1).await;
    let draft = bench.sends(compose).await;
    bench
        .outbox(|state| matches!(state, OutboxState::Files { .. }))
        .await;
    bench.execute(
        "CREATE TRIGGER no_update BEFORE UPDATE ON draft_files BEGIN SELECT RAISE(FAIL, 'full'); END; \
         CREATE TRIGGER no_delete BEFORE DELETE ON draft_files BEGIN SELECT RAISE(FAIL, 'full'); END;",
    );
    bench.send(WritingCommand::SendWithoutFiles {
        draft,
        files: Vec::new(),
    });
    let notice = bench
        .notice(|notice| matches!(notice, Notice::Failed { .. } | Notice::Sent { .. }))
        .await;
    assert!(matches!(notice, Notice::Failed { .. }), "{notice:?}");
    bench.execute("DROP TRIGGER no_update; DROP TRIGGER no_delete;");
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(bench.graph.sent().is_empty());
    bench.send(WritingCommand::SendWithoutFiles {
        draft,
        files: named(&["secret.txt"]),
    });
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    assert_eq!(went_with(&bench), [""; 0]);
    bench.stop().await;
}

/// One file was refused in the moment in which the user pressed the button that leaves out all of them, or only
/// that one is named and the message goes on already: what was shown counts.
#[tokio::test]
async fn what_was_shown_is_left_out_whatever_became_of_the_message() {
    for all in [true, false] {
        let mut bench = Bench::new().await;
        let compose = bench.written("mine").await;
        attached(&mut bench, compose, "there.txt", 1).await;
        bench.saved(compose).await;
        bench
            .until("the first is there", async || {
                bench.graph.drafts()[0].files.len() == 1
            })
            .await;
        bench.graph.fail(
            "POST /messages/m1/attachments",
            Fault::Refused(403, "ErrorAccessDenied"),
        );
        bench
            .graph
            .slow("GET /messages", Duration::from_millis(300));
        attached(&mut bench, compose, "secret.txt", 2).await;
        let draft = bench.sends(compose).await;
        assert_eq!(failed(&mut bench).await.1, ["secret.txt"]);
        if !all {
            bench.send(WritingCommand::SendAgain { draft });
        }
        let files = if all {
            Vec::new()
        } else {
            named(&["secret.txt"])
        };
        bench.send(WritingCommand::SendWithoutFiles { draft, files });
        bench
            .notice(|notice| *notice == Notice::Sent { draft })
            .await;
        let left: &[&str] = if all { &[] } else { &["there.txt"] };
        assert_eq!(went_with(&bench), left);
        bench.stop().await;
    }
}

/// The upload got no answer, the file is not there, and it is left out: should it arrive after all, it is in
/// a draft that is not sent.
#[tokio::test]
async fn a_file_that_was_left_out_and_arrives_late_does_not_go() {
    let mut bench = Bench::new().await;
    let compose = bench.written("mine").await;
    bench.saved(compose).await;
    bench.network.send_replace(Connectivity::Offline);
    attached(&mut bench, compose, "secret.txt", 1).await;
    let draft = bench.sends(compose).await;
    for _ in 0..40 {
        bench
            .graph
            .fail("POST /messages/m1/attachments", Fault::NotDone);
    }
    bench.network.send_replace(Connectivity::Online);
    bench.graph.was_asked("POST /messages/m1/attachments").await;
    bench.send(WritingCommand::SendWithoutFiles {
        draft,
        files: Vec::new(),
    });
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    assert_eq!(went_with(&bench), [""; 0]);
    assert_ne!(bench.graph.sent()[0].id, "m1", "it may still arrive there");
    bench
        .until("the other one goes", async || {
            bench.graph.drafts().is_empty()
        })
        .await;
    bench.stop().await;
}

#[tokio::test]
async fn it_is_too_late_to_leave_the_files_out() {
    let mut bench = Bench::new().await;
    let compose = bench.written("mine").await;
    attached(&mut bench, compose, "there.txt", 1).await;
    bench.saved(compose).await;
    bench.graph.slow("/send", Duration::from_millis(500));
    let draft = bench.sends(compose).await;
    bench.outbox(|state| *state == OutboxState::Sending).await;
    bench.send(WritingCommand::SendWithoutFiles {
        draft,
        files: Vec::new(),
    });
    bench
        .notice(|notice| *notice == Notice::TooLate { draft })
        .await;
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    assert_eq!(went_with(&bench), ["there.txt"]);
    bench.stop().await;
}

// ----- Kept past the store -----

/// A mail that is saved with Microsoft alone, while the user goes on with it.
pub(super) async fn past_the_store() -> (Bench, ComposeId, String) {
    let mut bench = Bench::new().await;
    bench.stop().await;
    bench.config.text_patience = Duration::from_secs(15);
    bench.start();
    let compose = bench.open_new().await;
    bench.rename("drafts", "fields", "elsewhere");
    bench.address(compose, "sam@example.com");
    bench.subject(compose, "Lunch");
    bench.write(compose, "first");
    bench
        .graph
        .slow("POST /messages", Duration::from_millis(300));
    bench.send(WritingCommand::Close {
        compose,
        lose: false,
    });
    bench
        .until("it is asked for", async || {
            bench.graph.count("POST /messages") == 1
        })
        .await;
    bench.send(WritingCommand::Edited { compose });
    // The copy is there and noted; the editor has not answered yet.
    tokio::time::sleep(Duration::from_millis(800)).await;
    let id = bench.graph.drafts()[0].id.clone();
    (bench, compose, id)
}

#[tokio::test]
async fn a_copy_past_the_store_that_another_device_changed_is_not_written_over() {
    for act in [
        Act::Text,
        Act::Person,
        Act::File,
        Act::TextAndSent,
        Act::Sent,
    ] {
        let (mut bench, compose, id) = past_the_store().await;
        bench.graph.act(&id, act, "theirs0001");
        let theirs = bench.graph.mails()[0].clone();
        bench.send(body(compose, "first and last"));
        let (was_sent, subject) = bench
            .find(|event| match event {
                WritingEvent::Notice(Notice::CopyKept {
                    was_sent, subject, ..
                }) => Some((*was_sent, subject.clone())),
                WritingEvent::Closed { how, .. } => panic!("{act:?}: nothing was said: {how:?}"),
                _ => None,
            })
            .await;
        assert_eq!(subject, "Lunch");
        assert_eq!(was_sent, matches!(act, Act::Sent | Act::TextAndSent));
        let how = bench.closed(compose).await;
        assert_eq!(
            how,
            Closed::Kept {
                draft: None,
                online: true
            }
        );
        let mails = bench.graph.mails();
        let (kept, ours): (Vec<_>, Vec<_>) = mails.into_iter().partition(|mail| mail.id == id);
        assert_eq!((&kept[0].html, &kept[0].to), (&theirs.html, &theirs.to));
        assert_eq!(ours.len(), 1);
        assert!(ours[0].html.contains("first and last"));
        bench.stop().await;
    }
}

/// Nobody touched it: it is written over, and one that was thrown away elsewhere is made again.
#[tokio::test]
async fn a_copy_past_the_store_stays_one() {
    for is_deleted in [false, true] {
        let (mut bench, compose, id) = past_the_store().await;
        if is_deleted {
            bench.graph.act(&id, Act::Deleted, "x");
        }
        bench.send(body(compose, "first and last"));
        bench.closed(compose).await;
        let drafts = bench.graph.drafts();
        assert_eq!(drafts.len(), 1, "{drafts:#?}");
        assert!(drafts[0].html.contains("first and last"));
        assert_eq!(drafts[0].id != id, is_deleted);
        let is_told =
            |event: &WritingEvent| matches!(event, WritingEvent::Notice(Notice::CopyKept { .. }));
        assert!(!bench.heard.iter().any(is_told));
        bench.stop().await;
    }
}

#[tokio::test]
async fn a_discard_takes_the_copy_past_the_store_along() {
    let (mut bench, compose, _) = past_the_store().await;
    bench.send(WritingCommand::Discard { compose });
    bench.send(body(compose, "first and last"));
    bench.closed(compose).await;
    bench
        .until("it is thrown away", async || {
            bench.graph.drafts().is_empty()
        })
        .await;
    bench.stop().await;
}

/// What goes wrong once does not leave a second one in Drafts, of which nobody would know.
#[tokio::test]
async fn a_copy_past_the_store_that_cannot_be_thrown_away_at_once_goes_later() {
    for (what, fault) in [
        (
            "GET /messages",
            Fault::Refused(409, "ErrorIrresolvableConflict"),
        ),
        ("/attachments", Fault::Refused(403, "ErrorAccessDenied")),
        ("/move", Fault::Refused(409, "ErrorIrresolvableConflict")),
        ("/move", Fault::NotDone),
    ] {
        let (mut bench, compose, _) = past_the_store().await;
        bench.graph.fail(what, fault);
        bench.send(WritingCommand::Discard { compose });
        bench.send(body(compose, "first and last"));
        bench.closed(compose).await;
        bench
            .until("it is thrown away", async || {
                bench.graph.drafts().is_empty()
            })
            .await;
        bench.stop().await;
    }
}

/// The same without a connection: it goes when that is back.
#[tokio::test]
async fn a_copy_past_the_store_goes_when_the_connection_is_back() {
    let (mut bench, compose, _) = past_the_store().await;
    bench.network.send_replace(Connectivity::Offline);
    bench.send(WritingCommand::Discard { compose });
    bench.send(body(compose, "first and last"));
    bench.closed(compose).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(bench.graph.drafts().len(), 1);
    bench.network.send_replace(Connectivity::Online);
    bench
        .until("it is thrown away", async || {
            bench.graph.drafts().is_empty()
        })
        .await;
    bench.stop().await;
}

/// The same when another device changed or sent it: that version stays, and is said.
#[tokio::test]
async fn a_discard_leaves_what_another_device_made_of_the_copy() {
    for act in [Act::Text, Act::File, Act::Sent] {
        let (mut bench, compose, id) = past_the_store().await;
        bench.graph.act(&id, act, "theirs0001");
        bench.send(WritingCommand::Discard { compose });
        bench.send(body(compose, "first and last"));
        let is_sent = bench
            .find(|event| match event {
                WritingEvent::Notice(Notice::CopyKept { was_sent, .. }) => Some(*was_sent),
                _ => None,
            })
            .await;
        assert_eq!(is_sent, act == Act::Sent);
        assert_eq!(bench.graph.record().moved, [""; 0]);
        bench.stop().await;
    }
}

/// The store takes it again: what another device made of the copy meanwhile stays, and is said.
#[tokio::test]
async fn a_copy_that_was_changed_stays_when_the_store_has_the_mail_again() {
    for act in [Act::Text, Act::File] {
        let (mut bench, compose, id) = past_the_store().await;
        bench.graph.act(&id, act, "theirs0001");
        bench.rename("drafts", "elsewhere", "fields");
        bench.send(body(compose, "first and last"));
        bench
            .notice(|notice| {
                matches!(
                    notice,
                    Notice::CopyKept {
                        was_sent: false,
                        ..
                    }
                )
            })
            .await;
        bench
            .until("both are there", async || bench.graph.drafts().len() == 2)
            .await;
        bench.stop().await;
    }
}

/// The disk has room again, my-mail quits without a connection or crashes, and only the next start can throw the copy
/// away: one mail is left, and what another device made of the copy stays and is said.
#[tokio::test]
async fn a_copy_past_the_store_is_known_after_a_restart() {
    for (is_crash, act) in [
        (false, None),
        (true, None),
        (false, Some(Act::Text)),
        (true, Some(Act::Sent)),
    ] {
        let (mut bench, compose, id) = past_the_store().await;
        bench.network.send_replace(Connectivity::Offline);
        bench.rename("drafts", "elsewhere", "fields");
        bench.send(body(compose, "first and last"));
        bench.closed(compose).await;
        bench
            .until("both are written down", async || {
                let rows = bench.store.drafts().await.unwrap();
                rows.len() == 2 && rows.iter().any(|row| row.dropped)
            })
            .await;
        if is_crash {
            bench.kill().await;
        } else {
            bench.stop().await;
        }
        assert_eq!(bench.graph.drafts().len(), 1);
        if let Some(act) = act {
            bench.graph.act(&id, act, "theirs0001");
        }
        bench.heard.clear();
        bench.start();
        bench.network.send_replace(Connectivity::Online);
        if let Some(act) = act {
            let was = bench
                .find(|event| match event {
                    WritingEvent::Notice(Notice::CopyKept {
                        was_sent, subject, ..
                    }) => Some((*was_sent, subject.clone())),
                    _ => None,
                })
                .await;
            assert_eq!(was, (act == Act::Sent, "Lunch".to_owned()));
        }
        bench
            .until("only the mail is left here", async || {
                let rows = bench.store.drafts().await.unwrap();
                rows.iter().all(|row| !row.dropped && row.server.is_some())
            })
            .await;
        let there = bench.graph.mails();
        let (old, new): (Vec<_>, Vec<_>) = there.into_iter().partition(|mail| mail.id == id);
        assert_eq!(new.len(), 1);
        assert!(new[0].html.contains("first and last"));
        assert_eq!(old[0].is_deleted, act.is_none());
        bench.stop().await;
    }
}

/// Exchange may write the same words in a form of its own after they were read back: the copy is still ours, and goes.
#[tokio::test]
async fn a_copy_past_the_store_is_known_by_its_words() {
    let (mut bench, compose, id) = past_the_store().await;
    bench.network.send_replace(Connectivity::Offline);
    bench.rename("drafts", "elsewhere", "fields");
    bench.send(body(compose, "first and last"));
    bench.closed(compose).await;
    bench
        .until("both are written down", async || {
            bench.store.drafts().await.unwrap().len() == 2
        })
        .await;
    bench.graph.elsewhere(|mails| {
        let mail = mails.get_mut(&id).unwrap();
        mail.html.push_str("\r\n");
    });
    bench.heard.clear();
    bench.network.send_replace(Connectivity::Online);
    bench
        .until("only the mail is left here", async || {
            let rows = bench.store.drafts().await.unwrap();
            rows.iter().all(|row| !row.dropped && row.server.is_some())
        })
        .await;
    let old = bench.graph.mails().into_iter().find(|mail| mail.id == id);
    assert!(old.unwrap().is_deleted);
    let is_told =
        |event: &WritingEvent| matches!(event, WritingEvent::Notice(Notice::CopyKept { .. }));
    bench.stop().await;
    while let Some(crate::Event::Writing(event)) = bench.events.try_recv() {
        bench.heard.push(event);
    }
    assert!(!bench.heard.iter().any(is_told), "nobody changed it");
}

/// The disk takes the mail and then no more, and my-mail ends: the copy that is one too many is no draft that opens empty.
#[tokio::test]
async fn a_copy_past_the_store_is_no_draft_of_its_own_when_my_mail_ends() {
    let (mut bench, compose, _) = past_the_store().await;
    bench.network.send_replace(Connectivity::Offline);
    bench.rename("drafts", "elsewhere", "fields");
    bench.execute(
        "CREATE TRIGGER no_drop BEFORE UPDATE OF dropped ON drafts BEGIN SELECT RAISE(FAIL, 'full'); END; \
         CREATE TRIGGER no_end BEFORE DELETE ON drafts BEGIN SELECT RAISE(FAIL, 'full'); END;",
    );
    bench.send(body(compose, "first and last"));
    bench.closed(compose).await;
    // It is tried again and again.
    tokio::time::sleep(Duration::from_millis(300)).await;
    bench.kill().await;
    bench.execute("DROP TRIGGER no_drop; DROP TRIGGER no_end;");
    bench.start();
    let rows = bench.store.drafts().await.unwrap();
    assert_eq!(rows.len(), 1, "{rows:#?}");
    let whole = bench.store.whole_draft(rows[0].id).await.unwrap().unwrap();
    assert!(whole.1.contains("first and last"));
    bench.stop().await;
}

/// A button that is pressed while the mail is being saved past the store counts when that is done.
#[tokio::test]
async fn send_and_discard_are_heard_while_it_is_saved_past_the_store() {
    for is_send in [true, false] {
        let mut bench = Bench::new().await;
        let compose = bench.open_new().await;
        bench.rename("drafts", "fields", "elsewhere");
        bench.address(compose, "sam@example.com");
        bench.subject(compose, "Lunch");
        bench.write(compose, "first");
        bench
            .graph
            .slow("POST /messages", Duration::from_millis(500));
        bench.send(WritingCommand::Close {
            compose,
            lose: false,
        });
        bench
            .until("it is asked for", async || {
                bench.graph.count("POST /messages") == 1
            })
            .await;
        if is_send {
            // It can be written down again by then.
            bench.rename("drafts", "elsewhere", "fields");
            let draft = bench.sends(compose).await;
            bench
                .notice(|notice| *notice == Notice::Sent { draft })
                .await;
        } else {
            bench.send(WritingCommand::Discard { compose });
            assert_eq!(bench.closed(compose).await, Closed::Lost);
        }
        bench
            .until("no draft is left", async || bench.graph.drafts().is_empty())
            .await;
        bench.stop().await;
    }
}

/// Send while it is saved past the store, which goes on refusing: it is said that it did not go.
#[tokio::test]
async fn send_is_refused_and_not_forgotten_when_the_store_goes_on_refusing() {
    let mut bench = Bench::new().await;
    let compose = bench.open_new().await;
    bench.rename("drafts", "fields", "elsewhere");
    bench.address(compose, "sam@example.com");
    bench.subject(compose, "Lunch");
    bench.write(compose, "first");
    bench
        .graph
        .slow("POST /messages", Duration::from_millis(500));
    bench.send(WritingCommand::Close {
        compose,
        lose: false,
    });
    bench
        .until("it is asked for", async || {
            bench.graph.count("POST /messages") == 1
        })
        .await;
    bench.send(WritingCommand::Send {
        compose,
        anyway: false,
    });
    bench
        .find(|event| match event {
            WritingEvent::Blocked {
                blocker: SendBlocker::NotKept(_),
                ..
            } => Some(()),
            WritingEvent::Closed { how, .. } => panic!("Send was not heard: {how:?}"),
            _ => None,
        })
        .await;
    assert!(bench.graph.sent().is_empty());
    bench.stop().await;
}

// ----- What is left behind on the server -----

/// The first saving is under way when From is changed; the server makes the draft later, once with my-mail
/// running and once after a restart.
#[tokio::test]
async fn a_draft_that_is_made_late_does_not_stay_in_the_old_account() {
    for is_restarted in [false, true] {
        let mut bench = Bench::new().await;
        bench.stop().await;
        bench.config.late_patience = Duration::from_secs(60);
        bench.start();
        let first = bench.account();
        let second = bench.second_account().await;
        bench.graph.fail("POST /messages", Fault::Silent);
        let compose = bench.written("mine").await;
        bench.graph.struck("POST /messages").await;
        let key = bench.store.drafts().await.unwrap()[0].key.clone();
        let looks = bench.graph.count("GET /messages");
        bench.send(WritingCommand::SetAccount {
            compose,
            account: second,
        });
        bench.saved(compose).await;
        bench
            .until("it is looked for", async || {
                let asked = bench.graph.asked();
                let lists = asked.iter().filter(|line| *line == "GET /messages");
                lists.count() > looks
            })
            .await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        if is_restarted {
            bench.stop().await;
        }
        bench.graph.elsewhere(|mails| {
            let mut late = mails.values().next().unwrap().clone();
            (late.id, late.key) = ("late".into(), Some(key));
            mails.insert("late".into(), late);
        });
        if is_restarted {
            bench.start();
        }
        bench
            .until("the late one goes", async || {
                bench.graph.record().moved == ["late"]
            })
            .await;
        bench
            .until("it is forgotten", async || {
                let rows = bench.store.drafts().await.unwrap();
                rows.iter().all(|row| row.account != first)
            })
            .await;
        assert_eq!(bench.graph.drafts().len(), 1);
        bench.stop().await;
    }
}

/// The mail goes to another account, and its copy in the old one is sent from another device: the recipients
/// have it, and it does not go a second time while that can be prevented.
#[tokio::test]
async fn a_mail_that_was_sent_from_the_account_it_left_does_not_go_twice() {
    let mut bench = Bench::new().await;
    let second = bench.second_account().await;
    let compose = bench.written("mine").await;
    bench.saved(compose).await;
    let id = bench.graph.drafts()[0].id.clone();
    bench.graph.act(&id, Act::Sent, "x");
    bench.network.send_replace(Connectivity::Offline);
    bench.send(WritingCommand::SetAccount {
        compose,
        account: second,
    });
    bench.state(compose, |state| state.account == second).await;
    let draft = bench.sends(compose).await;
    bench
        .graph
        .slow("POST /messages", Duration::from_millis(1500));
    bench.network.send_replace(Connectivity::Online);
    bench
        .notice(
            |notice| matches!(notice, Notice::AlreadySent { draft: told, .. } if *told == draft),
        )
        .await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(bench.graph.sent().is_empty());
    bench
        .outbox(|state| *state == OutboxState::AlreadySent)
        .await;
    bench.stop().await;
}

/// One that is never made is not looked for for ever.
#[tokio::test]
async fn a_draft_that_is_never_made_is_forgotten() {
    let mut bench = Bench::new().await;
    for _ in 0..2 {
        bench.graph.fail("POST /messages", Fault::NotDone);
    }
    let compose = bench.written("mine").await;
    bench
        .until("it is asked for", async || {
            bench.graph.count("POST /messages") > 0
        })
        .await;
    bench.send(WritingCommand::Discard { compose });
    bench.closed(compose).await;
    bench
        .until("nothing is left", async || {
            bench.store.drafts().await.unwrap().is_empty() && bench.graph.drafts().is_empty()
        })
        .await;
    bench.stop().await;
}

/// The files of an answer the server just made cannot be listed, again and again.
#[tokio::test]
async fn an_answer_is_made_once_however_often_its_files_cannot_be_listed() {
    for is_discarded in [true, false] {
        for kind in [AnswerKind::Reply, AnswerKind::Forward] {
            let mut bench = Bench::new().await;
            let files: &[(&str, &[u8])] = &[("given.txt", b"given.txt")];
            let message = bench.received("got", "<p>Hi</p>", files, |_| {}).await;
            let (compose, _) = bench.open(Start::Answer { message, kind }).await;
            for _ in 0..6 {
                bench
                    .graph
                    .fail("/attachments", Fault::Refused(503, "ServiceUnavailable"));
            }
            bench.address(compose, "sam@example.com");
            bench.write(compose, "mine");
            let draft = if is_discarded {
                bench
                    .until("the answer is made", async || {
                        bench.graph.count("/attachments") >= 2
                    })
                    .await;
                let rows = bench.store.drafts().await.unwrap();
                rows[0].id
            } else {
                bench.saved(compose).await.draft.unwrap()
            };
            let made = |bench: &Bench| {
                let asked = bench.graph.asked();
                asked.iter().filter(|line| line.contains("/create")).count()
            };
            if is_discarded {
                bench.send(WritingCommand::Discard { compose });
                bench
                    .until("it is gone", async || {
                        bench.store.draft(draft).await.unwrap().is_none()
                    })
                    .await;
                assert_eq!(bench.graph.drafts().len(), 0, "{:#?}", bench.graph.asked());
            } else {
                assert_eq!(bench.graph.drafts().len(), 1, "{:#?}", bench.graph.asked());
                bench.sends(compose).await;
                bench
                    .notice(|notice| *notice == Notice::Sent { draft })
                    .await;
                let given: &[&str] = match kind {
                    AnswerKind::Forward => &["given.txt"],
                    _ => &[],
                };
                assert_eq!(went_with(&bench), given);
            }
            assert_eq!(made(&bench), 1, "{:#?}", bench.graph.asked());
            bench.stop().await;
        }
    }
}

/// my-mail ends between the making of an answer and the end of the look at its files. Another device adds a
/// file to it meanwhile, which stays.
#[tokio::test]
async fn a_half_made_answer_goes_on_after_a_crash() {
    for is_touched in [false, true] {
        let mut bench = Bench::new().await;
        let files: &[(&str, &[u8])] = &[("given.txt", b"given.txt"), ("not.txt", b"not.txt")];
        let message = bench.received("got", "<p>Hi</p>", files, |_| {}).await;
        let (compose, content) = bench
            .open(Start::Answer {
                message,
                kind: AnswerKind::Forward,
            })
            .await;
        assert_eq!(content.compose, compose);
        let state = bench.state(compose, |state| state.files.len() == 2).await;
        let not = state
            .files
            .iter()
            .find(|file| file.name.as_str() == "not.txt")
            .unwrap()
            .id;
        bench.send(WritingCommand::RemoveFile { compose, file: not });
        bench.address(compose, "sam@example.com");
        bench.graph.fail("/attachments", Fault::Silent);
        bench.write(compose, "mine");
        bench.graph.struck("/attachments").await;
        bench.kill().await;
        let id = bench.graph.drafts()[0].id.clone();
        if is_touched {
            bench.graph.act(&id, Act::File, "theirs0001");
        }
        bench.start();
        bench
            .until("the server has it", async || {
                let rows = bench.store.drafts().await.unwrap();
                rows[0].saved_revision == rows[0].revision
                    && rows[0].files.iter().all(|file| file.server_id.is_some())
            })
            .await;
        let drafts = bench.graph.drafts();
        assert_eq!(drafts.len(), 1, "{:#?}", bench.graph.asked());
        assert_eq!(drafts[0].id, id);
        let mut names: Vec<_> = drafts[0]
            .files
            .iter()
            .map(|file| file.name.as_str())
            .collect();
        names.sort_unstable();
        let expected: &[&str] = if is_touched {
            &["given.txt", "theirs0001.txt"]
        } else {
            &["given.txt"]
        };
        assert_eq!(names, expected);
        bench.stop().await;
    }
}

// ----- Opened from the list while it is being made -----

/// The list brings the draft the server just made, and it is opened from there before its saving is over: it is
/// the one that waits in the outbox, and opening it takes that back.
#[tokio::test]
async fn a_draft_that_is_opened_from_the_list_while_it_is_saved_is_the_same() {
    for slow in ["GET /messages/", "POST /messages"] {
        let mut bench = Bench::new().await;
        bench.folders().await;
        bench.graph.slow(slow, Duration::from_millis(1500));
        let compose = bench.written("mine").await;
        bench
            .until("it is there", async || !bench.graph.drafts().is_empty())
            .await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        bench.graph.slow("nothing", Duration::ZERO);
        let id = bench.graph.drafts()[0].id.clone();
        let folders = bench.store.folders(bench.account()).await.unwrap();
        let drafts = folders.iter().find(|one| one.role == FolderRole::Drafts);
        let message = bench
            .known_in(drafts.unwrap().id, &id, false, |known| known.draft = true)
            .await;
        let draft = bench.sends(compose).await;
        let (other, content) = bench.open(Start::Message(message)).await;
        assert!(content.body.contains("mine"));
        let state = bench.state(other, |state| state.draft.is_some()).await;
        assert_eq!(state.draft, Some(draft), "{slow}");
        bench.outbox_is_empty().await;
        assert_eq!(bench.store.drafts().await.unwrap().len(), 1, "{slow}");
        bench.sends(other).await;
        bench
            .notice(|notice| *notice == Notice::Sent { draft })
            .await;
        assert_eq!(bench.graph.sent().len(), 1);
        assert_eq!(bench.graph.mails().len(), 1, "{slow}");
        bench.stop().await;
    }
}

/// The same for an answer, which has no key the server's copy could be known by: whichever is there first, both
/// go on, and the one that was sent goes.
#[tokio::test]
async fn an_answer_that_is_opened_from_the_list_while_it_is_made_goes_out() {
    for is_edited in [false, true] {
        let mut bench = Bench::new().await;
        bench.folders().await;
        let message = bench.received("got", "<p>Hi</p>", &[], |_| {}).await;
        let (compose, _) = bench
            .open(Start::Answer {
                message,
                kind: AnswerKind::Reply,
            })
            .await;
        bench
            .graph
            .slow("/createReply", Duration::from_millis(1500));
        bench.address(compose, "sam@example.com");
        bench.write(compose, "mine");
        bench
            .until("it is there", async || !bench.graph.drafts().is_empty())
            .await;
        let id = bench.graph.drafts()[0].id.clone();
        let folders = bench.store.folders(bench.account()).await.unwrap();
        let drafts = folders.iter().find(|one| one.role == FolderRole::Drafts);
        let message = bench
            .known_in(drafts.unwrap().id, &id, false, |known| known.draft = true)
            .await;
        let (other, _) = bench.open(Start::Message(message)).await;
        if is_edited {
            bench.write(other, "another");
        }
        let draft = bench.sends(compose).await;
        bench
            .notice(|notice| *notice == Notice::Sent { draft })
            .await;
        bench.send(WritingCommand::Close {
            compose: other,
            lose: false,
        });
        bench.closed(other).await;
        let sent = bench.graph.sent();
        assert_eq!(sent.len(), 1);
        assert!(sent[0].html.contains("mine") && !sent[0].html.contains("another"));
        bench
            .until("what was written there is kept", async || {
                let drafts = bench.graph.drafts();
                let has = drafts.iter().any(|mail| mail.html.contains("another"));
                has == is_edited && drafts.len() == usize::from(is_edited)
            })
            .await;
        bench.stop().await;
    }
}

// ----- Deleted from the outbox -----

/// It waits offline, goes out from the phone, and is deleted here.
#[tokio::test]
async fn it_is_said_that_a_message_deleted_from_the_outbox_went_from_another_device() {
    let mut bench = Bench::new().await;
    let compose = bench.written("mine").await;
    bench.saved(compose).await;
    bench.network.send_replace(Connectivity::Offline);
    let draft = bench.sends(compose).await;
    let id = bench.graph.drafts()[0].id.clone();
    bench.graph.act(&id, Act::Sent, "x");
    bench.send(WritingCommand::DeleteUnsent { draft });
    bench.outbox_is_empty().await;
    bench.network.send_replace(Connectivity::Online);
    bench
        .notice(|notice| {
            matches!(notice, Notice::OtherKept { draft: gone, was_sent: true, .. } if *gone == draft)
        })
        .await;
    assert_eq!(bench.graph.record().moved, [""; 0]);
    bench.stop().await;
}

/// Nobody knew whether it went; it is deleted, and it turns out that it did.
#[tokio::test]
async fn it_is_said_that_a_message_deleted_from_the_outbox_went_from_here() {
    let mut bench = Bench::new().await;
    let compose = bench.written("mine").await;
    bench.saved(compose).await;
    bench.graph.fail("/send", Fault::NotDone);
    let draft = bench.sends(compose).await;
    bench
        .notice(|notice| matches!(notice, Notice::Unsure { .. }))
        .await;
    // The request arrives after all.
    let id = bench.graph.drafts()[0].id.clone();
    bench.graph.act(&id, Act::Sent, "x");
    bench.send(WritingCommand::DeleteUnsent { draft });
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    bench.stop().await;
}

/// The user was told that it was sent from another device, and takes it out: that is not said again.
#[tokio::test]
async fn what_is_known_to_be_sent_is_not_said_again() {
    let mut bench = Bench::new().await;
    let compose = bench.written("mine").await;
    bench.saved(compose).await;
    bench.network.send_replace(Connectivity::Offline);
    let draft = bench.sends(compose).await;
    let id = bench.graph.drafts()[0].id.clone();
    bench.graph.act(&id, Act::Sent, "x");
    bench.network.send_replace(Connectivity::Online);
    bench
        .outbox(|state| *state == OutboxState::AlreadySent)
        .await;
    bench.heard.clear();
    bench.send(WritingCommand::DeleteUnsent { draft });
    bench
        .until("it is gone", async || {
            bench.store.draft(draft).await.unwrap().is_none()
        })
        .await;
    bench.outbox_is_empty().await;
    let is_told = |event: &WritingEvent| {
        matches!(
            event,
            WritingEvent::Notice(Notice::OtherKept { .. } | Notice::Sent { .. })
        )
    };
    assert!(!bench.heard.iter().any(is_told), "{:?}", bench.heard);
    bench.stop().await;
}

// ----- An account that is removed -----

/// The accounts cannot be read at that moment: it is no account to send from all the same, and what was
/// open goes on with another once they can.
#[tokio::test]
async fn an_account_that_is_removed_sends_nothing_though_the_accounts_cannot_be_read() {
    let mut bench = Bench::new().await;
    bench.stop().await;
    bench.config.undo_second = Duration::from_millis(200);
    bench.config.retry_after = Duration::from_millis(500);
    bench.start();
    let second = bench.second_account().await;
    bench
        .settings
        .send_modify(|all| all.undo_send = UndoWindow::Seconds5);
    let compose = bench.written("mine").await;
    bench.saved(compose).await;
    bench.sends(compose).await;
    let open = bench.written("another").await;
    bench.saved(open).await;
    let first = bench.mailboxes.borrow()[0].clone();
    bench.rename("accounts", "display_name", "elsewhere");
    bench
        .mailboxes
        .send_modify(|all| all.retain(|(id, _)| *id == second));
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(bench.graph.sent().len(), 0, "a removed account sent it");
    bench.rename("accounts", "elsewhere", "display_name");
    bench.state(open, |state| state.account == second).await;
    // It is back: what waited goes.
    bench.mailboxes.send_modify(|all| all.insert(0, first));
    bench
        .until("it goes", async || bench.graph.sent().len() == 1)
        .await;
    bench.stop().await;
}

/// The upload of a file has no answer, and another device adds one of the same name: only the content tells which
/// it is, and theirs is not thrown away with the draft.
#[tokio::test]
async fn a_file_by_the_name_of_ours_is_not_thrown_away_for_it() {
    for (is_theirs, moves) in [(true, false), (true, true), (false, false), (false, true)] {
        let mut bench = Bench::new().await;
        let second = bench.second_account().await;
        let compose = bench.written("mine").await;
        bench.saved(compose).await;
        for _ in 0..40 {
            bench
                .graph
                .fail("POST /messages/m1/attachments", Fault::NotDone);
        }
        bench.attach(compose, "plan.txt", b"mine");
        bench.graph.was_asked("POST /messages/m1/attachments").await;
        bench.network.send_replace(Connectivity::Offline);
        bench.graph.elsewhere(|mails| {
            mails.get_mut("m1").unwrap().files.push(Attached {
                id: "late".to_owned(),
                name: "plan.txt".to_owned(),
                content_id: None,
                bytes: if is_theirs { *b"them" } else { *b"mine" }.to_vec(),
            });
        });
        bench.send(if moves {
            WritingCommand::SetAccount {
                compose,
                account: second,
            }
        } else {
            WritingCommand::Discard { compose }
        });
        if moves {
            bench.state(compose, |state| state.account == second).await;
        } else {
            bench.closed(compose).await;
        }
        bench.network.send_replace(Connectivity::Online);
        if is_theirs {
            bench
                .notice(|notice| {
                    matches!(
                        notice,
                        Notice::OtherKept {
                            was_sent: false,
                            ..
                        }
                    )
                })
                .await;
            assert_eq!(bench.graph.record().moved, [""; 0]);
        } else {
            bench
                .until("it goes with our file", async || {
                    bench.graph.record().moved == ["m1"]
                })
                .await;
        }
        bench.stop().await;
    }
}

/// It waited to be sent again later when it was deleted, and my-mail ended: that wait is not for deleting it.
#[tokio::test]
async fn what_was_deleted_does_not_wait_as_if_it_were_sent() {
    let mut bench = Bench::new().await;
    bench.config.undo_discard = Duration::from_secs(3600);
    bench.stop().await;
    bench.start();
    let compose = bench.written("mine").await;
    bench.saved(compose).await;
    bench
        .graph
        .fail("/send", Fault::Refused(409, "ErrorIrresolvableConflict"));
    let draft = bench.sends(compose).await;
    bench
        .outbox(|state| matches!(state, OutboxState::Later { .. }))
        .await;
    bench.send(WritingCommand::DeleteUnsent { draft });
    bench.outbox_is_empty().await;
    bench.kill().await;
    bench.start();
    bench
        .until("it is deleted", async || bench.graph.drafts().is_empty())
        .await;
    assert!(bench.graph.sent().is_empty());
    bench.stop().await;
}

/// A file is taken out of a forward just while Exchange makes that, with the file in it. Nobody else changed it,
/// and the file does not go.
#[tokio::test]
async fn a_file_taken_out_while_the_forward_is_made_does_not_go() {
    let mut bench = Bench::new().await;
    let files: &[(&str, &[u8])] = &[("given.txt", b"given.txt")];
    let message = bench.received("got", "<p>Hi</p>", files, |_| {}).await;
    let kind = AnswerKind::Forward;
    let (compose, _) = bench.open(Start::Answer { message, kind }).await;
    bench
        .graph
        .slow("createForward", Duration::from_millis(700));
    bench.address(compose, "sam@example.com");
    bench.write(compose, "mine");
    let state = bench
        .state(compose, |state| state.files.iter().any(|file| file.id > 0))
        .await;
    bench.graph.was_asked("createForward").await;
    let file = state.files[0].id;
    bench.send(WritingCommand::RemoveFile { compose, file });
    bench.state(compose, |state| state.files.is_empty()).await;
    let draft = bench.sends(compose).await;
    let end = bench
        .notice(|notice| {
            matches!(
                notice,
                Notice::Sent { .. } | Notice::ChangedElsewhere { .. }
            )
        })
        .await;
    assert_eq!(end, Notice::Sent { draft });
    assert_eq!(went_with(&bench), [""; 0]);
    assert!(bench.graph.drafts().is_empty());
    bench.stop().await;
}

/// Exchange puts every file of the original into a forward: what the user took out before is taken out there by its name, and nothing is
/// downloaded to know it.
#[tokio::test]
async fn a_file_taken_out_of_a_forward_early_costs_no_download() {
    let mut bench = Bench::new().await;
    let given: &[(&str, &[u8])] = &[("plan.pdf", b"given"), ("notes.txt", b"notes")];
    let message = bench.received("got", "<p>Hi</p>", given, |_| {}).await;
    let kind = AnswerKind::Forward;
    let (compose, _) = bench.open(Start::Answer { message, kind }).await;
    let state = bench.state(compose, |state| state.files.len() == 2).await;
    let plan = state
        .files
        .iter()
        .find(|file| file.name.as_str() == "plan.pdf");
    let file = plan.unwrap().id;
    bench.send(WritingCommand::RemoveFile { compose, file });
    bench.state(compose, |state| state.files.len() == 1).await;
    bench.address(compose, "sam@example.com");
    bench.write(compose, "mine");
    bench.saved(compose).await;
    let drafts = bench.graph.drafts();
    let names: Vec<_> = drafts[0]
        .files
        .iter()
        .map(|file| file.name.as_str())
        .collect();
    assert_eq!(names, ["notes.txt"]);
    assert_eq!(bench.graph.count("/$value"), 0, "{:?}", bench.graph.asked());
    bench.stop().await;
}

/// Another device adds a file to an answer the moment that is there, and the message that is answered has one of the
/// same name: it is not taken for that one, which nobody wanted along.
#[tokio::test]
async fn a_file_that_is_added_to_an_answer_at_once_stays() {
    for kind in [AnswerKind::Reply, AnswerKind::Forward] {
        let mut bench = Bench::new().await;
        let given: &[(&str, &[u8])] = &[("theirs0001.txt", b"given")];
        let message = bench.received("got", "<p>Hi</p>", given, |_| {}).await;
        let (compose, _) = bench.open(Start::Answer { message, kind }).await;
        let what = if kind == AnswerKind::Reply {
            "/createReply"
        } else {
            "/createForward"
        };
        bench.graph.slow(what, Duration::from_millis(700));
        if kind == AnswerKind::Forward {
            let state = bench.state(compose, |state| state.files.len() == 1).await;
            let file = state.files[0].id;
            bench.send(WritingCommand::RemoveFile { compose, file });
            bench.state(compose, |state| state.files.is_empty()).await;
        }
        bench.address(compose, "sam@example.com");
        bench
            .until("it is there", async || !bench.graph.drafts().is_empty())
            .await;
        bench.graph.elsewhere(|mails| {
            let mail = mails.values_mut().find(|mail| mail.is_draft).unwrap();
            mail.files.push(Attached {
                id: "other".to_owned(),
                name: "theirs0001.txt".to_owned(),
                bytes: b"theirs".to_vec(),
                content_id: None,
            });
        });
        bench.write(compose, "mine");
        bench.saved(compose).await;
        let drafts = bench.graph.drafts();
        let files: Vec<_> = drafts.iter().flat_map(|mail| &mail.files).collect();
        let contents: Vec<_> = files.iter().map(|file| file.bytes.as_slice()).collect();
        assert_eq!(contents, [b"theirs"], "{kind:?}");
        bench.stop().await;
    }
}

// ----- An order that counts no more -----

const TABLES: [&str; 2] = ["draft_files", "outbox"];
const WRITES: [&str; 3] = ["INSERT", "UPDATE", "DELETE"];

/// Nothing about files and the outbox can be written down any more.
fn full(bench: &Bench) {
    for (table, what) in TABLES
        .iter()
        .flat_map(|table| WRITES.map(|what| (table, what)))
    {
        bench.execute(&format!(
            "CREATE TRIGGER full_{table}_{what} BEFORE {what} ON {table} \
             BEGIN SELECT RAISE(FAIL, 'full'); END;"
        ));
    }
}

fn room(bench: &Bench) {
    for (table, what) in TABLES
        .iter()
        .flat_map(|table| WRITES.map(|what| (table, what)))
    {
        bench.execute(&format!("DROP TRIGGER full_{table}_{what};"));
    }
}

/// The server's answer to a sending is written down as soon as there is room, whatever it was.
#[tokio::test]
async fn the_end_of_a_sending_is_written_down_when_there_is_room_again() {
    for (is_elsewhere, fault, stored) in [
        (true, None, "failed:sent_elsewhere"),
        (
            false,
            Some(Fault::Refused(403, "ErrorSendAsDenied")),
            "failed:",
        ),
    ] {
        let mut bench = Bench::new().await;
        let compose = bench.written("mine").await;
        bench.saved(compose).await;
        bench.graph.slow("/send", Duration::from_millis(800));
        if let Some(fault) = fault {
            bench.graph.fail("/send", fault);
        }
        if is_elsewhere {
            bench.graph.before("/send", |mail| {
                mail.html = "<p>theirs</p>".to_owned();
                mail.is_draft = false;
            });
            bench.graph.fail("/send", Fault::NotDone);
        }
        let draft = bench.sends(compose).await;
        bench.outbox(|state| *state == OutboxState::Sending).await;
        full(&bench);
        bench
            .notice(|notice| matches!(notice, Notice::AlreadySent { .. } | Notice::Failed { .. }))
            .await;
        room(&bench);
        bench
            .until("it is written down", async || {
                let row = bench.store.draft(draft).await.unwrap().unwrap();
                row.outbox.unwrap().state.starts_with(stored)
            })
            .await;
        bench.stop().await;
    }
}

/// A message whose file goes up, which is to go without it, and that cannot be written down.
async fn cannot_leave_out(bench: &mut Bench) -> DraftId {
    let compose = bench.written("mine").await;
    bench.saved(compose).await;
    bench
        .graph
        .slow("/attachments", Duration::from_millis(1500));
    attached(bench, compose, "secret.txt", 1).await;
    let draft = bench.sends(compose).await;
    bench
        .outbox(|state| matches!(state, OutboxState::Files { .. }))
        .await;
    full(bench);
    bench.send(WritingCommand::SendWithoutFiles {
        draft,
        files: Vec::new(),
    });
    bench
        .notice(|notice| matches!(notice, Notice::Failed { .. }))
        .await;
    draft
}

async fn is_stored_as_failed(bench: &Bench, draft: DraftId) -> bool {
    let row = bench.store.draft(draft).await.unwrap().unwrap();
    row.outbox.unwrap().state == "failed:attachment"
}

/// Until the end nothing can be written, and afterwards everything: what the user was told holds.
#[tokio::test]
async fn an_order_that_counts_no_more_is_not_carried_out_after_a_restart() {
    for is_killed in [false, true] {
        let mut bench = Bench::new().await;
        let draft = cannot_leave_out(&mut bench).await;
        if is_killed {
            bench.kill().await;
        } else {
            bench.stop().await;
        }
        assert!(!is_stored_as_failed(&bench, draft).await);
        // Twice, for at the first start it cannot be written down either.
        bench.graph.slow("nothing", Duration::ZERO);
        bench.start();
        assert_eq!(failed(&mut bench).await.0, FailureReason::AttachmentFailed);
        bench.stop().await;
        room(&bench);
        bench.start();
        failed(&mut bench).await;
        bench
            .until("it is written down", async || {
                is_stored_as_failed(&bench, draft).await
                    && bench.store.withheld().await.unwrap().orders.is_empty()
            })
            .await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(bench.graph.sent().is_empty());
        // The user decides again, and that holds after a restart, too.
        bench.network.send_replace(Connectivity::Offline);
        bench.send(WritingCommand::SendWithoutFiles {
            draft,
            files: named(&["secret.txt"]),
        });
        bench.outbox(|state| *state == OutboxState::Offline).await;
        bench.stop().await;
        bench.start();
        bench.network.send_replace(Connectivity::Online);
        bench
            .notice(|notice| *notice == Notice::Sent { draft })
            .await;
        assert_eq!(went_with(&bench), [""; 0]);
        bench.stop().await;
    }
}

/// There is room again while my-mail runs: it is written down without anybody doing anything.
#[tokio::test]
async fn an_order_that_counts_no_more_is_written_down_as_soon_as_there_is_room() {
    let mut bench = Bench::new().await;
    let draft = cannot_leave_out(&mut bench).await;
    let noted = bench.store.withheld().await.unwrap().orders;
    assert_eq!(noted, [(draft, "without_files".to_owned())]);
    room(&bench);
    bench
        .until("it is written down", async || {
            is_stored_as_failed(&bench, draft).await
                && bench.store.withheld().await.unwrap().orders.is_empty()
        })
        .await;
    bench.kill().await;
    bench.graph.slow("nothing", Duration::ZERO);
    bench.start();
    failed(&mut bench).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(bench.graph.sent().is_empty());
    bench.stop().await;
}

/// One file is there and one goes up when the user wants neither, and that cannot be written down. Whatever is
/// pressed after that, before or after a restart, neither goes, and the message says so of both.
#[tokio::test]
async fn a_file_that_was_refused_does_not_go_by_another_button() {
    for (is_killed, tries_again) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut bench = Bench::new().await;
        let compose = bench.written("mine").await;
        attached(&mut bench, compose, "there.txt", 1).await;
        bench
            .until("the first is there", async || {
                bench
                    .graph
                    .drafts()
                    .iter()
                    .any(|mail| mail.files.len() == 1)
            })
            .await;
        bench
            .graph
            .slow("/attachments", Duration::from_millis(1500));
        attached(&mut bench, compose, "secret.txt", 2).await;
        let draft = bench.sends(compose).await;
        bench
            .outbox(|state| matches!(state, OutboxState::Files { .. }))
            .await;
        full(&bench);
        let files = Vec::new();
        bench.send(WritingCommand::SendWithoutFiles { draft, files });
        assert_eq!(failed(&mut bench).await.1, ["there.txt", "secret.txt"]);
        if is_killed {
            bench.kill().await;
            bench.start();
            assert_eq!(failed(&mut bench).await.1, ["there.txt", "secret.txt"]);
        }
        room(&bench);
        bench.graph.slow("nothing", Duration::ZERO);
        bench.send(if tries_again {
            WritingCommand::SendAgain { draft }
        } else {
            let files = named(&["there.txt", "secret.txt"]);
            WritingCommand::SendWithoutFiles { draft, files }
        });
        bench
            .notice(|notice| *notice == Notice::Sent { draft })
            .await;
        assert_eq!(went_with(&bench), [""; 0], "{is_killed} {tries_again}");
        bench.stop().await;
    }
}

/// It failed for one file, the user wants to send it without that one, and that cannot be written down, not even
/// before my-mail ends: that very file does not go, and the other one does.
#[tokio::test]
async fn the_one_file_that_was_refused_is_remembered() {
    let mut bench = Bench::new().await;
    let compose = bench.written("mine").await;
    attached(&mut bench, compose, "there.txt", 1).await;
    bench
        .until("the first is there", async || {
            bench
                .graph
                .drafts()
                .iter()
                .any(|mail| mail.files.len() == 1)
        })
        .await;
    bench.graph.fail(
        "POST /messages/m1/attachments",
        Fault::Refused(403, "ErrorAccessDenied"),
    );
    attached(&mut bench, compose, "secret.txt", 2).await;
    let draft = bench.sends(compose).await;
    assert_eq!(failed(&mut bench).await.1, ["secret.txt"]);
    let row = bench.store.draft(draft).await.unwrap().unwrap();
    full(&bench);
    let files = named(&["secret.txt"]);
    bench.send(WritingCommand::SendWithoutFiles { draft, files });
    bench
        .find(|event| matches!(event, WritingEvent::Answered { result: Err(_), .. }).then_some(()))
        .await;
    let secret = format!("f{}", row.files[1].id);
    let noted = [(draft, "attachment".to_owned()), (draft, secret)];
    assert_eq!(bench.store.withheld().await.unwrap().orders, noted);
    bench.kill().await;
    bench.start();
    assert_eq!(failed(&mut bench).await.1, ["secret.txt"]);
    assert_eq!(bench.store.withheld().await.unwrap().orders, noted);
    room(&bench);
    bench.send(WritingCommand::SendAgain { draft });
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    assert_eq!(went_with(&bench), ["there.txt"]);
    bench.stop().await;
}

/// What is stored of the message is not what was agreed to, by whatever fault: it does not go, and the user
/// decides.
#[tokio::test]
async fn nothing_goes_that_is_not_what_was_agreed_to() {
    let faults = [
        "UPDATE outbox SET agreed_version = agreed_version + 1",
        "UPDATE outbox SET agreed_account = 'ffffffff-ffff-4fff-8fff-ffffffffffff'",
        "UPDATE outbox SET agreed_files = ''",
    ];
    for (number, fault) in faults.into_iter().enumerate() {
        let mut bench = Bench::new().await;
        let compose = bench.written("mine").await;
        attached(&mut bench, compose, "plan.txt", 1).await;
        bench.saved(compose).await;
        bench.network.send_replace(Connectivity::Offline);
        let draft = bench.sends(compose).await;
        bench.outbox(|state| *state == OutboxState::Offline).await;
        bench.stop().await;
        bench.execute(fault);
        bench.start();
        bench.network.send_replace(Connectivity::Online);
        let is_of_files = number == 2;
        let names: &[&str] = if is_of_files { &["plan.txt"] } else { &[] };
        let (reason, files) = failed(&mut bench).await;
        assert_eq!(
            (reason, &files[..]),
            (
                FailureReason::NotAsAgreed,
                &names
                    .iter()
                    .map(|name| (*name).to_owned())
                    .collect::<Vec<_>>()[..]
            )
        );
        assert!(bench.graph.sent().is_empty());
        bench.send(WritingCommand::SendAgain { draft });
        bench
            .notice(|notice| *notice == Notice::Sent { draft })
            .await;
        let went: &[&str] = if is_of_files { &[] } else { &["plan.txt"] };
        assert_eq!(went_with(&bench), went);
        bench.stop().await;
    }
}

/// Two files with the same name, and one of them was refused: that is the one that is left out.
#[tokio::test]
async fn of_two_files_with_one_name_the_one_that_failed_is_left_out() {
    let mut bench = Bench::new().await;
    let compose = bench.written("mine").await;
    bench.attach(compose, "a.txt", b"first");
    bench
        .until("the first is there", async || {
            bench
                .graph
                .drafts()
                .iter()
                .any(|mail| mail.files.len() == 1)
        })
        .await;
    bench.graph.fail(
        "POST /messages/m1/attachments",
        Fault::Refused(403, "ErrorAccessDenied"),
    );
    bench.attach(compose, "a.txt", b"another");
    bench
        .state(compose, |state| {
            state.files.len() == 2 && state.copying.is_empty()
        })
        .await;
    let draft = bench.sends(compose).await;
    assert_eq!(failed(&mut bench).await.1, ["a.txt"]);
    let files = named(&["a.txt"]);
    bench.send(WritingCommand::SendWithoutFiles { draft, files });
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    let sent = bench.graph.sent();
    assert_eq!(sent[0].files.len(), 1);
    assert_eq!(sent[0].files[0].bytes, b"first");
    bench.stop().await;
}

/// Two of them, and the disk has room for neither at the next start: none is forgotten for the other.
#[tokio::test]
async fn every_order_that_counts_no_more_is_remembered() {
    let mut bench = Bench::new().await;
    bench.network.send_replace(Connectivity::Offline);
    let mut drafts = Vec::new();
    for text in ["one", "two"] {
        let compose = bench.written(text).await;
        attached(&mut bench, compose, "secret.txt", 1).await;
        drafts.push(bench.sends(compose).await);
    }
    full(&bench);
    for draft in &drafts {
        bench.send(WritingCommand::SendWithoutFiles {
            draft: *draft,
            files: Vec::new(),
        });
        bench
            .notice(|notice| matches!(notice, Notice::Failed { .. }))
            .await;
    }
    let wanted: Vec<_> = drafts
        .iter()
        .map(|draft| (*draft, "without_files".to_owned()))
        .collect();
    for _ in 0..2 {
        bench.kill().await;
        assert_eq!(bench.store.withheld().await.unwrap().orders, wanted);
        bench.start();
        for _ in 0..2 {
            bench
                .notice(|notice| matches!(notice, Notice::Failed { .. }))
                .await;
        }
    }
    room(&bench);
    bench.network.send_replace(Connectivity::Online);
    bench
        .until("both are written down", async || {
            is_stored_as_failed(&bench, drafts[0]).await
                && is_stored_as_failed(&bench, drafts[1]).await
        })
        .await;
    assert!(bench.graph.sent().is_empty());
    bench.stop().await;
}

/// Nobody can tell which orders count: none is carried out until that is known.
#[tokio::test]
async fn nothing_goes_while_it_is_not_known_which_orders_count() {
    let mut bench = Bench::new().await;
    bench.network.send_replace(Connectivity::Offline);
    let compose = bench.written("mine").await;
    let draft = bench.sends(compose).await;
    bench.stop().await;
    let place = bench.data().join("withheld");
    let aside = bench.data().join("aside");
    std::fs::rename(&place, &aside).unwrap();
    crate::test_files::link_folder(&aside, &place).unwrap();
    bench.start();
    bench.network.send_replace(Connectivity::Online);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(bench.graph.sent().is_empty());
    crate::test_files::remove_folder_link(&place).unwrap();
    std::fs::rename(&aside, &place).unwrap();
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    bench.stop().await;
}

// ----- A mail that went to another account -----

/// The phone sent it, and From is changed here. Answers the draft, which was sent from here as well.
async fn moved_after_it_was_sent(bench: &mut Bench) -> DraftId {
    let second = bench.second_account().await;
    let compose = bench.written("mine").await;
    bench.saved(compose).await;
    bench.graph.act("m1", Act::Sent, "x");
    bench.send(WritingCommand::SetAccount {
        compose,
        account: second,
    });
    bench.state(compose, |state| state.account == second).await;
    bench.sends(compose).await
}

/// What became of the old copy takes a while to be found out: the new one waits for that.
#[tokio::test]
async fn a_mail_waits_until_it_is_known_what_became_of_the_copy_it_left() {
    let mut bench = Bench::new().await;
    bench
        .graph
        .slow("/messages/m1", Duration::from_millis(1500));
    let draft = moved_after_it_was_sent(&mut bench).await;
    bench
        .outbox(|state| *state == OutboxState::AlreadySent)
        .await;
    bench.stop().await;
    bench.start();
    bench
        .outbox(|state| *state == OutboxState::AlreadySent)
        .await;
    assert!(bench.graph.sent().is_empty());
    let row = bench.store.draft(draft).await.unwrap().unwrap();
    assert_eq!(row.outbox.unwrap().state, "failed:sent_elsewhere");
    bench.stop().await;
}

/// my-mail ends before anybody could look.
#[tokio::test]
async fn which_copy_a_mail_left_is_known_after_a_restart() {
    for is_killed in [false, true] {
        let mut bench = Bench::new().await;
        // It is nowhere while it is being sent there.
        bench.stop().await;
        bench.config.send_patience = Duration::from_secs(5);
        bench.start();
        let second = bench.second_account().await;
        let compose = bench.written("mine").await;
        bench.saved(compose).await;
        bench.network.send_replace(Connectivity::Offline);
        bench.graph.elsewhere(|mails| {
            mails.get_mut("m1").unwrap().is_gone = true;
        });
        bench.send(WritingCommand::SetAccount {
            compose,
            account: second,
        });
        bench.state(compose, |state| state.account == second).await;
        bench.sends(compose).await;
        if is_killed {
            bench.kill().await;
        } else {
            bench.stop().await;
        }
        bench.start();
        bench.network.send_replace(Connectivity::Online);
        tokio::time::sleep(Duration::from_millis(700)).await;
        assert!(bench.graph.sent().is_empty());
        arrives(&bench);
        bench
            .outbox(|state| *state == OutboxState::AlreadySent)
            .await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(bench.graph.sent().is_empty());
        bench.stop().await;
    }
}

/// The message that was being sent from another device is in Sent Items.
fn arrives(bench: &Bench) {
    bench.graph.elsewhere(|mails| {
        let mail = mails.get_mut("m1").unwrap();
        (mail.is_gone, mail.is_draft) = (false, false);
    });
}

/// The account it left has to be signed in to again, which may be why the user chose another: it goes.
#[tokio::test]
async fn a_mail_does_not_wait_for_a_sign_in_to_the_account_it_left() {
    let mut bench = Bench::new().await;
    let second = bench.second_account().await;
    let compose = bench.written("mine").await;
    bench.saved(compose).await;
    bench
        .tokens()
        .problem(Some(my_mail_graph::TokenProblem::SignInAgain));
    bench.send(WritingCommand::SetAccount {
        compose,
        account: second,
    });
    bench.state(compose, |state| state.account == second).await;
    let draft = bench.sends(compose).await;
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    bench.stop().await;
}

/// It is deleted here while it is being sent from another device, and nowhere for a moment.
#[tokio::test]
async fn a_message_that_is_nowhere_for_a_moment_is_looked_for_before_it_is_forgotten() {
    let mut bench = Bench::new().await;
    bench.stop().await;
    bench.config.send_patience = Duration::from_secs(5);
    bench.start();
    let compose = bench.written("mine").await;
    bench.saved(compose).await;
    bench.network.send_replace(Connectivity::Offline);
    let draft = bench.sends(compose).await;
    bench.graph.elsewhere(|mails| {
        mails.get_mut("m1").unwrap().is_gone = true;
    });
    let looks = bench.graph.count("GET /messages/m1");
    bench.send(WritingCommand::DeleteUnsent { draft });
    bench.outbox_is_empty().await;
    bench.network.send_replace(Connectivity::Online);
    bench
        .until("it is looked for", async || {
            bench.graph.count("GET /messages/m1") > looks
        })
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    arrives(&bench);
    bench
        .notice(|notice| {
            matches!(notice, Notice::OtherKept { draft: gone, was_sent: true, .. } if *gone == draft)
        })
        .await;
    bench.stop().await;
}

/// The upload had no answer, and the next one is refused: the first may still arrive, so what goes without the
/// file is another draft.
#[tokio::test]
async fn a_refusal_says_nothing_of_the_upload_before_it() {
    let mut bench = Bench::new().await;
    let compose = bench.written("mine").await;
    bench.saved(compose).await;
    let what = "POST /messages/m1/attachments";
    bench.graph.fail(what, Fault::NotDone);
    bench
        .graph
        .fail(what, Fault::Refused(403, "ErrorAccessDenied"));
    attached(&mut bench, compose, "secret.txt", 1).await;
    let draft = bench.sends(compose).await;
    assert_eq!(failed(&mut bench).await.1, ["secret.txt"]);
    assert_eq!(bench.graph.count(what), 2);
    bench.send(WritingCommand::SendWithoutFiles {
        draft,
        files: named(&["secret.txt"]),
    });
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    assert_eq!(went_with(&bench), [""; 0]);
    assert_ne!(bench.graph.sent()[0].id, "m1", "it may still arrive there");
    bench.stop().await;
}
