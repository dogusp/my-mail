//! What the user chose: it goes with its key, comes back from the copy, and nothing he took back returns.

use super::restored::{files, lay};
use super::rows::{FIRST, asked, spoil};
use super::*;

fn person(name: &str) -> KeyAddress {
    address(&format!("{name}@example.com"))
}

async fn always(store: &KeyStore) -> Vec<KeyAddress> {
    let asked = vec![person("paul"), person("mateo"), person("ada")];
    store.always_encrypted(asked).await.unwrap()
}

#[tokio::test]
async fn a_key_says_where_it_came_from_and_what_is_done_with_it() {
    let mut world = World::new().await;
    world.add(FIRST, NewPassphrase::Saved).await.unwrap();
    let mut second = new_key(Version { key: 1, ..FIRST }, NewPassphrase::Asked);
    second.is_made_here = false;
    world.store.add_own_key(second).await.unwrap();
    let keys = world.store.own_keys().await.unwrap();
    let brought = KeyChoices::default();
    assert!(brought.goes_along && !brought.is_published && !brought.is_made_here);
    let made = KeyChoices {
        is_made_here: true,
        ..brought
    };
    assert_eq!([keys[0].choices, keys[1].choices], [made, brought]);

    let later = Some(at(9));
    let change = move |choices: &mut KeyChoices| choices.remind_at = later;
    let changed = world.store.choose_for_own_key(keys[0].id, change).await;
    let expected = KeyChoices {
        remind_at: later,
        ..made
    };
    assert_eq!(changed.unwrap(), expected);
    world.die().await;
    let keys = world.store.own_keys().await.unwrap();
    assert_eq!([keys[0].choices, keys[1].choices], [expected, brought]);

    // It goes with its key, and one that comes again begins anew.
    world.remove(keys[0].id).await.unwrap();
    let gone = world.store.choose_for_own_key(keys[0].id, change).await;
    assert!(matches!(gone, Err(StoreError::KeyNotFound)), "{gone:?}");
    world.add(FIRST, NewPassphrase::Saved).await.unwrap();
    let (key, ..) = world.look(0).await.unwrap();
    let keys = world.store.own_keys().await.unwrap();
    let again = keys.iter().find(|own| own.id == key).unwrap();
    assert_eq!(again.choices, made);
}

#[tokio::test]
async fn always_encrypt_goes_on_and_off() {
    let mut world = World::new().await;
    for name in ["mateo", "ada", "mateo"] {
        world
            .store
            .always_encrypt(person(name), true)
            .await
            .unwrap();
    }
    // In the order of the question.
    assert_eq!(always(&world.store).await, [person("mateo"), person("ada")]);
    world
        .store
        .always_encrypt(person("mateo"), false)
        .await
        .unwrap();
    world.die().await;
    assert_eq!(always(&world.store).await, [person("ada")]);
    assert!(world.is_copy_right().await);
    assert!(!world.is_in_a_file("mateo@example.com"));
}

/// It goes on after a start, and when the file is made anew of its copy.
#[tokio::test]
async fn when_to_ask_is_kept() {
    let mut world = World::new().await;
    asked(&world.store, FIRST).await;
    let now = world.store.asks_for_passphrase().await.unwrap();
    assert_eq!(now, AskPassphrase::Never);
    for asks in AskPassphrase::ALL {
        world.store.ask_for_passphrase(asks).await.unwrap();
        world.die().await;
        assert_eq!(world.store.asks_for_passphrase().await.unwrap(), asks);
        assert!(world.is_copy_right().await);
        spoil(&world.store, "UPDATE key_settings SET asks = 9").await;
        world.die().await;
        assert_eq!(world.store.asks_for_passphrase().await.unwrap(), asks);
    }
}

/// The same in the database and in its copy.
async fn in_both(world: &mut World, sql: &'static str) {
    spoil(&world.store, sql).await;
    let copy = Connection::open(world.folder().join(file::COPY)).unwrap();
    copy.execute_batch(sql).unwrap();
    drop(copy);
    world.die().await;
}

/// An older file gets the new tables, and its keys are as if nothing had been chosen.
#[tokio::test]
async fn an_older_file_goes_on() {
    let mut world = World::new().await;
    asked(&world.store, FIRST).await;
    let older = "DROP TABLE key_choices; DROP TABLE peer_choices; DROP TABLE key_settings; DROP TABLE trusted_companies; UPDATE key_steps SET version = 1; PRAGMA user_version = 1";
    in_both(&mut world, older).await;
    let keys = world.store.own_keys().await.unwrap();
    assert_eq!(keys[0].choices, KeyChoices::default());
    assert_eq!(world.store.damaged_files().await.unwrap().len(), 0);
    assert!(world.is_copy_right().await && always(&world.store).await.is_empty());
}

/// The table of the withdrawals is written anew for a reason more. None is lost by that, not even one that is damaged.
#[tokio::test]
async fn an_older_file_keeps_every_withdrawal() {
    const OLDER: &str = "
        PRAGMA ignore_check_constraints = ON;
        ALTER TABLE withdrawn_keys RENAME TO newer;
        CREATE TABLE withdrawn_keys (
            kind TEXT NOT NULL CHECK (kind IN ('openpgp', 'smime')),
            name BLOB NOT NULL CHECK (length(name) BETWEEN 16 AND 64),
            certificate BLOB NOT NULL CHECK (length(certificate) = iif(kind = 'smime', 32, 0)),
            why TEXT NOT NULL CHECK (why IN ('unsafe', 'retired')),
            withdrawn_at INTEGER,
            source TEXT NOT NULL,
            learnt_at INTEGER NOT NULL,
            check_sum BLOB NOT NULL CHECK (length(check_sum) = 32),
            PRIMARY KEY (kind, name, certificate)
        ) STRICT, WITHOUT ROWID;
        INSERT INTO withdrawn_keys SELECT * FROM newer;
        DROP TABLE newer;
        UPDATE withdrawn_keys SET why = 'whatever' WHERE learnt_at = 3000;
        UPDATE withdrawn_keys SET check_sum = x'07' WHERE learnt_at = 4000;
        UPDATE withdrawn_keys SET certificate = x'07' WHERE learnt_at = 5000;
        UPDATE key_steps SET version = 3;
        PRAGMA user_version = 3;";
    let mut world = World::new().await;
    let withdrawal = |key: u8, why| KeyWithdrawal {
        key: reference(key),
        why,
        since: None,
        source: KeySource::PublicList,
        learnt_at: Timestamp::from_unix_millis(i64::from(key) * 1000),
    };
    let all = [
        withdrawal(1, WhyWithdrawn::Retired),
        withdrawal(2, WhyWithdrawn::Unsafe),
        withdrawal(3, WhyWithdrawn::Retired),
        withdrawal(4, WhyWithdrawn::Retired),
        withdrawal(5, WhyWithdrawn::Retired),
    ];
    for one in all.clone() {
        world.store.withdraw_key(one).await.unwrap();
    }
    in_both(&mut world, OLDER).await;
    for one in all {
        let found = world.store.key_withdrawal(one.key.clone()).await;
        let found = found.unwrap().expect("it is never forgotten");
        if one.learnt_at.unix_millis() < 3000 {
            assert_eq!(found, one);
        } else {
            assert_eq!(
                (found.why, found.source),
                (WhyWithdrawn::Unsafe, KeySource::Unknown)
            );
        }
    }
    // The new reason can be written there.
    let new = KeyWithdrawal {
        key: KeyRef::smime(&[9; 300], &certified(b"new")),
        ..withdrawal(6, WhyWithdrawn::Other)
    };
    world.store.withdraw_key(new.clone()).await.unwrap();
    let found = world.store.key_withdrawal(new.key.clone()).await.unwrap();
    assert_eq!(found, Some(new));
}

/// Only that something was said of an address can still be seen: then its mail doesn't go out readable, until the user says it again.
#[tokio::test]
async fn what_nobody_can_read_any_more_is_always() {
    let mut world = World::new().await;
    for (name, is_always) in [("mateo", true), ("mateo", false), ("ada", true)] {
        world
            .store
            .always_encrypt(person(name), is_always)
            .await
            .unwrap();
    }
    in_both(&mut world, "UPDATE peer_choices SET number = 5").await;
    assert_eq!(always(&world.store).await, [person("mateo"), person("ada")]);
    world
        .store
        .always_encrypt(person("mateo"), false)
        .await
        .unwrap();
    world.die().await;
    assert_eq!(always(&world.store).await, [person("ada")]);
    assert!(world.is_copy_right().await);
}

/// The database is mended and newer than its copy. Whoever was taken out stays out, unless nobody can tell any more: then mail is
/// rather encrypted.
#[tokio::test]
async fn who_was_taken_out_comes_back_only_in_doubt() {
    for is_lost in [false, true] {
        let mut world = World::new().await;
        asked(&world.store, FIRST).await;
        for name in ["mateo", "ada"] {
            world
                .store
                .always_encrypt(person(name), true)
                .await
                .unwrap();
        }
        let way = world.folder().join("keys.copy.new");
        std::fs::create_dir(&way).unwrap();
        world
            .store
            .always_encrypt(person("mateo"), false)
            .await
            .unwrap();
        // Another address than the one that was written, or something else that has to be mended.
        let spoilt = if is_lost {
            "UPDATE peer_choices SET number = 5"
        } else {
            "UPDATE own_key_forms SET sealed = x'00'"
        };
        spoil(&world.store, spoilt).await;
        std::fs::remove_dir(way).unwrap();
        world.die().await;
        let expected = if is_lost {
            vec![person("mateo"), person("ada")]
        } else {
            vec![person("ada")]
        };
        assert_eq!(always(&world.store).await, expected);
        assert_eq!(world.store.damaged_files().await.unwrap().len(), 1);
    }
}

/// What was said last can't be read, and another file has what was said before it. That doesn't take its place: mail isn't to go out
/// readable for a word that was taken back.
#[tokio::test]
async fn an_older_word_does_not_settle_a_doubt() {
    let mut world = World::new().await;
    let store = world.store.clone();
    store.always_encrypt(person("ada"), true).await.unwrap();
    store.always_encrypt(person("ada"), false).await.unwrap();
    drop(store);
    let older = files(&mut world).await;
    let store = world.store.clone();
    store.always_encrypt(person("ada"), true).await.unwrap();
    drop(store);
    in_both(&mut world, "UPDATE peer_choices SET number = 9").await;
    let newer = files(&mut world).await;
    for (main, copy) in [(&older.main, &newer.main), (&newer.main, &older.main)] {
        let folder = lay(&mut world, main, copy).await;
        world.store = KeyStore::open_in(&folder).await.unwrap();
        assert_eq!(always(&world.store).await, [person("ada")]);
        // Only the user settles it.
        let store = world.store.clone();
        store.always_encrypt(person("ada"), false).await.unwrap();
        drop(store);
        assert_eq!(always(&world.store).await, []);
        world.die().await;
        assert_eq!(always(&world.store).await, []);
    }
}

/// A key was brought in once more here, and on another computer the one from before was removed: it stays, and so does what the user
/// chose for it. Nothing of it goes along with mail because of a removal elsewhere.
#[tokio::test]
async fn what_was_chosen_stays_with_a_key_that_was_brought_in_again() {
    let mut world = World::new().await;
    let (key, from) = asked(&world.store, FIRST).await;
    let stays_here = |choices: &mut KeyChoices| choices.goes_along = false;
    let chosen = world
        .store
        .choose_for_own_key(key, stays_here)
        .await
        .unwrap();
    let before = files(&mut world).await;
    let form = Version {
        version: 2,
        ..FIRST
    }
    .form(KeyKind::OpenPgp);
    let place = Some(NewPassphrase::Asked);
    let again = world.store.bring_into_own_key(key, from, form, place, None);
    again.await.unwrap();
    let here = files(&mut world).await;

    let folder = lay(&mut world, &before.main, &before.copy).await;
    world.store = KeyStore::open_in(&folder).await.unwrap();
    world.store.remove_own_key(key).await.unwrap();
    let there = files(&mut world).await;
    for (main, copy) in [(&here.main, &there.main), (&there.main, &here.main)] {
        let folder = lay(&mut world, main, copy).await;
        world.store = KeyStore::open_in(&folder).await.unwrap();
        let keys = world.store.own_keys().await.unwrap();
        assert_eq!((keys.len(), keys[0].choices), (1, chosen));
        assert!(world.is_copy_right().await);
    }
}
