//! How long a passphrase stays, who gets a helper, and what is given out for opening a message.

use std::time::Duration;

use my_mail_auth::{Ask, CredentialStoreError};
use my_mail_layers::{Own, Unlock as _, Unlocked};
use my_mail_seal::pgp::Fingerprint;
use my_mail_store::{AskPassphrase, OwnKeyId};

use super::bench::{DAY, ME, Made, Step, WORDS, World, file, secret, today};
use crate::accounts::tests::support::{Door, Op};
use crate::keys::entries::NoStore;
use crate::keys::locksmith::{For, NoKey, NoPassphrase};
use crate::keys::own::{Came, NotDone};
use crate::keys::workshop::Fault;

/// A key whose passphrase the user keeps, given just now.
async fn asked(asks: AskPassphrase, until_the_end: bool) -> (World, OwnKeyId) {
    let world = World::new().await;
    world.keys.ask_when(asks, None).await.unwrap();
    let words = secret(WORDS);
    let (file, open) = (file("", &[Made::pgp(1)]), secret(""));
    let came = world.keys.bring_in(&file, &open, Some(&words), &[]);
    let Came::Here(key) = came.await.unwrap().keys[0] else {
        panic!("it came");
    };
    world.keys.unlock(key, &words, until_the_end).await.unwrap();
    (world, key)
}

async fn is_held(world: &World, key: OwnKeyId) -> bool {
    let found = world.keys.smith.passphrase(key, None, Ask::User).await;
    found.is_ok_and(|found| found[..] == *WORDS.as_bytes())
}

#[tokio::test]
async fn after_fifteen_minutes_without_use_it_is_gone() {
    let (world, key) = asked(AskPassphrase::AfterFifteenMinutes, false).await;
    // Every use begins the time anew.
    for _ in 0..3 {
        world.clock.on(14 * 60, 14 * 60);
        assert!(is_held(&world, key).await);
    }
    world.clock.on(15 * 60, 15 * 60);
    assert!(!is_held(&world, key).await);
    world.clock.on(1, 1);
    assert!(!is_held(&world, key).await, "and doesn't come back");
}

#[tokio::test]
async fn a_night_asleep_counts_and_a_clock_that_was_set_back_ends_it() {
    // The steady clock stood still.
    let (world, key) = asked(AskPassphrase::AfterFifteenMinutes, false).await;
    world.clock.on(0, 8 * 60 * 60);
    assert!(!is_held(&world, key).await);
    // The day's clock was set back, to get more time.
    let (world, key) = asked(AskPassphrase::AfterFifteenMinutes, false).await;
    world.clock.on(60, -60);
    assert!(!is_held(&world, key).await);
    // A little apart they always are.
    let (world, key) = asked(AskPassphrase::AfterFifteenMinutes, false).await;
    world.clock.on(60, 57);
    assert!(is_held(&world, key).await);
}

#[tokio::test]
async fn every_time_means_once_and_soon() {
    let (world, key) = asked(AskPassphrase::EveryTime, false).await;
    assert!(is_held(&world, key).await);
    assert!(!is_held(&world, key).await);
    let (world, key) = asked(AskPassphrase::EveryTime, false).await;
    world.clock.on(2 * 60, 2 * 60);
    assert!(!is_held(&world, key).await, "it wasn't used at all");
}

#[tokio::test]
async fn until_my_mail_closes_goes_before_the_rule() {
    for (asks, until_the_end) in [
        (AskPassphrase::AtStart, false),
        (AskPassphrase::AfterFifteenMinutes, true),
        (AskPassphrase::EveryTime, true),
    ] {
        let (mut world, key) = asked(asks, until_the_end).await;
        for _ in 0..2 {
            world.clock.on(24 * 60 * 60, 24 * 60 * 60);
            assert!(!world.keys.smith.sweep());
            assert!(is_held(&world, key).await, "{asks:?}");
        }
        world.start_again().await;
        assert!(!is_held(&world, key).await, "{asks:?}");
    }
}

#[tokio::test]
async fn what_is_over_is_wiped_without_anybody_asking_for_it() {
    let (world, key) = asked(AskPassphrase::AfterFifteenMinutes, false).await;
    assert!(world.keys.smith.sweep(), "something will go");
    world.clock.on(15 * 60, 15 * 60);
    assert!(!world.keys.smith.sweep());
    // Back at the time when it was good: it is really gone.
    world.clock.on(0, -15 * 60);
    assert!(!is_held(&world, key).await);
}

#[tokio::test]
async fn another_rule_or_a_removed_key_forgets_what_is_in_memory() {
    let (world, key) = asked(AskPassphrase::AtStart, false).await;
    let same = world.keys.ask_when(AskPassphrase::AtStart, None).await;
    assert!(same.unwrap().is_empty());
    assert!(is_held(&world, key).await);
    let other = world.keys.ask_when(AskPassphrase::EveryTime, None).await;
    assert!(other.unwrap().is_empty());
    assert!(!is_held(&world, key).await);
    world.keys.unlock(key, &secret(WORDS), true).await.unwrap();
    world.keys.remove(key).await.unwrap();
    assert!(!is_held(&world, key).await);
}

#[tokio::test]
async fn what_is_looked_at_does_not_wait_behind_the_rest() {
    let world = World::new().await;
    let smith = &world.keys.smith;
    let _later = smith.bench(For::Later).await;
    let _first = smith.bench(For::Eyes).await;
    let second = smith.bench(For::Eyes).await;
    let soon = Duration::from_millis(50);
    for whose in [For::Later, For::Eyes] {
        let waits = tokio::time::timeout(soon, smith.bench(whose)).await;
        assert!(waits.is_err(), "{whose:?}");
    }
    drop(second);
    let next = tokio::time::timeout(Duration::from_secs(5), smith.bench(For::Eyes));
    assert!(next.await.is_ok());
}

#[tokio::test]
async fn whether_anything_can_be_done_here_is_asked_of_the_helper() {
    let world = World::new().await;
    assert_eq!(world.keys.smith.helper_trouble().await, None);
    let why = Fault::NotHere("no namespaces".to_owned());
    world.work.fail(Step::Probe, why.clone());
    assert_eq!(world.keys.smith.helper_trouble().await, Some(why));
}

fn own(no: u8) -> Own {
    Own::Pgp(Fingerprint::V6([no; 32]))
}

#[tokio::test]
async fn a_message_gets_the_key_or_one_learns_why_not() {
    let world = World::new().await;
    let key = world.bring(&[Made::pgp(1), Made::smime(2)]).await;
    let Came::Here(key) = key.keys[0] else {
        panic!("it came");
    };
    let smith = &world.keys.smith;

    let opener = smith.opener();
    let Unlocked::Key(locked) = opener.unlock(&own(1)).await else {
        panic!("it is here");
    };
    let (stored, _, words) = world.stored(key).await;
    assert_eq!(locked.key[..], stored.form.sealed[..]);
    assert_eq!(locked.passphrase[..], *words.as_bytes());
    assert!(opener.why().is_none());

    let opener = smith.opener();
    let missing = opener.unlock(&own(9)).await;
    assert!(matches!(missing, Unlocked::Unavailable));
    assert!(matches!(opener.why(), Some(NoKey::NotHere)));

    world.vault.set_door(Door::Locked);
    let opener = smith.opener();
    let closed = opener.unlock(&own(1)).await;
    assert!(matches!(closed, Unlocked::Unavailable));
    let locked = NoPassphrase::Store(NoStore::Locked);
    assert!(matches!(opener.why(), Some(NoKey::Passphrase(why)) if why == locked));
    assert_eq!(world.vault.windows(), 0, "a message brings up no window");

    world.vault.set_door(Door::Open);
    world.vault.lose(&super::bench::named(&stored));
    let opener = smith.opener();
    let lost = opener.unlock(&own(1)).await;
    assert!(matches!(lost, Unlocked::Unavailable));
    assert!(matches!(
        opener.why(),
        Some(NoKey::Passphrase(NoPassphrase::Gone))
    ));
}

#[tokio::test]
async fn a_message_asks_the_user_for_a_passphrase_he_keeps() {
    let (world, _) = asked(AskPassphrase::EveryTime, false).await;
    let first = world.keys.smith.opener().unlock(&own(1)).await;
    assert!(matches!(first, Unlocked::Key(_)));
    let opener = world.keys.smith.opener();
    assert!(matches!(opener.unlock(&own(1)).await, Unlocked::Ask));
    assert!(matches!(
        opener.why(),
        Some(NoKey::Passphrase(NoPassphrase::Ask))
    ));
}

#[tokio::test]
async fn a_reader_learns_which_keys_are_here_and_which_parts_are_not() {
    let world = World::new().await;
    let part = Made {
        parts: vec![2],
        missing: vec![1],
        ..Made::pgp(1)
    };
    world.bring(&[part, Made::smime(2)]).await;
    let keys = world.keys.smith.own_keys().await.unwrap();
    let [pgp] = &keys.pgp[..] else {
        panic!("one of them");
    };
    assert_eq!(pgp.name, Fingerprint::V6([1; 32]));
    let kinds = |parts: &[my_mail_seal::pgp::Subkey]| -> Vec<u8> {
        parts.iter().map(|part| part.algorithm).collect()
    };
    assert_eq!((kinds(&pgp.parts), kinds(&pgp.missing)), (vec![2], vec![1]));
    assert_eq!(keys.smime.len(), 1);
}

/// What happens to a key while its passphrase is tried.
#[derive(Debug, Clone, Copy)]
enum Meanwhile {
    Removed,
    Relocked,
    AnotherRule,
}

#[tokio::test]
async fn a_passphrase_that_is_tried_while_its_key_changes_is_not_kept() {
    for what in [
        Meanwhile::Removed,
        Meanwhile::Relocked,
        Meanwhile::AnotherRule,
    ] {
        let (world, key) = asked(AskPassphrase::AtStart, false).await;
        let (is_there, go) = world.work.stop_at(Step::Open);
        let keys = world.keys.clone();
        let tried = tokio::spawn(async move { keys.unlock(key, &secret(WORDS), true).await });
        is_there.await.unwrap();
        match what {
            Meanwhile::Removed => world.keys.remove(key).await.unwrap(),
            Meanwhile::Relocked => {
                let left = world.keys.ask_when(AskPassphrase::Never, None).await;
                assert_eq!(left.unwrap().len(), 0);
            }
            Meanwhile::AnotherRule => {
                let left = world.keys.ask_when(AskPassphrase::EveryTime, None).await;
                assert_eq!(left.unwrap().len(), 0);
            }
        }
        go.send(()).unwrap();
        let tried = tried.await.unwrap();
        assert!(matches!(tried, Err(NotDone::Changed)), "{what:?}");
        assert!(!is_held(&world, key).await, "{what:?}");
    }
}

#[tokio::test]
async fn what_happens_to_another_key_does_not_disturb_the_one_that_is_tried() {
    let (world, key) = asked(AskPassphrase::AtStart, false).await;
    let words = secret(WORDS);
    let other = world.keys.make("Alex", ME, Some(&words)).await.unwrap();
    let (is_there, go) = world.work.stop_at(Step::Open);
    let keys = world.keys.clone();
    let tried = tokio::spawn(async move { keys.unlock(key, &secret(WORDS), false).await });
    is_there.await.unwrap();
    world.keys.remove(other).await.unwrap();
    go.send(()).unwrap();
    tried.await.unwrap().unwrap();
    assert!(is_held(&world, key).await);
}

#[tokio::test]
async fn nothing_is_kept_of_a_key_that_is_in_the_credential_store() {
    let world = World::new().await;
    let key = world.make().await;
    let words = secret(&world.stored(key).await.2);
    world.keys.unlock(key, &words, true).await.unwrap();
    let held = world.keys.smith.passphrase(key, None, Ask::User).await;
    assert!(matches!(held, Err(NoPassphrase::Ask)));
}

/// A key of which a part is elsewhere: what is left of it shows only when it is opened.
async fn in_part(asks: AskPassphrase) -> (World, OwnKeyId) {
    let world = World::new().await;
    world.keys.ask_when(asks, None).await.unwrap();
    let part = Made {
        parts: vec![2],
        missing: vec![1],
        until: Some(today() + 10 * DAY),
        ..Made::pgp(1)
    };
    let (file, words) = (file(WORDS, &[part]), secret(WORDS));
    let came = world.keys.bring_in(&file, &words, Some(&words), &[]);
    let Came::Here(key) = came.await.unwrap().keys[0] else {
        panic!("it came");
    };
    world.keys.unlock(key, &words, false).await.unwrap();
    (world, key)
}

#[tokio::test]
async fn the_page_uses_up_no_passphrase_and_keeps_none_longer() {
    // Given for one use, which isn't the page's.
    let (world, key) = in_part(AskPassphrase::EveryTime).await;
    for _ in 0..2 {
        let known = world.keys.list().await.unwrap()[0].facts.clone().unwrap();
        assert!(!known.encrypts, "nothing is promised without opening it");
    }
    assert!(is_held(&world, key).await);

    // Only what the user does begins the time anew.
    let (world, key) = in_part(AskPassphrase::AfterFifteenMinutes).await;
    world.clock.on(14 * 60, 14 * 60);
    let known = world.keys.list().await.unwrap()[0].facts.clone().unwrap();
    assert!(known.encrypts, "it is there and may be looked at");
    world.clock.on(60, 60);
    world.keys.list().await.unwrap();
    assert!(!is_held(&world, key).await);
}

#[tokio::test]
async fn what_is_done_by_itself_uses_up_no_passphrase_and_keeps_none_longer() {
    let (world, key) = in_part(AskPassphrase::EveryTime).await;
    let later = world.keys.renew(key, Ask::Nobody).await;
    let asks = |why: &NotDone| matches!(why, NotDone::Passphrase(NoPassphrase::Ask));
    assert!(asks(&later.unwrap_err()));
    assert!(is_held(&world, key).await);
    // What the user does himself uses it.
    world.keys.unlock(key, &secret(WORDS), false).await.unwrap();
    world.keys.renew(key, Ask::User).await.unwrap();
    assert!(!is_held(&world, key).await);

    let (world, key) = in_part(AskPassphrase::AfterFifteenMinutes).await;
    world.clock.on(14 * 60, 14 * 60);
    world.keys.renew(key, Ask::Nobody).await.unwrap();
    world.clock.on(60, 60);
    assert!(!is_held(&world, key).await);
}

#[tokio::test]
async fn an_unreadable_entry_is_a_lost_passphrase_and_a_locked_store_is_not() {
    let world = World::new().await;
    let key = world.make().await;
    let entry = world.stored(key).await.0.entry;
    for (why, expected) in [
        (CredentialStoreError::CorruptKey, NoPassphrase::Gone),
        (
            CredentialStoreError::Locked,
            NoPassphrase::Store(NoStore::Locked),
        ),
    ] {
        world.vault.fail(Op::Load, why);
        let found = world.keys.smith.passphrase(key, entry, Ask::User).await;
        assert_eq!(found.unwrap_err(), expected);
    }
    world.vault.fail(Op::Load, CredentialStoreError::CorruptKey);
    assert!(world.keys.list().await.unwrap()[0].is_gone);
    world.vault.fail(Op::Load, CredentialStoreError::Locked);
    assert!(!world.keys.list().await.unwrap()[0].is_gone);
}
