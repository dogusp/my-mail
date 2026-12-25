//! Which of our keys opens an encrypted draft: when the account has two, when it changes, and when a key is to be removed.

use std::sync::Arc;

use my_mail_compose::FailureReason;
use my_mail_store::{DraftRow, DraftText, OwnKeyId, Protection};

use super::super::*;
use super::locks::{self, ANOTHER_PASSPHRASE, PASSPHRASE, another, key};
use super::protected::{
    FILE, SAM, WORDS, blocked, failed, has_file, keeps, kept_here, nothing_on_disk, protect,
    secret, went,
};
use super::support::{Bench, Gate};
use crate::accounts::TypedPassword;
use crate::keys::NoPassphrase;
use crate::protection::{NotProtected, OwnState};

const ME: &str = "me1@example.com";
const OTHER_ME: &str = "me2@example.com";

async fn row(bench: &Bench, draft: DraftId) -> DraftRow {
    bench.store.draft(draft).await.unwrap().unwrap()
}

/// Text and files of the draft are closed for this key: it is said, and it is so.
async fn all_for(bench: &Bench, draft: DraftId, key: OwnKeyId) {
    let is_so = async || {
        let Some((row, DraftText::Sealed(text))) = bench.store.draft_and_text(draft).await.unwrap()
        else {
            return false;
        };
        let (readers, _) = locks::unlocked(&text).unwrap();
        let mut files = row.files.iter().filter(|file| !file.dropped);
        row.sealed_for == Some(key)
            && readers.ends_with("another key") == (key == another())
            && files.all(|file| file.sealed_size.is_some() && file.sealed_for == Some(key))
    };
    bench.until("all of it is closed for the key", is_so).await;
}

/// The key is to be removed: these drafts would be lost with it.
async fn left(bench: &Bench, key: OwnKeyId) -> Vec<DraftId> {
    let left = bench.locks.leaves(key).await;
    left.unwrap().into_iter().collect()
}

fn typed(words: &str) -> TypedPassphrase {
    let words = TypedPassword::new(words.to_owned());
    TypedPassphrase::new(words, false)
}

/// An encrypted draft with a file.
async fn with_file(bench: &mut Bench) -> (ComposeId, DraftId) {
    bench.locks.with(&[SAM]);
    let (compose, draft) = secret(bench).await;
    bench.attach(compose, "plan.txt", FILE);
    has_file(bench, draft).await;
    all_for(bench, draft, key()).await;
    (compose, draft)
}

async fn close(bench: &mut Bench, compose: ComposeId) {
    bench.send(WritingCommand::Close {
        compose,
        lose: false,
    });
    bench.closed(compose).await;
}

/// The key of the account it began in is removed, and the draft is still there, whole.
#[tokio::test]
async fn a_draft_that_goes_to_another_account_is_closed_for_that_one() {
    let mut bench = Bench::new().await;
    bench.locks.has(OTHER_ME, &[another()]);
    // Known before it is chosen.
    let account = bench.second_account().await;
    let (compose, draft) = with_file(&mut bench).await;
    bench.send(WritingCommand::SetAccount { compose, account });
    all_for(&bench, draft, another()).await;
    assert_eq!(row(&bench, draft).await.account, account);
    assert_eq!(left(&bench, key()).await, []);
    bench.locks.is_removed(key());
    bench.locks.change(|state| {
        state.own = OwnState::Ready {
            key: another(),
            waits: None,
        };
    });
    bench.kill().await;
    bench.start();
    let (compose, content) = bench.open(Start::Draft(draft)).await;
    assert!(content.body.contains(WORDS), "{}", content.body);
    assert_eq!(kept_here(&mut bench, compose).await.files.len(), 1);
    nothing_on_disk(&bench);
    bench.sends(compose).await;
    bench.outbox_is_empty().await;
    assert_eq!(went(&bench), [SAM]);
}

/// What was begun for the account before is not what is kept: it would be closed for the key of that one.
#[tokio::test]
async fn what_was_being_closed_for_the_account_before_is_dropped() {
    let mut bench = Bench::new().await;
    bench.locks.has(OTHER_ME, &[another()]);
    bench.locks.with(&[SAM]);
    let (compose, draft) = secret(&mut bench).await;
    let account = bench.second_account().await;
    let gate = Arc::<Gate>::default();
    bench.locks.state().closing_waits = Some(gate.clone());
    bench.write(compose, "the guards leave at one");
    gate.reached().await;
    bench.send(WritingCommand::SetAccount { compose, account });
    let is_there = |state: &DraftState| state.account == account;
    bench.state(compose, is_there).await;
    gate.open();
    all_for(&bench, draft, another()).await;
    keeps(&bench, draft, "the guards leave").await;
    assert_eq!(row(&bench, draft).await.account, account);
    nothing_on_disk(&bench);
}

/// Nobody has it open: a key that takes the place of another closes it anew, and it stays the same draft.
#[tokio::test]
async fn a_draft_follows_the_key_that_is_used_now() {
    let mut bench = Bench::new().await;
    let (compose, draft) = with_file(&mut bench).await;
    close(&mut bench, compose).await;
    let before = row(&bench, draft).await;
    // As long as the old key can't be opened, everything stays as it is.
    bench.locks.waits(Some(NoPassphrase::Ask));
    bench.locks.has(ME, &[another(), key()]);
    assert_eq!(left(&bench, key()).await, [draft]);
    bench.locks.stays();
    all_for(&bench, draft, key()).await;
    bench.locks.waits(None);
    all_for(&bench, draft, another()).await;
    let after = row(&bench, draft).await;
    assert_eq!(
        (before.version, before.fields),
        (after.version, after.fields)
    );
    // After a restart it is known, too, and opens with that key alone.
    bench.kill().await;
    bench.locks.is_removed(key());
    bench.start();
    let (_, content) = bench.open(Start::Draft(draft)).await;
    assert!(content.body.contains(WORDS));
    nothing_on_disk(&bench);
}

#[tokio::test]
async fn a_key_that_no_other_takes_the_place_of_is_needed() {
    let mut bench = Bench::new().await;
    let (compose, draft) = with_file(&mut bench).await;
    let (other, second) = secret(&mut bench).await;
    close(&mut bench, other).await;
    assert_eq!(left(&bench, key()).await, [draft, second]);
    assert_eq!(left(&bench, another()).await, []);
    // It is not removed then, and used as before.
    bench.locks.stays();
    bench.write(compose, "the guards leave at one");
    keeps(&bench, draft, "the guards leave").await;
    all_for(&bench, draft, key()).await;
    all_for(&bench, second, key()).await;
    // With another one of the account there is nothing to be lost.
    bench.locks.has(ME, &[key(), another()]);
    assert_eq!(left(&bench, key()).await, []);
    all_for(&bench, draft, another()).await;
    all_for(&bench, second, another()).await;
}

/// One draft would be lost, and another is just being encrypted for the same key and hangs: nobody can say yet which would be lost, so
/// nothing is said that could be agreed to.
#[tokio::test]
async fn while_a_draft_is_being_encrypted_nobody_is_told_what_would_be_lost() {
    let mut bench = Bench::new().await;
    bench.stop().await;
    bench.config.key_patience = Duration::from_millis(100);
    bench.start();
    let (_, first) = with_file(&mut bench).await;
    let (compose, second) = secret(&mut bench).await;
    all_for(&bench, second, key()).await;
    let gate = Arc::<Gate>::default();
    bench.locks.state().closing_waits = Some(gate.clone());
    bench.write(compose, "the guards leave at one");
    gate.reached().await;
    assert!(bench.locks.leaves(key()).await.is_err(), "the key stays");
    bench.locks.stays();
    gate.open();
    keeps(&bench, second, "the guards leave").await;
    // Now it is known, and both are named.
    bench.stop().await;
    bench.config.key_patience = Duration::from_secs(20);
    bench.start();
    assert_eq!(left(&bench, key()).await, [first, second]);
}

/// As long as Undo brings it back, a draft that was thrown away needs the key like any other.
#[tokio::test]
async fn a_draft_that_undo_brings_back_needs_its_key() {
    let mut bench = Bench::new().await;
    bench.stop().await;
    bench.config.undo_discard = Duration::from_secs(3600);
    bench.start();
    let (compose, draft) = with_file(&mut bench).await;
    bench.send(WritingCommand::Discard { compose });
    assert!(matches!(bench.closed(compose).await, Closed::Discarded(id) if id == draft));
    assert!(row(&bench, draft).await.dropped);
    assert_eq!(left(&bench, key()).await, [draft]);
    bench.locks.stays();
    all_for(&bench, draft, key()).await;
    // With another key of the account it is closed for that one, and nothing is lost.
    bench.locks.has(ME, &[key(), another()]);
    assert_eq!(left(&bench, key()).await, []);
    all_for(&bench, draft, another()).await;
    assert!(row(&bench, draft).await.dropped, "it is still thrown away");
    bench.locks.is_removed(key());
    bench.locks.change(|state| {
        state.own = OwnState::Ready {
            key: another(),
            waits: None,
        };
    });
    let compose = bench.next_compose();
    bench.send(WritingCommand::UndoDiscard {
        draft,
        compose: Some(compose),
    });
    let content = bench.content(compose).await;
    assert!(content.body.contains(WORDS), "{}", content.body);
    assert_eq!(kept_here(&mut bench, compose).await.files.len(), 1);
    nothing_on_disk(&bench);
}

/// Once its Undo has ended nobody gets it back, so it keeps no key, whether it is deleted already or not.
#[tokio::test]
async fn a_draft_that_is_thrown_away_for_good_needs_no_key() {
    let mut bench = Bench::new().await;
    bench.stop().await;
    bench.config.undo_discard = Duration::from_millis(50);
    bench.start();
    let (compose, _) = with_file(&mut bench).await;
    bench.send(WritingCommand::Discard { compose });
    bench.closed(compose).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(left(&bench, key()).await, []);
}

/// A message that waits in the outbox and isn't made yet needs our key as much as a draft does, and is still the one that was agreed to.
#[tokio::test]
async fn a_message_in_the_outbox_that_is_not_made_yet_leaves_the_key_too() {
    let mut bench = Bench::new().await;
    let (compose, draft) = with_file(&mut bench).await;
    let too_large: locks::Fails = || NotProtected::TooLarge;
    bench.locks.state().make_fails = Some(too_large);
    bench.sends(compose).await;
    failed(&mut bench, FailureReason::TooLarge).await;
    assert_eq!(left(&bench, key()).await, [draft]);
    bench.locks.stays();
    bench.locks.has(ME, &[key(), another()]);
    assert_eq!(left(&bench, key()).await, []);
    all_for(&bench, draft, another()).await;
    bench.locks.is_removed(key());
    bench.locks.change(|state| {
        state.make_fails = None;
        state.own = OwnState::Ready {
            key: another(),
            waits: None,
        };
    });
    bench.send(WritingCommand::SendAgain { draft });
    bench.outbox_is_empty().await;
    assert_eq!(went(&bench), [SAM]);
}

/// The account has a key and a certificate, and either may be the one a mail needs.
#[tokio::test]
async fn the_passphrase_is_tried_on_the_key_that_is_asked_for() {
    let both = [
        (key(), PASSPHRASE, another(), ANOTHER_PASSPHRASE),
        (another(), ANOTHER_PASSPHRASE, key(), PASSPHRASE),
    ];
    for (used, right, first, wrong) in both {
        let shut = |state: &mut locks::State| {
            state.own = OwnState::Ready {
                key: used,
                waits: Some(NoPassphrase::Ask),
            };
        };
        let tries = [(wrong, false), (right, true)];
        let mut bench = Bench::new().await;
        bench.locks.with(&[SAM]);
        bench.locks.has(ME, &[first, used]);
        let (compose, draft) = secret(&mut bench).await;
        all_for(&bench, draft, first).await;

        // In the window.
        bench.locks.change(shut);
        let state = blocked(&mut bench, compose).await;
        assert!(state.protection.bar == ProtectionBar::OwnKey(OwnKeyTrouble::Ask(used)));
        for (words, is_right) in tries {
            let words = Some(typed(words));
            bench.send(WritingCommand::UnlockForWriting { compose, words });
            let is_done = bench
                .find(|event| match event {
                    WritingEvent::Unlocked { is_done, .. } => Some(*is_done),
                    _ => None,
                })
                .await;
            assert_eq!(is_done, is_right);
        }

        // In the outbox.
        let gate = Arc::<Gate>::default();
        bench.locks.state().making_waits = Some(gate.clone());
        bench.sends(compose).await;
        gate.reached().await;
        shut(&mut bench.locks.state());
        gate.open();
        failed(&mut bench, FailureReason::KeyLocked).await;
        for (words, is_right) in tries {
            let words = Some(typed(words));
            bench.send(WritingCommand::UnlockToSend { draft, words });
            let is_done = bench
                .find(|event| match event {
                    WritingEvent::UnlockedToSend { is_done, .. } => Some(*is_done),
                    _ => None,
                })
                .await;
            assert_eq!(is_done, is_right);
        }
        bench.outbox_is_empty().await;
        assert_eq!(went(&bench), [SAM]);
    }
}

/// A file is to be kept readable again, and its key is shut: it is not the key the mail would be sent with, and can be opened all the same.
#[tokio::test]
async fn what_waits_for_a_key_to_be_kept_says_which_and_goes_on() {
    let mut bench = Bench::new().await;
    let (compose, draft) = with_file(&mut bench).await;
    bench.locks.change(|state| {
        state.shut.insert(key());
        state.own = OwnState::Ready {
            key: another(),
            waits: None,
        };
    });
    protect(&bench, compose, MailProtection::None);
    let asks = ProtectionBar::OwnKey(OwnKeyTrouble::Ask(key()));
    bench
        .state(compose, |state| state.protection.bar == asks)
        .await;
    assert_eq!(row(&bench, draft).await.protection, Protection::Encrypted);
    let words = Some(typed(PASSPHRASE));
    bench.send(WritingCommand::UnlockForWriting { compose, words });
    let is_so = async || {
        let row = row(&bench, draft).await;
        let is_open = row.files.iter().all(|file| file.sealed_size.is_none());
        row.protection == Protection::None && row.sealed_for.is_none() && is_open
    };
    bench.until("it is kept as the user wants it", is_so).await;
}

/// The copy of a draft that is gone is closed already. It is not closed once more, and its file is the one that was attached.
#[tokio::test]
async fn an_encrypted_draft_that_is_written_down_anew_keeps_its_file() {
    let mut bench = Bench::new().await;
    let (compose, draft) = with_file(&mut bench).await;
    // As when its account is removed for good: the copies of its files are on the disk until the next start.
    bench.execute("PRAGMA foreign_keys = ON; DELETE FROM drafts;");
    bench.write(compose, "the vault opens at midnight, sharp");
    let is_new = |state: &DraftState| state.draft.is_some_and(|id| id != draft);
    let draft = bench.state(compose, is_new).await.draft.unwrap();
    keeps(&bench, draft, "sharp").await;
    has_file(&bench, draft).await;
    all_for(&bench, draft, key()).await;
    let files = row(&bench, draft).await.files;
    assert_eq!(files.len(), 1);
    let place = bench.data().join("drafts");
    let closed = std::fs::read(place.join(files[0].stored.as_ref().unwrap())).unwrap();
    let (_, inside) = locks::unlocked(&closed).unwrap();
    assert_eq!(inside, FILE);
    assert_eq!(files[0].size, FILE.len() as u64);
    nothing_on_disk(&bench);
}
