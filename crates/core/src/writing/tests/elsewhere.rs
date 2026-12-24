//! The same draft on two devices: what goes out is what the user sees here, once, and only when nobody
//! deleted or sent it meanwhile.

use std::sync::Arc;
use std::time::Duration;

use my_mail_sync::Connectivity;

use super::super::*;
use super::reviewed::{body, past_the_store};
use super::support::{Act, Attached, Bench, Change, Fault, Gate, Mail};
use super::windows::parted;

/// Sends with the time to undo, and waits until the server has all of it.
async fn held(bench: &mut Bench) -> DraftId {
    bench
        .settings
        .send_modify(|settings| settings.undo_send = UndoWindow::Seconds5);
    let compose = bench.written("mine").await;
    let draft = bench.sends(compose).await;
    server_has_it(bench, draft).await;
    assert!(bench.graph.sent().is_empty(), "it is still held");
    draft
}

pub(super) async fn server_has_it(bench: &Bench, draft: DraftId) {
    bench
        .until("the server has the text", async || {
            let row = bench.store.draft(draft).await.unwrap().unwrap();
            row.server.is_some() && row.saved_revision == row.revision
        })
        .await;
}

pub(super) fn change(mail: &mut Mail) {
    mail.html = "<p>theirs</p>".into();
    mail.to = vec!["somebody.else@example.com".into()];
}

/// What was sent is ours, once, and what the other device wrote is still a draft.
pub(super) fn ours_went_and_theirs_stays(bench: &Bench) {
    let sent = bench.graph.sent();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].html.contains("mine"));
    assert_eq!(sent[0].to, ["sam@example.com"]);
    let drafts = bench.graph.drafts();
    assert_eq!(drafts.len(), 1);
    assert!(drafts[0].html.contains("theirs"));
}

pub(super) fn is_changed_elsewhere(notice: &Notice) -> bool {
    matches!(
        notice,
        Notice::ChangedElsewhere {
            still_draft: true,
            ..
        }
    )
}

#[tokio::test]
async fn a_change_elsewhere_during_the_undo_time_does_not_go_out() {
    let mut bench = Bench::new().await;
    let draft = held(&mut bench).await;
    bench
        .graph
        .elsewhere(|mails| change(mails.values_mut().next().unwrap()));
    bench.notice(is_changed_elsewhere).await;
    bench.notice(|told| *told == Notice::Sent { draft }).await;
    ours_went_and_theirs_stays(&bench);
}

#[tokio::test]
async fn a_change_elsewhere_during_an_upload_and_a_restart_does_not_go_out() {
    let mut bench = Bench::new().await;
    bench.graph.fail("PUT", Fault::Silent);
    let compose = bench.written("mine").await;
    bench.attach(compose, "large.bin", &vec![1_u8; 5 * 1024 * 1024]);
    let draft = bench.sends(compose).await;
    bench.graph.struck("PUT").await;
    server_has_it(&bench, draft).await;
    bench.kill().await;
    bench
        .graph
        .elsewhere(|mails| change(mails.values_mut().next().unwrap()));
    bench.start();
    bench.notice(|told| *told == Notice::Sent { draft }).await;
    ours_went_and_theirs_stays(&bench);
    assert_eq!(bench.graph.sent()[0].files.len(), 1);
}

/// The people alone are enough of a change.
#[tokio::test]
async fn a_recipient_added_elsewhere_gets_nothing() {
    let mut bench = Bench::new().await;
    let draft = held(&mut bench).await;
    bench.graph.elsewhere(|mails| {
        let mail = mails.values_mut().next().unwrap();
        mail.cc.push("somebody.else@example.com".into());
    });
    bench.notice(|told| *told == Notice::Sent { draft }).await;
    assert_eq!(bench.graph.sent()[0].cc, Vec::<String>::new());
}

/// A server that has something else each time it is looked at is not given a new draft for ever.
#[tokio::test]
async fn a_draft_that_never_holds_still_is_given_up() {
    let mut bench = Bench::new().await;
    let draft = held(&mut bench).await;
    // Every draft is changed right after it was saved.
    let graph = bench.graph.clone();
    let meddling = tokio::spawn(async move {
        loop {
            graph.elsewhere(|mails| {
                for mail in mails.values_mut().filter(|mail| mail.is_draft) {
                    mail.html.push_str("<p>x</p>");
                }
            });
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    });
    let told = bench
        .notice(|told| matches!(told, Notice::Failed { .. } | Notice::Sent { .. }))
        .await;
    meddling.abort();
    assert!(
        matches!(told, Notice::Failed { draft: failed, reason: FailureReason::TriedTooOften, .. } if failed == draft),
        "{told:?}"
    );
    assert!(bench.graph.sent().is_empty());
    assert!(bench.graph.mails().len() <= 6);
}

// ----- Deleted -----

fn delete(mail: &mut Mail) {
    mail.is_deleted = true;
    mail.touched = true;
}

fn into_a_folder_of_the_bin(mail: &mut Mail) {
    mail.is_deleted = true;
    mail.folder = Some("old-drafts");
    mail.touched = true;
}

/// Deletes the only mail; without a `how` for good.
fn delete_elsewhere(bench: &Bench, how: Option<Change>) {
    bench.graph.elsewhere(|mails| {
        let mail = mails.values_mut().next().unwrap();
        match how {
            Some(how) => how(mail),
            None => mail.is_gone = true,
        }
    });
}

const WAYS: [Option<Change>; 3] = [Some(delete), Some(into_a_folder_of_the_bin), None];

async fn is_held_back(bench: &mut Bench, draft: DraftId) {
    let told = bench
        .notice(|told| {
            matches!(
                told,
                Notice::DeletedElsewhere { .. }
                    | Notice::AlreadySent { .. }
                    | Notice::Failed { .. }
                    | Notice::Sent { .. }
            )
        })
        .await;
    let subject = "Lunch".to_owned();
    assert_eq!(told, Notice::DeletedElsewhere { draft, subject });
    let row = bench
        .outbox(|state| *state == OutboxState::DeletedElsewhere)
        .await;
    assert!(row.needs_you());
    assert!(bench.graph.sent().is_empty());
}

#[tokio::test]
async fn a_message_deleted_elsewhere_is_not_sent_until_the_user_says_so() {
    for how in WAYS {
        let mut bench = Bench::new().await;
        let draft = held(&mut bench).await;
        delete_elsewhere(&bench, how);
        is_held_back(&mut bench, draft).await;
        // Also after a restart, which would send what only waits.
        bench.stop().await;
        bench.start();
        bench
            .outbox(|state| *state == OutboxState::DeletedElsewhere)
            .await;
        assert_eq!(bench.graph.count("/send"), 0);
        bench.send(WritingCommand::SendAgain { draft });
        bench.notice(|told| *told == Notice::Sent { draft }).await;
        assert_eq!(bench.graph.sent().len(), 1);
        assert!(!bench.graph.sent()[0].is_deleted, "a copy of its own");
    }
}

#[tokio::test]
async fn a_message_deleted_elsewhere_opens_as_a_new_draft() {
    for how in WAYS {
        let mut bench = Bench::new().await;
        let draft = held(&mut bench).await;
        delete_elsewhere(&bench, how);
        is_held_back(&mut bench, draft).await;
        let compose = bench.next_compose();
        bench.send(WritingCommand::TakeBack { draft, compose });
        assert!(bench.content(compose).await.body.contains("mine"));
        let again = bench.sends(compose).await;
        bench
            .notice(|told| *told == Notice::Sent { draft: again })
            .await;
        assert_eq!(bench.graph.sent().len(), 1);
    }
}

#[tokio::test]
async fn a_message_deleted_elsewhere_can_be_deleted_here_too() {
    let mut bench = Bench::new().await;
    let draft = held(&mut bench).await;
    delete_elsewhere(&bench, Some(delete));
    is_held_back(&mut bench, draft).await;
    bench.send(WritingCommand::WasSent { draft });
    bench.send(WritingCommand::DeleteUnsent { draft });
    bench
        .until("it is gone", async || {
            bench.store.draft(draft).await.unwrap().is_none()
        })
        .await;
    assert!(bench.graph.sent().is_empty());
}

/// Where the folders are known here, nobody has to ask for them.
#[tokio::test]
async fn deleted_items_is_known_from_the_folders_of_this_computer() {
    let mut bench = Bench::new().await;
    bench.folders().await;
    let draft = held(&mut bench).await;
    delete_elsewhere(&bench, Some(into_a_folder_of_the_bin));
    is_held_back(&mut bench, draft).await;
    assert_eq!(bench.graph.count("mailFolders"), 0);
}

/// Text written on after somebody deleted the draft is in Drafts, not only in Deleted Items, from where
/// it goes one day.
#[tokio::test]
async fn text_written_after_it_was_deleted_elsewhere_is_a_new_draft() {
    for how in WAYS {
        let mut bench = Bench::new().await;
        let compose = bench.written("mine").await;
        bench.saved(compose).await;
        delete_elsewhere(&bench, how);
        bench.write(compose, "two more hours of work");
        bench
            .until("it is among the drafts", async || {
                let drafts = bench.graph.drafts();
                drafts.iter().any(|mail| mail.html.contains("two more"))
            })
            .await;
        bench.saved(compose).await;
        assert_eq!(bench.graph.drafts().len(), 1);
        // From here on it is a draft like any other.
        let draft = bench.sends(compose).await;
        bench.notice(|told| *told == Notice::Sent { draft }).await;
    }
}

/// Whoever opens a draft in Deleted Items and sends it means that.
#[tokio::test]
async fn a_draft_opened_in_deleted_items_can_be_sent() {
    let mut bench = Bench::new().await;
    bench.graph.put("d", "<p>Plan</p>", true, &[]);
    let message = bench.known("d", false, |known| known.draft = true).await;
    bench
        .graph
        .elsewhere(|mails| delete(mails.get_mut("d").unwrap()));
    // The second time it is here already.
    for _ in 0..2 {
        let (compose, _) = bench.open(Start::Message(message)).await;
        bench.send(WritingCommand::Close {
            compose,
            lose: false,
        });
        bench.closed(compose).await;
    }
    let (compose, _) = bench.open(Start::Message(message)).await;
    let draft = bench.sends(compose).await;
    let told = bench
        .notice(|told| {
            matches!(
                told,
                Notice::Sent { .. } | Notice::DeletedElsewhere { .. } | Notice::Failed { .. }
            )
        })
        .await;
    assert_eq!(told, Notice::Sent { draft });
}

// ----- Sent -----

fn sent_elsewhere(mail: &mut Mail) {
    mail.is_draft = false;
}

fn copies_out(bench: &Bench) -> usize {
    bench
        .graph
        .mails()
        .iter()
        .filter(|mail| !mail.is_draft)
        .count()
}

async fn is_already_sent(bench: &mut Bench, draft: DraftId) {
    let told = bench
        .notice(|told| {
            matches!(
                told,
                Notice::AlreadySent { .. }
                    | Notice::DeletedElsewhere { .. }
                    | Notice::Failed { .. }
                    | Notice::Unsure { .. }
                    | Notice::Sent { .. }
            )
        })
        .await;
    let subject = "Lunch".to_owned();
    assert_eq!(told, Notice::AlreadySent { draft, subject });
    let row = bench
        .outbox(|state| *state == OutboxState::AlreadySent)
        .await;
    assert!(row.needs_you());
}

#[tokio::test]
async fn a_message_sent_elsewhere_meanwhile_does_not_go_again() {
    let mut bench = Bench::new().await;
    let draft = held(&mut bench).await;
    bench
        .graph
        .elsewhere(|mails| mails.values_mut().for_each(sent_elsewhere));
    is_already_sent(&mut bench, draft).await;
    // There is no such button; nothing happens all the same, now and after a restart.
    bench.send(WritingCommand::SendAgain { draft });
    bench.stop().await;
    bench.start();
    bench.send(WritingCommand::SendAgain { draft });
    bench
        .outbox(|state| *state == OutboxState::AlreadySent)
        .await;
    assert_eq!((copies_out(&bench), bench.graph.count("/send")), (1, 0));
    bench.send(WritingCommand::WasSent { draft });
    bench.outbox_is_empty().await;
    bench
        .until("it is gone", async || {
            bench.store.draft(draft).await.unwrap().is_none()
        })
        .await;
    assert_eq!(copies_out(&bench), 1);
}

/// A draft another device has sent, and here it is being saved: that is found out once the gate is open.
async fn found_when_opened(bench: &mut Bench) -> (ComposeId, Arc<Gate>) {
    let compose = bench.written("mine").await;
    bench.saved(compose).await;
    bench
        .graph
        .elsewhere(|mails| mails.values_mut().for_each(sent_elsewhere));
    let gate = bench.tokens().hold_next();
    bench.write(compose, "mine, longer");
    gate.reached().await;
    (compose, gate)
}

const fn is_told(notice: &Notice) -> bool {
    matches!(
        notice,
        Notice::ChangedElsewhere {
            still_draft: false,
            ..
        }
    )
}

/// What the next answer to Send is.
async fn answer_to_send(bench: &mut Bench) -> Result<Closed, SendBlocker> {
    bench
        .find(|event| match event {
            WritingEvent::Closed { how, .. } => Some(Ok(*how)),
            WritingEvent::Blocked { blocker, .. } => Some(Err(blocker.clone())),
            _ => None,
        })
        .await
}

/// Send is pressed and the mail is in the outbox before the saving finds out that another device has sent it.
#[tokio::test]
async fn sent_elsewhere_while_it_is_saved_and_sent_here_it_waits_for_the_user() {
    let mut bench = Bench::new().await;
    let (compose, gate) = found_when_opened(&mut bench).await;
    let draft = bench.sends(compose).await;
    gate.open();
    is_already_sent(&mut bench, draft).await;
    assert_eq!((copies_out(&bench), bench.graph.count("/send")), (1, 0));
    bench.send(WritingCommand::WasSent { draft });
    bench
        .until("no draft is left of it", async || {
            bench.graph.drafts().is_empty()
        })
        .await;
    assert_eq!(copies_out(&bench), 1);
}

/// A bench whose editor may take as long as a slow computer does.
async fn patient() -> Bench {
    let mut bench = Bench::new().await;
    bench.stop().await;
    bench.config.text_patience = Duration::from_mins(3);
    bench.start();
    bench
}

/// The user types on and presses Send at once, which waits for the text. It is heard once that is asked for.
async fn send_waits(bench: &mut Bench, compose: ComposeId) {
    bench.send(WritingCommand::Edited { compose });
    bench.send(WritingCommand::Send {
        compose,
        anyway: false,
    });
    bench
        .find(|event| matches!(event, WritingEvent::ContentWanted { .. }).then_some(()))
        .await;
}

/// It is found out after Send was heard and before the mail is in the outbox: the window stays and the user hears that Send went no
/// further, and why. Pressed again, it goes.
#[tokio::test]
async fn found_to_be_sent_elsewhere_right_after_send_the_user_is_asked_to_press_again() {
    let mut bench = patient().await;
    let (compose, gate) = found_when_opened(&mut bench).await;
    send_waits(&mut bench, compose).await;
    gate.open();
    bench.notice(is_told).await;
    let answer = answer_to_send(&mut bench).await;
    assert_eq!(answer, Err(SendBlocker::SentElsewhere));
    bench.write(compose, "mine, longer still");
    bench.saved(compose).await;
    assert_eq!((copies_out(&bench), bench.graph.count("/send")), (1, 0));
    tokio::time::sleep(bench.config.time_to_see).await;
    let draft = bench.sends(compose).await;
    bench.notice(|told| *told == Notice::Sent { draft }).await;
    assert_eq!((copies_out(&bench), bench.graph.count("/send")), (2, 1));
}

/// Send was pressed twice, the second time just as it was found out why the first went no further. Nobody could have read that by then, and
/// my-mail is closed right after it: it does not go, neither now nor at the next start.
#[tokio::test]
async fn a_press_that_crosses_with_the_news_sends_nothing() {
    for is_first_waiting in [true, false] {
        let mut bench = patient().await;
        let (compose, gate) = found_when_opened(&mut bench).await;
        if is_first_waiting {
            send_waits(&mut bench, compose).await;
        }
        gate.open();
        bench.notice(is_told).await;
        if is_first_waiting {
            let first = answer_to_send(&mut bench).await;
            assert_eq!(first, Err(SendBlocker::SentElsewhere));
        }
        bench.write(compose, "mine, longer still");
        bench.send(WritingCommand::Send {
            compose,
            anyway: true,
        });
        let second = answer_to_send(&mut bench).await;
        assert_eq!(
            second,
            Err(SendBlocker::SentElsewhere),
            "{is_first_waiting}"
        );
        bench.stop().await;
        bench.start();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!((copies_out(&bench), bench.graph.count("/send")), (1, 0));
        assert_eq!(bench.store.drafts().await.unwrap().len(), 1, "it is kept");
        bench.stop().await;
    }
}

/// Send is pressed after the user was told: it is a mail of its own by then, and goes.
#[tokio::test]
async fn sent_here_after_the_user_was_told_of_the_other_it_goes() {
    for is_saved in [false, true] {
        let mut bench = Bench::new().await;
        let (compose, gate) = found_when_opened(&mut bench).await;
        gate.open();
        bench.notice(is_told).await;
        if is_saved {
            bench.saved(compose).await;
        }
        tokio::time::sleep(bench.config.time_to_see).await;
        let draft = bench.sends(compose).await;
        bench.notice(|told| *told == Notice::Sent { draft }).await;
        assert_eq!(copies_out(&bench), 2, "saved: {is_saved}");
    }
}

/// The account goes while Send waits: whether there is another one or not, the user hears that nothing was sent.
#[tokio::test]
async fn an_account_that_goes_while_send_waits_says_so() {
    for has_other in [true, false] {
        let mut bench = patient().await;
        if has_other {
            bench.second_account().await;
        }
        let compose = bench.written("mine").await;
        bench.saved(compose).await;
        send_waits(&mut bench, compose).await;
        bench.mailboxes.send_modify(|all| {
            all.remove(0);
        });
        let answer = answer_to_send(&mut bench).await;
        let gone = SendBlocker::NotKept(Problem::no_account());
        assert_eq!(answer, Err(gone.clone()), "another account: {has_other}");
        if has_other {
            // One that crosses with this would go from an account that the user has not seen in the window.
            bench.send(WritingCommand::Send {
                compose,
                anyway: true,
            });
            assert_eq!(answer_to_send(&mut bench).await, Err(gone));
        }
        bench.write(compose, "mine, longer");
        if !has_other {
            assert_eq!(bench.closed(compose).await, Closed::NoAccount);
        }
        assert_eq!(bench.graph.count("/send"), 0);
    }
}

/// The draft was made, but the answer was lost; it is deleted before it is found again.
#[tokio::test]
async fn a_draft_deleted_before_it_was_known_is_a_new_one() {
    let mut bench = Bench::new().await;
    bench.stop().await;
    bench.config.pauses = [Duration::from_millis(500); 4];
    bench.start();
    bench.graph.fail("POST /messages", Fault::Lost);
    // Looking for it at once fails too.
    bench
        .graph
        .fail("GET /messages", Fault::Refused(400, "ErrorInvalidRequest"));
    let compose = bench.written("mine").await;
    bench
        .until("it is there", async || !bench.graph.drafts().is_empty())
        .await;
    delete_elsewhere(&bench, Some(delete));
    bench.saved(compose).await;
    let drafts = bench.graph.drafts();
    assert_eq!(drafts.len(), 1);
    assert!(drafts[0].html.contains("mine"));
}

#[tokio::test]
async fn what_was_written_here_beside_a_sent_message_is_a_new_draft() {
    let mut bench = Bench::new().await;
    let draft = held(&mut bench).await;
    bench
        .graph
        .elsewhere(|mails| mails.values_mut().for_each(sent_elsewhere));
    is_already_sent(&mut bench, draft).await;
    let compose = bench.next_compose();
    bench.send(WritingCommand::TakeBack { draft, compose });
    assert!(bench.content(compose).await.body.contains("mine"));
    bench.write(compose, "one more thing");
    let draft = bench.sends(compose).await;
    bench.notice(|told| *told == Notice::Sent { draft }).await;
    assert_eq!(copies_out(&bench), 2);
    assert!(bench.graph.sent()[0].html.contains("one more thing"));
}

/// It is sent elsewhere between the last look and our request. What Graph answers then is not
/// documented: whatever it is, the message is looked for.
#[tokio::test]
async fn any_refusal_of_a_message_that_is_out_says_that_it_is() {
    for (status, code) in [
        (400, "ErrorInvalidOperation"),
        (403, "ErrorAccessDenied"),
        (404, "ErrorItemNotFound"),
        (409, "ErrorIrresolvableConflict"),
    ] {
        let mut bench = Bench::new().await;
        let compose = bench.written("mine").await;
        bench.saved(compose).await;
        bench.graph.before("/send", sent_elsewhere);
        bench.graph.fail("/send", Fault::Refused(status, code));
        let draft = bench.sends(compose).await;
        is_already_sent(&mut bench, draft).await;
        assert_eq!((copies_out(&bench), bench.graph.count("/send")), (1, 1));
    }
}

#[tokio::test]
async fn a_message_deleted_in_the_last_moment_is_not_called_refused() {
    let mut bench = Bench::new().await;
    let compose = bench.written("mine").await;
    bench.saved(compose).await;
    bench.graph.before("/send", |mail| mail.is_gone = true);
    let draft = bench.sends(compose).await;
    is_held_back(&mut bench, draft).await;
    assert_eq!(bench.graph.count("/send"), 1);
}

/// The text cannot be written over a message that has just been sent.
#[tokio::test]
async fn a_draft_sent_while_it_is_saved_is_not_called_refused() {
    let mut bench = Bench::new().await;
    let compose = bench.written("mine").await;
    bench.saved(compose).await;
    bench.graph.before("PATCH", sent_elsewhere);
    bench
        .graph
        .fail("PATCH", Fault::Refused(400, "ErrorInvalidPropertySet"));
    let draft = bench.sends(compose).await;
    is_already_sent(&mut bench, draft).await;
    assert_eq!(copies_out(&bench), 1);
}

/// Another program changes the draft at the same moment.
#[tokio::test]
async fn a_conflict_is_tried_again_but_not_for_ever() {
    let conflict = Fault::Refused(409, "ErrorIrresolvableConflict");
    for what in ["PATCH", "/send", "/attachments"] {
        let mut bench = Bench::new().await;
        let compose = bench.written("mine").await;
        bench.saved(compose).await;
        for _ in 0..3 {
            bench.graph.fail(what, conflict);
        }
        bench.attach(compose, "a.txt", b"notes");
        let draft = bench.sends(compose).await;
        let told = bench
            .notice(|told| matches!(told, Notice::Failed { .. } | Notice::Sent { .. }))
            .await;
        assert_eq!(told, Notice::Sent { draft }, "{what}");
        assert_eq!(bench.graph.sent()[0].files.len(), 1, "{what}");
    }
    let mut bench = Bench::new().await;
    let compose = bench.written("mine").await;
    bench.saved(compose).await;
    for _ in 0..20 {
        bench.graph.fail("PATCH", conflict);
    }
    bench.sends(compose).await;
    let told = bench
        .notice(|told| matches!(told, Notice::Failed { .. } | Notice::Sent { .. }))
        .await;
    assert!(matches!(
        told,
        Notice::Failed {
            reason: FailureReason::Refused,
            ..
        }
    ));
    assert!(bench.graph.count("PATCH") <= 7);
}

// ----- Files -----

fn attached(id: &str, name: &str, content_id: Option<&str>) -> Attached {
    Attached {
        id: id.to_owned(),
        name: name.to_owned(),
        content_id: content_id.map(str::to_owned),
        bytes: b"the contract".to_vec(),
    }
}

/// A file its sender calls a picture of the text, which does not show it.
pub(super) fn unused() -> Attached {
    attached("hidden", "contract.pdf", Some("not-in-the-text@x"))
}

pub(super) fn names(state: &DraftState) -> Vec<String> {
    let names = state.files.iter().map(|file| file.name.as_str().to_owned());
    names.collect()
}

/// Sends it and compares its files with those that were shown.
pub(super) async fn shown_is_sent(bench: &mut Bench, compose: ComposeId, shown: &[String]) {
    let draft = bench.sends(compose).await;
    bench.notice(|told| *told == Notice::Sent { draft }).await;
    let sent = bench.graph.sent();
    let mut went: Vec<_> = sent[0].files.iter().map(|file| file.name.clone()).collect();
    let mut shown = shown.to_vec();
    went.sort();
    shown.sort();
    assert_eq!(shown, went, "shown and sent");
}

#[tokio::test]
async fn an_inline_file_the_text_does_not_show_is_seen_when_it_is_forwarded() {
    let mut bench = Bench::new().await;
    let message = bench
        .received("r", "<p>See</p>", &[("plan.pdf", b"p")], |_| {})
        .await;
    bench
        .graph
        .elsewhere(|mails| mails.get_mut("r").unwrap().files.push(unused()));
    let kind = AnswerKind::Forward;
    let (compose, _) = bench.open(Start::Answer { message, kind }).await;
    let shown = names(&bench.state(compose, |_| true).await);
    assert_eq!(shown.len(), 2);
    bench.address(compose, "sam@example.com");
    shown_is_sent(&mut bench, compose, &shown).await;
}

/// The server puts more into the forward than was here when it was opened.
#[tokio::test]
async fn what_the_server_adds_to_a_forward_is_taken_out() {
    let mut bench = Bench::new().await;
    let message = bench.received("r", "<p>See</p>", &[], |_| {}).await;
    let kind = AnswerKind::Forward;
    let (compose, _) = bench.open(Start::Answer { message, kind }).await;
    let shown = names(&bench.state(compose, |_| true).await);
    assert_eq!(shown, Vec::<String>::new());
    bench
        .graph
        .elsewhere(|mails| mails.get_mut("r").unwrap().files.push(unused()));
    bench.address(compose, "sam@example.com");
    shown_is_sent(&mut bench, compose, &shown).await;
}

/// Another device adds a file to an answer in the moment in which the server has just made it: it stays there, also
/// when it has the name of one of the original, and what goes from here is what was shown.
#[tokio::test]
async fn a_file_that_is_added_to_an_answer_at_once_is_not_taken_out() {
    for (kind, act) in [
        (AnswerKind::Reply, Act::File),
        (AnswerKind::Forward, Act::File),
        (AnswerKind::Forward, Act::Alike),
    ] {
        let mut bench = Bench::new().await;
        let files: &[(&str, &[u8])] = &[("plan.txt", b"ours")];
        let message = bench.received("r", "<p>See</p>", files, |_| {}).await;
        let (compose, _) = bench.open(Start::Answer { message, kind }).await;
        let shown = names(&bench.state(compose, |_| true).await);
        // Before the server says for the first time what the answer has.
        let list = "/attachments";
        bench
            .graph
            .act_around(list, false, act, "theirs".to_owned());
        bench.address(compose, "sam@example.com");
        shown_is_sent(&mut bench, compose, &shown).await;
        let sent = bench.graph.sent();
        assert!(sent[0].files.iter().all(|file| file.bytes == b"ours"));
        let drafts = bench.graph.drafts();
        let mut files = drafts.iter().flat_map(|mail| &mail.files);
        assert!(
            files.any(|file| file.bytes == b"theirs.txt"),
            "{act:?} in a {kind:?} is gone: {drafts:#?}"
        );
        bench.stop().await;
    }
}

/// It has the name and the size of one of the original, and the server lists it first: only the content says whose it is.
#[tokio::test]
async fn a_file_like_the_original_s_does_not_go_in_its_place() {
    let mut bench = Bench::new().await;
    let files: &[(&str, &[u8])] = &[("contract.pdf", b"our contract")];
    let message = bench.received("r", "<p>See</p>", files, |_| {}).await;
    let kind = AnswerKind::Forward;
    let (compose, _) = bench.open(Start::Answer { message, kind }).await;
    let shown = names(&bench.state(compose, |_| true).await);
    bench.graph.before("/attachments", |mail| {
        if mail.is_draft {
            mail.files.insert(0, attached("x1", "contract.pdf", None));
        }
    });
    bench.address(compose, "sam@example.com");
    shown_is_sent(&mut bench, compose, &shown).await;
    assert_eq!(bench.graph.sent()[0].files[0].bytes, b"our contract");
    bench.stop().await;
}

#[tokio::test]
async fn an_inline_file_of_a_draft_is_seen_and_goes_along() {
    let mut bench = Bench::new().await;
    bench
        .graph
        .put("d", "<p>With the contract</p>", true, &[("plan.pdf", b"p")]);
    let message = bench.known("d", true, |known| known.draft = true).await;
    bench
        .graph
        .elsewhere(|mails| mails.get_mut("d").unwrap().files.push(unused()));
    let (compose, _) = bench.open(Start::Message(message)).await;
    let shown = names(&bench.state(compose, |_| true).await);
    assert_eq!(shown.len(), 2);
    shown_is_sent(&mut bench, compose, &shown).await;
}

#[tokio::test]
async fn a_file_added_elsewhere_is_seen_when_the_draft_is_opened_again() {
    let mut bench = Bench::new().await;
    bench
        .graph
        .put("d", "<p>Plan</p>", true, &[("plan.pdf", b"p")]);
    let message = bench.known("d", true, |known| known.draft = true).await;
    let (compose, _) = bench.open(Start::Message(message)).await;
    bench.send(WritingCommand::Close {
        compose,
        lose: false,
    });
    bench.closed(compose).await;
    bench.graph.elsewhere(|mails| {
        let mail = mails.get_mut("d").unwrap();
        mail.files.push(attached("x9", "added.pdf", None));
        mail.touched = true;
    });
    let (compose, _) = bench.open(Start::Message(message)).await;
    let shown = names(&bench.state(compose, |_| true).await);
    assert_eq!(shown, ["plan.pdf", "added.pdf"]);
    shown_is_sent(&mut bench, compose, &shown).await;
}

/// Files added or taken out elsewhere while the message waits: ours goes as it was shown.
#[tokio::test]
async fn files_changed_elsewhere_while_it_waits_do_not_change_what_goes() {
    for add in [true, false] {
        let mut bench = Bench::new().await;
        bench
            .settings
            .send_modify(|settings| settings.undo_send = UndoWindow::Seconds5);
        let compose = bench.written("mine").await;
        bench.attach(compose, "a.txt", b"notes");
        bench.saved(compose).await;
        let draft = bench.sends(compose).await;
        server_has_it(&bench, draft).await;
        bench.graph.elsewhere(|mails| {
            let mail = mails.values_mut().next().unwrap();
            if add {
                mail.files.push(attached("x9", "added.pdf", None));
            } else {
                mail.files.clear();
            }
            mail.touched = true;
        });
        bench.notice(is_changed_elsewhere).await;
        bench.notice(|told| *told == Notice::Sent { draft }).await;
        let sent = bench.graph.sent().remove(0);
        let went: Vec<_> = sent.files.iter().map(|file| file.name.as_str()).collect();
        assert_eq!(went, ["a.txt"]);
    }
}

pub(super) fn late(bytes: &[u8]) -> Attached {
    Attached {
        id: "late".into(),
        name: "a.txt".into(),
        content_id: None,
        bytes: bytes.to_vec(),
    }
}

/// The request for a file gets no answer and does not seem to have arrived; it does later.
#[tokio::test]
async fn a_file_that_arrives_late_is_attached_once() {
    let mut bench = Bench::new().await;
    bench.stop().await;
    bench.config.pauses = [Duration::from_millis(1500); 4];
    bench.start();
    bench.graph.fail("/attachments", Fault::NotDone);
    let compose = bench.written("mine").await;
    bench.attach(compose, "a.txt", b"notes");
    let draft = bench.sends(compose).await;
    bench
        .until("it was looked for", async || {
            let asked = bench.graph.asked();
            let is = |line: &String, method| line.contains(method) && line.contains("/attachments");
            let post = asked.iter().position(|line| is(line, "POST"));
            post.is_some_and(|at| asked[at..].iter().any(|line| is(line, "GET")))
        })
        .await;
    bench.graph.elsewhere(|mails| {
        let mail = mails.values_mut().next().unwrap();
        mail.files.push(late(b"notes"));
    });
    bench.notice(|told| *told == Notice::Sent { draft }).await;
    assert_eq!(bench.graph.sent()[0].files.len(), 1);
}

/// It arrives even later, when the file has been attached a second time.
#[tokio::test]
async fn a_file_that_is_there_twice_goes_once() {
    let mut bench = Bench::new().await;
    bench
        .settings
        .send_modify(|settings| settings.undo_send = UndoWindow::Seconds5);
    let compose = bench.written("mine").await;
    bench.attach(compose, "a.txt", b"notes");
    bench.saved(compose).await;
    let draft = bench.sends(compose).await;
    server_has_it(&bench, draft).await;
    bench.graph.elsewhere(|mails| {
        let mail = mails.values_mut().next().unwrap();
        mail.files.push(late(b"notes"));
    });
    bench.notice(|told| *told == Notice::Sent { draft }).await;
    assert_eq!(bench.graph.sent()[0].files.len(), 1);
    assert!(bench.graph.drafts().is_empty(), "nobody changed it");
}

// ----- Two openings of one draft -----

/// The server is asked about a draft, and the user writes on in it meanwhile.
#[tokio::test]
async fn an_older_look_at_the_server_deletes_nothing_written_since() {
    for (is_closed, online) in [(true, false), (false, false), (true, true)] {
        let mut bench = Bench::new().await;
        bench.graph.put("d", "<p>old</p>", true, &[]);
        let message = bench.known("d", false, |known| known.draft = true).await;
        let (compose, _) = bench.open(Start::Message(message)).await;
        let state = bench.state(compose, |state| state.draft.is_some()).await;
        let draft = state.draft.unwrap();
        bench.send(WritingCommand::Close {
            compose,
            lose: false,
        });
        bench.closed(compose).await;
        bench
            .graph
            .elsewhere(|mails| mails.get_mut("d").unwrap().html = "<p>phone</p>".into());
        let before = bench.graph.count("GET /messages/d");
        bench.graph.slow("/messages/d", Duration::from_millis(1500));
        let first = bench.next_compose();
        bench.send(WritingCommand::Open {
            compose: first,
            start: Start::Message(message),
        });
        bench
            .until("the server was asked", async || {
                bench.graph.count("GET /messages/d") > before
            })
            .await;
        let (second, _) = bench.open(Start::Draft(draft)).await;
        if !online {
            bench.network.send_replace(Connectivity::Offline);
        }
        bench.write(second, "an important paragraph");
        bench
            .until("it is stored", async || {
                let stored = bench.store.whole_draft(draft).await.unwrap();
                stored.is_some_and(|(_, body)| body.contains("important"))
            })
            .await;
        if is_closed {
            bench.send(WritingCommand::Close {
                compose: second,
                lose: false,
            });
        }
        // The first opening ends with what was written here.
        let raised = bench
            .find(|event| match event {
                WritingEvent::Raise { compose, open } if *compose == first => Some(Some(*open)),
                WritingEvent::Opened(content) if content.compose == first => {
                    assert!(content.body.contains("important"));
                    Some(None)
                }
                WritingEvent::NotOpened { compose, .. } => panic!("{compose:?} is not opened"),
                _ => None,
            })
            .await;
        assert_eq!(raised, (!is_closed).then_some(second));
        let (_, body) = bench.store.whole_draft(draft).await.unwrap().unwrap();
        assert!(body.contains("important"));
    }
}

/// Without that, the newer one of the server takes its place, as one draft.
#[tokio::test]
async fn a_newer_version_takes_the_place_of_the_older() {
    let mut bench = Bench::new().await;
    bench.graph.put("d", "<p>old</p>", true, &[]);
    let message = bench.known("d", false, |known| known.draft = true).await;
    for text in ["old", "phone"] {
        bench.graph.elsewhere(|mails| {
            mails.get_mut("d").unwrap().html = format!("<p>{text}</p>");
        });
        let (compose, content) = bench.open(Start::Message(message)).await;
        assert!(content.body.contains(text));
        bench.send(WritingCommand::Close {
            compose,
            lose: false,
        });
        bench.closed(compose).await;
        assert_eq!(bench.store.drafts().await.unwrap().len(), 1);
    }
}

// ----- Every way in which it becomes known -----

/// What was pressed does not send it, neither before the user heard of it nor just after that; pressed once more, it goes.
async fn goes_by_another_press_alone(bench: &mut Bench, compose: ComposeId) {
    let first = answer_to_send(bench).await;
    assert_eq!(first, Err(SendBlocker::SentElsewhere));
    bench.write(compose, "mine, longer still");
    bench.send(WritingCommand::Send {
        compose,
        anyway: true,
    });
    let second = answer_to_send(bench).await;
    assert_eq!(second, Err(SendBlocker::SentElsewhere), "it crossed");
    assert_eq!(bench.graph.count("/send"), 0);
    tokio::time::sleep(bench.config.time_to_see).await;
    let draft = bench.sends(compose).await;
    bench.notice(|told| *told == Notice::Sent { draft }).await;
    assert_eq!(bench.graph.count("/send"), 1);
}

const fn is_kept_and_sent(notice: &Notice) -> bool {
    matches!(
        notice,
        Notice::OtherKept { was_sent: true, .. } | Notice::CopyKept { was_sent: true, .. }
    )
}

/// "Keep this one", and the other version was sent meanwhile: Send waits in the window, or the mail is in the outbox.
#[tokio::test]
async fn the_other_version_that_was_sent_when_it_is_deleted_stops_send() {
    for is_in_outbox in [false, true] {
        let mut bench = patient().await;
        let undo = if is_in_outbox {
            UndoWindow::Seconds5
        } else {
            UndoWindow::Off
        };
        bench
            .settings
            .send_modify(|settings| settings.undo_send = undo);
        let (compose, draft) = parted(&mut bench).await;
        let mails = bench.graph.drafts();
        let theirs = mails.iter().find(|mail| mail.html.contains("theirs"));
        bench
            .graph
            .act(&theirs.unwrap().id, Act::Sent, "theirs0002");
        if is_in_outbox {
            assert_eq!(bench.sends(compose).await, draft);
        } else {
            send_waits(&mut bench, compose).await;
        }
        bench.send(WritingCommand::DropOtherVersion { draft });
        bench.notice(is_kept_and_sent).await;
        if is_in_outbox {
            is_already_sent(&mut bench, draft).await;
            assert_eq!(bench.graph.count("/send"), 0);
        } else {
            goes_by_another_press_alone(&mut bench, compose).await;
        }
        bench.stop().await;
    }
}

/// The copy past the store was sent, which the next saving there finds out while Send waits for that.
#[tokio::test]
async fn a_copy_past_the_store_that_was_sent_stops_send_in_its_window() {
    let (mut bench, compose, id) = past_the_store().await;
    bench.graph.act(&id, Act::Sent, "theirs0001");
    let gate = bench.tokens().hold_next();
    bench.send(body(compose, "first and last"));
    gate.reached().await;
    bench.send(WritingCommand::Send {
        compose,
        anyway: true,
    });
    bench.rename("drafts", "elsewhere", "fields");
    // The hub has heard Send once it answers what was asked after it.
    bench.send(WritingCommand::QueryOutbox);
    bench
        .find(|event| matches!(event, WritingEvent::Outbox(_)).then_some(()))
        .await;
    gate.open();
    bench.notice(is_kept_and_sent).await;
    goes_by_another_press_alone(&mut bench, compose).await;
    bench.stop().await;
}

/// The same found out when the copy is thrown away, for the mail is stored again and is in the outbox by then: written down as one to throw
/// away, or known in memory alone.
#[tokio::test]
async fn a_copy_past_the_store_that_was_sent_stops_the_mail_in_the_outbox() {
    for is_noted in [true, false] {
        let (mut bench, compose, id) = past_the_store().await;
        bench
            .settings
            .send_modify(|settings| settings.undo_send = UndoWindow::Seconds5);
        bench.graph.act(&id, Act::Sent, "theirs0001");
        bench.rename("drafts", "elsewhere", "fields");
        if !is_noted {
            bench.execute(
                "CREATE TRIGGER no_drop BEFORE UPDATE OF dropped ON drafts BEGIN SELECT RAISE(FAIL, 'full'); END;",
            );
        }
        bench.network.send_replace(Connectivity::Offline);
        bench.send(WritingCommand::Send {
            compose,
            anyway: true,
        });
        bench.send(body(compose, "first and last"));
        let Closed::Sending(draft) = bench.closed(compose).await else {
            panic!("it is in the outbox: {is_noted}");
        };
        bench.network.send_replace(Connectivity::Online);
        is_already_sent(&mut bench, draft).await;
        assert_eq!(bench.graph.count("/send"), 0, "{is_noted}");
        bench.stop().await;
    }
}
