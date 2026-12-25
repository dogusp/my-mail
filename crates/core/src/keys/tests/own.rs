//! Making, backing up, renewing, removing, the setting, and what a start puts in order.

use std::fs;

use my_mail_auth::{Ask, CredentialStoreError};
use my_mail_model::Timestamp;
use my_mail_store::{AddedKey, AskPassphrase, NewOwnKey, NewPassphrase, StoreError};

use super::bench::{DAY, ME, Made, Step, WORDS, World, file, named, secret, today};
use crate::accounts::tests::support::{Door, Op, failed};
use crate::keys::backup::NotWritten;
use crate::keys::entries::NoStore;
use crate::keys::locksmith::NoPassphrase;
use crate::keys::own::{Came, NotDone, Settled};
use crate::keys::view::KeyTrouble;
use crate::keys::workshop::Fault;

fn new_key(made: &Made, words: &str, passphrase: NewPassphrase) -> NewOwnKey {
    NewOwnKey {
        key: made.key(),
        form: made.form(words),
        addresses: vec![ME.parse().unwrap()],
        passphrase,
        is_made_here: true,
        at: Timestamp::now(),
    }
}

#[tokio::test]
async fn a_new_key_opens_with_what_the_credential_store_has() {
    let world = World::new().await;
    let key = world.make().await;
    assert!(world.opens(key).await);
    assert!(world.writes(key).await);
    assert!(world.one(key).await.choices.is_made_here);
    let (_, _, words) = world.stored(key).await;
    assert!(words.len() >= 20, "nobody can guess it");
    // Another one, with a passphrase of its own, writes from now on.
    let other = world.make().await;
    assert!(world.writes(other).await && !world.writes(key).await);
    assert_ne!(world.stored(other).await.2, words);
    assert_eq!(world.vault.passphrases(), 2);
}

#[tokio::test]
async fn a_new_key_is_under_the_users_passphrase_if_he_is_to_be_asked() {
    let world = World::new().await;
    let rule = world.keys.ask_when(AskPassphrase::AtStart, None).await;
    assert!(rule.unwrap().is_empty());
    let none = world.keys.make("Alex", ME, None).await;
    assert!(matches!(none, Err(NotDone::NoWords)));
    assert!(world.is_empty().await);
    let words = secret(WORDS);
    let key = world.keys.make("Alex", ME, Some(&words)).await.unwrap();
    let (stored, _, under) = world.stored(key).await;
    assert_eq!((stored.entry, under.as_str()), (None, WORDS));
    assert_eq!(world.vault.passphrases(), 0);
    // Only the user has it, and only the right one is kept.
    let asked = || world.keys.smith.passphrase(key, None, Ask::Nobody);
    assert_eq!(asked().await.unwrap_err(), NoPassphrase::Ask);
    let wrong = world.keys.unlock(key, &secret("wrong"), false).await;
    assert!(matches!(wrong, Err(NotDone::Fault(Fault::WrongPassphrase))));
    assert_eq!(asked().await.unwrap_err(), NoPassphrase::Ask);
    world.keys.unlock(key, &words, false).await.unwrap();
    assert_eq!(asked().await.unwrap()[..], *WORDS.as_bytes());
}

#[tokio::test]
async fn nothing_is_left_of_a_key_that_could_not_be_made() {
    let world = World::new().await;
    let make = || world.keys.make("Alex", ME, None);

    world.work.fail(Step::Make, Fault::NotHere("no".to_owned()));
    assert!(matches!(
        make().await,
        Err(NotDone::Fault(Fault::NotHere(_)))
    ));
    assert!(world.is_empty().await);

    // It can't be opened with what was read back.
    world.work.fail(Step::Open, Fault::Broken);
    assert!(matches!(make().await, Err(NotDone::Fault(Fault::Broken))));
    assert!(world.is_empty().await);

    world.vault.fail(Op::Save, failed());
    assert!(matches!(
        make().await,
        Err(NotDone::NotSaved(NoStore::Locked))
    ));
    assert!(world.is_empty().await);

    // Saved, and not to be read back.
    world.vault.fail(Op::Load, failed());
    assert!(matches!(
        make().await,
        Err(NotDone::NotSaved(NoStore::Locked))
    ));
    assert!(world.is_empty().await);

    world.vault.set_door(Door::Missing);
    assert!(matches!(
        make().await,
        Err(NotDone::NotSaved(NoStore::Missing))
    ));
    world.vault.set_door(Door::Open);
    world.keys.settle().await.unwrap();
    assert!(world.is_empty().await);

    // Last, as it doesn't become any better.
    world.vault.forgets();
    assert!(matches!(
        make().await,
        Err(NotDone::NotSaved(NoStore::Unreadable))
    ));
    assert!(world.is_empty().await);
}

#[tokio::test]
async fn a_locked_keyring_is_opened_by_the_user_or_the_key_is_not_made() {
    let world = World::new().await;
    world.vault.set_door(Door::Locked);
    world.vault.will_answer(false);
    let closed = world.keys.make("Alex", ME, None).await;
    assert!(matches!(closed, Err(NotDone::NotSaved(NoStore::Locked))));
    assert_eq!(world.vault.windows(), 1, "asked once and not again");
    assert_eq!(world.all().await.len(), 0);
    world.vault.will_answer(true);
    let key = world.make().await;
    assert!(world.opens(key).await);
    assert_eq!(world.vault.windows(), 2);
    // What the first one left is cleared now that it can be.
    assert_eq!(world.vault.passphrases(), 1);
}

#[tokio::test]
async fn a_backup_counts_once_it_was_read_and_opened() {
    let world = World::new().await;
    let key = world.make().await;
    let to = world.folder.path().join("key.asc");
    let words = secret(WORDS);

    let short = world.keys.back_up(key, &secret("short"), to.clone()).await;
    assert!(matches!(short, Err(NotDone::Fault(Fault::TooShort))));
    assert!(!to.exists());

    fs::write(&to, "an older backup").unwrap();
    world.work.fail(Step::CheckBackup, Fault::BadFile);
    let bad = world.keys.back_up(key, &words, to.clone()).await;
    assert!(matches!(bad, Err(NotDone::Fault(Fault::BadFile))));
    assert_eq!(fs::read(&to).unwrap(), b"an older backup");
    assert_eq!(world.one(key).await.backed_up_at, None);

    world.keys.back_up(key, &words, to.clone()).await.unwrap();
    let (_, made, _) = world.stored(key).await;
    assert_eq!(fs::read(&to).unwrap(), file(WORDS, &[made])[..]);
    assert!(world.one(key).await.backed_up_at.is_some());

    let nowhere = world.folder.path().join("no such folder/key.asc");
    let lost = world.keys.back_up(key, &words, nowhere).await;
    assert!(matches!(
        lost,
        Err(NotDone::NotWritten(NotWritten::NoFolder))
    ));
}

#[tokio::test]
async fn a_renewed_key_keeps_its_passphrase() {
    let world = World::new().await;
    let key = world.make().await;
    let before = world.stored(key).await;
    let facts = world.keys.renew(key, Ask::Nobody).await.unwrap();
    let after = world.stored(key).await;
    assert!(facts.until > before.1.until);
    assert_eq!(after.1.until, facts.until);
    assert_eq!((after.0.entry, after.2), (before.0.entry, before.2));
    assert!(world.opens(key).await);

    // Nobody is asked for a passphrase when nobody waits.
    world.vault.set_door(Door::Locked);
    let locked = world.keys.renew(key, Ask::Nobody).await;
    let is_locked = |why: &NotDone| {
        matches!(
            why,
            NotDone::Passphrase(NoPassphrase::Store(NoStore::Locked))
        )
    };
    assert!(is_locked(&locked.unwrap_err()));
    assert_eq!(world.vault.windows(), 0);
    world.vault.set_door(Door::Open);

    // A certificate is renewed by who made it.
    let made = [Made::smime(3)];
    let came = world.bring(&made).await;
    let Came::Here(certificate) = came.keys[0] else {
        panic!("{came:?}");
    };
    let refused = world.keys.renew(certificate, Ask::User).await;
    assert!(matches!(refused, Err(NotDone::Fault(Fault::KeptElsewhere))));
}

#[tokio::test]
async fn keys_follow_the_setting_and_back() {
    let mut world = World::new().await;
    let key = world.make().await;
    let came = world.bring(&[Made::smime(3)]).await;
    let Came::Here(certificate) = came.keys[0] else {
        panic!("{came:?}");
    };
    let words = secret(WORDS);

    // Without a passphrase none can follow, and all stay as they were.
    let left = world.keys.ask_when(AskPassphrase::AtStart, None).await;
    let left = left.unwrap();
    assert_eq!(left.len(), 2);
    assert!(left.iter().all(|(_, why)| matches!(why, NotDone::NoWords)));
    assert!(world.opens(key).await && world.opens(certificate).await);

    let left = world.keys.ask_when(AskPassphrase::AtStart, Some(&words));
    assert!(left.await.unwrap().is_empty());
    for one in [key, certificate] {
        let (stored, _, under) = world.stored(one).await;
        assert_eq!((stored.entry, under.as_str()), (None, WORDS));
    }
    // What they were stays until the new form was opened after a start. That it does nobody but the user can show.
    world.keys.unlock(key, &words, false).await.unwrap();
    world.keys.settle().await.unwrap();
    assert_eq!(world.vault.passphrases(), 2);
    world.start_again().await;
    assert_eq!(world.keys.settle().await.unwrap(), Settled::default());
    assert_eq!(world.vault.passphrases(), 2);
    let wrong = world.keys.unlock(key, &secret("another"), false).await;
    assert!(matches!(wrong, Err(NotDone::Fault(Fault::WrongPassphrase))));
    assert_eq!(world.vault.passphrases(), 2);
    for (one, left) in [(key, 1), (certificate, 0)] {
        world.keys.unlock(one, &words, false).await.unwrap();
        assert_eq!(world.vault.passphrases(), left, "and nothing of it is left");
    }
    let work = world.keys.store.own_key_work().await.unwrap();
    assert!(work.unproven.is_empty() && work.beside.is_empty());
    world.keys.smith.forget(key);
    world.keys.smith.forget(certificate);
    let kept = world.keys.store.asks_for_passphrase().await.unwrap();
    assert_eq!(kept, AskPassphrase::AtStart);

    // Back: the passphrase of each is needed once more.
    let left = world.keys.ask_when(AskPassphrase::Never, None).await;
    let left = left.unwrap();
    assert!(
        left.iter()
            .all(|(_, why)| { matches!(why, NotDone::Passphrase(NoPassphrase::Ask)) })
    );
    assert_eq!(left.len(), 2);
    world.keys.unlock(key, &words, false).await.unwrap();
    let left = world.keys.ask_when(AskPassphrase::Never, None).await;
    let left: Vec<_> = left.unwrap().into_iter().map(|(key, _)| key).collect();
    assert_eq!(left, [certificate]);
    assert!(world.opens(key).await);
}

#[tokio::test]
async fn a_key_that_can_not_follow_is_as_before() {
    let world = World::new().await;
    let key = world.make().await;
    world.work.fail(Step::Relock, Fault::Broken);
    let words = secret(WORDS);
    let left = world.keys.ask_when(AskPassphrase::EveryTime, Some(&words));
    let left = left.await.unwrap();
    assert!(matches!(
        left[..],
        [(one, NotDone::Fault(Fault::Broken))] if one == key
    ));
    assert!(world.opens(key).await);
    // Tried again, it follows.
    let left = world.keys.ask_when(AskPassphrase::EveryTime, Some(&words));
    assert!(left.await.unwrap().is_empty());
    assert_eq!(world.stored(key).await.2, WORDS);
}

#[tokio::test]
async fn a_removed_key_leaves_nothing_even_if_the_keyring_is_locked() {
    let world = World::new().await;
    let key = world.make().await;
    world.vault.set_door(Door::Locked);
    world.keys.remove(key).await.unwrap();
    assert_eq!(world.all().await.len(), 0);
    assert_eq!(world.vault.passphrases(), 1);
    assert!(world.keys.settle().await.unwrap().waits);
    world.vault.set_door(Door::Open);
    assert_eq!(world.keys.settle().await.unwrap(), Settled::default());
    assert!(world.is_empty().await);
    let again = world.keys.remove(key).await;
    assert!(matches!(again, Err(NotDone::Changed)));
}

#[tokio::test]
async fn a_start_takes_what_was_saved_and_drops_what_was_not() {
    let mut world = World::new().await;
    let (saved, lost) = (Made::pgp(1), Made::pgp(2));
    let store = &world.keys.store;
    // my-mail was stopped after the passphrase of the first, and before that of the second.
    let mut keys = Vec::new();
    for made in [&saved, &lost] {
        let new = new_key(made, WORDS, NewPassphrase::Saved);
        let AddedKey::Coming { key, entry, .. } = store.add_own_key(new).await.unwrap() else {
            panic!("it is coming");
        };
        keys.push((key, entry));
    }
    let entries = &world.keys.smith.entries;
    entries.save(keys[0].1, &secret(WORDS)).await.unwrap();
    world.start_again().await;

    world.vault.set_door(Door::Locked);
    let settled = world.keys.settle().await.unwrap();
    assert!(settled.waits && settled.lost.is_empty());
    assert_eq!(world.vault.windows(), 0, "nobody asked for anything");
    let work = world.keys.store.own_key_work().await.unwrap();
    assert_eq!(work.unfinished.len(), 2, "a locked store proves nothing");

    // Nor does a helper that breaks.
    world.vault.set_door(Door::Open);
    world.work.fail(Step::Open, Fault::Broken);
    let settled = world.keys.settle().await.unwrap();
    assert_eq!(settled.failed, Some(KeyTrouble::Failed));
    assert!(!settled.waits && settled.lost.is_empty());
    let work = world.keys.store.own_key_work().await.unwrap();
    assert_eq!(
        work.unfinished.len(),
        1,
        "the other one was seen to all the same"
    );

    let settled = world.keys.settle().await.unwrap();
    assert_eq!(settled.lost.len(), 0);
    let ids: Vec<_> = world.all().await.iter().map(|one| one.id).collect();
    assert_eq!(ids, [keys[0].0]);
    assert!(world.opens(keys[0].0).await);
}

#[tokio::test]
async fn a_key_goes_back_to_what_it_was_when_its_new_passphrase_is_lost() {
    let mut world = World::new().await;
    let small = Made {
        parts: vec![1],
        ..Made::pgp(1)
    };
    let came = world.bring(std::slice::from_ref(&small)).await;
    let Came::Here(key) = came.keys[0] else {
        panic!("{came:?}");
    };
    let first = world.stored(key).await.0;
    let came = world.bring(&[Made::pgp(1)]).await;
    assert!(matches!(came.keys[..], [Came::Here(same)] if same == key));
    let second = world.stored(key).await.0;
    assert_ne!(first.entry, second.entry);

    // The credential store lost the newer one, as one does that never wrote it to the disk.
    world.vault.lose(&named(&second));
    world.start_again().await;
    let settled = world.keys.settle().await.unwrap();
    assert_eq!(settled.lost.len(), 0);
    assert_eq!(world.stored(key).await.1, small);
    assert!(world.opens(key).await);

    // And the older one too: it is told, and the key is kept, as its backup brings it back.
    let came = world.bring(&[Made::pgp(1)]).await;
    assert!(matches!(came.keys[..], [Came::Here(_)]));
    world.vault.lose(&named(&first));
    world.vault.lose(&named(&world.stored(key).await.0));
    world.start_again().await;
    assert_eq!(world.keys.settle().await.unwrap().lost, [key]);
    let listed = world.keys.list().await.unwrap();
    assert!(listed[0].is_gone);
    let came = world.bring(&[Made::pgp(1)]).await;
    assert!(matches!(came.keys[..], [Came::Here(same)] if same == key));
    assert!(world.opens(key).await);
    assert!(!world.keys.list().await.unwrap()[0].is_gone);
}

#[tokio::test]
async fn what_is_missing_of_a_key_is_told_by_opening_it() {
    let world = World::new().await;
    let part = Made {
        parts: vec![2],
        missing: vec![1],
        ..Made::pgp(1)
    };
    world.bring(&[part]).await;
    let facts = |listed: Vec<crate::keys::own::Listed>| listed[0].facts.clone().unwrap();
    let known = facts(world.keys.list().await.unwrap());
    assert!(known.encrypts && !known.signs);
    // Without its passphrase nothing is promised.
    world.vault.set_door(Door::Locked);
    let known = facts(world.keys.list().await.unwrap());
    assert!(!known.encrypts && !known.signs);
    assert_eq!(known.missing, [1]);
}

#[tokio::test]
async fn a_key_changed_meanwhile_is_not_overwritten() {
    let error = NotDone::from(StoreError::KeyChanged);
    assert!(matches!(error, NotDone::Changed));
    let world = World::new().await;
    let key = world.make().await;
    let (stored, made, words) = world.stored(key).await;
    // Another my-mail renewed it between the reading and the writing.
    let later = Made {
        said: made.said + 1,
        ..made
    };
    let store = &world.keys.store;
    let change = |form| store.change_own_key(key, stored.id, form, None, None);
    change(later.form(&words)).await.unwrap();
    let second = change(later.form(&words)).await;
    assert!(matches!(second, Err(StoreError::KeyChanged)));
}

#[test]
fn the_end_is_near_or_not() {
    type Keys = crate::keys::own::Keys<
        crate::accounts::tests::support::FakeVault,
        super::bench::FakeWorkshop,
    >;
    let now = std::time::SystemTime::now();
    let ends = |until| {
        let made = Made {
            until,
            ..Made::pgp(1)
        };
        Keys::ends_within(&made.forged(WORDS, now).facts, 30, now)
    };
    assert!(!ends(None));
    assert!(!ends(Some(today() + 31 * DAY)));
    assert!(ends(Some(today() + 29 * DAY)));
    assert!(ends(Some(today() - DAY)));
}

#[tokio::test]
async fn a_withdrawn_key_is_not_renewed_and_writes_for_nobody_anew() {
    let world = World::new().await;
    let made = Made::pgp(1);
    let came = world.bring(std::slice::from_ref(&made)).await;
    let Came::Here(key) = came.keys[0] else {
        panic!("{came:?}");
    };
    world.take_back(key).await;
    let known = world.keys.list().await.unwrap()[0].facts.clone().unwrap();
    assert!(known.is_withdrawn && !known.can_be_renewed);
    assert!(!known.signs && !known.encrypts);
    for ask in [Ask::User, Ask::Nobody] {
        let refused = world.keys.renew(key, ask).await;
        assert!(matches!(refused, Err(NotDone::Withdrawn)));
    }
    assert_eq!(world.work.count(Step::Renew), 0);

    // Another one takes its place, and its own file doesn't bring it back there.
    let came = world.bring(&[Made::pgp(2)]).await;
    let Came::Here(other) = came.keys[0] else {
        panic!("{came:?}");
    };
    assert!(world.writes(other).await && !world.writes(key).await);
    world.keys.remove(other).await.unwrap();
    assert!(!world.writes(key).await);
    let newer = Made {
        said: made.said + 1,
        ..made
    };
    world.bring(&[newer]).await;
    assert!(!world.writes(key).await);
}

/// What can't be read says nothing: the key stays what it is, and nobody waits for it either.
#[tokio::test]
async fn a_start_neither_judges_by_an_unreadable_entry_nor_waits_for_it() {
    let mut world = World::new().await;
    let key = world.make().await;
    let form = world.stored(key).await.0.id;
    world.start_again().await;
    world.vault.fail(Op::Load, CredentialStoreError::CorruptKey);
    assert_eq!(world.keys.settle().await.unwrap(), Settled::default());
    assert_eq!(world.stored(key).await.0.id, form);
    // A new form that wasn't finished isn't taken either.
    let (saved, store) = (Made::pgp(7), &world.keys.store);
    let new = new_key(&saved, WORDS, NewPassphrase::Saved);
    store.add_own_key(new).await.unwrap();
    world.start_again().await;
    world.vault.fail(Op::Load, CredentialStoreError::CorruptKey);
    assert_eq!(world.keys.settle().await.unwrap(), Settled::default());
    let work = world.keys.store.own_key_work().await.unwrap();
    assert_eq!((work.unfinished.len(), world.all().await.len()), (1, 1));
}

/// A key whose newest form has less than the one before, and nothing in the credential store: that form came from another computer.
#[tokio::test]
async fn a_key_goes_back_to_a_form_beside_it_that_opens() {
    let mut world = World::new().await;
    world.bring(&[Made::pgp(1), Made::pgp(2)]).await;
    let keys: Vec<_> = world.all().await.iter().map(|one| one.id).collect();
    let mut before = Vec::new();
    for (no, key) in [1, 2].into_iter().zip(&keys) {
        let stored = world.stored(*key).await.0;
        let less = Made {
            parts: vec![1],
            ..Made::pgp(no)
        };
        let saved = Some(NewPassphrase::Saved);
        let form = less.form("from elsewhere");
        let store = &world.keys.store;
        let changed = store.change_own_key(*key, stored.id, form, saved, None);
        let AddedKey::Coming { form, .. } = changed.await.unwrap() else {
            panic!("it is coming");
        };
        store.own_key_proved(form).await.unwrap();
        before.push(stored);
    }
    world.vault.lose(&named(&before[1]));
    world.start_again().await;
    let settled = world.keys.settle().await.unwrap();
    assert_eq!(settled.lost, [keys[1]], "that one has none that opens");
    assert_eq!(world.stored(keys[0]).await.0.id, before[0].id);
    assert!(world.opens(keys[0]).await);
}

/// The store says that something isn't there also of a form another my-mail took away. That is no lost passphrase.
#[tokio::test]
async fn a_key_that_goes_meanwhile_has_lost_nothing() {
    let mut world = World::new().await;
    let key = world.make().await;
    world.keys.renew(key, Ask::User).await.unwrap();
    world.start_again().await;
    let (came, goes) = world.work.stop_at(Step::Open);
    let keys = world.keys.clone();
    let settled = tokio::spawn(async move { keys.settle().await.unwrap() });
    came.await.unwrap();
    world.keys.store.remove_own_key(key).await.unwrap();
    goes.send(()).unwrap();
    let settled = settled.await.unwrap();
    assert!(settled.lost.is_empty() && settled.failed.is_none());
    assert!(world.is_empty().await);
}
