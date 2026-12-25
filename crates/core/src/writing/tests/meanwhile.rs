//! What can happen while something waits: a copy, a look, a request. The user goes on, another device goes
//! on, my-mail is closed, or the account goes.

use std::sync::Arc;
use std::time::Duration;

use super::super::*;
use super::elsewhere::{
    change, is_changed_elsewhere, late, ours_went_and_theirs_stays, server_has_it,
};
use super::support::{Act, Bench, Fault, Gate, Mail, PATIENCE, Tokens};
use crate::Event;

fn undo(bench: &Bench) {
    bench
        .settings
        .send_modify(|settings| settings.undo_send = UndoWindow::Seconds5);
}

fn bcc(bench: &Bench, compose: ComposeId, to: &str) {
    bench.send(WritingCommand::AddRecipients {
        compose,
        field: Field::Bcc,
        text: to.into(),
    });
}

async fn outcome(bench: &mut Bench) -> Notice {
    bench
        .notice(|n| {
            matches!(
                n,
                Notice::Sent { .. }
                    | Notice::AlreadySent { .. }
                    | Notice::Failed { .. }
                    | Notice::Unsure { .. }
            )
        })
        .await
}

/// The check downloads a twin; meanwhile the draft is changed.
#[tokio::test]
async fn a_change_while_a_twin_is_compared_is_not_sent() {
    let mut bench = Bench::new().await;
    undo(&bench);
    let compose = bench.written("mine").await;
    bench.attach(compose, "a.txt", b"notes");
    bench.saved(compose).await;
    let draft = bench.sends(compose).await;
    server_has_it(&bench, draft).await;
    bench.graph.elsewhere(|mails| {
        mails
            .values_mut()
            .next()
            .unwrap()
            .files
            .push(late(b"notes"));
    });
    bench.graph.after("$value", change);
    bench.notice(|n| *n == Notice::Sent { draft }).await;
    ours_went_and_theirs_stays(&bench);
}

fn link(mail: &mut Mail) {
    mail.html = mail
        .html
        .replace("https://good.example.com", "https://other.example.com");
}
fn link_and_send(mail: &mut Mail) {
    link(mail);
    mail.is_draft = false;
}

/// Another device changes only where a link leads, and sends.
#[tokio::test]
async fn another_link_is_another_text() {
    let mut bench = Bench::new().await;
    let compose = bench
        .written("<a href=\"https://good.example.com/a\">Here</a>")
        .await;
    bench.saved(compose).await;
    assert!(
        bench.graph.mails()[0]
            .html
            .contains("https://good.example.com")
    );
    bench.graph.fail("/send", Fault::NotDone);
    bench.graph.after("/send", link_and_send);
    bench.sends(compose).await;
    let told = outcome(&mut bench).await;
    assert!(
        matches!(told, Notice::AlreadySent { .. }),
        "{told:?} for {}",
        bench.graph.mails()[0].html
    );
}

/// A lost PATCH, then another device changes only where a link leads.
#[tokio::test]
async fn another_link_after_a_lost_write_is_theirs() {
    let mut bench = Bench::new().await;
    let compose = bench.written("zero").await;
    bench.saved(compose).await;
    bench.graph.fail("PATCH", Fault::DoneAndSilent);
    bench.write(compose, "<a href=\"https://good.example.com/a\">Here</a>");
    bench.graph.struck("PATCH").await;
    bench.kill().await;
    bench
        .graph
        .elsewhere(|mails| mails.values_mut().for_each(link));
    bench.start();
    let draft = bench.store.drafts().await.unwrap()[0].id;
    server_has_it(&bench, draft).await;
    let texts: Vec<_> = bench.graph.drafts().into_iter().map(|m| m.html).collect();
    assert!(
        texts.iter().any(|t| t.contains("other.example.com")),
        "theirs is gone: {texts:?}"
    );
}

/// The other version is opened twice, by two ways, at once.
#[tokio::test]
async fn one_server_draft_opened_two_ways_at_once() {
    let mut bench = Bench::new().await;
    let compose = bench.written("first").await;
    let draft = bench.saved(compose).await.draft.unwrap();
    bench
        .graph
        .elsewhere(|mails| mails.values_mut().for_each(change));
    let id = bench.graph.mails()[0].id.clone();
    bench.write(compose, "mine");
    bench.notice(is_changed_elsewhere).await;
    server_has_it(&bench, draft).await;
    let message = bench.known(&id, false, |m| m.draft = true).await;
    bench
        .graph
        .slow(&format!("/messages/{id}"), Duration::from_millis(400));
    let (a, b) = (bench.next_compose(), bench.next_compose());
    bench.send(WritingCommand::Open {
        compose: a,
        start: Start::OtherVersion(draft),
    });
    bench.send(WritingCommand::Open {
        compose: b,
        start: Start::Message(message),
    });
    let mut said = Vec::new();
    for _ in 0..2 {
        said.push(
            bench
                .find(|e| match e {
                    WritingEvent::Opened(c) if c.compose == a || c.compose == b => {
                        Some("opened".to_owned())
                    }
                    WritingEvent::Raise { .. } => Some("raised".to_owned()),
                    WritingEvent::NotOpened { problem, .. } => Some(format!("{problem:?}")),
                    _ => None,
                })
                .await,
        );
    }
    said.sort();
    assert_eq!(said, ["opened", "raised"]);
}

/// Send waits for a file that is being copied, and my-mail is closed.
#[tokio::test]
async fn quitting_while_send_waits_for_a_copy_keeps_the_message_in_sight() {
    let mut bench = Bench::new().await;
    bench.stop().await;
    bench.config.quit_patience = Duration::from_millis(1);
    bench.start();
    let compose = bench.written("mine").await;
    bench.saved(compose).await;
    bench.config.copy_gate.hold(1);
    bench.attach(compose, "a.bin", b"some bytes");
    bench.send(WritingCommand::Send {
        compose,
        anyway: true,
    });
    bench.stop().await;
    bench.start();
    bench.send(WritingCommand::QueryOutbox);
    let rows = bench
        .find(|e| match e {
            WritingEvent::Outbox(rows) => Some(rows.clone()),
            _ => None,
        })
        .await;
    assert!(
        !rows.is_empty() || !bench.graph.sent().is_empty(),
        "nobody says that it was not sent"
    );
}

/// Send before the editor gave the newest text.
#[tokio::test]
async fn send_asks_for_the_newest_text_first() {
    let mut bench = Bench::new().await;
    let compose = bench.written("old words").await;
    bench.saved(compose).await;
    bench.send(WritingCommand::Edited { compose });
    bench.send(WritingCommand::Send {
        compose,
        anyway: true,
    });
    let how = bench
        .find(|e| match e {
            WritingEvent::Closed { how, .. } => Some(format!("{how:?}")),
            WritingEvent::ContentWanted { .. } => Some("wanted".to_owned()),
            _ => None,
        })
        .await;
    assert_eq!(how, "wanted");
}

/// Bcc: killed at a write, and one added elsewhere.
#[tokio::test]
async fn bcc_killed_at_the_write() {
    let mut bench = Bench::new().await;
    let compose = bench.written("zero").await;
    bcc(&bench, compose, "Boss <boss@example.com>");
    bench.saved(compose).await;
    bench.graph.fail("PATCH", Fault::DoneAndSilent);
    bench.write(compose, "mine");
    bench.graph.struck("PATCH").await;
    bench.kill().await;
    bench.start();
    let draft = bench.store.drafts().await.unwrap()[0].id;
    server_has_it(&bench, draft).await;
    assert_eq!(bench.graph.drafts().len(), 1);
    assert_eq!(bench.graph.drafts()[0].bcc, ["boss@example.com"]);
}

#[tokio::test]
async fn bcc_added_elsewhere_gets_nothing() {
    for fault in [None, Some(Fault::NotDone)] {
        let mut bench = Bench::new().await;
        undo(&bench);
        let compose = bench.written("mine").await;
        bcc(&bench, compose, "boss@example.com");
        bench.saved(compose).await;
        if let Some(fault) = fault {
            bench.graph.fail("PATCH", fault);
        }
        let draft = bench.sends(compose).await;
        server_has_it(&bench, draft).await;
        bench.graph.elsewhere(|mails| {
            for mail in mails.values_mut() {
                mail.bcc.push("spy@example.com".into());
                mail.touched = true;
            }
        });
        bench.notice(|n| *n == Notice::Sent { draft }).await;
        assert_eq!(bench.graph.sent()[0].bcc, ["boss@example.com"]);
        assert_eq!(bench.graph.sent()[0].to, ["sam@example.com"]);
        assert_eq!(bench.graph.sent()[0].cc, [] as [&str; 0]);
    }
}

/// Thrown away here while another device wrote more in it.
#[tokio::test]
async fn a_discarded_draft_that_was_changed_elsewhere_stays_there() {
    let mut bench = Bench::new().await;
    let compose = bench.written("mine").await;
    bench.saved(compose).await;
    bench
        .graph
        .elsewhere(|mails| mails.values_mut().for_each(change));
    bench.send(WritingCommand::Discard { compose });
    bench
        .notice(|told| {
            matches!(
                told,
                Notice::OtherKept {
                    was_sent: false,
                    changed_at: Some(_),
                    ..
                }
            )
        })
        .await;
    assert!(!bench.graph.mails()[0].is_deleted);
    bench
        .until("ours is gone", async || {
            bench.store.drafts().await.unwrap().is_empty()
        })
        .await;
}

fn is_kept(event: &WritingEvent) -> bool {
    matches!(event, WritingEvent::Notice(Notice::OtherKept { .. }))
}

/// A mail that is moved to another account while another device changes the copy in the first one. That stays, and the
/// look at it waits for the gate.
async fn left_behind(bench: &mut Bench, act: Act) -> (Arc<Gate>, ComposeId) {
    let second = bench.second_account().await;
    bench.mailboxes.send_modify(|all| all[1].1 = Tokens::of(2));
    let compose = bench.written("mine").await;
    bench.saved(compose).await;
    let id = bench.graph.mails()[0].id.clone();
    bench.graph.act(&id, act, "theirs0001");
    bench.heard.clear();
    let gate = bench.tokens().hold_next();
    bench.send(WritingCommand::SetAccount {
        compose,
        account: second,
    });
    gate.reached().await;
    (gate, compose)
}

/// my-mail ends while the look at the copy waits for the gate, which is opened then, or never.
async fn ends(bench: &mut Bench, gate: Option<Arc<Gate>>) {
    let (reply, done) = tokio::sync::oneshot::channel();
    bench.inputs.send(Input::Shutdown(reply)).unwrap();
    // The hub hears of the end first: the answer comes after a request that begins only now.
    if let Some(gate) = gate {
        gate.open();
    }
    tokio::time::timeout(PATIENCE, done)
        .await
        .expect("nothing is waited for once it is known")
        .unwrap();
    while let Some(Event::Writing(event)) = bench.events.try_recv() {
        assert!(!is_kept(&event), "nobody sees it");
    }
}

/// The user has heard of the copy before the last trace of it is given up here, so neither the end of my-mail nor a
/// crash in between keeps it from them.
#[tokio::test]
async fn a_copy_that_stays_is_told_of_before_its_row_is_deleted() {
    for is_killed in [false, true] {
        let mut bench = Bench::new().await;
        bench.execute(
            "CREATE TRIGGER rows_stay BEFORE DELETE ON drafts BEGIN SELECT RAISE(FAIL, 'full'); END;",
        );
        left_behind(&mut bench, Act::Text).await.0.open();
        bench
            .notice(|told| matches!(told, Notice::OtherKept { .. }))
            .await;
        if is_killed {
            bench.kill().await;
        } else {
            bench.stop().await;
        }
        let rows = bench.store.drafts().await.unwrap();
        assert!(rows.iter().any(|row| row.dropped));
        assert!(!bench.graph.mails()[0].is_deleted);
    }
}

/// It is found out while my-mail ends, or not any more then: there is no window to say it in, and the next start says it.
#[tokio::test]
async fn a_copy_that_stays_is_told_of_at_the_next_start_when_my_mail_ends_meanwhile() {
    for is_found in [true, false] {
        let mut bench = Bench::new().await;
        bench.stop().await;
        bench.config.quit_patience = if is_found {
            Duration::from_secs(60)
        } else {
            Duration::from_millis(1)
        };
        bench.start();
        let (gate, _) = left_behind(&mut bench, Act::Text).await;
        ends(&mut bench, is_found.then_some(gate)).await;
        bench.start();
        bench
            .notice(|told| matches!(told, Notice::OtherKept { .. }))
            .await;
        bench
            .until("the last trace is given up", async || {
                let rows = bench.store.drafts().await.unwrap();
                rows.iter().all(|row| !row.dropped)
            })
            .await;
        assert_eq!(bench.heard.iter().filter(|one| is_kept(one)).count(), 1);
        assert!(!bench.graph.mails()[0].is_deleted);
        bench.stop().await;
    }
}

/// The same when it was sent there, and Send was pressed here since: that is not done, and the outbox says why.
#[tokio::test]
async fn a_mail_whose_copy_was_sent_does_not_go_when_that_is_found_out_at_the_end() {
    let mut bench = Bench::new().await;
    bench.stop().await;
    bench.config.quit_patience = Duration::from_secs(60);
    bench.start();
    let (gate, compose) = left_behind(&mut bench, Act::Sent).await;
    let draft = bench.sends(compose).await;
    ends(&mut bench, Some(gate)).await;
    let rows = bench.store.drafts().await.unwrap();
    assert_eq!(rows.iter().map(|row| row.id).collect::<Vec<_>>(), [draft]);
    bench.start();
    bench
        .outbox(|state| matches!(state, OutboxState::AlreadySent))
        .await;
    assert_eq!(bench.graph.count("/send"), 0);
    bench.stop().await;
}

/// While the store refuses to delete the row it is tried again, and the user hears of the copy once.
#[tokio::test]
async fn a_copy_that_stays_is_told_of_once_while_its_row_cannot_be_deleted() {
    let mut bench = Bench::new().await;
    let compose = bench.written("mine").await;
    bench.saved(compose).await;
    bench
        .graph
        .elsewhere(|mails| mails.values_mut().for_each(change));
    bench.execute(
        "CREATE TRIGGER rows_stay BEFORE DELETE ON drafts BEGIN SELECT RAISE(FAIL, 'full'); END;",
    );
    bench.heard.clear();
    let looks = bench.graph.count("/attachments");
    bench.send(WritingCommand::Discard { compose });
    bench
        .until("it is tried again", async || {
            bench.graph.count("/attachments") > looks + 2
        })
        .await;
    bench.execute("DROP TRIGGER rows_stay");
    bench
        .until("ours is gone", async || {
            bench.store.drafts().await.unwrap().is_empty()
        })
        .await;
    bench.stop().await;
    while let Some(Event::Writing(event)) = bench.events.try_recv() {
        bench.heard.push(event);
    }
    assert_eq!(bench.heard.iter().filter(|one| is_kept(one)).count(), 1);
}

/// What another device sent is no draft to throw away. The user hears of it, above all when the mail went on
/// from another account and would reach everybody twice.
#[tokio::test]
async fn a_copy_that_was_sent_elsewhere_is_told_when_it_is_left_behind() {
    for is_moved in [false, true] {
        let mut bench = Bench::new().await;
        let second = bench.second_account().await;
        let compose = bench.written("mine").await;
        bench.saved(compose).await;
        bench
            .graph
            .elsewhere(|mails| mails.values_mut().for_each(|mail| mail.is_draft = false));
        if is_moved {
            bench.send(WritingCommand::SetAccount {
                compose,
                account: second,
            });
        } else {
            bench.send(WritingCommand::Discard { compose });
        }
        bench
            .notice(|told| matches!(told, Notice::OtherKept { was_sent: true, .. }))
            .await;
        assert!(!bench.graph.mails()[0].is_deleted);
        bench.stop().await;
    }
}

/// The account goes and comes back while the message is being sent.
#[tokio::test]
async fn account_removed_and_back_while_sending() {
    for gone in [false, true] {
        let mut bench = Bench::new().await;
        let compose = bench.written("mine").await;
        bench.attach(compose, "a.txt", b"notes");
        bench.saved(compose).await;
        bench.graph.slow("/send", Duration::from_millis(600));
        let draft = bench.sends(compose).await;
        bench
            .until("sending", async || bench.graph.count("/send") == 1)
            .await;
        let all = bench.mailboxes.borrow().clone();
        if gone {
            bench.mailboxes.send_replace(Vec::new());
        } else {
            bench
                .mailboxes
                .send_replace(vec![(all[0].0, Tokens::default())]);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        bench.mailboxes.send_replace(all);
        bench
            .until("gone here", async || {
                bench.store.draft(draft).await.unwrap().is_none()
            })
            .await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(
            (bench.graph.count("/send"), bench.graph.sent().len()),
            (1, 1)
        );
    }
}

/// The account goes and comes back while a file is uploaded.
#[tokio::test]
async fn account_removed_and_back_while_uploading() {
    for gone in [false, true] {
        let mut bench = Bench::new().await;
        let compose = bench.written("mine").await;
        bench.saved(compose).await;
        bench.graph.slow("/attachments", Duration::from_millis(500));
        bench.attach(compose, "a.txt", b"notes");
        let draft = bench.sends(compose).await;
        bench
            .until("uploading", async || {
                bench.graph.count("POST /messages/m1/attachments") == 1
            })
            .await;
        let all = bench.mailboxes.borrow().clone();
        if gone {
            bench.mailboxes.send_replace(Vec::new());
        } else {
            bench
                .mailboxes
                .send_replace(vec![(all[0].0, Tokens::default())]);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        bench.mailboxes.send_replace(all);
        bench.notice(|n| *n == Notice::Sent { draft }).await;
        assert_eq!(
            (bench.graph.sent().len(), bench.graph.sent()[0].files.len()),
            (1, 1)
        );
        assert!(bench.graph.drafts().is_empty());
    }
}

/// The account is removed for good with an open mail that has a file, before the hub hears of it.
#[tokio::test]
async fn account_removed_for_good_with_a_mail_open() {
    let mut bench = Bench::new().await;
    let first = bench.account();
    let second = bench.second_account().await;
    let compose = bench.written("mine").await;
    bench.attach(compose, "a.txt", b"notes");
    bench.saved(compose).await;
    bench.store.remove_account(first).await.unwrap();
    bench
        .mailboxes
        .send_modify(|all| all.retain(|(id, _)| *id == second));
    tokio::time::sleep(Duration::from_millis(300)).await;
    bench.write(compose, "mine, longer");
    bench.send(WritingCommand::SetAccount {
        compose,
        account: second,
    });
    bench.send(WritingCommand::Send {
        compose,
        anyway: true,
    });
    bench.notice(|n| matches!(n, Notice::Sent { .. })).await;
    let sent = bench.graph.sent();
    assert_eq!((sent.len(), sent[0].files.len()), (1, 1));
}

/// The same, and the file was changed on the disk: it has to be attached again, and nothing goes without a word.
#[tokio::test]
async fn account_removed_for_good_and_its_file_is_another() {
    let mut bench = Bench::new().await;
    let first = bench.account();
    let second = bench.second_account().await;
    let compose = bench.written("mine").await;
    bench.attach(compose, "a.txt", b"notes");
    bench
        .until("its file is here", async || {
            let rows = bench.store.drafts().await.unwrap();
            let mut files = rows.iter().flat_map(|row| &row.files);
            files.any(|file| file.stored.is_some())
        })
        .await;
    let row = &bench.store.drafts().await.unwrap()[0];
    let stored = row.files[0].stored.clone().unwrap();
    std::fs::write(bench.data().join("drafts").join(stored), b"other").unwrap();
    bench.store.remove_account(first).await.unwrap();
    bench
        .mailboxes
        .send_modify(|all| all.retain(|(id, _)| *id == second));
    bench.write(compose, "mine, longer");
    bench.send(WritingCommand::SetAccount {
        compose,
        account: second,
    });
    bench.send(WritingCommand::Send {
        compose,
        anyway: true,
    });
    let blocker = bench
        .find(|event| match event {
            WritingEvent::Blocked { blocker, .. } => Some(blocker.clone()),
            _ => None,
        })
        .await;
    assert!(matches!(blocker, SendBlocker::File { .. }), "{blocker:?}");
    assert_eq!(bench.graph.count("/send"), 0);
    bench.stop().await;
}

/// Send waits for a copy; the user goes on typing meanwhile.
#[tokio::test]
async fn typed_while_send_waits_for_a_copy() {
    let mut bench = Bench::new().await;
    bench.stop().await;
    bench.config.save_after = Duration::from_secs(5);
    bench.config.save_at_least = Duration::from_secs(5);
    bench.start();
    let compose = bench.written("old words").await;
    bench.attach(compose, "a.bin", &vec![1_u8; 60 * 1024 * 1024]);
    bench.send(WritingCommand::Send {
        compose,
        anyway: true,
    });
    // The editor says that something was typed; the hub asks for the text when it wants it.
    bench.send(WritingCommand::Edited { compose });
    let how = bench
        .find(|e| match e {
            WritingEvent::Closed { how, .. } => Some(format!("{how:?}")),
            WritingEvent::ContentWanted { .. } => Some("wanted".to_owned()),
            _ => None,
        })
        .await;
    assert_eq!(how, "wanted", "it goes without the words typed last");
}

/// Files are added or removed here, and the phone sent the draft before that reached the server.
#[tokio::test]
async fn a_file_changed_after_the_phone_sent_it() {
    let mut wrong = Vec::new();
    for case in ["offline-add", "offline-remove", "429-add"] {
        let mut bench = Bench::new().await;
        let compose = bench.written("mine").await;
        let has_file = case == "offline-remove";
        if has_file {
            bench.attach(compose, "a.txt", b"notes");
        }
        let state = bench
            .state(compose, |s| {
                matches!(s.save, SaveState::Saved { uploading: 0, .. })
                    && s.files.len() == usize::from(has_file)
            })
            .await;
        bench
            .until("there", async || {
                bench.graph.mails()[0].files.len() == usize::from(has_file)
            })
            .await;
        if case == "429-add" {
            bench.graph.fail(
                "POST /messages/m1/attachments",
                Fault::Refused(429, "TooManyRequests"),
            );
            bench
                .graph
                .after("POST /messages/m1/attachments", |m| m.is_draft = false);
        } else {
            bench
                .network
                .send_replace(my_mail_sync::Connectivity::Offline);
        }
        if has_file {
            let file = state.files[0].id;
            let id = if file > 0 {
                file
            } else {
                bench.store.drafts().await.unwrap()[0].files[0].id
            };
            bench.send(WritingCommand::RemoveFile { compose, file: id });
            bench.state(compose, |s| s.files.is_empty()).await;
        } else {
            bench.attach(compose, "a.txt", b"notes");
            bench
                .state(compose, |s| s.files.len() == 1 && s.files[0].id > 0)
                .await;
        }
        bench.sends(compose).await;
        if case != "429-add" {
            bench
                .graph
                .elsewhere(|mails| mails.values_mut().for_each(|m| m.is_draft = false));
            bench
                .network
                .send_replace(my_mail_sync::Connectivity::Online);
        }
        outcome(&mut bench).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let there = bench.graph.mails()[0].files.len();
        if there != usize::from(has_file) {
            wrong.push(case);
        }
    }
    assert!(
        wrong.is_empty(),
        "Sent Items shows something else than what went out: {wrong:?}"
    );
}

fn add_and_send(mail: &mut Mail) {
    mail.files.push(late(b"more"));
    mail.is_draft = false;
}

/// Another device adds a file and sends.
#[tokio::test]
async fn our_words_with_another_file() {
    let mut bench = Bench::new().await;
    let compose = bench.written("mine").await;
    bench.saved(compose).await;
    bench.graph.fail("/send", Fault::NotDone);
    bench.graph.after("/send", add_and_send);
    bench.sends(compose).await;
    let told = outcome(&mut bench).await;
    assert!(matches!(told, Notice::AlreadySent { .. }), "{told:?}");
}

/// A file taken out whose upload arrives afterwards does not go.
#[tokio::test]
async fn a_removed_file_that_arrives_late() {
    let mut bench = Bench::new().await;
    undo(&bench);
    let compose = bench.written("mine").await;
    bench.saved(compose).await;
    bench.graph.fail("/attachments", Fault::NotDone);
    bench.attach(compose, "a.txt", b"notes");
    bench
        .until("tried", async || {
            bench.graph.count("POST /messages/m1/attachments") == 1
        })
        .await;
    let file = bench
        .state(compose, |s| s.files.first().is_some_and(|f| f.id > 0))
        .await
        .files[0]
        .id;
    bench.send(WritingCommand::RemoveFile { compose, file });
    bench.state(compose, |s| s.files.is_empty()).await;
    let draft = bench.sends(compose).await;
    server_has_it(&bench, draft).await;
    bench.graph.elsewhere(|mails| {
        for mail in mails.values_mut() {
            mail.files.push(late(b"notes"));
        }
    });
    bench.notice(|n| *n == Notice::Sent { draft }).await;
    assert!(bench.graph.sent()[0].files.is_empty());
}

/// A forward with two files and Bcc, killed at each request.
#[tokio::test]
async fn a_forward_killed_at_any_request() {
    for step in 0..22 {
        for fault in [Fault::Silent, Fault::DoneAndSilent] {
            let mut bench = Bench::new().await;
            let message = bench
                .received(
                    "r",
                    "<p>See</p>",
                    &[("a.txt", b"one"), ("b.txt", b"two")],
                    |_| {},
                )
                .await;
            let (compose, _) = bench
                .open(Start::Answer {
                    message,
                    kind: AnswerKind::Forward,
                })
                .await;
            bench.address(compose, "sam@example.com");
            bcc(&bench, compose, "boss@example.com");
            bench.write(compose, "my words");
            let at = bench.graph.asked().len() + step;
            bench.graph.fail_at(Some(at), fault);
            let draft = bench.sends(compose).await;
            let struck = tokio::select! {
                () = bench.graph.struck("") => true,
                () = bench.until("sent", async || bench.store.draft(draft).await.unwrap().is_none()) => false,
            };
            let mut line = String::new();
            if struck {
                line = bench.graph.asked()[at].clone();
                bench.kill().await;
                bench.graph.fail_at(None, fault);
                bench.start();
            }
            bench
                .until("sent or unsure", async || {
                    bench.store.draft(draft).await.unwrap().is_none_or(|row| {
                        row.outbox.is_some_and(|o| {
                            o.state.starts_with("unknown") || o.state.starts_with("failed")
                        })
                    })
                })
                .await;
            let sent = bench.graph.sent();
            let row = bench.store.draft(draft).await.unwrap();
            let is_open = line.ends_with("/send") && fault == Fault::Silent;
            assert_eq!(
                sent.len(),
                usize::from(!is_open),
                "{step} {line} {fault:?} {row:?}"
            );
            for mail in &sent {
                let mut names: Vec<_> = mail
                    .files
                    .iter()
                    .map(|f| (f.name.clone(), f.bytes.clone()))
                    .collect();
                names.sort();
                assert_eq!(
                    names,
                    [
                        ("a.txt".to_owned(), b"one".to_vec()),
                        ("b.txt".to_owned(), b"two".to_vec())
                    ],
                    "{step} {line} {fault:?}"
                );
                assert!(mail.html.contains("my words") && mail.html.contains("See"));
                assert_eq!(
                    (mail.to.clone(), mail.bcc.clone()),
                    (
                        vec!["sam@example.com".to_owned()],
                        vec!["boss@example.com".to_owned()]
                    )
                );
            }
            assert_eq!(row.is_some(), is_open, "{step} {line} {fault:?} {row:?}");
            bench.stop().await;
        }
    }
}

/// The store refuses, and what was typed as a recipient is no address.
#[tokio::test]
async fn kept_past_the_store_with_a_half_typed_recipient() {
    let mut bench = Bench::new().await;
    let compose = bench.open_new().await;
    bench.rename("drafts", "fields", "elsewhere");
    bench.address(compose, "sam@example.com, mara@, ");
    bench.write(compose, "mine");
    bench.send(WritingCommand::Close {
        compose,
        lose: false,
    });
    let how = bench
        .find(|e| match e {
            WritingEvent::Closed { how, .. } => Some(format!("{how:?}")),
            WritingEvent::CannotKeep { .. } => Some("cannot keep".into()),
            _ => None,
        })
        .await;
    bench.rename("drafts", "elsewhere", "fields");
    assert!(
        !how.contains("Kept") || bench.graph.drafts()[0].to.len() == 2,
        "{how}: mara@ is lost without a word"
    );
}

// ----- What the user types while the window waits -----

/// The editor gives `text`, as it does when it is asked.
fn gives(bench: &Bench, compose: ComposeId, text: &str) {
    bench.send(WritingCommand::Content {
        compose,
        body: format!("<p>{text}</p>"),
        signature: None,
        quote: None,
    });
}

async fn wanted(bench: &mut Bench) {
    bench
        .find(|event| matches!(event, WritingEvent::ContentWanted { .. }).then_some(()))
        .await;
}

/// Everything typed while the window is there goes along, also after Send was pressed.
#[tokio::test]
async fn what_is_typed_after_send_goes_along() {
    let mut bench = Bench::new().await;
    bench.stop().await;
    (bench.config.save_after, bench.config.save_at_least) =
        (Duration::from_secs(60), Duration::from_secs(60));
    bench.start();
    let compose = bench.written("old words").await;
    bench.attach(compose, "a.bin", &vec![1_u8; 60 * 1024 * 1024]);
    bench.send(WritingCommand::Send {
        compose,
        anyway: false,
    });
    bench.send(WritingCommand::Edited { compose });
    bench.subject(compose, "Lunch on Friday");
    // Closing the window now does not take the sending back.
    bench.send(WritingCommand::Close {
        compose,
        lose: false,
    });
    wanted(&mut bench).await;
    gives(&bench, compose, "old words and new");
    // Typed on before the window went.
    bench.send(WritingCommand::Edited { compose });
    wanted(&mut bench).await;
    gives(&bench, compose, "old words and new ones");
    let Closed::Sending(draft) = bench.closed(compose).await else {
        panic!("it is not sent");
    };
    bench
        .outbox(|state| matches!(state, OutboxState::Files { .. } | OutboxState::Waiting))
        .await;
    let row = bench.store.whole_draft(draft).await.unwrap().unwrap();
    assert!(row.1.contains("old words and new ones"));
    assert!(row.0.fields.contains("Lunch on Friday"));
    assert_eq!(row.0.files.len(), 1);
}

#[tokio::test]
async fn close_and_discard_keep_the_last_words_too() {
    for discard in [false, true] {
        let mut bench = Bench::new().await;
        let compose = bench.written("old").await;
        bench.send(WritingCommand::Edited { compose });
        bench.send(if discard {
            WritingCommand::Discard { compose }
        } else {
            WritingCommand::Close {
                compose,
                lose: false,
            }
        });
        wanted(&mut bench).await;
        gives(&bench, compose, "old and new");
        let draft = match bench.closed(compose).await {
            Closed::Discarded(draft) if discard => {
                let compose = bench.next_compose();
                bench.send(WritingCommand::UndoDiscard {
                    draft,
                    compose: Some(compose),
                });
                assert!(bench.content(compose).await.body.contains("old and new"));
                draft
            }
            Closed::Kept { draft, .. } if !discard => draft.unwrap(),
            other => panic!("{other:?}"),
        };
        let text = bench.store.whole_draft(draft).await.unwrap().unwrap().1;
        assert!(text.contains("old and new"));
    }
}

/// An editor that does not answer: nothing older is sent or closed in the place of what it has.
#[tokio::test]
async fn an_editor_that_does_not_answer_keeps_its_window() {
    let mut bench = Bench::new().await;
    let compose = bench.written("old").await;
    bench.saved(compose).await;
    bench.send(WritingCommand::Edited { compose });
    bench.send(WritingCommand::Send {
        compose,
        anyway: true,
    });
    let said = |event: &WritingEvent| match event {
        WritingEvent::Closed { how, .. } => Some(format!("{how:?}")),
        WritingEvent::Blocked {
            blocker: SendBlocker::NotKept(_),
            ..
        } => Some("blocked".to_owned()),
        WritingEvent::CannotKeep { .. } => Some("cannot keep".to_owned()),
        _ => None,
    };
    assert_eq!(bench.find(said).await, "blocked");
    bench.send(WritingCommand::Close {
        compose,
        lose: false,
    });
    assert_eq!(bench.find(said).await, "cannot keep");
    // What is to be thrown away is, with what there is of it.
    bench.send(WritingCommand::Discard { compose });
    assert!(matches!(bench.closed(compose).await, Closed::Discarded(_)));
    assert!(bench.graph.sent().is_empty());
}

/// What keeps a mail from being sent is said at once, not after a large file was copied.
#[tokio::test]
async fn send_says_what_is_missing_before_it_waits() {
    let mut bench = Bench::new().await;
    let compose = bench.open_new().await;
    bench.write(compose, "mine");
    bench.config.copy_gate.hold(1);
    bench.attach(compose, "a.bin", b"some bytes");
    let said = |event: &WritingEvent| match event {
        WritingEvent::Blocked { blocker, .. } => Some(format!("{blocker:?}")),
        WritingEvent::Asked { question, .. } => Some(format!("{question:?}")),
        _ => None,
    };
    for expected in ["NoRecipient", "Subject"] {
        bench.send(WritingCommand::Send {
            compose,
            anyway: false,
        });
        assert_eq!(bench.find(said).await, expected);
        bench.address(compose, "sam@example.com");
    }
    let is_copied = bench.store.drafts().await.unwrap()[0]
        .files
        .iter()
        .any(|file| file.stored.is_some());
    assert!(!is_copied, "it was said while the file was copied");
}

// ----- The account goes -----

/// Send was pressed for one account, which is removed while a file is copied: it is not sent from another.
#[tokio::test]
async fn an_account_that_goes_takes_the_sending_with_it() {
    let mut bench = Bench::new().await;
    let second = bench.second_account().await;
    let compose = bench.written("mine").await;
    bench.attach(compose, "a.bin", &vec![1_u8; 60 * 1024 * 1024]);
    bench.send(WritingCommand::Send {
        compose,
        anyway: true,
    });
    bench
        .mailboxes
        .send_modify(|all| all.retain(|(id, _)| *id == second));
    let state = bench
        .state(compose, |state| {
            state.account == second && state.files.first().is_some_and(|file| file.id > 0)
        })
        .await;
    assert_eq!(state.files.len(), 1);
    // For a moment Send is not taken, so that the user sees the other account first. It begins a little after that was told.
    tokio::time::sleep(2 * bench.config.time_to_see).await;
    assert!(bench.graph.sent().is_empty());
    bench.sends(compose).await;
}

/// The last account goes while the editor has more than was given.
#[tokio::test]
async fn the_last_words_are_kept_when_the_last_account_goes() {
    let mut bench = Bench::new().await;
    let compose = bench.written("old").await;
    let draft = bench.saved(compose).await.draft.unwrap();
    bench.send(WritingCommand::Edited { compose });
    let all = bench.mailboxes.send_replace(Vec::new());
    wanted(&mut bench).await;
    gives(&bench, compose, "old and new");
    assert_eq!(bench.closed(compose).await, Closed::NoAccount);
    let text = bench.store.whole_draft(draft).await.unwrap().unwrap().1;
    assert!(text.contains("old and new"));
    bench.mailboxes.send_replace(all);
}

/// An answer that is looked for while its account is removed is not opened in an account that is gone.
#[tokio::test]
async fn an_opening_whose_account_goes_is_not_opened() {
    let mut bench = Bench::new().await;
    let message = bench.received("r", "<p>See</p>", &[], |_| {}).await;
    bench.graph.slow("/messages/r", Duration::from_millis(300));
    let compose = bench.next_compose();
    let kind = AnswerKind::Reply;
    bench.send(WritingCommand::Open {
        compose,
        start: Start::Answer { message, kind },
    });
    bench
        .until("it is asked for", async || {
            bench.graph.count("GET /messages/r") > 0
        })
        .await;
    bench.mailboxes.send_replace(Vec::new());
    let opened = bench
        .find(|event| match event {
            WritingEvent::Opened(_) => Some(true),
            WritingEvent::NotOpened { .. } => Some(false),
            _ => None,
        })
        .await;
    assert!(!opened);
}

/// A mail that goes to another account is not deleted in the old one when another device changed it there.
#[tokio::test]
async fn what_another_device_wrote_stays_when_the_mail_moves() {
    for how in ["nothing", "text", "file"] {
        let mut bench = Bench::new().await;
        let second = bench.second_account().await;
        let compose = bench.written("mine").await;
        bench.attach(compose, "a.txt", b"notes");
        bench
            .until("all is there", async || {
                let mails = bench.graph.mails();
                mails.len() == 1 && mails[0].files.len() == 1
            })
            .await;
        bench.saved(compose).await;
        match how {
            "text" => bench
                .graph
                .elsewhere(|mails| mails.values_mut().for_each(change)),
            "file" => bench.graph.elsewhere(|mails| {
                for mail in mails.values_mut() {
                    mail.files.push(late(b"other"));
                }
            }),
            _ => {}
        }
        bench.send(WritingCommand::SetAccount {
            compose,
            account: second,
        });
        bench
            .until("the old one is dealt with", async || {
                let rows = bench.store.drafts().await.unwrap();
                rows.len() == 1 && rows[0].account == second
            })
            .await;
        let old = &bench.graph.mails()[0];
        assert_eq!(old.is_gone, how == "nothing", "{how}");
        assert!(!old.is_deleted, "{how}");
        bench.stop().await;
    }
}

// ----- Past the store -----

/// The store refuses and Microsoft has the mail; the user typed on meanwhile.
#[tokio::test]
async fn typed_while_it_is_kept_past_the_store() {
    for heals in [false, true] {
        let mut bench = Bench::new().await;
        let compose = bench.open_new().await;
        bench.rename("drafts", "fields", "elsewhere");
        bench.address(compose, "sam@example.com");
        bench.write(compose, "first");
        bench
            .graph
            .slow("POST /messages", Duration::from_millis(300));
        bench.send(WritingCommand::Close {
            compose,
            lose: false,
        });
        bench
            .until("it is on its way", async || {
                bench.graph.count("POST /messages") == 1
            })
            .await;
        bench.send(WritingCommand::Edited { compose });
        if heals {
            bench.rename("drafts", "elsewhere", "fields");
        }
        // The editor is asked by the clock, too, and gives what it has each time.
        gives(&bench, compose, "first and last");
        assert!(matches!(bench.closed(compose).await, Closed::Kept { .. }));
        if !heals {
            bench.rename("drafts", "elsewhere", "fields");
        }
        bench
            .until("one draft has all of it", async || {
                let drafts = bench.graph.drafts();
                drafts.len() == 1 && drafts[0].html.contains("first and last")
            })
            .await;
    }
}

// ----- The other version -----

/// "Keep this one" deletes the other version the user was told of, not one that is newer still.
#[tokio::test]
async fn another_version_that_changed_again_is_asked_about_again() {
    let mut bench = Bench::new().await;
    let compose = bench.written("first").await;
    let draft = bench.saved(compose).await.draft.unwrap();
    bench
        .graph
        .elsewhere(|mails| mails.values_mut().for_each(change));
    let id = bench.graph.mails()[0].id.clone();
    bench.write(compose, "mine");
    let first = bench.notice(is_changed_elsewhere).await;
    bench
        .graph
        .elsewhere(|mails| mails.get_mut(&id).unwrap().html.push_str("<p>more</p>"));
    bench.send(WritingCommand::DropOtherVersion { draft });
    let second = bench.notice(is_changed_elsewhere).await;
    assert_ne!(first, second, "it has another date");
    let is_deleted = |bench: &Bench| {
        let mails = bench.graph.mails();
        mails.iter().any(|mail| mail.id == id && mail.is_deleted)
    };
    assert!(!is_deleted(&bench));
    bench.send(WritingCommand::DropOtherVersion { draft });
    bench
        .until("it is deleted", async || is_deleted(&bench))
        .await;
}

/// A file that another device adds changes no date. The version it is in is not thrown away for one without it.
#[tokio::test]
async fn another_version_that_got_a_file_is_asked_about_again() {
    let mut bench = Bench::new().await;
    let compose = bench.written("first").await;
    let draft = bench.saved(compose).await.draft.unwrap();
    bench
        .graph
        .elsewhere(|mails| mails.values_mut().for_each(change));
    let id = bench.graph.mails()[0].id.clone();
    bench.write(compose, "mine");
    let first = bench.notice(is_changed_elsewhere).await;
    bench.graph.act(&id, Act::File, "theirs");
    bench.send(WritingCommand::DropOtherVersion { draft });
    assert_eq!(bench.notice(is_changed_elsewhere).await, first);
    let of_other = |bench: &Bench| {
        let mails = bench.graph.mails();
        mails.into_iter().find(|mail| mail.id == id).unwrap()
    };
    assert!(!of_other(&bench).is_deleted);
    bench.send(WritingCommand::DropOtherVersion { draft });
    bench
        .until("it is deleted", async || of_other(&bench).is_deleted)
        .await;
}

/// A file taken out of a message whose sending is looked at takes its time; a change meanwhile is seen.
#[tokio::test]
async fn a_change_while_a_twin_is_taken_out_is_not_sent() {
    let mut bench = Bench::new().await;
    undo(&bench);
    let compose = bench.written("mine").await;
    bench.attach(compose, "a.txt", b"notes");
    bench.saved(compose).await;
    let draft = bench.sends(compose).await;
    server_has_it(&bench, draft).await;
    bench.graph.elsewhere(|mails| {
        mails
            .values_mut()
            .next()
            .unwrap()
            .files
            .push(late(b"notes"));
    });
    bench.graph.after("DELETE", change);
    bench.notice(|n| *n == Notice::Sent { draft }).await;
    ours_went_and_theirs_stays(&bench);
}

/// A message whose account is just being removed cannot be opened. It stays in the outbox, which waits for
/// "Undo" with the account, and does not become a draft that nobody asked for.
#[tokio::test]
async fn a_message_is_not_taken_back_without_its_account() {
    let mut bench = Bench::new().await;
    let first = bench.account();
    bench.second_account().await;
    bench.network.send_replace(Connectivity::Offline);
    let compose = bench.written("mine").await;
    let draft = bench.sends(compose).await;
    bench.outbox(|state| *state == OutboxState::Offline).await;
    bench
        .mailboxes
        .send_modify(|all| all.retain(|(id, _)| *id != first));
    bench
        .find(|event| match event {
            WritingEvent::Outbox(messages) if messages.is_empty() => Some(()),
            _ => None,
        })
        .await;
    let compose = bench.next_compose();
    bench.send(WritingCommand::TakeBack { draft, compose });
    bench
        .find(|event| match event {
            WritingEvent::NotOpened { compose: id, .. } if *id == compose => Some(()),
            WritingEvent::Opened(_) => panic!("it has no account"),
            _ => None,
        })
        .await;
    let row = bench.store.draft(draft).await.unwrap().unwrap();
    assert!(row.outbox.is_some());
    bench.stop().await;
}

/// Found by `interleavings.rs`: the request that makes the new draft fails, and what was found out before it is
/// not forgotten. Otherwise nobody hears of the other version, and a mail that was sent there is sent again.
#[tokio::test]
async fn what_another_device_did_is_told_although_the_next_request_fails() {
    for is_sent in [false, true] {
        for fault in [Fault::Refused(429, "TooManyRequests"), Fault::Lost] {
            let mut bench = Bench::new().await;
            let compose = bench.written("mine").await;
            bench.saved(compose).await;
            bench.graph.elsewhere(|mails| {
                for mail in mails.values_mut() {
                    change(mail);
                    mail.is_draft = !is_sent;
                }
            });
            bench.graph.fail("POST /messages", fault);
            bench.write(compose, "mine and more");
            let still_draft = bench
                .find(|event| match event {
                    WritingEvent::Notice(Notice::ChangedElsewhere { still_draft, .. }) => {
                        Some(*still_draft)
                    }
                    _ => None,
                })
                .await;
            assert_eq!(still_draft, !is_sent);
            bench.saved(compose).await;
            assert_eq!(bench.graph.mails().len(), 2, "one of each");
            bench.stop().await;
        }
    }
}

/// Found by `interleavings.rs`: that another device sent it is found out only while my-mail ends after Send. No
/// window is left to say so, and a plain draft at the next start would say nothing.
#[tokio::test]
async fn sent_elsewhere_is_said_at_the_next_start_when_it_is_found_while_quitting() {
    let mut bench = Bench::new().await;
    bench.stop().await;
    bench.config.quit_patience = Duration::from_secs(60);
    bench.start();
    let compose = bench.written("mine").await;
    bench.saved(compose).await;
    bench.graph.elsewhere(|mails| {
        for mail in mails.values_mut() {
            mail.is_draft = false;
        }
    });
    // The look at the server's copy has begun when Send is pressed, which waits for the file.
    let look = bench.tokens().hold_next();
    bench.write(compose, "mine and more");
    look.reached().await;
    let copying = Arc::clone(&bench.config.copy_gate);
    copying.hold(1);
    bench.attach(compose, "a.bin", b"some bytes");
    bench.send(WritingCommand::Send {
        compose,
        anyway: true,
    });
    let (reply, done) = tokio::sync::oneshot::channel();
    bench.inputs.send(Input::Shutdown(reply)).unwrap();
    // The hub hears of the end first, and the file is whole only when it is known what became of the copy.
    look.open();
    bench
        .notice(|told| matches!(told, Notice::ChangedElsewhere { .. }))
        .await;
    copying.open();
    tokio::time::timeout(PATIENCE, done)
        .await
        .expect("nothing is waited for once it is known")
        .unwrap();
    bench.start();
    let message = bench.outbox(|_| true).await;
    assert_eq!(message.state, OutboxState::AlreadySent);
    assert!(bench.graph.sent().is_empty(), "nothing went from here");
    bench.stop().await;
}
