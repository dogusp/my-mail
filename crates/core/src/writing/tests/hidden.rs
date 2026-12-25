//! People in the Bcc of a message that is attached (DESIGN §3.2): the mail doesn't go before the user has said what becomes of them, and
//! what it takes along then is what the user said.

use std::time::Duration;

use my_mail_model::SafeFileName;
use my_mail_store::DraftFile;

use super::super::*;
use super::office::read;
use super::protected::{SAM, has_nothing, protect, secret};
use super::support::{Bench, Mail};
use super::world::World as _;
use crate::ProblemReason;

/// As the one who sent it has it.
pub(super) const MAIL: &[u8] =
    b"From: ann@example.com\r\nTo: sam@example.com\r\nBcc: Ben <ben@example.org>,\r\n di@example.org\r\n\
      Subject: Offer\r\n\r\nBcc: only a word\r\n";
/// As it may go on.
pub(super) const GOES: &[u8] =
    b"From: ann@example.com\r\nTo: sam@example.com\r\nSubject: Offer\r\n\r\nBcc: only a word\r\n";
const SIGNED: &[u8] =
    b"From: ann@example.com\r\nBcc: eva@example.org\r\nContent-Type: multipart/signed; boundary=b\r\n\r\n--b--\r\n";
const ASKS: HiddenPeople = HiddenPeople {
    count: 2,
    fate: HiddenFate::Asks,
};
const ASKS_SIGNED: HiddenPeople = HiddenPeople {
    count: 1,
    fate: HiddenFate::AsksSigned,
};

const fn after(asked: HiddenPeople, fate: HiddenFate) -> HiddenPeople {
    HiddenPeople { fate, ..asked }
}

fn hidden_of(state: &DraftState) -> Vec<Option<HiddenPeople>> {
    state.files.iter().map(|file| file.hidden).collect()
}

/// Waits until every file is copied and stands like this.
async fn stands(
    bench: &mut Bench,
    compose: ComposeId,
    wanted: &[Option<HiddenPeople>],
) -> DraftState {
    let is_so = |state: &DraftState| {
        state.draft.is_some() && state.copying.is_empty() && hidden_of(state) == wanted
    };
    bench.state(compose, is_so).await
}

fn take_out(bench: &Bench, compose: ComposeId, send: bool) {
    bench.send(WritingCommand::TakeHiddenOut { compose, send });
}

fn leave_in(bench: &Bench, compose: ComposeId, send: bool) {
    bench.send(WritingCommand::LeaveHiddenIn { compose, send });
}

async fn taken_out(bench: &mut Bench, compose: ComposeId) {
    bench
        .find(|event| match event {
            WritingEvent::HiddenTakenOut {
                compose: told,
                files: 1,
            } if *told == compose => Some(()),
            _ => None,
        })
        .await;
}

/// Presses Send, and it doesn't go because of them.
async fn is_asked(bench: &mut Bench, compose: ComposeId) {
    bench.send(WritingCommand::Send {
        compose,
        anyway: true,
    });
    stops(bench).await;
}

async fn stops(bench: &mut Bench) {
    let blocker = bench
        .find(|event| match event {
            WritingEvent::Blocked { blocker, .. } => Some(blocker.clone()),
            WritingEvent::Closed { how, .. } => panic!("{how:?}"),
            _ => None,
        })
        .await;
    assert_eq!(blocker, SendBlocker::Hidden);
}

/// What the user is shown.
async fn who(bench: &mut Bench, compose: ComposeId) -> Vec<(String, Vec<String>)> {
    bench.send(WritingCommand::ShowHidden { compose });
    let files = bench
        .find(|event| match event {
            WritingEvent::Hidden { files, .. } => Some(files.clone()),
            _ => None,
        })
        .await;
    let one = |file: HiddenIn| {
        let people = file.people.iter();
        let people: Vec<_> = people.map(|one| one.address.as_str().to_owned()).collect();
        (file.name.as_str().to_owned(), people)
    };
    files.into_iter().map(one).collect()
}

async fn not_done(bench: &mut Bench, wanted: MailTask) -> ProblemReason {
    bench
        .find(|event| match event {
            WritingEvent::NotDone { task, problem, .. } if *task == wanted => Some(problem.reason),
            _ => None,
        })
        .await
}

fn bytes_of(bench: &Bench, file: &DraftFile) -> Vec<u8> {
    let stored = file.stored.as_deref().unwrap();
    let mut bytes = Vec::new();
    let mut copy = bench.store.open_draft_file(stored).unwrap();
    std::io::Read::read_to_end(&mut copy, &mut bytes).unwrap();
    bytes
}

/// The only file of the only mail that went.
fn went(bench: &Bench) -> Vec<u8> {
    let sent = bench.graph.sent();
    assert_eq!((sent.len(), sent[0].files.len()), (1, 1));
    sent[0].files[0].bytes.clone()
}

/// A message that is dragged onto an answer is a file like this one, and one that was sent names its Bcc.
#[tokio::test]
async fn nobody_in_the_bcc_of_an_attached_message_is_named_unasked() {
    let mut bench = Bench::new().await;
    let compose = bench.written("Look").await;
    bench.attach(compose, "offer.eml", MAIL);
    bench.attach(compose, "offer.txt", MAIL);
    // What is no message goes as it is.
    let draft = stands(&mut bench, compose, &[Some(ASKS), None])
        .await
        .draft
        .unwrap();
    is_asked(&mut bench, compose).await;
    assert!(bench.graph.sent().is_empty());
    let people = ["ben@example.org", "di@example.org"].map(str::to_owned);
    assert_eq!(
        who(&mut bench, compose).await,
        [("offer.eml".to_owned(), people.to_vec())]
    );

    take_out(&bench, compose, false);
    taken_out(&mut bench, compose).await;
    let gone = Some(after(ASKS, HiddenFate::TakenOut));
    bench
        .state(compose, |state| {
            state.files.iter().any(|file| file.hidden == gone)
                && state
                    .files
                    .iter()
                    .all(|file| file.progress == FileProgress::Ready)
        })
        .await;
    let row = bench.store.draft(draft).await.unwrap().unwrap();
    let mut found: Vec<_> = row.files.iter().filter(|file| !file.dropped).collect();
    found.sort_by_key(|file| file.name.as_str().to_owned());
    let found = found.into_iter().map(|file| {
        let bytes = bytes_of(&bench, file);
        assert_eq!(file.size, bytes.len() as u64);
        (file.name.as_str().to_owned(), bytes)
    });
    assert_eq!(
        found.collect::<Vec<_>>(),
        [
            ("offer.eml".to_owned(), GOES.to_vec()),
            ("offer.txt".to_owned(), MAIL.to_vec()),
        ]
    );
    let own = std::fs::read(bench.dir.path().join("offer.eml")).unwrap();
    assert_eq!(own, MAIL, "the file of the user is not touched");
    // It is not asked again, and nobody is shown any more.
    assert_eq!(
        who(&mut bench, compose).await,
        [] as [(String, Vec<String>); 0]
    );
    bench.sends(compose).await;
    bench.outbox_is_empty().await;
    let sent = bench.graph.sent().remove(0);
    let offer = sent.files.iter().find(|file| file.name == "offer.eml");
    assert_eq!(offer.unwrap().bytes, GOES);
    assert_eq!(sent.files.len(), 2);
}

// ----- Until it is answered it is on this computer alone -----

/// The files of a draft at the server, by name.
pub(super) fn files_there(mail: &Mail) -> Vec<(&str, &[u8])> {
    let files = mail.files.iter();
    let mut files: Vec<_> = files.map(|file| (&*file.name, &*file.bytes)).collect();
    files.sort_unstable();
    files
}

/// The server has all but the file that is asked about.
async fn is_held(bench: &mut Bench, compose: ComposeId) -> DraftState {
    let is_so = |state: &DraftState| {
        let progress: Vec<_> = state.files.iter().map(|file| &file.progress).collect();
        let is_saved = matches!(
            state.save,
            SaveState::Saved {
                uploading: 0,
                held: 1,
                ..
            }
        );
        is_saved && progress == [&FileProgress::Held, &FileProgress::Ready]
    };
    bench.state(compose, is_so).await
}

/// Whoever opened the draft elsewhere would not be asked.
#[tokio::test]
async fn the_server_gets_a_file_only_when_its_question_is_answered() {
    for (answer, there) in [
        ("take them out", Some(GOES)),
        ("leave them in", Some(MAIL)),
        ("remove the file", None),
    ] {
        let mut bench = Bench::new().await;
        let compose = bench.written("Look").await;
        bench.attach(compose, "offer.eml", MAIL);
        bench.attach(compose, "plan.txt", b"the plan");
        let file = is_held(&mut bench, compose).await.files[0].id;
        let drafts = bench.graph.drafts();
        let plan = ("plan.txt", &b"the plan"[..]);
        assert_eq!(files_there(&drafts[0]), [plan], "{answer}");
        match answer {
            "take them out" => take_out(&bench, compose, false),
            "leave them in" => leave_in(&bench, compose, false),
            _ => bench.send(WritingCommand::RemoveFile { compose, file }),
        }
        let count = 1 + usize::from(there.is_some());
        let is_whole = |state: &DraftState| {
            let is_ready = |file: &FileRow| file.progress == FileProgress::Ready;
            let is_saved = matches!(
                state.save,
                SaveState::Saved {
                    uploading: 0,
                    held: 0,
                    ..
                }
            );
            is_saved && state.files.len() == count && state.files.iter().all(is_ready)
        };
        bench.state(compose, is_whole).await;
        let mut wanted = vec![plan];
        wanted.extend(there.map(|bytes| ("offer.eml", bytes)));
        wanted.sort_unstable();
        let drafts = bench.graph.drafts();
        assert_eq!(files_there(&drafts[0]), wanted, "{answer}");
        bench.stop().await;
    }
}

/// It is closed unanswered: another computer has the draft without the file, and this one still asks.
#[tokio::test]
async fn on_another_computer_the_file_is_not_there_yet() {
    let mut bench = Bench::new().await;
    let compose = bench.written("Look").await;
    bench.attach(compose, "offer.eml", MAIL);
    bench.attach(compose, "plan.txt", b"the plan");
    let draft = is_held(&mut bench, compose).await.draft.unwrap();
    closes(&mut bench, compose).await;
    bench.stop().await;
    bench.start();
    let (compose, _) = bench.open(Start::Draft(draft)).await;
    let state = is_held(&mut bench, compose).await;
    assert_eq!(hidden_of(&state), [Some(ASKS), None]);
    is_asked(&mut bench, compose).await;

    // As another computer: nothing is known of it here.
    bench.stop().await;
    bench.execute("PRAGMA foreign_keys = ON; DELETE FROM drafts;");
    bench.start();
    bench.folders().await;
    let id = bench.graph.drafts()[0].id.clone();
    let account = bench.account();
    let message = bench.graph.known(&bench, account, &id, true).await;
    let (compose, _) = bench.open(Start::Message(message)).await;
    let state = bench.state(compose, |_| true).await;
    let names: Vec<_> = state.files.iter().map(|file| file.name.as_str()).collect();
    assert_eq!(names, ["plan.txt"]);
}

async fn closes(bench: &mut Bench, compose: ComposeId) {
    bench.send(WritingCommand::Close {
        compose,
        lose: false,
    });
    bench.closed(compose).await;
}

/// Has a question be asked about the file that the server has already.
const ASKED_LATE: &str =
    "UPDATE draft_files SET hidden = 'asks', hidden_count = 2 WHERE name = 'plan.txt'";

/// Neither one whose file is here alone, nor one whose file the server has.
#[tokio::test]
async fn a_draft_with_an_open_question_is_not_tidied_away() {
    let mut bench = Bench::new().await;
    let mut asking = Vec::new();
    for (name, bytes) in [
        ("offer.eml", MAIL),
        ("plan.txt", &b"p"[..]),
        ("other.txt", &b"o"[..]),
    ] {
        let compose = bench.written(name).await;
        bench.attach(compose, name, bytes);
        let is_there = |state: &DraftState| {
            matches!(state.save, SaveState::Saved { uploading: 0, .. })
                && state.copying.is_empty()
                && state.files.len() == 1
        };
        let state = bench.state(compose, is_there).await;
        if name != "other.txt" {
            asking.push(state.draft.unwrap());
        }
        closes(&mut bench, compose).await;
    }
    let are_settled = async || {
        let rows = bench.store.drafts().await.unwrap();
        rows.len() == 3
            && rows.iter().all(|row| {
                let is_there = row.files[0].server_id.is_some() || row.files[0].asks();
                row.saved_revision == row.revision && is_there
            })
    };
    bench.until("all are saved", are_settled).await;
    bench.stop().await;
    bench.execute(ASKED_LATE);
    bench.execute("UPDATE drafts SET changed_at = 0");
    bench.start();
    let is_tidy = async || bench.store.drafts().await.unwrap().len() < 3;
    bench.until("the other one is gone", is_tidy).await;
    let rows = bench.store.drafts().await.unwrap();
    let mut left: Vec<_> = rows.iter().map(|row| row.id).collect();
    left.sort_unstable();
    asking.sort_unstable();
    assert_eq!(left, asking);
    assert!(rows.iter().all(|row| row.files[0].asks()));
}

/// The server's has no question in it, so it doesn't take the place of the one that has.
#[tokio::test]
async fn a_newer_version_does_not_take_the_question_away() {
    let mut bench = Bench::new().await;
    bench
        .graph
        .put("d", "<p>old</p>", true, &[("plan.txt", b"p")]);
    let message = bench.known("d", true, |known| known.draft = true).await;
    let (compose, _) = bench.open(Start::Message(message)).await;
    closes(&mut bench, compose).await;
    let before = bench.store.drafts().await.unwrap();
    assert_eq!(before.len(), 1);
    bench.stop().await;
    bench.execute(ASKED_LATE);
    bench.start();
    bench.graph.elsewhere(|mails| {
        mails.get_mut("d").unwrap().html = "<p>phone</p>".to_owned();
    });
    let (compose, content) = bench.open(Start::Message(message)).await;
    assert!(content.body.contains("old"), "{}", content.body);
    stands(&mut bench, compose, &[Some(ASKS)]).await;
    let after = bench.store.drafts().await.unwrap();
    assert_eq!((after.len(), after[0].id), (1, before[0].id));
}

#[tokio::test]
async fn taken_out_and_sent_in_one_step_it_goes_without_them() {
    let mut bench = Bench::new().await;
    let compose = bench.written("Look").await;
    bench.attach(compose, "offer.eml", MAIL);
    stands(&mut bench, compose, &[Some(ASKS)]).await;
    is_asked(&mut bench, compose).await;
    take_out(&bench, compose, true);
    assert!(matches!(bench.closed(compose).await, Closed::Sending(_)));
    bench.outbox_is_empty().await;
    assert_eq!(went(&bench), GOES);
}

/// Whoever says "Take them out" and presses Send at once has said everything.
#[tokio::test]
async fn send_pressed_meanwhile_waits_until_they_are_out() {
    let mut bench = Bench::new().await;
    let compose = bench.written("Look").await;
    bench.attach(compose, "offer.eml", MAIL);
    stands(&mut bench, compose, &[Some(ASKS)]).await;
    take_out(&bench, compose, false);
    bench.sends(compose).await;
    bench.outbox_is_empty().await;
    assert_eq!(went(&bench), GOES);
}

#[tokio::test]
async fn left_in_it_goes_as_it_is_and_is_not_asked_again() {
    let mut bench = Bench::new().await;
    let compose = bench.written("Look").await;
    bench.attach(compose, "offer.eml", MAIL);
    let draft = stands(&mut bench, compose, &[Some(ASKS)]).await.draft;
    leave_in(&bench, compose, false);
    let left = [Some(after(ASKS, HiddenFate::LeftIn))];
    stands(&mut bench, compose, &left).await;
    // It is known after a crash too.
    bench.kill().await;
    bench.start();
    let (compose, _) = bench.open(Start::Draft(draft.unwrap())).await;
    stands(&mut bench, compose, &left).await;
    bench.sends(compose).await;
    bench.outbox_is_empty().await;
    assert_eq!(went(&bench), MAIL);
}

/// Whoever changes their mind before the copy is made: the last word counts.
#[tokio::test]
async fn left_in_after_all_they_are_not_taken_out() {
    let mut bench = Bench::new().await;
    let compose = bench.written("Look").await;
    bench.attach(compose, "offer.eml", MAIL);
    let draft = stands(&mut bench, compose, &[Some(ASKS)]).await.draft;
    take_out(&bench, compose, false);
    leave_in(&bench, compose, true);
    bench.closed(compose).await;
    bench.outbox_is_empty().await;
    assert!(draft.is_some());
    let bytes = went(&bench);
    // Both are said in one moment; if they were out before the second was heard, there was nothing left to leave in.
    let were_out = bench
        .heard
        .iter()
        .any(|event| matches!(event, WritingEvent::HiddenTakenOut { .. }));
    assert_eq!(bytes, if were_out { GOES } else { MAIL });
}

#[tokio::test]
async fn what_nobody_answered_is_asked_after_a_crash() {
    let mut bench = Bench::new().await;
    let compose = bench.written("Look").await;
    bench.attach(compose, "offer.eml", MAIL);
    let draft = stands(&mut bench, compose, &[Some(ASKS)]).await.draft;
    bench.kill().await;
    bench.start();
    let (compose, _) = bench.open(Start::Draft(draft.unwrap())).await;
    let file = stands(&mut bench, compose, &[Some(ASKS)]).await.files[0].id;
    is_asked(&mut bench, compose).await;
    // Without the file there is nothing to ask.
    bench.send(WritingCommand::RemoveFile { compose, file });
    bench.sends(compose).await;
    bench.outbox_is_empty().await;
    assert!(bench.graph.sent()[0].files.is_empty());
}

/// Taking them out would break the signature: it isn't done, and that is asked after the others.
#[tokio::test]
async fn a_signed_message_is_left_as_it_is() {
    let mut bench = Bench::new().await;
    let compose = bench.written("Look").await;
    bench.attach(compose, "signed.eml", SIGNED);
    stands(&mut bench, compose, &[Some(ASKS_SIGNED)]).await;
    bench.attach(compose, "offer.eml", MAIL);
    stands(&mut bench, compose, &[Some(ASKS_SIGNED), Some(ASKS)]).await;
    assert_eq!(who(&mut bench, compose).await[0].0, "offer.eml");

    take_out(&bench, compose, true);
    stops(&mut bench).await;
    let eva = ("signed.eml".to_owned(), vec!["eva@example.org".to_owned()]);
    assert_eq!(who(&mut bench, compose).await, [eva]);
    // There is nothing to take out of it.
    take_out(&bench, compose, true);
    stops(&mut bench).await;
    leave_in(&bench, compose, true);
    assert!(matches!(bench.closed(compose).await, Closed::Sending(_)));
    bench.outbox_is_empty().await;
    let sent = bench.graph.sent().remove(0);
    let of = |name: &str| {
        let file = sent.files.iter().find(|file| file.name == name);
        file.unwrap().bytes.clone()
    };
    assert_eq!(of("signed.eml"), SIGNED);
    assert_eq!(of("offer.eml"), GOES);
}

/// "Leave them in" is said of the files that the bar names, not of the signed ones that it asks about next.
#[tokio::test]
async fn what_was_not_asked_about_yet_is_not_answered() {
    let mut bench = Bench::new().await;
    let compose = bench.written("Look").await;
    bench.attach(compose, "offer.eml", MAIL);
    stands(&mut bench, compose, &[Some(ASKS)]).await;
    bench.attach(compose, "signed.eml", SIGNED);
    stands(&mut bench, compose, &[Some(ASKS), Some(ASKS_SIGNED)]).await;
    leave_in(&bench, compose, false);
    let left = after(ASKS, HiddenFate::LeftIn);
    stands(&mut bench, compose, &[Some(left), Some(ASKS_SIGNED)]).await;
    is_asked(&mut bench, compose).await;
}

/// What is dragged out of my-mail's own list onto a mail: nobody has seen its Bcc there, and nobody is asked about it.
#[tokio::test]
async fn a_message_from_my_mail_itself_loses_them_without_a_word() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    let place = bench.dir.path().join("cache/opened/1");
    std::fs::create_dir_all(&place).unwrap();
    let path = place.join("offer.eml");
    std::fs::write(&path, MAIL).unwrap();
    assert!(bench.copies.has(&path));
    #[cfg(unix)]
    {
        // Another way to the same place is no other place.
        let link = bench.dir.path().join("link");
        std::os::unix::fs::symlink(&place, &link).unwrap();
        assert!(bench.copies.has(&link.join("offer.eml")));
    }
    assert!(!bench.copies.has(&bench.file("offer.eml", MAIL)));

    let compose = bench.written("Look").await;
    let attach = |bench: &Bench, compose| {
        bench.send(WritingCommand::AttachFiles {
            compose,
            files: vec![path.clone()],
            in_text: false,
        });
    };
    attach(&bench, compose);
    stands(&mut bench, compose, &[None]).await;
    bench.sends(compose).await;
    bench.outbox_is_empty().await;
    assert_eq!(went(&bench), GOES);

    // The same in a mail that is encrypted.
    let (compose, _) = secret(&mut bench).await;
    attach(&bench, compose);
    let state = stands(&mut bench, compose, &[None]).await;
    assert_eq!(state.files[0].size, GOES.len() as u64);
}

#[tokio::test]
async fn in_an_encrypted_mail_it_is_asked_too_and_nothing_is_readable() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    let (compose, draft) = secret(&mut bench).await;
    bench.attach(compose, "offer.eml", MAIL);
    stands(&mut bench, compose, &[Some(ASKS)]).await;
    is_asked(&mut bench, compose).await;
    assert_eq!(who(&mut bench, compose).await[0].1.len(), 2);
    take_out(&bench, compose, false);
    taken_out(&mut bench, compose).await;
    let gone = [Some(after(ASKS, HiddenFate::TakenOut))];
    let state = stands(&mut bench, compose, &gone).await;
    assert_eq!(state.files[0].size, GOES.len() as u64);
    let row = bench.store.draft(draft).await.unwrap().unwrap();
    let file = row.files.iter().find(|file| !file.dropped).unwrap();
    assert!(file.sealed_size.is_some() && file.sealed_for.is_some());
    let closed = bytes_of(&bench, file);
    assert!(!closed.windows(5).any(|there| there == b"Offer"));
    bench.sends(compose).await;
    bench.outbox_is_empty().await;
    let sent = bench.graph.sent().remove(0);
    has_nothing(&sent, "ben@example.org");
    let (_, inside) = super::locks::inside(sent.raw.as_ref().unwrap()).unwrap();
    let files = read(inside.as_bytes()).files;
    assert_eq!((files.len(), files[0].bytes.as_slice()), (1, GOES));
}

/// The switch turns the copies into others; what was found in them, and what was said of it, stays.
#[tokio::test]
async fn encrypt_switched_on_or_off_changes_nothing_about_it() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    let compose = bench.written("Look").await;
    bench.attach(compose, "offer.eml", MAIL);
    let draft = stands(&mut bench, compose, &[Some(ASKS)]).await.draft;
    let is_sealed = async |bench: &Bench, wanted: bool| {
        let row = bench.store.draft(draft.unwrap()).await.unwrap().unwrap();
        let mut files = row.files.iter().filter(|file| !file.dropped);
        files.all(|file| file.sealed_size.is_some() == wanted)
    };
    protect(&bench, compose, MailProtection::Encrypted);
    // At once, while the copies are being encrypted.
    take_out(&bench, compose, false);
    taken_out(&mut bench, compose).await;
    let gone = [Some(after(ASKS, HiddenFate::TakenOut))];
    stands(&mut bench, compose, &gone).await;
    let is_so = async || is_sealed(&bench, true).await;
    bench.until("it is encrypted", is_so).await;
    protect(&bench, compose, MailProtection::None);
    let is_so = async || is_sealed(&bench, false).await;
    bench.until("it is readable", is_so).await;
    let row = bench.store.draft(draft.unwrap()).await.unwrap().unwrap();
    let file = row.files.iter().find(|file| !file.dropped).unwrap();
    assert_eq!(bytes_of(&bench, file), GOES);
    assert_eq!(file.hidden, gone[0]);
}

#[tokio::test]
async fn what_the_disk_refuses_is_said_and_still_asked() {
    let mut bench = Bench::new().await;
    let compose = bench.written("Look").await;
    bench.attach(compose, "offer.eml", MAIL);
    let state = stands(&mut bench, compose, &[Some(ASKS)]).await;
    bench.saved(compose).await;
    bench.execute(
        "CREATE TRIGGER full BEFORE INSERT ON draft_files BEGIN SELECT RAISE(FAIL, 'full'); END;
         CREATE TRIGGER full_too BEFORE UPDATE OF hidden ON draft_files BEGIN SELECT RAISE(FAIL, 'full'); END;",
    );
    take_out(&bench, compose, true);
    let reason = not_done(&mut bench, MailTask::TakeHiddenOut).await;
    assert_eq!(reason, ProblemReason::Storage);
    leave_in(&bench, compose, true);
    let reason = not_done(&mut bench, MailTask::LeaveHiddenIn).await;
    assert_eq!(reason, ProblemReason::Storage);
    is_asked(&mut bench, compose).await;
    let row = bench.store.draft(state.draft.unwrap()).await;
    let row = row.unwrap().unwrap();
    assert_eq!(row.files.len(), 1);
    assert_eq!(bytes_of(&bench, &row.files[0]), MAIL);

    bench.execute("DROP TRIGGER full; DROP TRIGGER full_too;");
    take_out(&bench, compose, true);
    assert!(matches!(bench.closed(compose).await, Closed::Sending(_)));
    bench.outbox_is_empty().await;
    assert_eq!(went(&bench), GOES);
}

#[tokio::test]
async fn of_a_copy_that_is_damaged_nobody_can_be_shown_or_taken_out() {
    let mut bench = Bench::new().await;
    let compose = bench.written("Look").await;
    bench.attach(compose, "offer.eml", MAIL);
    let state = stands(&mut bench, compose, &[Some(ASKS)]).await;
    bench.saved(compose).await;
    let row = bench.store.draft(state.draft.unwrap()).await;
    let stored = row.unwrap().unwrap().files[0].stored.clone().unwrap();
    std::fs::write(bench.data().join("drafts").join(stored), b"something else").unwrap();
    bench.send(WritingCommand::ShowHidden { compose });
    not_done(&mut bench, MailTask::ShowHidden).await;
    take_out(&bench, compose, false);
    not_done(&mut bench, MailTask::TakeHiddenOut).await;
    is_asked(&mut bench, compose).await;
}

/// A mail that is closed while they are taken out is asked about them the next time.
#[tokio::test]
async fn closed_meanwhile_nothing_is_said_that_did_not_happen() {
    let mut bench = Bench::new().await;
    let compose = bench.written("Look").await;
    bench.attach(compose, "offer.eml", MAIL);
    let draft = stands(&mut bench, compose, &[Some(ASKS)]).await.draft;
    take_out(&bench, compose, false);
    bench.send(WritingCommand::Close {
        compose,
        lose: false,
    });
    bench.closed(compose).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let row = bench.store.draft(draft.unwrap()).await.unwrap().unwrap();
    let file = row.files.iter().find(|file| !file.dropped).unwrap();
    let is_out = bytes_of(&bench, file) == GOES;
    let fate = file.hidden.unwrap().fate;
    assert_eq!(is_out, fate == HiddenFate::TakenOut);
    assert_eq!(!is_out, fate == HiddenFate::Asks);
}

#[test]
fn nobody_is_named_in_a_log() {
    let shown = format!(
        "{:?} {:?}",
        HiddenIn {
            name: SafeFileName::new("offer.eml"),
            people: vec![my_mail_model::Mailbox::default()],
        },
        WritingEvent::Hidden {
            compose: ComposeId(1),
            files: Vec::new(),
        }
    );
    assert!(!shown.contains("offer"), "{shown}");
    assert!(shown.contains("people: 1"), "{shown}");
}
