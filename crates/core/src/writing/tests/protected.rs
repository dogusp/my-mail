//! Mails that are signed or encrypted while they are written, stored and sent. What everything here asks: is there a moment in which
//! words that were to be encrypted can be read by somebody else.

use std::sync::Arc;
use std::time::Duration;

use my_mail_compose::{AnswerKind, FailureReason, UndoWindow};
use my_mail_layers::Rules;
use my_mail_model::{MessageId, MessageProtection, SafeFileName};
use my_mail_store::{AttachmentKind, AttachmentRecord, BodyKind, DraftText, KeptBody, ParcelState};

use super::super::*;
use super::google::Google;
use super::locks::{self, PASSPHRASE, State};
use super::office::{Office, read};
use super::post_office::imap::EVERYTHING;
use super::post_office::{Keeps, Moment as Step, Trouble};
use super::support::{Bench, Fault, Gate, Mail, person};
use super::wire::Spot;
use super::world::World as _;
use crate::accounts::TypedPassword;
use crate::keys::{NoPassphrase, NoStore};
use crate::protection::{
    EncryptionMark, HowKnown, LookedUp, NotProtected, Opened, OwnState, People, ProtectionView,
    SignatureMark, SubjectInside, too_large,
};

/// Not to be found anywhere outside.
pub(super) const WORDS: &str = "the vault opens at midnight";
pub(super) const FILE: &[u8] = b"the plan of the vault, whole";
pub(super) const SAM: &str = "sam@example.com";
const PAUL: &str = "paul@example.com";
const RAY: &str = "ray@example.com";
/// More than anything takes that must not happen.
pub(super) const MOMENT: Duration = Duration::from_millis(400);

/// The files of my-mail in which these words can be read.
fn on_disk(bench: &Bench, words: &[u8]) -> Vec<String> {
    let mut found = Vec::new();
    let mut folders = vec![bench.data()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if let Ok(bytes) = std::fs::read(&path)
                && bytes.windows(words.len()).any(|there| there == words)
            {
                found.push(path.display().to_string());
            }
        }
    }
    found
}

pub(super) fn nothing_on_disk(bench: &Bench) {
    assert_eq!(on_disk(bench, WORDS.as_bytes()), [""; 0]);
    assert_eq!(on_disk(bench, FILE), [""; 0]);
}

/// Nothing readable is at the server, not even as a draft that was thrown away.
pub(super) fn nothing_there(bench: &Bench) {
    for mail in bench.graph.mails() {
        has_nothing(&mail, WORDS);
        assert!(mail.files.iter().all(|file| file.bytes != FILE), "{mail:?}");
    }
}

/// These words can't be read in it.
pub(super) fn has_nothing(mail: &Mail, words: &str) {
    assert!(!mail.html.contains(words), "{mail:?}");
    let raw = mail.raw.as_deref().map(String::from_utf8_lossy);
    assert!(raw.is_none_or(|raw| !raw.contains(words)), "{mail:?}");
}

/// What is in a draft that is encrypted for its writer alone.
pub(super) fn inside(mail: &Mail) -> Option<(String, Mail)> {
    let (readers, content) = locks::draft_inside(mail.raw.as_ref()?)?;
    Some((readers, read(content.as_bytes())))
}

/// The only draft there is encrypted, and has these words.
pub(super) async fn closed_there(bench: &Bench, words: &str) -> Mail {
    let is_so = async || {
        let drafts = bench.graph.drafts();
        matches!(drafts.as_slice(), [one] if inside(one).is_some_and(|(_, it)| it.html.contains(words)))
    };
    bench.until("it is there encrypted", is_so).await;
    let mail = bench.graph.drafts().remove(0);
    has_nothing(&mail, words);
    mail
}

/// The server has the draft as it is here, and nothing older.
async fn is_settled(bench: &Bench, draft: DraftId) {
    let is_so = async || {
        let row = bench.store.draft(draft).await.unwrap().unwrap();
        row.saved_revision == row.revision && row.copies.len() == 1
    };
    bench.until("the server has it", is_so).await;
}

pub(super) fn protect(bench: &Bench, compose: ComposeId, protection: MailProtection) {
    bench.send(WritingCommand::SetProtection {
        compose,
        protection,
    });
}

fn bcc(bench: &Bench, compose: ComposeId, who: &str) {
    bench.send(WritingCommand::AddRecipients {
        compose,
        field: Field::Bcc,
        text: who.to_owned(),
    });
}

pub(super) async fn kept_here(bench: &mut Bench, compose: ComposeId) -> DraftState {
    let is_so = |state: &DraftState| {
        matches!(state.save, SaveState::SavedThere { .. })
            && state.draft.is_some()
            && state.protection.wanted == MailProtection::Encrypted
            && state.protection.bar != ProtectionBar::Nothing
    };
    bench.state(compose, is_so).await
}

/// A mail that was encrypted from its first word on, and is kept.
pub(super) async fn secret(bench: &mut Bench) -> (ComposeId, DraftId) {
    let compose = bench.open_new().await;
    protect(bench, compose, MailProtection::Encrypted);
    bench.address(compose, SAM);
    bench.subject(compose, "Lunch");
    bench.write(compose, WORDS);
    let draft = kept_here(bench, compose).await.draft.unwrap();
    keeps(bench, draft, WORDS).await;
    (compose, draft)
}

/// The text of a draft, which is kept encrypted.
async fn text(bench: &Bench, draft: DraftId) -> Option<String> {
    let (_, text) = bench.store.draft_and_text(draft).await.unwrap()?;
    match text {
        DraftText::Sealed(sealed) => {
            let (_, text) = locks::unlocked(&sealed).unwrap();
            Some(String::from_utf8(text).unwrap())
        }
        DraftText::Readable(_) => panic!("it can be read by anybody"),
        DraftText::NotYet => None,
    }
}

pub(super) async fn keeps(bench: &Bench, draft: DraftId, words: &str) {
    let is_so = async || {
        let text = text(bench, draft).await;
        text.is_some_and(|text| text.contains(words))
    };
    bench.until("the draft is kept encrypted", is_so).await;
}

pub(super) async fn has_file(bench: &Bench, draft: DraftId) {
    let is_so = async || {
        let row = bench.store.draft(draft).await.unwrap().unwrap();
        matches!(row.files.as_slice(), [file] if file.stored.is_some() && file.sealed_size.is_some())
    };
    bench.until("the file is kept encrypted", is_so).await;
}

pub(super) async fn failed(bench: &mut Bench, wanted: FailureReason) {
    let is_it = |state: &OutboxState| matches!(state, OutboxState::Failed { reason, .. } if *reason == wanted);
    bench.outbox(is_it).await;
}

fn sorted(all: impl Iterator<Item = String>) -> Vec<String> {
    let mut all: Vec<_> = all.collect();
    all.sort();
    all
}

/// To whom each went. Each was encrypted, and for nobody else.
pub(super) fn went(bench: &Bench) -> Vec<String> {
    let sent = bench.graph.sent();
    sorted(sent.iter().map(|mail| {
        let raw = mail.raw.as_ref().expect("it was made here");
        let (readers, content) = locks::inside(raw).expect("it is encrypted");
        assert!(content.contains(WORDS));
        let to = [&mail.to[..], &mail.cc, &mail.bcc].concat().join(" ");
        assert!(readers.starts_with(&format!("{to} ")), "{readers}: {to}");
        assert_eq!(readers.split(' ').count(), to.split(' ').count() + 1);
        to
    }))
}

pub(super) async fn blocked(bench: &mut Bench, compose: ComposeId) -> DraftState {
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
    assert_eq!(blocker, SendBlocker::Protection);
    let mut heard = bench.heard.iter().rev();
    let last = heard.find_map(|event| match event {
        WritingEvent::State(state) if state.compose == compose => Some((**state).clone()),
        _ => None,
    });
    last.unwrap()
}

// ----- Drafts -----

#[tokio::test]
async fn a_draft_that_is_to_be_encrypted_is_readable_nowhere() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    let (compose, draft) = secret(&mut bench).await;
    bench.attach(compose, "plan.txt", FILE);
    has_file(&bench, draft).await;
    nothing_on_disk(&bench);
    is_settled(&bench, draft).await;
    // The text may be there before the file is.
    let has_both = async || {
        let there = inside(&closed_there(&bench, WORDS).await).unwrap().1;
        there.files.len() == 1
    };
    bench.until("the file is in it", has_both).await;
    nothing_there(&bench);

    // After a crash it is there again, whole.
    bench.kill().await;
    nothing_on_disk(&bench);
    bench.start();
    let (compose, content) = bench.open(Start::Draft(draft)).await;
    assert!(content.body.contains(WORDS), "{}", content.body);
    let state = kept_here(&mut bench, compose).await;
    assert_eq!(state.files.len(), 1);
    assert_eq!(state.files[0].size, FILE.len() as u64);
    // A new subject leaves its text and its file as they are.
    bench.subject(compose, "Dinner");
    let is_so = async || {
        let row = bench.store.draft(draft).await.unwrap().unwrap();
        row.fields.contains("Dinner")
    };
    bench.until("the subject is kept", is_so).await;
    keeps(&bench, draft, WORDS).await;
    has_file(&bench, draft).await;
    nothing_on_disk(&bench);
    is_settled(&bench, draft).await;
    let (_, there) = inside(&closed_there(&bench, WORDS).await).unwrap();
    assert_eq!((there.subject.as_str(), there.files.len()), ("Dinner", 1));
    nothing_there(&bench);
}

#[tokio::test]
async fn what_was_saved_readable_is_deleted_for_good_once_it_is_to_be_encrypted() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    let compose = bench.written(WORDS).await;
    bench.attach(compose, "plan.txt", FILE);
    let has_all = async || {
        let drafts = bench.graph.drafts();
        matches!(drafts.as_slice(), [one] if one.files.len() == 1 && one.html.contains(WORDS))
    };
    bench.until("the server has it", has_all).await;
    protect(&bench, compose, MailProtection::Encrypted);
    let draft = kept_here(&mut bench, compose).await.draft.unwrap();
    keeps(&bench, draft, WORDS).await;
    has_file(&bench, draft).await;
    closed_there(&bench, WORDS).await;
    let is_readable = |mail: &Mail| mail.raw.is_none();
    let mails = bench.graph.mails();
    let readable: Vec<_> = mails.iter().filter(|mail| is_readable(mail)).collect();
    assert!(readable.len() == 1 && readable[0].is_gone);
    assert_eq!(bench.graph.count("/move"), 0, "it is not in Deleted Items");
    // Whatever is written now goes there encrypted.
    bench.write(compose, "and the guards leave at one");
    keeps(&bench, draft, "the guards leave").await;
    closed_there(&bench, "the guards leave").await;
    let mails = bench.graph.mails();
    assert_eq!(mails.iter().filter(|mail| is_readable(mail)).count(), 1);
    nothing_on_disk(&bench);
}

#[tokio::test]
async fn an_earlier_version_at_the_server_is_told_of() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    let compose = bench.written(WORDS).await;
    bench.saved(compose).await;
    bench
        .graph
        .fail("permanentDelete", Fault::Refused(503, "Busy"));
    protect(&bench, compose, MailProtection::Encrypted);
    let is_told = |state: &DraftState| state.protection.bar == ProtectionBar::ReadableStillThere;
    bench.state(compose, is_told).await;
    let is_over = |state: &DraftState| matches!(&state.protection.bar, ProtectionBar::Everybody { readers, .. } if readers.len() == 1);
    bench.state(compose, is_over).await;
    closed_there(&bench, WORDS).await;
}

#[tokio::test]
async fn what_cannot_be_encrypted_is_not_written_down_and_not_lost() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    let (compose, draft) = secret(&mut bench).await;
    bench
        .locks
        .change(|state| state.close_fails = Some(|| NotProtected::NotHere));
    bench.write(compose, "the newest words of all");
    let is_told = |state: &DraftState| matches!(state.save, SaveState::Error(_));
    let state = bench.state(compose, is_told).await;
    assert!(state.protection.bar == ProtectionBar::NotHere);
    // What was kept before still is, and nothing goes.
    keeps(&bench, draft, WORDS).await;
    blocked(&mut bench, compose).await;
    assert_eq!(on_disk(&bench, b"the newest words"), [""; 0]);
    bench.locks.change(|state| state.close_fails = None);
    bench.send(WritingCommand::TryProtectionAgain { compose });
    keeps(&bench, draft, "the newest words").await;
    assert_eq!(on_disk(&bench, b"the newest words"), [""; 0]);
    closed_there(&bench, "the newest words").await;
    for mail in bench.graph.mails() {
        has_nothing(&mail, "the newest words");
    }
}

#[tokio::test]
async fn closing_a_window_that_cannot_be_kept_asks_and_writes_nothing_readable() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    let (compose, _) = secret(&mut bench).await;
    bench
        .locks
        .change(|state| state.close_fails = Some(|| NotProtected::Passing));
    bench.write(compose, "the newest words of all");
    bench.send(WritingCommand::Close {
        compose,
        lose: false,
    });
    bench
        .find(|event| matches!(event, WritingEvent::CannotKeep { .. }).then_some(()))
        .await;
    tokio::time::sleep(MOMENT).await;
    assert_eq!(on_disk(&bench, b"the newest words"), [""; 0]);
    for mail in bench.graph.mails() {
        has_nothing(&mail, "the newest words");
    }
    nothing_there(&bench);
}

#[tokio::test]
async fn what_is_typed_while_it_is_encrypted_is_kept_too() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    let (compose, draft) = secret(&mut bench).await;
    let gate = Arc::<Gate>::default();
    bench.locks.state().closing_waits = Some(gate.clone());
    bench.write(compose, "the second words of all");
    gate.reached().await;
    bench.write(compose, "the third words of all");
    bench.attach(compose, "plan.txt", FILE);
    tokio::time::sleep(MOMENT).await;
    assert_eq!(on_disk(&bench, b"words of all"), [""; 0]);
    gate.open();
    keeps(&bench, draft, "the third words").await;
    has_file(&bench, draft).await;
    nothing_on_disk(&bench);
}

#[tokio::test]
async fn switched_off_it_is_a_draft_as_any_other() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    let (compose, draft) = secret(&mut bench).await;
    bench.attach(compose, "plan.txt", FILE);
    has_file(&bench, draft).await;
    protect(&bench, compose, MailProtection::None);
    let has_all = async || {
        let drafts = bench.graph.drafts();
        matches!(drafts.as_slice(), [one]
            if one.html.contains(WORDS) && one.files.len() == 1 && one.files[0].bytes == FILE)
    };
    bench.until("the server has it", has_all).await;
}

// ----- Sending -----

#[tokio::test]
async fn an_encrypted_mail_goes_once_and_nobody_else_can_read_it() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    let (compose, draft) = secret(&mut bench).await;
    bench.attach(compose, "plan.txt", FILE);
    has_file(&bench, draft).await;
    assert_eq!(bench.sends(compose).await, draft);
    bench.outbox_is_empty().await;
    assert_eq!(went(&bench), [SAM]);
    let (_, inside) = locks::inside(bench.graph.sent()[0].raw.as_ref().unwrap()).unwrap();
    assert!(inside.contains("plan.txt"));
    nothing_there(&bench);
    nothing_on_disk(&bench);
    let is_gone = async || bench.graph.drafts().is_empty();
    bench.until("its draft is gone", is_gone).await;
    let is_forgotten = async || !bench.locks.state().is_needed;
    bench
        .until("the passphrase is forgotten", is_forgotten)
        .await;
}

#[tokio::test]
async fn nobody_sees_who_is_in_bcc() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM, PAUL, RAY]);
    let (compose, _) = secret(&mut bench).await;
    bcc(&bench, compose, PAUL);
    bcc(&bench, compose, RAY);
    let is_told = |state: &DraftState| {
        matches!(&state.protection.bar, ProtectionBar::Everybody { readers, separate, .. }
            if (readers.len(), separate.len()) == (1, 2))
    };
    bench.state(compose, is_told).await;
    bench.sends(compose).await;
    bench.outbox_is_empty().await;
    assert_eq!(went(&bench), [PAUL, RAY, SAM]);
    let mut ids = std::collections::BTreeSet::new();
    for mail in bench.graph.sent() {
        let raw = mail.raw.as_ref().unwrap();
        let (_, inside) = locks::inside(raw).unwrap();
        for hidden in [PAUL, RAY] {
            assert!(!inside.contains(hidden) || mail.bcc == [hidden], "{hidden}");
        }
        ids.insert(mail.internet_id.clone());
    }
    assert_eq!(ids.len(), 3, "each is a message of its own");
}

/// Waits until it went. Where nobody knows, the user says that it goes again.
async fn is_through(bench: &mut Bench, draft: DraftId, when: &str) {
    let mut is_asked = false;
    loop {
        let state = bench
            .find(|event| match event {
                WritingEvent::Outbox(all) => Some(all.first().map(|one| one.state.clone())),
                _ => None,
            })
            .await;
        match state {
            None => return,
            Some(OutboxState::Unsure) if !is_asked => {
                is_asked = true;
                bench.send(WritingCommand::SendAgain { draft });
            }
            Some(OutboxState::Failed { reason, .. }) => panic!("{when}: {reason:?}"),
            Some(_) => {}
        }
    }
}

/// Whatever is lost on the way at whichever request, everybody gets it once, and nobody a readable one.
#[tokio::test]
async fn at_every_cut_everybody_gets_it_once() {
    tokio::join!(
        cut_everywhere(Fault::NotDone),
        cut_everywhere(Fault::Lost),
        cut_everywhere(Fault::Refused(503, "Busy")),
        cut_everywhere(Fault::Refused(429, "TooManyRequests")),
    );
}

/// Paul is in Bcc of the draft that is at the server, and nothing more is to be done for it.
async fn has_paul(bench: &Bench, draft: DraftId) {
    let has_him = async || {
        let row = bench.store.draft(draft).await.unwrap().unwrap();
        row.fields.contains(PAUL)
    };
    bench.until("he is written down", has_him).await;
    is_settled(bench, draft).await;
}

async fn cut_everywhere(fault: Fault) {
    // It is looked at the draft first, and that is thrown away last.
    for at in 0..14 {
        let mut bench = Bench::new().await;
        bench.locks.with(&[SAM, PAUL]);
        let (compose, draft) = secret(&mut bench).await;
        bcc(&bench, compose, PAUL);
        has_paul(&bench, draft).await;
        let first = bench.graph.asked().len();
        bench.graph.fail_at(Some(first + at), fault);
        let draft = bench.sends(compose).await;
        let when = format!("{fault:?} at {at}");
        is_through(&mut bench, draft, &when).await;
        assert_eq!(went(&bench), [PAUL, SAM], "{when}");
        nothing_there(&bench);
    }
}

/// my-mail ends in the middle of it, wherever that is.
#[tokio::test]
async fn at_every_end_of_the_program_everybody_gets_it_once() {
    // For each of the two: it is laid there, and sent.
    for what in ["POST /messages", "/send"] {
        for is_done in [true, false] {
            let mut bench = Bench::new().await;
            bench.locks.with(&[SAM, PAUL]);
            let (compose, draft) = secret(&mut bench).await;
            bcc(&bench, compose, PAUL);
            has_paul(&bench, draft).await;
            let fault = if is_done {
                Fault::DoneAndSilent
            } else {
                Fault::Silent
            };
            bench.graph.fail(what, fault);
            let draft = bench.sends(compose).await;
            bench.graph.struck(what).await;
            bench.kill().await;
            nothing_on_disk(&bench);
            nothing_there(&bench);
            bench.start();
            let when = format!("{what}, {fault:?}");
            is_through(&mut bench, draft, &when).await;
            assert_eq!(went(&bench), [PAUL, SAM], "{when}");
        }
    }
}

#[tokio::test]
async fn somebody_without_a_key_stops_it_until_the_user_decides() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    let (compose, _) = secret(&mut bench).await;
    bench.address(compose, PAUL);
    let state = blocked(&mut bench, compose).await;
    let ProtectionBar::Missing(who) = &state.protection.bar else {
        panic!("{:?}", state.protection.people);
    };
    assert_eq!(who[0].address().to_string(), PAUL);
    let people = [(SAM.to_owned(), true), (PAUL.to_owned(), false)];
    assert_eq!(state.protection.people, people);
    // A key came, and went again before it was sent.
    bench.locks.with(&[SAM, PAUL]);
    let is_fine =
        |state: &DraftState| matches!(state.protection.bar, ProtectionBar::Everybody { .. });
    bench.state(compose, is_fine).await;
    bench.locks.with(&[SAM]);
    blocked(&mut bench, compose).await;
    assert!(bench.graph.sent().is_empty());
    nothing_there(&bench);

    bench.send(WritingCommand::SendReadable { compose });
    bench.sends(compose).await;
    bench.outbox_is_empty().await;
    let sent = bench.graph.sent();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].html.contains(WORDS));
}

/// What was right when Send was pressed is looked at again when the mail is made.
#[tokio::test]
async fn a_key_that_is_gone_when_it_is_made_keeps_it_here() {
    type Case = (fn(&mut State), FailureReason);
    let cases: [Case; 6] = [
        (|state| state.people.clear(), FailureReason::RecipientKey),
        (
            |state| {
                state.people.insert(SAM.to_owned(), Some("another"));
            },
            FailureReason::RecipientKey,
        ),
        (
            |state| state.own = OwnState::None,
            FailureReason::KeyUnusable,
        ),
        (
            |state| state.own = OwnState::Broken,
            FailureReason::KeyUnusable,
        ),
        (
            |state| state.make_fails = Some(|| NotProtected::NotHere),
            FailureReason::NoEncryption,
        ),
        (
            |state| state.make_fails = Some(|| NotProtected::TooLarge),
            FailureReason::TooLarge,
        ),
    ];
    for (change, reason) in cases {
        let mut bench = Bench::new().await;
        bench.locks.with(&[SAM]);
        let (compose, draft) = secret(&mut bench).await;
        let gate = Arc::<Gate>::default();
        bench.locks.state().making_waits = Some(gate.clone());
        bench.sends(compose).await;
        gate.reached().await;
        change(&mut bench.locks.state());
        gate.open();
        failed(&mut bench, reason).await;
        // Neither time nor a restart sends it another way.
        bench.stop().await;
        bench.start();
        failed(&mut bench, reason).await;
        assert!(bench.graph.sent().is_empty(), "{reason:?}");
        nothing_there(&bench);
        nothing_on_disk(&bench);
        // The user mends it, and it goes as it was to go.
        bench.locks.state().make_fails = None;
        bench.locks.with(&[SAM]);
        bench.send(WritingCommand::SendAgain { draft });
        bench.outbox_is_empty().await;
        assert_eq!(went(&bench), [SAM], "{reason:?}");
    }
}

#[tokio::test]
async fn a_locked_keyring_holds_it_until_it_is_open() {
    let cases = [
        (
            NoPassphrase::Store(NoStore::Locked),
            FailureReason::KeyringLocked,
        ),
        (
            NoPassphrase::Store(NoStore::Missing),
            FailureReason::NoKeyring,
        ),
        (NoPassphrase::Ask, FailureReason::KeyLocked),
    ];
    for (why, reason) in cases {
        let mut bench = Bench::new().await;
        bench.locks.with(&[SAM]);
        let (compose, _) = secret(&mut bench).await;
        let gate = Arc::<Gate>::default();
        bench.locks.state().making_waits = Some(gate.clone());
        bench.sends(compose).await;
        gate.reached().await;
        bench.locks.waits(Some(why));
        gate.open();
        failed(&mut bench, reason).await;
        bench.kill().await;
        bench.start();
        failed(&mut bench, reason).await;
        assert!(bench.graph.sent().is_empty());
        nothing_there(&bench);
        // Nobody presses anything here.
        bench.locks.waits(None);
        bench.outbox_is_empty().await;
        assert_eq!(went(&bench), [SAM]);
    }
}

#[tokio::test]
async fn our_locked_key_is_opened_from_the_window() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    let (compose, _) = secret(&mut bench).await;
    bench.locks.waits(Some(NoPassphrase::Ask));
    let state = blocked(&mut bench, compose).await;
    let asks = ProtectionBar::OwnKey(OwnKeyTrouble::Ask(locks::key()));
    assert!(state.protection.bar == asks);
    for (words, is_right) in [("sesame", false), (PASSPHRASE, true)] {
        bench.send(WritingCommand::UnlockForWriting {
            compose,
            words: Some(TypedPassphrase::new(
                TypedPassword::new(words.to_owned()),
                false,
            )),
        });
        let is_done = bench
            .find(|event| match event {
                WritingEvent::Unlocked { is_done, .. } => Some(*is_done),
                _ => None,
            })
            .await;
        assert_eq!(is_done, is_right);
    }
    bench.sends(compose).await;
    bench.outbox_is_empty().await;
    assert_eq!(went(&bench), [SAM]);
}

#[tokio::test]
async fn a_new_key_is_used_only_when_the_user_says_so() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    let (compose, draft) = secret(&mut bench).await;
    let sam_has = |key| {
        move |state: &mut State| {
            state.people.insert(SAM.to_owned(), Some(key));
        }
    };
    bench.locks.change(sam_has("new"));
    let state = blocked(&mut bench, compose).await;
    let ProtectionBar::AskFirst(new) = &state.protection.bar else {
        panic!("nothing is asked about");
    };
    let keys = new.iter().map(|one| one.key.clone()).collect();
    bench.send(WritingCommand::UseNewKeys { compose, keys });
    let is_fine =
        |state: &DraftState| matches!(state.protection.bar, ProtectionBar::Everybody { .. });
    bench.state(compose, is_fine).await;
    // Still another one is not the one the user agreed to.
    let gate = Arc::<Gate>::default();
    bench.locks.state().making_waits = Some(gate.clone());
    bench.sends(compose).await;
    gate.reached().await;
    sam_has("newer")(&mut bench.locks.state());
    gate.open();
    failed(&mut bench, FailureReason::RecipientKey).await;
    bench.locks.change(sam_has("new"));
    bench.send(WritingCommand::SendAgain { draft });
    bench.outbox_is_empty().await;
    assert_eq!(went(&bench), [SAM]);
}

#[tokio::test]
async fn it_is_offered_once_and_switched_on_for_those_marked() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    let compose = bench.written("Hello").await;
    let is_offered = |state: &DraftState| matches!(&state.protection.bar, ProtectionBar::Offer(who) if who.len() == 1);
    bench.state(compose, is_offered).await;
    bench.send(WritingCommand::DontOffer { compose });
    let is_over = |state: &DraftState| state.protection.bar == ProtectionBar::Nothing;
    let state = bench.state(compose, is_over).await;
    assert_eq!(state.protection.wanted, MailProtection::None);
    assert!(state.protection.can);
    bench.send(WritingCommand::AlwaysEncrypt {
        compose,
        is_on: true,
    });
    let is_on = |state: &DraftState| state.protection.wanted == MailProtection::Encrypted;
    bench.state(compose, is_on).await;

    let other = bench.open_new().await;
    bench.address(other, SAM);
    bench.state(other, is_on).await;
    // The user switches it off, and nothing switches it on again.
    protect(&bench, other, MailProtection::None);
    bench.locks.news.send_modify(|news| *news += 1);
    bench.subject(other, "Hello");
    let state = bench.state(other, |state| state.subject == "Hello").await;
    assert_eq!(state.protection.wanted, MailProtection::None);
}

fn signs_all(bench: &Bench, is_on: bool) {
    let settings = &bench.settings;
    settings.send_modify(|settings| settings.sign_mail = is_on);
}

fn goes(wanted: MailProtection) -> impl Fn(&DraftState) -> bool {
    move |state| state.protection.wanted == wanted
}

/// "Sign every message": nobody chose it for this mail, and it goes signed.
#[tokio::test]
async fn whoever_signs_every_message_has_this_one_signed() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[]);
    signs_all(&bench, true);
    let compose = bench.written(WORDS).await;
    let state = bench.state(compose, goes(MailProtection::Signed)).await;
    assert!(state.protection.can && state.protection.signs);
    assert!(state.protection.bar == ProtectionBar::Nothing);
    bench.sends(compose).await;
    bench.outbox_is_empty().await;
    let sent = bench.graph.sent();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].html.contains("X-Signed: yes") && sent[0].html.contains(WORDS));
}

#[tokio::test]
async fn the_setting_counts_at_once_and_what_was_chosen_for_a_mail_stays() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[]);
    let compose = bench.written("Hello").await;
    bench
        .state(compose, |state| {
            state.protection.can && !state.protection.signs
        })
        .await;
    signs_all(&bench, true);
    bench.state(compose, goes(MailProtection::Signed)).await;
    signs_all(&bench, false);
    let state = bench.state(compose, goes(MailProtection::None)).await;
    assert!(!state.protection.signs);
    // "Neither", for this mail alone.
    signs_all(&bench, true);
    bench.state(compose, goes(MailProtection::Signed)).await;
    protect(&bench, compose, MailProtection::None);
    bench.state(compose, goes(MailProtection::None)).await;
    bench.locks.news.send_modify(|news| *news += 1);
    bench.subject(compose, "Another");
    let state = bench
        .state(compose, |state| state.subject == "Another")
        .await;
    assert_eq!(state.protection.wanted, MailProtection::None);
    assert!(state.protection.signs);
    let other = bench.open_new().await;
    bench.state(other, goes(MailProtection::Signed)).await;
}

/// An account without a key can't, and nothing about it is shown.
#[tokio::test]
async fn without_a_key_no_message_is_signed() {
    let mut bench = Bench::new().await;
    signs_all(&bench, true);
    let compose = bench.written(WORDS).await;
    let state = bench.saved(compose).await;
    assert_eq!(state.protection, WritingProtection::default());
    bench.sends(compose).await;
    bench.outbox_is_empty().await;
    assert!(!bench.graph.sent()[0].html.contains("X-Signed"));
}

/// Encrypting is offered beside it, and going back from that is not going unsigned.
#[tokio::test]
async fn a_signed_message_is_offered_to_be_encrypted_and_stays_signed_without() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    signs_all(&bench, true);
    let compose = bench.written(WORDS).await;
    let is_offered = |state: &DraftState| {
        state.protection.wanted == MailProtection::Signed
            && matches!(state.protection.bar, ProtectionBar::Offer(_))
    };
    bench.state(compose, is_offered).await;
    protect(&bench, compose, MailProtection::Encrypted);
    let state = bench.state(compose, goes(MailProtection::Encrypted)).await;
    assert_eq!(state.protection.without(), MailProtection::Signed);
    bench.locks.with(&[]);
    blocked(&mut bench, compose).await;
    bench.send(WritingCommand::SendReadable { compose });
    let state = bench.state(compose, goes(MailProtection::Signed)).await;
    assert_eq!(state.protection.without(), MailProtection::None);
    bench.sends(compose).await;
    bench.outbox_is_empty().await;
    assert!(bench.graph.sent()[0].html.contains("X-Signed: yes"));
}

/// It was promised that every message is signed: one that can't be stops, until the user says that it goes without.
#[tokio::test]
async fn what_cannot_be_signed_stops_and_says_why() {
    const NOT_HERE: locks::Fails = || NotProtected::NotHere;
    const PASSING: locks::Fails = || NotProtected::Passing;
    type Case = (fn(&mut State), fn(&ProtectionBar) -> bool);
    let cases: [Case; 3] = [
        (
            |state| state.standing_fails = Some((NOT_HERE, false)),
            |bar| *bar == ProtectionBar::NotHere,
        ),
        (
            |state| state.standing_fails = Some((PASSING, false)),
            |bar| *bar == ProtectionBar::KeysSilent,
        ),
        (
            |state| state.own = OwnState::Broken,
            |bar| *bar == ProtectionBar::OwnKey(OwnKeyTrouble::Broken),
        ),
    ];
    for (goes_wrong, is_said) in cases {
        let mut bench = Bench::new().await;
        bench.locks.with(&[]);
        bench.locks.change(goes_wrong);
        signs_all(&bench, true);
        let compose = bench.written(WORDS).await;
        bench
            .state(compose, |state| is_said(&state.protection.bar))
            .await;
        blocked(&mut bench, compose).await;
        assert!(bench.graph.sent().is_empty());
        bench.send(WritingCommand::SendReadable { compose });
        bench.sends(compose).await;
        bench.outbox_is_empty().await;
        assert!(!bench.graph.sent()[0].html.contains("X-Signed"));
    }
}

#[tokio::test]
async fn encrypting_is_offered_only_while_the_user_wants_that() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    let compose = bench.written("Hello").await;
    let is_offered = |state: &DraftState| matches!(state.protection.bar, ProtectionBar::Offer(_));
    bench.state(compose, is_offered).await;
    let settings = &bench.settings;
    settings.send_modify(|settings| settings.offer_encryption = false);
    let state = bench.state(compose, |state| !is_offered(state)).await;
    // It is there all the same, for whoever looks for it.
    assert!(state.protection.can);
    let settings = &bench.settings;
    settings.send_modify(|settings| settings.offer_encryption = true);
    bench.state(compose, is_offered).await;
}

#[tokio::test]
async fn without_a_key_there_is_nothing_to_see() {
    let mut bench = Bench::new().await;
    let compose = bench.written("Hello").await;
    let state = bench.saved(compose).await;
    assert_eq!(state.protection, WritingProtection::default());
}

#[tokio::test]
async fn a_signed_mail_is_made_here_and_everybody_can_read_it() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[]);
    let compose = bench.written(WORDS).await;
    bench.saved(compose).await;
    protect(&bench, compose, MailProtection::Signed);
    bcc(&bench, compose, RAY);
    bench.sends(compose).await;
    bench.outbox_is_empty().await;
    let sent = bench.graph.sent();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].html.contains("X-Signed: yes") && sent[0].html.contains(WORDS));
    assert_eq!(
        (sent[0].to.join(" "), sent[0].bcc.join(" ")),
        (SAM.to_owned(), RAY.to_owned())
    );
    let is_gone = async || bench.graph.drafts().is_empty();
    bench
        .until("the draft that was there is gone", is_gone)
        .await;
}

/// Taken back from the outbox it is a draft again, and still to be encrypted.
#[tokio::test]
async fn undone_it_is_still_to_be_encrypted() {
    let mut bench = Bench::new().await;
    bench
        .settings
        .send_modify(|settings| settings.undo_send = UndoWindow::Seconds30);
    bench.locks.with(&[SAM]);
    let (compose, draft) = secret(&mut bench).await;
    bench.sends(compose).await;
    let compose = bench.next_compose();
    bench.send(WritingCommand::TakeBack { draft, compose });
    let content = bench.content(compose).await;
    assert!(content.body.contains(WORDS));
    let state = kept_here(&mut bench, compose).await;
    assert_eq!(state.draft, Some(draft));
    assert!(bench.graph.sent().is_empty());
    closed_there(&bench, WORDS).await;
    nothing_there(&bench);
    nothing_on_disk(&bench);
}

// ----- The other providers -----

#[tokio::test]
async fn at_a_mail_server_everybody_in_bcc_gets_a_letter_of_his_own() {
    let (office, mut bench) = Office::<false>::with(EVERYTHING, Keeps::Nothing).await;
    bench.locks.with(&[SAM, PAUL, RAY]);
    let (compose, _) = secret(&mut bench).await;
    bcc(&bench, compose, PAUL);
    bcc(&bench, compose, RAY);
    bench.sends(compose).await;
    bench.outbox_is_empty().await;
    let taken = office.post(1).taken();
    let to: Vec<_> = taken.iter().map(|one| one.to.join(" ")).collect();
    assert_eq!(to, [SAM, PAUL, RAY]);
    for one in &taken {
        let (readers, inside) = locks::inside(&one.message).unwrap();
        assert!(readers.starts_with(&one.to[0]));
        assert!(inside.contains(WORDS));
        for hidden in [PAUL, RAY] {
            assert!(!inside.contains(hidden), "{hidden}");
            assert!(!readers.contains(hidden) || one.to == [hidden], "{hidden}");
        }
    }
}

fn addresses(people: &[Recipient]) -> Vec<&str> {
    people.iter().map(|one| one.address().as_str()).collect()
}

/// The outbox says that Paul, who is in Bcc, didn't get it, and that Sam did.
async fn only_sam_has_it(bench: &mut Bench) {
    let is_it = |state: &OutboxState| {
        matches!(state, OutboxState::PartlySent { reason: FailureReason::Refused, got, missed, is_bcc: true }
            if addresses(got) == [SAM] && addresses(missed) == [PAUL])
    };
    let message = bench.outbox(is_it).await;
    assert!(message.needs_you() && message.is_unsent());
}

/// One of the parts is refused for good: who has it does not get it twice.
#[tokio::test]
async fn a_part_that_is_refused_is_sent_again_alone() {
    let (office, mut bench) = Office::<false>::with(EVERYTHING, Keeps::Nothing).await;
    bench.locks.with(&[SAM, PAUL]);
    let (compose, _) = secret(&mut bench).await;
    bcc(&bench, compose, PAUL);
    let gate = office.hold(Spot::End, 0, true);
    let draft = bench.sends(compose).await;
    gate.reached().await;
    office.post(1).trouble(Step::End, Trouble::Never);
    gate.open();
    // It is said who is left out, not that nobody has it.
    let notice = bench
        .notice(|told| matches!(told, Notice::Failed { .. }))
        .await;
    let Notice::Failed { missed, .. } = notice else {
        panic!("it is said");
    };
    assert_eq!(addresses(&missed), [PAUL]);
    only_sam_has_it(&mut bench).await;
    let row = bench.store.draft(draft).await.unwrap().unwrap();
    let states: Vec<_> = row.parcels.iter().map(|one| one.state).collect();
    assert_eq!(states, [ParcelState::Sent, ParcelState::Refused]);
    // It cannot be taken back, as somebody has it.
    let other = bench.next_compose();
    bench.send(WritingCommand::TakeBack {
        draft,
        compose: other,
    });
    bench
        .notice(|notice| *notice == Notice::TooLate { draft })
        .await;
    bench.stop().await;
    bench.start();
    only_sam_has_it(&mut bench).await;
    bench.send(WritingCommand::SendAgain { draft });
    bench.outbox_is_empty().await;
    let taken = office.post(1).taken();
    let to: Vec<_> = taken.iter().map(|one| one.to.join(" ")).collect();
    assert_eq!(to, [SAM, PAUL]);
}

#[tokio::test]
async fn at_gmail_it_goes_as_it_was_made() {
    let (google, mut bench) = Google::open().await;
    bench.locks.with(&[SAM, PAUL]);
    let (compose, _) = secret(&mut bench).await;
    bcc(&bench, compose, PAUL);
    bench.sends(compose).await;
    bench.outbox_is_empty().await;
    let went = google.went().into_iter();
    let to = sorted(went.map(|(_, mail)| [mail.to, mail.cc, mail.bcc].concat().join(" ")));
    assert_eq!(to, [PAUL, SAM]);
}

// ----- Answers -----

fn plan() -> AttachmentRecord {
    AttachmentRecord {
        server_id: "my-mail:inside::2".parse().unwrap(),
        name: "plan.txt".to_owned(),
        file_name: SafeFileName::new("plan.txt"),
        media_type: "text/plain".to_owned(),
        size: FILE.len() as u64,
        is_inline: false,
        content_id: None,
        kind: AttachmentKind::File,
    }
}

fn kept(content: &str) -> KeptBody {
    KeptBody {
        kind: BodyKind::Text,
        content: content.to_owned(),
        reply_to: Vec::new(),
        bcc: Vec::new(),
        web_link: None,
        attachments: Vec::new(),
        meeting: None,
    }
}

pub(super) fn opened(is_never_quoted: bool, is_open: bool) -> Opened {
    let view = ProtectionView {
        encryption: Some(EncryptionMark::Whole),
        is_closed: !is_open,
        ..ProtectionView::default()
    };
    let body = KeptBody {
        attachments: vec![plan()],
        ..kept(WORDS)
    };
    let rules = Rules {
        is_offline: true,
        is_plain: false,
        has_full_links: false,
        is_silent: true,
        is_never_quoted,
        is_quoted_encrypted: true,
    };
    let content = std::str::from_utf8(FILE).unwrap();
    Opened::made_up(
        view,
        is_open.then_some(body),
        rules,
        Some((&plan(), content)),
    )
}

const OUTSIDE: &str = "words that somebody put around it";

/// An encrypted message, with what my-mail kept of it.
pub(super) async fn encrypted(bench: &Bench) -> MessageId {
    encrypted_in(bench, kept(OUTSIDE)).await
}

/// The same, with this around it.
async fn encrypted_in(bench: &Bench, outer: KeptBody) -> MessageId {
    let secret = |message: &mut my_mail_model::RemoteMessage| {
        message.protection = Some(MessageProtection::Encrypted);
    };
    let message = bench.received("secret", OUTSIDE, &[], secret).await;
    let known = bench.store.message_to_read(message).await.unwrap().unwrap();
    let (body, source) = (Arc::new(outer), Arc::new(b"as it came".to_vec()));
    let store = &bench.store;
    store
        .keep_protected_body(message, known.revision, body, source)
        .await
        .unwrap();
    message
}

pub(super) async fn answers(
    bench: &mut Bench,
    kind: AnswerKind,
    inside: impl Fn() -> Opened + Send + Sync + 'static,
) -> (ComposeId, Content) {
    let message = encrypted(bench).await;
    bench.locks.state().inside = Some(Arc::new(inside));
    bench.open(Start::Answer { message, kind }).await
}

#[tokio::test]
async fn an_answer_to_an_encrypted_message_is_encrypted_by_itself() {
    let mut bench = Bench::new().await;
    let (compose, content) = {
        bench.locks.with(&[SAM]);
        answers(&mut bench, AnswerKind::Reply, || opened(false, true)).await
    };
    let quote = &content.quote;
    assert!(quote.contains(WORDS) && !quote.contains(OUTSIDE), "{quote}");
    let is_on = |state: &DraftState| state.protection.wanted == MailProtection::Encrypted;
    let state = bench.state(compose, is_on).await;
    assert_eq!(state.protection.quote, QuoteNotice::IsItFrom);
    // Whoever wrote it is somebody with a key now.
    let sender = state.to.recipients().next().unwrap().address().to_string();
    bench.locks.with(&[&sender]);
    bench.write(compose, "Yes");
    let draft = kept_here(&mut bench, compose).await.draft.unwrap();
    keeps(&bench, draft, "Yes").await;
    nothing_on_disk(&bench);
    bench.send(WritingCommand::KeepQuote { compose });
    let is_fine = |state: &DraftState| state.protection.quote == QuoteNotice::Nothing;
    bench.state(compose, is_fine).await;

    // Switched off it stops, until the quote is out or it is on again.
    protect(&bench, compose, MailProtection::None);
    let state = blocked(&mut bench, compose).await;
    assert!(state.protection.bar == ProtectionBar::AnswerGoesReadable);
    nothing_there(&bench);
}

#[tokio::test]
async fn a_forward_takes_the_files_of_the_encrypted_message_along() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    let (compose, _) = answers(&mut bench, AnswerKind::Forward, || opened(false, true)).await;
    bench.address(compose, SAM);
    let state = kept_here(&mut bench, compose).await;
    assert_eq!(state.files.len(), 1);
    let draft = state.draft.unwrap();
    has_file(&bench, draft).await;
    nothing_on_disk(&bench);
    protect(&bench, compose, MailProtection::None);
    blocked(&mut bench, compose).await;
    // Without the quote and its files it is a mail as any other.
    bench.send(WritingCommand::RemoveQuote { compose });
    let is_fine = |state: &DraftState| {
        state.files.is_empty() && state.protection.bar == ProtectionBar::Nothing
    };
    bench.state(compose, is_fine).await;
    bench.sends(compose).await;
    bench.outbox_is_empty().await;
    nothing_there(&bench);
}

#[tokio::test]
async fn what_must_not_be_quoted_is_left_out() {
    #[allow(clippy::type_complexity, reason = "a table of cases")]
    let cases: [(fn() -> Opened, bool, QuoteNotice); 4] = [
        (|| opened(true, true), true, QuoteNotice::LeftOutUncertain),
        (|| opened(false, false), true, QuoteNotice::LeftOutClosed),
        (|| opened(false, true), false, QuoteNotice::LeftOutNoKey),
        // Nothing of it was read, so no rule says that it is secret. What stands around it isn't quoted either.
        (
            || too_large(Some(MessageProtection::Encrypted)),
            true,
            QuoteNotice::LeftOutClosed,
        ),
    ];
    for (inside, has_key, notice) in cases {
        let mut bench = Bench::new().await;
        if has_key {
            bench.locks.with(&[SAM]);
        }
        let (compose, content) = answers(&mut bench, AnswerKind::Reply, inside).await;
        assert_eq!(content.quote, "", "{notice:?}");
        let is_told = |state: &DraftState| state.protection.quote == notice;
        let state = bench.state(compose, is_told).await;
        let is_on = state.protection.wanted == MailProtection::Encrypted;
        assert_eq!(is_on, has_key);
    }
}

/// What stood around the encrypted part is quoted, and the answer isn't encrypted by itself: everybody could read that.
#[tokio::test]
async fn of_a_message_that_is_encrypted_in_part_only_the_rest_is_quoted() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    let inside = || {
        let view = ProtectionView {
            encryption: Some(EncryptionMark::Partly),
            ..ProtectionView::default()
        };
        let rules = Rules {
            is_offline: true,
            is_plain: false,
            has_full_links: false,
            is_silent: true,
            is_never_quoted: false,
            is_quoted_encrypted: false,
        };
        Opened::made_up(view, Some(kept("what stands around it")), rules, None)
    };
    let (compose, content) = answers(&mut bench, AnswerKind::Reply, inside).await;
    assert!(content.quote.contains("what stands around it"));
    let is_told = |state: &DraftState| state.protection.quote == QuoteNotice::LeftOutUncertain;
    let state = bench.state(compose, is_told).await;
    assert_eq!(state.protection.wanted, MailProtection::None);
}

/// A message that is signed alone, as anybody could read it.
fn signed_alone() -> Opened {
    let rules = Rules {
        is_offline: false,
        is_plain: false,
        has_full_links: false,
        is_silent: false,
        is_never_quoted: false,
        is_quoted_encrypted: false,
    };
    let inside = KeptBody {
        attachments: vec![plan()],
        reply_to: vec![person("Paul", PAUL)],
        ..kept("signed words")
    };
    let content = std::str::from_utf8(FILE).unwrap();
    let view = ProtectionView::default();
    Opened::made_up(view, Some(inside), rules, Some((&plan(), content)))
}

/// Its files were in what was signed, so no server gives them.
#[tokio::test]
async fn a_forward_takes_the_files_of_a_signed_message_along() {
    let mut bench = Bench::new().await;
    let (compose, content) = answers(&mut bench, AnswerKind::Forward, signed_alone).await;
    assert!(content.quote.contains("signed words"));
    bench.address(compose, SAM);
    bench.sends(compose).await;
    bench.outbox_is_empty().await;
    let mails = bench.graph.sent();
    assert_eq!(mails.len(), 1);
    let files: Vec<_> = mails[0].files.iter().map(|file| &file.bytes[..]).collect();
    assert_eq!(files, [FILE]);
}

/// The message says nothing in its protected headers of who has to do with it. What its text brings along names nobody.
#[tokio::test]
async fn an_answer_goes_to_whom_the_message_names_outside() {
    let mut bench = Bench::new().await;
    let (compose, _) = answers(&mut bench, AnswerKind::Reply, signed_alone).await;
    let is_there = |state: &DraftState| state.to.recipients().next().is_some();
    let state = bench.state(compose, is_there).await;
    let to = state.to.recipients().map(|one| one.address().to_string());
    assert!(!to.collect::<Vec<_>>().contains(&PAUL.to_owned()));
    assert_eq!(state.protection.wanted, MailProtection::None);
}

/// Everybody an answer to all goes to, To and Cc, when a server wrote Ray into `Reply-To` and Tom and Ana into the rest.
async fn answered(inside: impl Fn() -> Opened + Send + Sync + 'static) -> [Vec<String>; 2] {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    let outer = KeptBody {
        reply_to: vec![person("Ray", RAY)],
        ..kept(OUTSIDE)
    };
    let message = encrypted_in(&bench, outer).await;
    bench.locks.state().inside = Some(Arc::new(inside));
    everybody(&mut bench, message).await
}

/// Whom an answer to all goes to, To and Cc.
pub(super) async fn everybody(bench: &mut Bench, message: MessageId) -> [Vec<String>; 2] {
    let kind = AnswerKind::ReplyAll;
    let (compose, _) = bench.open(Start::Answer { message, kind }).await;
    let is_there = |state: &DraftState| state.to.recipients().next().is_some();
    let state = bench.state(compose, is_there).await;
    [&state.to, &state.cc].map(|list| {
        let all = list.recipients().map(|one| one.address().to_string());
        all.collect()
    })
}

const PRIYA: &str = "priya@example.com";

/// Whoever carries the mail can write anybody outside, and an answer to an encrypted mail would take its text there.
#[tokio::test]
async fn an_answer_goes_to_nobody_a_server_wrote_in() {
    let people = || People {
        reply_to: Vec::new(),
        to: vec![person("Me", "me1@example.com"), person("Sam", SAM)],
        cc: vec![person("Paul", PAUL)],
    };
    let with = |mut opened: Opened, people: People| {
        opened.people = Some(people);
        opened
    };
    let expected = [
        vec![PRIYA.to_owned(), SAM.to_owned()],
        vec![PAUL.to_owned()],
    ];
    // Signed alone, encrypted, and one of which nothing is quoted.
    let signed = answered(move || with(signed_alone(), people())).await;
    assert_eq!(signed, expected);
    let secret = answered(move || with(opened(false, true), people())).await;
    assert_eq!(secret, expected);
    let uncertain = answered(move || with(opened(true, true), people())).await;
    assert_eq!(uncertain, expected);

    // Where the sender says inside that answers go elsewhere, they do.
    let elsewhere = move || {
        let reply_to = vec![person("Sam", SAM)];
        with(
            opened(false, true),
            People {
                reply_to,
                ..people()
            },
        )
    };
    let [to, cc] = answered(elsewhere).await;
    assert!(to.contains(&SAM.to_owned()) && !to.contains(&RAY.to_owned()));
    assert_eq!(cc, [PAUL]);

    // It names another sender inside: only the one outside, whom servers checked, gets it.
    let other = answered(move || with(opened(true, true), People::default())).await;
    assert_eq!(other, [vec![PRIYA.to_owned()], Vec::new()]);

    // Nothing inside says who: then there is only what stands outside.
    let [to, _] = answered(|| opened(false, true)).await;
    assert!(to.contains(&RAY.to_owned()));
}

/// It was never opened, or the message as it came isn't here any more. It is fetched, as only its own headers say whom an answer goes to; and
/// where that fails it goes to its sender alone, whoever stands outside.
#[tokio::test]
async fn a_signed_message_that_is_not_here_is_fetched_before_it_is_answered() {
    for (has_text, is_given) in [(false, true), (true, true), (false, false), (true, false)] {
        let mut bench = Bench::new().await;
        let signed = |message: &mut my_mail_model::RemoteMessage| {
            message.protection = Some(MessageProtection::Signed);
        };
        let message = bench.received("signed", OUTSIDE, &[], signed).await;
        if has_text {
            let known = bench.store.message_to_read(message).await.unwrap();
            let body = Arc::new(KeptBody {
                reply_to: vec![person("Ray", RAY)],
                ..kept(OUTSIDE)
            });
            let keeping = bench
                .store
                .keep_body(message, known.unwrap().revision, body);
            keeping.await.unwrap();
        }
        if is_given {
            bench.graph.give_whole("signed", b"as it came");
        }
        bench.locks.state().inside = Some(Arc::new(|| {
            let mut opened = signed_alone();
            opened.people = Some(People {
                reply_to: Vec::new(),
                to: vec![person("Sam", SAM)],
                cc: vec![person("Paul", PAUL)],
            });
            opened
        }));
        let expected = if is_given {
            [
                vec![PRIYA.to_owned(), SAM.to_owned()],
                vec![PAUL.to_owned()],
            ]
        } else {
            [vec![PRIYA.to_owned()], Vec::new()]
        };
        let found = everybody(&mut bench, message).await;
        assert_eq!(found, expected, "{has_text} {is_given}");
    }
}

/// A message of Microsoft's with these files, of which its list says nothing. Outside it is to Tom and Ana too.
async fn untold(bench: &Bench, files: &[&str], has_text: bool) -> MessageId {
    let content: Vec<(&str, &[u8])> = files.iter().map(|name| (*name, FILE)).collect();
    let silent = |message: &mut my_mail_model::RemoteMessage| message.has_attachments = false;
    let message = bench.received("untold", OUTSIDE, &content, silent).await;
    if has_text {
        let record = |(at, name): (usize, &&str)| AttachmentRecord {
            server_id: format!("f{at}").parse().unwrap(),
            name: (*name).to_owned(),
            file_name: SafeFileName::new(name),
            media_type: match *name {
                "smime.p7s" => "application/pkcs7-signature".to_owned(),
                _ => "application/octet-stream".to_owned(),
            },
            ..plan()
        };
        let body = Arc::new(KeptBody {
            attachments: files.iter().enumerate().map(record).collect(),
            ..kept(OUTSIDE)
        });
        let known = bench.store.message_to_read(message).await.unwrap().unwrap();
        let keeping = bench.store.keep_body(message, known.revision, body);
        keeping.await.unwrap();
    }
    message
}

fn to_priya_alone() -> [Vec<String>; 2] {
    [vec![PRIYA.to_owned()], Vec::new()]
}

/// Whom it goes to when what stands outside counts.
fn to_all_outside() -> [Vec<String>; 2] {
    [
        vec![PRIYA.to_owned(), "tom@example.com".to_owned()],
        vec!["ana@example.com".to_owned()],
    ]
}

/// Microsoft's list says of no message that it is signed: its files do. Whether it was read before or not, it is answered by its own
/// headers, and where they can't be had by its sender's address alone.
#[tokio::test]
async fn a_signed_message_whose_list_does_not_say_so_is_answered_by_what_is_inside() {
    for (has_text, is_given) in [(false, true), (true, true), (false, false), (true, false)] {
        let mut bench = Bench::new().await;
        let message = untold(&bench, &["smime.p7s", "plan.pdf"], has_text).await;
        if is_given {
            bench.graph.give_whole("untold", b"as it came");
        }
        bench.locks.state().inside = Some(Arc::new(|| {
            let mut opened = signed_alone();
            opened.people = Some(People {
                reply_to: Vec::new(),
                to: vec![person("Sam", SAM)],
                cc: vec![person("Paul", PAUL)],
            });
            opened
        }));
        let expected = if is_given {
            [
                vec![PRIYA.to_owned(), SAM.to_owned()],
                vec![PAUL.to_owned()],
            ]
        } else {
            to_priya_alone()
        };
        let found = everybody(&mut bench, message).await;
        assert_eq!(found, expected, "{has_text} {is_given}");
        bench.stop().await;
    }
}

/// The same where nothing is there that could look into it.
#[tokio::test]
async fn a_signed_message_nobody_can_look_into_is_answered_to_its_sender_alone() {
    for has_text in [false, true] {
        let mut bench = Bench::new().await;
        bench.locks.state().is_missing = true;
        bench.kill().await;
        bench.start();
        let message = untold(&bench, &["smime.p7s", "plan.pdf"], has_text).await;
        bench.graph.give_whole("untold", b"as it came");
        let found = everybody(&mut bench, message).await;
        assert_eq!(found, to_priya_alone(), "{has_text}");
        bench.stop().await;
    }
}

/// A list of people that puts its own words under a signed message: nothing vouches for the whole, so it is answered as any mail. And
/// one with ordinary files isn't even fetched for it.
#[tokio::test]
async fn a_message_that_is_not_signed_as_a_whole_is_answered_as_any_mail() {
    for (file, looks) in [("smime.p7s", 1), ("smime.p7m", 1), ("plan.pdf", 0)] {
        for has_text in [false, true] {
            let mut bench = Bench::new().await;
            let message = untold(&bench, &[file, "notes.txt"], has_text).await;
            bench.graph.give_whole("untold", b"as it came");
            let kind = AnswerKind::ReplyAll;
            let (_, content) = bench.open(Start::Answer { message, kind }).await;
            assert!(content.quote.contains(OUTSIDE), "{file} {has_text}");
            assert_eq!(bench.graph.count("$value"), looks, "{file} {has_text}");
            let found = everybody(&mut bench, message).await;
            assert_eq!(found, to_all_outside(), "{file} {has_text}");
            bench.stop().await;
        }
    }
}

/// Of an encrypted one nothing is quoted that stands around it, and nobody gets the answer whom only the server names.
#[tokio::test]
async fn an_encrypted_message_whose_list_does_not_say_so_is_never_quoted_from_outside() {
    for (has_text, is_given) in [(false, true), (true, true), (false, false), (true, false)] {
        let mut bench = Bench::new().await;
        bench.locks.with(&[PRIYA, SAM]);
        let message = untold(&bench, &["smime.p7m", "plan.pdf"], has_text).await;
        if is_given {
            bench.graph.give_whole("untold", b"as it came");
        }
        bench.locks.state().inside = Some(Arc::new(|| {
            let mut opened = opened(false, true);
            opened.people = Some(People {
                to: vec![person("Sam", SAM)],
                ..People::default()
            });
            opened
        }));
        let kind = AnswerKind::Reply;
        let (compose, content) = bench.open(Start::Answer { message, kind }).await;
        if is_given {
            assert!(content.quote.contains(WORDS), "{has_text}");
        } else {
            assert_eq!(content.quote, "", "{has_text}");
            let is_told = |state: &DraftState| state.protection.quote == QuoteNotice::LeftOutClosed;
            bench.state(compose, is_told).await;
        }
        let expected = if is_given {
            [vec![PRIYA.to_owned(), SAM.to_owned()], Vec::new()]
        } else {
            to_priya_alone()
        };
        let found = everybody(&mut bench, message).await;
        assert_eq!(found, expected, "{has_text} {is_given}");
        bench.stop().await;
    }
}

/// Without its files nobody knows whether it is signed, so no answer opens that may go to the wrong one.
#[tokio::test]
async fn a_message_whose_files_cannot_be_listed_is_not_answered() {
    let mut bench = Bench::new().await;
    let message = untold(&bench, &["smime.p7s", "plan.pdf"], false).await;
    let refused = Fault::Refused(403, "ErrorAccessDenied");
    bench.graph.fail("/attachments", refused);
    let compose = bench.next_compose();
    let kind = AnswerKind::Reply;
    let start = Start::Answer { message, kind };
    bench.send(WritingCommand::Open { compose, start });
    let is_opened = bench
        .find(|event| match event {
            WritingEvent::Opened(_) => Some(true),
            WritingEvent::NotOpened { .. } => Some(false),
            _ => None,
        })
        .await;
    assert!(!is_opened);
}

/// A message that is signed alone, with another subject inside than outside.
fn about_bergen(signature: Option<SignatureMark>) -> Opened {
    let mut opened = signed_alone();
    opened.view.signature = signature;
    opened.subject = Some(SubjectInside {
        subject: my_mail_model::Subject::new("Plans for Bergen"),
        is_hidden: false,
    });
    opened
}

/// The signature covers the subject inside, and a server can have changed the one outside. It was no secret, so an answer says it.
#[tokio::test]
async fn an_answer_to_a_signed_message_has_the_subject_that_was_signed() {
    let mut bench = Bench::new().await;
    let (compose, _) = answers(&mut bench, AnswerKind::Reply, || {
        about_bergen(Some(SignatureMark::SignedBy {
            who: PRIYA.to_owned(),
            how: HowKnown::Compared,
            looked_up: LookedUp::Nowhere,
        }))
    })
    .await;
    let is_there = |state: &DraftState| state.to.recipients().next().is_some();
    let state = bench.state(compose, is_there).await;
    assert_eq!(state.subject, "Re: Plans for Bergen");
    assert_eq!(state.protection.wanted, MailProtection::None);
}

/// Nobody knows who signed it, so what it says inside is worth no more than what the pane shows.
#[tokio::test]
async fn an_answer_has_no_subject_of_a_signature_that_is_not_good() {
    let doubtful = Some(SignatureMark::NotCompared { is_first: true });
    for signature in [doubtful, Some(SignatureMark::NotTheirKey), None] {
        let mut bench = Bench::new().await;
        let inside = move || about_bergen(signature.clone());
        let (compose, _) = answers(&mut bench, AnswerKind::Reply, inside).await;
        let is_there = |state: &DraftState| state.to.recipients().next().is_some();
        let state = bench.state(compose, is_there).await;
        assert!(state.subject.starts_with("Re: "), "{}", state.subject);
        assert!(!state.subject.contains("Bergen"), "{}", state.subject);
    }
}
