//! The hub makes the message for an outgoing server as soon as the user cannot change it any more without saying so: with or without a
//! connection, once for each agreement, and never something else than was agreed to.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use my_mail_compose::{FailureReason, UndoWindow};
use my_mail_store::{DraftRow, NewDraft, NewDraftFile, Origin};

use super::super::fetching::Sources;
use super::super::server_draft::{self, Trouble};
use super::super::*;
use super::office::{Office, read};
use super::support::{Bench, Mail, PNG, Refusal};
use super::world::World as _;

const WORDS: &str = "The words that must not be lost";

/// An account at a mail server that cannot be reached for now.
async fn offline() -> (Office<false>, Bench) {
    let (office, bench) = Office::<false>::open().await;
    bench.network.send_replace(Connectivity::Offline);
    (office, bench)
}

/// The same, with this time to undo.
async fn with_undo(second: Duration) -> (Office<false>, Bench) {
    let (office, mut bench) = offline().await;
    bench.stop().await;
    bench.config.undo_second = second;
    let long = |all: &mut Settings| all.undo_send = UndoWindow::Seconds5;
    bench.settings.send_modify(long);
    bench.start();
    (office, bench)
}

async fn row(bench: &Bench, draft: DraftId) -> DraftRow {
    bench.store.draft(draft).await.unwrap().unwrap()
}

/// Waits until it is sealed as it is agreed to now, and reads the message.
async fn sealed(bench: &Bench, draft: DraftId) -> (DraftRow, Mail) {
    bench
        .until("it is sealed", async || {
            let row = row(bench, draft).await;
            let agreed = row.outbox.map(|item| item.agreed);
            row.parcels.len() == 1 && Some(&row.parcels[0].made_of) == agreed.as_ref()
        })
        .await;
    let row = row(bench, draft).await;
    let bytes = std::fs::read(place(bench, &row)).unwrap();
    (row, read(&bytes))
}

fn place(bench: &Bench, row: &DraftRow) -> std::path::PathBuf {
    let file = &row.parcels[0].bytes.file;
    bench.data().join("drafts").join(file)
}

/// The names of the files on the disk.
fn on_disk(bench: &Bench) -> BTreeSet<String> {
    let all = std::fs::read_dir(bench.data().join("drafts")).unwrap();
    all.map(|one| one.unwrap().file_name().into_string().unwrap())
        .collect()
}

#[tokio::test]
async fn it_is_sealed_without_a_connection_and_nobody_is_told_of_it() {
    let (office, mut bench) = offline().await;
    let compose = bench.written(WORDS).await;
    bench.attach(compose, "notes.txt", b"some notes");
    let draft = bench.sends(compose).await;
    let (row, mail) = sealed(&bench, draft).await;
    assert!(mail.html.contains(WORDS));
    assert_eq!((mail.subject.as_str(), mail.files.len()), ("Lunch", 1));
    assert_eq!(mail.files[0].bytes, b"some notes");
    assert_eq!(row.parcels[0].recipients.len(), 1);
    assert!(row.outbox.unwrap().state.starts_with("queued"));
    assert!(row.server.is_none() && office.post(1).taken().is_empty());
    // It is made once, and the same goes after a start.
    bench.stop().await;
    bench.start();
    bench.outbox(|state| *state == OutboxState::Offline).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(sealed(&bench, draft).await.0.parcels, row.parcels);
    bench.stop().await;
}

#[tokio::test]
async fn undone_and_changed_it_is_another_message() {
    let (_office, mut bench) = with_undo(Duration::from_secs(60)).await;
    let compose = bench.written(WORDS).await;
    let draft = bench.sends(compose).await;
    let (first, _) = sealed(&bench, draft).await;
    assert!(first.outbox.as_ref().unwrap().state.starts_with("held"));
    let old = place(&bench, &first);

    let compose = bench.next_compose();
    bench.send(WritingCommand::TakeBack { draft, compose });
    assert!(bench.content(compose).await.body.contains(WORDS));
    let now = row(&bench, draft).await;
    assert!(now.outbox.is_none() && now.parcels.is_empty());
    assert!(!old.exists(), "its bytes are gone with it");

    bench.write(compose, "Other words");
    assert_eq!(bench.sends(compose).await, draft);
    let (second, mail) = sealed(&bench, draft).await;
    assert!(mail.html.contains("Other words") && !mail.html.contains(WORDS));
    assert_ne!(
        second.parcels[0].internet_id, first.parcels[0].internet_id,
        "another text has another name"
    );
    bench.stop().await;
}

/// The time to undo does not end before there is something that can go.
#[tokio::test]
async fn a_disk_that_refuses_it_leaves_undo_until_it_is_sealed() {
    let (office, mut bench) = with_undo(Duration::from_millis(20)).await;
    bench.refuse(Refusal::Seal);
    let compose = bench.written(WORDS).await;
    let draft = bench.sends(compose).await;
    bench.network.send_replace(Connectivity::Online);
    bench
        .outbox(|state| matches!(state, OutboxState::Later { .. }))
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let waiting = row(&bench, draft).await;
    assert_eq!(waiting.parcels, []);
    assert!(waiting.outbox.unwrap().state.starts_with("held"));
    // One may be under way at this moment; what a try left behind would stay for good.
    bench
        .until("nothing is left of the tries", async || {
            on_disk(&bench).is_empty()
        })
        .await;
    bench.allow(Refusal::Seal);
    // Then the time to undo is over, and it goes.
    bench.outbox_is_empty().await;
    assert_eq!(office.post(1).taken().len(), 1);
    bench.stop().await;
}

#[tokio::test]
async fn killed_before_it_was_sealed_it_is_sealed_at_the_start() {
    let (_office, mut bench) = offline().await;
    bench.refuse(Refusal::Seal);
    let compose = bench.written(WORDS).await;
    let draft = bench.sends(compose).await;
    bench.kill().await;
    bench.allow(Refusal::Seal);
    bench.start();
    assert!(sealed(&bench, draft).await.1.html.contains(WORDS));
    bench.stop().await;
}

#[tokio::test]
async fn sent_without_its_files_it_is_sealed_again_without_them() {
    let (_office, mut bench) = with_undo(Duration::from_secs(60)).await;
    let compose = bench.written(WORDS).await;
    bench.attach(compose, "notes.txt", b"some notes");
    let draft = bench.sends(compose).await;
    let (first, mail) = sealed(&bench, draft).await;
    assert_eq!(mail.files.len(), 1);
    bench.send(WritingCommand::SendWithoutFiles {
        draft,
        files: Vec::new(),
    });
    bench
        .until("something else is agreed to", async || {
            let item = row(&bench, draft).await.outbox.unwrap();
            item.agreed != first.parcels[0].made_of
        })
        .await;
    let (second, mail) = sealed(&bench, draft).await;
    assert!(mail.files.is_empty() && mail.html.contains(WORDS));
    assert_eq!(
        on_disk(&bench),
        BTreeSet::from([second.parcels[0].bytes.file.clone()]),
        "neither the file nor the first message is kept"
    );
    bench.stop().await;
}

/// While the store refuses to write down what the outbox says, nothing is sealed: what is stored may not be what is agreed to.
#[tokio::test]
async fn nothing_is_sealed_before_the_outbox_is_written() {
    let (_office, mut bench) = with_undo(Duration::from_secs(60)).await;
    let compose = bench.written(WORDS).await;
    bench.attach(compose, "notes.txt", b"some notes");
    let draft = bench.sends(compose).await;
    sealed(&bench, draft).await;
    bench.execute(
        "CREATE TRIGGER still_waits BEFORE UPDATE OF uploads ON outbox WHEN OLD.uploads = 1 AND NEW.uploads = 0 \
         BEGIN SELECT RAISE(FAIL, 'full'); END;",
    );
    bench.hold_sealing(1);
    bench.send(WritingCommand::SendWithoutFiles {
        draft,
        files: Vec::new(),
    });
    bench
        .until("the file is taken out", async || {
            let row = row(&bench, draft).await;
            row.files.is_empty() && row.outbox.unwrap().uploads_pending
        })
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(bench.sealings_left(), 1, "nothing was sealed");
    bench.hold_sealing(0);
    bench.execute("DROP TRIGGER still_waits;");
    let (_, mail) = sealed(&bench, draft).await;
    assert!(mail.files.is_empty() && mail.html.contains(WORDS));
    bench.stop().await;
}

/// Taken back, nobody waits for what is being sealed: the draft goes on at once, and the user hears of no failure.
#[tokio::test]
async fn taken_back_while_it_is_sealed_it_is_a_draft_at_once() {
    let (_office, mut bench) = with_undo(Duration::from_secs(60)).await;
    bench.hold_sealing(1);
    let compose = bench.written(WORDS).await;
    let draft = bench.sends(compose).await;
    bench.sealing_is_held().await;

    let compose = bench.next_compose();
    bench.send(WritingCommand::TakeBack { draft, compose });
    assert!(bench.content(compose).await.body.contains(WORDS));
    bench.write(compose, "Other words");
    assert_eq!(bench.sends(compose).await, draft);
    // The first one is still held, if it was not ended.
    let (_, mail) = sealed(&bench, draft).await;
    assert!(mail.html.contains("Other words") && !mail.html.contains(WORDS));
    let has_failed =
        |event: &WritingEvent| matches!(event, WritingEvent::Notice(Notice::Failed { .. }));
    assert!(!bench.heard.iter().any(has_failed));
    bench.stop().await;
}

/// Its size is what it was. The user hears that it has to be attached again.
#[tokio::test]
async fn a_file_that_changed_on_the_disk_does_not_go() {
    let (_office, mut bench) = with_undo(Duration::from_secs(60)).await;
    bench.refuse(Refusal::Seal);
    let compose = bench.written(WORDS).await;
    bench.attach(compose, "notes.txt", b"some notes");
    let draft = bench.sends(compose).await;
    let file = row(&bench, draft).await.files[0].stored.clone().unwrap();
    std::fs::write(bench.data().join("drafts").join(file), b"evil notes").unwrap();
    // The store refuses what is sealed all the while, so none of it can have been sealed before.
    bench
        .notice(|told| {
            matches!(
                told,
                Notice::Failed {
                    reason: FailureReason::FileDamaged,
                    ..
                }
            )
        })
        .await;
    bench.allow(Refusal::Seal);
    assert_eq!(row(&bench, draft).await.parcels, []);
    bench.stop().await;
}

/// The user hears it while they may still be at the desk, not when the time to undo is over.
#[tokio::test]
async fn a_file_that_is_cut_short_is_said_at_once() {
    let (_office, mut bench) = with_undo(Duration::from_secs(60)).await;
    bench.refuse(Refusal::Seal);
    let compose = bench.written(WORDS).await;
    bench.attach(compose, "notes.txt", b"some notes");
    let draft = bench.sends(compose).await;
    let file = row(&bench, draft).await.files[0].stored.clone().unwrap();
    std::fs::write(bench.data().join("drafts").join(file), b"some").unwrap();
    let is_it = |notice: &Notice| {
        matches!(
            notice,
            Notice::Failed {
                reason: FailureReason::FileDamaged,
                ..
            }
        )
    };
    // The store refuses what is sealed all the while, so none of it can have been sealed before.
    bench.notice(is_it).await;
    bench.allow(Refusal::Seal);
    assert_eq!(row(&bench, draft).await.parcels, []);
    bench.stop().await;
}

/// Which file it was is found out again, and "Send without the files" leaves out that one,
/// and not the other one of the same name.
#[tokio::test]
async fn after_a_restart_it_is_still_known_which_file_is_damaged() {
    let (_office, mut bench) = offline().await;
    bench.refuse(Refusal::Seal);
    let compose = bench.written(WORDS).await;
    bench.attach(compose, "notes.txt", b"some notes");
    bench.attach(compose, "notes.txt", b"other notes");
    let draft = bench.sends(compose).await;
    let files = row(&bench, draft).await.files;
    let place = files[1].stored.clone().unwrap();
    std::fs::remove_file(bench.data().join("drafts").join(place)).unwrap();
    let is_named = |state: &OutboxState| {
        matches!(state, OutboxState::Failed { reason: FailureReason::FileDamaged, files }
            if files.len() == 1 && files[0].as_str() == "notes.txt")
    };
    bench.outbox(is_named).await;
    bench.allow(Refusal::Seal);
    bench.stop().await;
    bench.start();
    let message = bench.outbox(is_named).await;
    bench.send(WritingCommand::SendWithoutFiles {
        draft,
        files: message.state.named_files().to_vec(),
    });
    let (_, mail) = sealed(&bench, draft).await;
    assert_eq!(mail.files.len(), 1);
    assert_eq!(row(&bench, draft).await.files[0].id, files[0].id);
    bench.stop().await;
}

#[tokio::test]
async fn thrown_away_without_a_connection_nothing_of_it_is_left() {
    let (_office, mut bench) = offline().await;
    let compose = bench.written(WORDS).await;
    bench.attach(compose, "notes.txt", b"some notes");
    let draft = bench.sends(compose).await;
    sealed(&bench, draft).await;
    bench.send(WritingCommand::DeleteUnsent { draft });
    bench
        .until("it is gone", async || {
            bench.store.draft(draft).await.unwrap().is_none()
        })
        .await;
    bench.stop().await;
    let begin = my_mail_model::Timestamp::from_unix_millis(0);
    bench.store.tidy_drafts(begin, Vec::new()).await.unwrap();
    assert_eq!(on_disk(&bench), BTreeSet::new());
}

/// Writes down that an attempt began, and whether the end of it was about to leave.
async fn cut_off(bench: &Bench, draft: DraftId, is_marked: bool) {
    let row = row(bench, draft).await;
    let mut order = row.outbox.unwrap();
    (order.state, order.attempts) = ("sending:1".to_owned(), 1);
    assert!(
        bench
            .store
            .write_outbox(draft, order.clone())
            .await
            .unwrap()
    );
    if is_marked {
        let id = row.parcels[0].id;
        let marked = bench.store.mark_parcel(id, order, None, None).await;
        assert!(marked.unwrap());
    }
}

#[tokio::test]
async fn cut_off_before_the_mark_it_waits_and_after_it_nobody_knows() {
    for is_marked in [false, true] {
        let (_office, mut bench) = offline().await;
        let compose = bench.written(WORDS).await;
        let draft = bench.sends(compose).await;
        let (before, _) = sealed(&bench, draft).await;
        bench.stop().await;
        cut_off(&bench, draft, is_marked).await;
        bench.start();
        let wanted = if is_marked {
            OutboxState::Unsure
        } else {
            OutboxState::Offline
        };
        bench.outbox(|state| *state == wanted).await;
        let now = row(&bench, draft).await;
        assert_eq!(
            now.parcels[0].internet_id, before.parcels[0].internet_id,
            "it is the same message"
        );
        bench.stop().await;
    }
}

/// Only a mark says that it did not go. Without parcels there is none, whatever the account is.
#[tokio::test]
async fn cut_off_without_a_parcel_nobody_knows() {
    let (_office, mut bench) = offline().await;
    bench.refuse(Refusal::Seal);
    let compose = bench.written(WORDS).await;
    let draft = bench.sends(compose).await;
    bench.stop().await;
    cut_off(&bench, draft, false).await;
    bench.allow(Refusal::Seal);
    bench.start();
    bench.outbox(|state| *state == OutboxState::Unsure).await;
    assert_eq!(row(&bench, draft).await.parcels, []);
    bench.stop().await;
}

// ----- Files that are not here -----

#[tokio::test]
async fn a_file_is_fetched_or_taken_out_or_said_to_be_missing() {
    let mut bench = Bench::new().await;
    // What starts sweeps away the copies that are not in a draft yet: here nobody else is at work.
    bench.stop().await;
    let id = bench
        .store
        .add_draft(NewDraft {
            account: bench.account(),
            key: server_draft::new_key(),
            fields: "{}".to_owned(),
            body: String::new(),
            server: None,
        })
        .await
        .unwrap();
    bench
        .received("m1", "<p>Plans</p>", &[("a.png", PNG)], |_| {})
        .await;
    let attachment = bench.graph.mails()[0].files[0].id.clone();
    let origin = |message: &str| Origin {
        account: bench.account(),
        message: message.parse().unwrap(),
        attachment: attachment.parse().unwrap(),
    };
    for origin in [Some(origin("m1")), Some(origin("gone")), None] {
        let file = NewDraftFile {
            name: my_mail_model::SafeFileName::new("a.png"),
            media_type: "image/png".to_owned(),
            size: PNG.len() as u64,
            content_id: None,
            sealed_for: None,
            copy: None,
            server_id: None,
            origin,
            hidden: None,
        };
        bench.store.add_draft_file(id, file).await.unwrap();
    }
    let client = bench.client_of(bench.account(), &bench.tokens());
    let sources = Sources {
        store: bench.store.clone(),
        clients: BTreeMap::from([(bench.account(), client)]),
        closer: None,
    };
    let files = row(&bench, id).await.files;
    sources.settle(id, files[0].clone()).await.unwrap();
    let stored = row(&bench, id).await.files[0].stored.clone().unwrap();
    let there = std::fs::read(bench.data().join("drafts").join(stored)).unwrap();
    assert_eq!(there, PNG);
    let gone = sources.settle(id, files[1].clone()).await;
    assert!(matches!(gone, Err(Trouble::File(FileFault::Gone))));
    let nowhere = sources.settle(id, files[2].clone()).await;
    assert!(matches!(nowhere, Err(Trouble::File(FileFault::CutOff))));

    let mut dropped = files[2].clone();
    dropped.dropped = true;
    sources.settle(id, dropped).await.unwrap();
    assert_eq!(row(&bench, id).await.files.len(), 2);
}
