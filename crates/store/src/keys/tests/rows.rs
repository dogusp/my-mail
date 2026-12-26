//! Single rules for our own keys, and what is and isn't in the files.

use my_mail_system::ours::Precious;

use super::super::sealed::tests::packet_of;
use super::damage::delete_all_damaged;
use super::*;
use crate::Store;
use crate::testing::new_account;

pub(super) const FIRST: Version = Version {
    key: 0,
    version: 1,
    passphrase: 1,
};

pub(super) fn id(added: AddedKey) -> (OwnKeyId, FormId) {
    match added {
        AddedKey::Ready { key, form } | AddedKey::Coming { key, form, .. } => (key, form),
        AddedKey::HereAlready { .. } => panic!("{added:?}"),
    }
}

/// A key the user is asked for the passphrase of.
pub(super) async fn asked(store: &KeyStore, version: Version) -> (OwnKeyId, FormId) {
    let new = new_key(version, NewPassphrase::Asked);
    id(store.add_own_key(new).await.unwrap())
}

#[tokio::test]
async fn a_key_that_can_be_read_does_not_get_onto_the_disk() {
    let world = World::new().await;
    let secret = "<private key in the open>";
    let below = |how: &[u8]| packet_of(7, &[&[4, 0, 0, 0, 1, 27][..], &[7; 32], how].concat());
    let mut open = pgp(b"");
    // The byte that says how the secret part is protected, of the last part.
    let place = open.iter().rposition(|byte| *byte == 253).unwrap();
    open[place] = 0;
    let end = open.len() - secret.len();
    open[end..].copy_from_slice(secret.as_bytes());
    for (key, sealed) in [
        (0, open),
        (0, secret.as_bytes().to_vec()),
        (1, secret.as_bytes().to_vec()),
        (1, pgp(secret.as_bytes())),
        (0, pkcs8(secret.as_bytes())),
        (0, Vec::new()),
        // Behind one that is sealed: a packet nobody expects, and one below it.
        (0, [pgp(b"x"), packet_of(60, secret.as_bytes())].concat()),
        (
            0,
            [pgp(b"x"), below(&[&[0], secret.as_bytes()].concat())].concat(),
        ),
        // Without a cipher.
        (
            0,
            [
                pgp(b"x"),
                below(&[&[254, 0, 3, 8][..], &[1; 25], secret.as_bytes()].concat()),
            ]
            .concat(),
        ),
    ] {
        let mut new = new_key(Version { key, ..FIRST }, NewPassphrase::Asked);
        new.form.sealed.clone_from(&sealed);
        let error = world.store.add_own_key(new).await.unwrap_err();
        assert!(matches!(error, StoreError::KeyNotSealed), "{error:?}");
        assert!(!format!("{error} {error:?}").contains(secret));
        let version = Version {
            key: key + 2,
            ..FIRST
        };
        let (id, from) = match world.look(key + 2).await {
            Some((id, ..)) => (id, world.store.own_key(id).await.unwrap().id),
            None => asked(&world.store, version).await,
        };
        let mut form = version.form(reference(key).kind());
        form.sealed = sealed;
        let changed = world.store.change_own_key(id, from, form, None, None).await;
        assert!(
            matches!(changed, Err(StoreError::KeyNotSealed)),
            "{changed:?}"
        );
    }
    assert!(!world.is_in_a_file(secret));
}

#[tokio::test]
async fn what_is_no_form_of_the_key_is_refused() {
    let world = World::new().await;
    let part = |number| KeyPart {
        name: name(number),
        algorithm: 1,
        is_missing: false,
    };
    let too_many = (0..=1000).map(|_| part(1)).collect();
    let too_large = pkcs8(&vec![7; MAX_KEY]);
    let pgp_form = FIRST.form(KeyKind::OpenPgp);
    let smime_form = Version { key: 1, ..FIRST }.form(KeyKind::Smime);
    for (key, form) in [
        (
            0,
            KeyForm {
                public: Vec::new(),
                ..pgp_form.clone()
            },
        ),
        (
            0,
            KeyForm {
                parts: too_many,
                ..pgp_form.clone()
            },
        ),
        (
            0,
            KeyForm {
                above: vec![certified(b"above")],
                ..pgp_form.clone()
            },
        ),
        // A private key in the place of the public one.
        (
            0,
            KeyForm {
                public: pgp_form.sealed.clone(),
                ..pgp_form.clone()
            },
        ),
        (
            0,
            KeyForm {
                public: others::in_the_open(),
                ..pgp_form
            },
        ),
        (
            1,
            KeyForm {
                public: certificate(3),
                ..smime_form.clone()
            },
        ),
        (
            1,
            KeyForm {
                parts: vec![part(1)],
                ..smime_form.clone()
            },
        ),
        (
            1,
            KeyForm {
                above: vec![vec![1]],
                ..smime_form.clone()
            },
        ),
        (
            1,
            KeyForm {
                sealed: too_large,
                ..smime_form
            },
        ),
    ] {
        let mut new = new_key(Version { key, ..FIRST }, NewPassphrase::Asked);
        new.form = form;
        let error = world.store.add_own_key(new).await.unwrap_err();
        assert!(matches!(error, StoreError::KeyUnfit), "{error:?}");
    }
    assert_eq!(world.store.own_keys().await.unwrap(), []);
}

#[tokio::test]
async fn a_key_comes_back_as_it_was_given() {
    let mut world = World::new().await;
    for key in [0, 1] {
        asked(&world.store, Version { key, ..FIRST }).await;
    }
    world.die().await;
    let keys = world.store.own_keys().await.unwrap();
    assert_eq!(keys.len(), 2);
    for (own, key) in keys.iter().zip([0, 1]) {
        assert_eq!(own.key, reference(key));
        assert_eq!(own.key.name(), &name_of(key));
        assert_eq!(own.added_at, at(key.into()));
        assert_eq!(
            (own.backed_up_at, own.entry, own.withdrawal.as_ref()),
            (None, None, None)
        );
        let addresses = [("also@example.com", false), ("me@example.com", false)];
        assert_eq!(
            own.addresses,
            addresses.map(|(text, used)| (address(text), used))
        );
        // `look` compares the form.
        assert!(world.look(key).await.is_some());
    }
}

#[tokio::test]
async fn a_key_is_here_once() {
    let world = World::new().await;
    let (key, _) = asked(&world.store, FIRST).await;
    let again = new_key(
        Version {
            version: 9,
            ..FIRST
        },
        NewPassphrase::Saved,
    );
    let added = world.store.add_own_key(again).await.unwrap();
    assert_eq!(added, AddedKey::HereAlready { key });
    assert_eq!(world.look(0).await.unwrap().1, FIRST);
    // One that never came to its end gives way, and its entry is to go.
    let coming = |version| {
        new_key(
            Version {
                key: 2,
                version,
                passphrase: 1,
            },
            NewPassphrase::Saved,
        )
    };
    let AddedKey::Coming { entry, form, .. } = world.store.add_own_key(coming(1)).await.unwrap()
    else {
        panic!("it has no passphrase yet")
    };
    let second = world.store.add_own_key(coming(2)).await.unwrap();
    assert_eq!(world.store.own_key_work().await.unwrap().unneeded, [entry]);
    let proved = world.store.own_key_proved(form).await;
    assert!(matches!(proved, Err(StoreError::KeyNotFound)));
    let (_, form) = id(second);
    world.store.own_key_proved(form).await.unwrap();
    world.store.own_key_proved(form).await.unwrap();
    assert_eq!(world.store.own_keys().await.unwrap().len(), 2);
}

#[tokio::test]
async fn one_key_is_used_for_writing_from_an_address() {
    let world = World::new().await;
    let store = &world.store;
    let me = || address("me@example.com");
    let used = || async {
        let keys = store.own_keys().await.unwrap();
        let used = keys
            .iter()
            .filter(|key| key.addresses.contains(&(me(), true)));
        used.map(|key| key.id).collect::<Vec<_>>()
    };
    let (one, _) = asked(store, FIRST).await;
    let (two, _) = asked(store, Version { key: 2, ..FIRST }).await;
    let (certificate, _) = asked(store, Version { key: 1, ..FIRST }).await;
    store.use_own_key(one, me()).await.unwrap();
    assert_eq!(used().await, [one]);
    store.use_own_key(two, me()).await.unwrap();
    store.use_own_key(certificate, me()).await.unwrap();
    // One of each kind.
    assert_eq!(used().await, [certificate, two]);
    let stranger = store.use_own_key(one, address("you@example.com")).await;
    assert!(matches!(stranger, Err(StoreError::KeyUnfit)));
    assert_eq!(used().await, [certificate, two]);
    store.remove_own_key(two).await.unwrap();
    assert_eq!(used().await, [certificate]);
}

#[tokio::test]
async fn a_backup_counts_for_what_was_in_it() {
    let world = World::new().await;
    let store = &world.store;
    let (key, form) = asked(store, FIRST).await;
    let backed_up = || async { store.own_keys().await.unwrap()[0].backed_up_at };
    assert!(store.own_key_backed_up(form, at(50)).await.unwrap());
    assert_eq!(backed_up().await, Some(at(50)));
    let change = |from, version: u32, parts: Vec<(u8, bool)>| {
        let mut new = Version { version, ..FIRST }.form(KeyKind::OpenPgp);
        new.parts
            .extend(parts.into_iter().map(|(number, is_missing)| KeyPart {
                name: name(number),
                algorithm: 25,
                is_missing,
            }));
        store.change_own_key(key, from, new, None, None)
    };
    // Renewed, or with a part that is said to be elsewhere: nothing the backup lacks.
    let (_, second) = id(change(form, 2, vec![(90, true)]).await.unwrap());
    assert_eq!(backed_up().await, Some(at(50)));
    // A backup made of what it no longer is says nothing about what it is.
    assert!(!store.own_key_backed_up(form, at(60)).await.unwrap());
    // Now the part is here, whether it opens something and is named, or only signs.
    let (_, third) = id(change(second, 3, vec![(90, false)]).await.unwrap());
    assert_eq!(backed_up().await, None);
    assert!(store.own_key_backed_up(third, at(70)).await.unwrap());
    let (_, fourth) = id(change(third, 4, vec![(90, false), (91, true)])
        .await
        .unwrap());
    assert_eq!(backed_up().await, Some(at(70)));
    id(change(fourth, 5, vec![(90, false)]).await.unwrap());
    assert_eq!(backed_up().await, None);
}

#[tokio::test]
async fn a_key_that_goes_back_is_still_taken_back() {
    let mut world = World::new().await;
    world.add(FIRST, NewPassphrase::Saved).await.unwrap();
    world.die().await;
    world.start().await.unwrap();
    let (key, ..) = world.look(0).await.unwrap();
    let from = world.store.own_key(key).await.unwrap().id;
    let next = Version {
        version: 2,
        passphrase: 2,
        ..FIRST
    };
    let withdrawal = |of| KeyWithdrawal {
        key: reference(of),
        why: WhyWithdrawn::Unsafe,
        since: Some(at(3)),
        source: KeySource::Own,
        learnt_at: at(4),
    };
    let change = |of| {
        let form = next.form(KeyKind::OpenPgp);
        let saved = Some(NewPassphrase::Saved);
        world
            .store
            .change_own_key(key, from, form, saved, Some(withdrawal(of)))
    };
    // Of another key: nothing is changed.
    assert!(matches!(change(2).await, Err(StoreError::KeyUnfit)));
    assert_eq!(
        world.store.key_withdrawal(reference(2)).await.unwrap(),
        None
    );
    let AddedKey::Coming { form, entry, .. } = change(0).await.unwrap() else {
        panic!("it has no passphrase yet")
    };
    world.keyring.mood = Mood::Forgetful;
    world.keyring.save(entry, 2).unwrap();
    world.store.own_key_proved(form).await.unwrap();
    // Since this start it proves nothing.
    let early = world.store.own_key_lasted(form).await;
    assert!(matches!(early, Err(StoreError::KeyChanged)));
    world.die().await;
    world.start().await.unwrap();
    assert_eq!(world.look(0).await.unwrap().1, FIRST);
    let own = world.store.own_keys().await.unwrap().remove(0);
    assert_eq!(own.withdrawal, Some(withdrawal(0)));
    world.remove(key).await.unwrap();
    let kept = world.store.key_withdrawal(reference(0)).await.unwrap();
    assert_eq!(kept, Some(withdrawal(0)));
}

/// Two changes in one run, and only the last was not kept: the one before it is the key, not the oldest. If that isn't kept
/// either, it is the oldest.
#[tokio::test]
async fn a_key_goes_back_no_further_than_it_must() {
    for (second_mood, expected) in [(Mood::Good, 2), (Mood::Forgetful, 1)] {
        let mut world = World::new().await;
        world.add(FIRST, NewPassphrase::Saved).await.unwrap();
        let (key, ..) = world.look(0).await.unwrap();
        for (version, mood) in [(2, second_mood), (3, Mood::Forgetful)] {
            world.keyring.mood = mood;
            let next = Version {
                version,
                passphrase: version,
                ..FIRST
            };
            let told = world.change(key, next, Some(NewPassphrase::Saved)).await;
            assert_eq!(told.unwrap(), Told::Saved);
        }
        world.die().await;
        world.start().await.unwrap();
        let (_, version, opens) = world.look(0).await.unwrap();
        assert!(opens && version.version == expected, "{version:?}");
        world.assert_no_loose_ends().await;
    }
}

#[tokio::test]
async fn a_form_does_only_what_its_role_allows() {
    let world = World::new().await;
    let store = &world.store;
    let changed = |result| matches!(result, Err(StoreError::KeyChanged));
    let not_found = |result| matches!(result, Err(StoreError::KeyNotFound));
    let (key, first) = asked(store, FIRST).await;
    // It was nothing before.
    let other = FormId([7; 16]);
    assert!(not_found(store.own_key_went_back(first, other).await));
    assert!(changed(store.own_key_failed(first).await));
    let form = Version {
        version: 2,
        ..FIRST
    }
    .form(KeyKind::OpenPgp);
    let (_, second) = id(store
        .change_own_key(key, first, form, None, None)
        .await
        .unwrap());
    for old in [
        store.own_key_proved(first).await,
        store.own_key_failed(first).await,
        store.own_key_lasted(first).await.map(drop),
        store.own_key_went_back(first, second).await,
    ] {
        assert!(changed(old));
    }
    // Somebody made this from what the key was: the change since then would be lost.
    let form = Version {
        version: 3,
        ..FIRST
    }
    .form(KeyKind::OpenPgp);
    let late = store.change_own_key(key, first, form, None, None).await;
    assert!(changed(late.map(drop)));
    store.own_key_went_back(second, first).await.unwrap();
    assert_eq!(world.look(0).await.unwrap().1, FIRST);
    // It is still here, as another computer may open it.
    assert!(changed(store.own_key_failed(second).await));
    // One that is only coming is nothing to go back to.
    let form = FIRST.form(KeyKind::OpenPgp);
    let saved = Some(NewPassphrase::Saved);
    let coming = store.change_own_key(key, first, form, saved, None).await;
    let AddedKey::Coming { form: coming, .. } = coming.unwrap() else {
        panic!("it has no passphrase yet")
    };
    assert!(changed(store.own_key_went_back(first, coming).await));
    store.own_key_failed(coming).await.unwrap();
    store.remove_own_key(key).await.unwrap();
    assert!(not_found(store.remove_own_key(key).await));
    assert!(not_found(store.own_key_lasted(first).await.map(drop)));
    let form = FIRST.form(KeyKind::OpenPgp);
    let gone = store.change_own_key(key, first, form, None, None).await;
    assert!(not_found(gone.map(drop)));
}

#[tokio::test]
async fn an_entry_a_key_needs_is_not_forgotten() {
    let mut world = World::new().await;
    world.add(FIRST, NewPassphrase::Saved).await.unwrap();
    let entry = world.store.own_keys().await.unwrap()[0].entry.unwrap();
    world.store.key_entry_is_gone(entry).await.unwrap();
    assert_eq!(world.store.own_keys().await.unwrap()[0].entry, Some(entry));
    // Its text says nothing about the key.
    let text = entry.to_string();
    assert!(text.len() == 32 && text.bytes().all(|byte| byte.is_ascii_hexdigit()));
}

/// Neither an account that goes nor the loss of the mail's whole database takes a key with it.
#[tokio::test]
async fn keys_do_not_go_with_the_mail() {
    let mut world = World::new().await;
    let me = address("user1@example.com");
    let mut new = new_key(FIRST, NewPassphrase::Asked);
    new.addresses = vec![me.clone()];
    let (key, _) = id(world.store.add_own_key(new).await.unwrap());
    world.store.use_own_key(key, me).await.unwrap();
    let before = world.store.own_keys().await.unwrap();
    // Both live in one directory, and each keeps to its own file.
    let mail = Store::open(world.folder()).await.unwrap();
    let account = mail.add_account(new_account(1)).await.unwrap().id;
    mail.set_removal_pending(account, true).await.unwrap();
    mail.remove_account(account).await.unwrap();
    assert_eq!(world.store.own_keys().await.unwrap(), before);
    let file = mail.path().to_owned();
    mail.close().await.unwrap();
    std::fs::remove_file(file).unwrap();
    world.die().await;
    assert_eq!(world.store.own_keys().await.unwrap(), before);
}

/// Not in the database, not in its log, also when what replaced it is of the same size.
#[tokio::test]
async fn nothing_of_what_is_gone_is_left_in_a_file() {
    let mut world = World::new().await;
    let versions: Vec<Version> = (1..=4)
        .map(|version| Version {
            version,
            passphrase: version,
            ..FIRST
        })
        .collect();
    asked(&world.store, versions[0]).await;
    for pair in versions.windows(2) {
        let (key, ..) = world.look(0).await.unwrap();
        let place = Some(NewPassphrase::Asked);
        world.change(key, pair[1], place).await.unwrap();
        assert!(world.is_in_a_file(&pair[0].text()), "it is kept for now");
        world.die().await;
        world.start().await.unwrap();
        assert!(!world.is_in_a_file(&pair[0].text()));
        assert!(world.is_in_a_file(&pair[1].text()));
    }
    let (key, ..) = world.look(0).await.unwrap();
    world.store.remove_own_key(key).await.unwrap();
    assert!(!world.is_in_a_file("<private key"));
}

/// The database is one that was written as a copy: every row once, and where SQLite moved one from page to page while it wrote, something of
/// it may be left. In which order they are written is by chance, and with these lengths about every second one had it.
#[tokio::test]
async fn nothing_of_what_goes_is_left_in_a_file_that_was_made_anew() {
    for length in (1400..2200).step_by(70) {
        let mut world = World::new().await;
        let [long, short] = [900, 1].map(|version| Version {
            version,
            passphrase: version,
            ..FIRST
        });
        let (key, from) = asked(&world.store, long).await;
        let mut form = short.form(KeyKind::OpenPgp);
        form.public = public(&vec![7; length]);
        let place = Some(NewPassphrase::Asked);
        let changed = world.store.change_own_key(key, from, form, place, None);
        changed.await.unwrap();
        let old = restored::files(&mut world).await;
        let folder = restored::lay(&mut world, &old.copy, &old.copy).await;
        world.store = KeyStore::open_in(&folder).await.unwrap();
        world.start().await.unwrap();
        assert!(!world.is_in_a_file(&long.text()), "{length}");
        assert!(world.is_in_a_file(&short.text()));
    }
}

/// While somebody reads the log can't be emptied. It is at the next start.
#[tokio::test]
async fn a_log_in_use_is_emptied_later() {
    let mut world = World::new().await;
    let (key, _) = asked(&world.store, FIRST).await;
    let reader = Connection::open(world.folder().join("keys.db")).unwrap();
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM own_keys;")
        .unwrap();
    let started = std::time::Instant::now();
    world.store.remove_own_key(key).await.unwrap();
    // Nobody waits for the reader, and the next one waits for another writer as before.
    assert!(started.elapsed() < crate::database::BUSY_TIMEOUT / 2);
    let timeout = world.store.call(|connection, _| {
        Ok(connection
            .pragma_query_value(None, "busy_timeout", |row| row.get::<_, i64>(0))
            .unwrap())
    });
    assert_eq!(
        timeout.await.unwrap(),
        i64::try_from(crate::database::BUSY_TIMEOUT.as_millis()).unwrap()
    );
    assert_eq!(world.store.own_keys().await.unwrap(), []);
    assert!(world.is_in_a_file("<private key"));
    let has_remains = async |world: &World| {
        let read = world
            .store
            .step(|db| db.first("SELECT has_remains FROM key_steps", [], |row| row.get(0)));
        read.await.unwrap().unwrap()
    };
    assert!(has_remains(&world).await);
    drop(reader);
    world.die().await;
    assert!(!has_remains(&world).await);
    world.start().await.unwrap();
    assert!(!world.is_in_a_file("<private key"));
}

#[tokio::test]
async fn the_database_of_the_keys_is_careful_all_the_time() {
    let world = World::new().await;
    let (key, _) = asked(&world.store, FIRST).await;
    world.store.remove_own_key(key).await.unwrap();
    // On the disk when it is answered, written over when it is deleted, and every trigger asked.
    for (name, value) in [
        ("synchronous", 2),
        ("secure_delete", 1),
        ("recursive_triggers", 1),
        ("foreign_keys", 1),
    ] {
        let set = world.store.call(move |connection, _| {
            Ok(connection
                .pragma_query_value(None, name, |row| row.get::<_, i64>(0))
                .unwrap())
        });
        assert_eq!(set.await.unwrap(), value, "{name}");
    }
}

/// Runs this past every rule of the tables, as a disk that fails would.
pub(super) async fn spoil(store: &KeyStore, sql: &'static str) {
    let spoiled = store.call(move |connection, _| {
        connection
            .execute_batch(&format!(
                "PRAGMA ignore_check_constraints = ON; {sql}; PRAGMA ignore_check_constraints = OFF;"
            ))
            .unwrap();
        Ok(())
    });
    spoiled.await.unwrap();
}

/// Every column of a form: the key is named, the other goes on, and a backup puts it right.
#[tokio::test]
async fn a_key_that_can_not_be_read_is_named_and_the_others_go_on() {
    for (number, sql) in [
        (
            1,
            "UPDATE own_key_forms SET above = x'300501' WHERE key_id = (SELECT id FROM own_keys WHERE kind = 'smime')",
        ),
        (
            0,
            "UPDATE own_key_forms SET sealed = CAST(sealed || x'00' AS BLOB) WHERE key_id = (SELECT id FROM own_keys WHERE kind = 'openpgp')",
        ),
        (
            0,
            "UPDATE own_key_forms SET entry_id = NULL, public = CAST(public || x'00' AS BLOB) WHERE key_id = (SELECT id FROM own_keys WHERE kind = 'openpgp')",
        ),
        (
            0,
            "UPDATE own_key_forms SET parts = zeroblob(length(parts)) WHERE kind = 'openpgp'",
        ),
        (
            0,
            "UPDATE own_key_forms SET parts = CAST(x'10' || parts AS BLOB) WHERE kind = 'openpgp'",
        ),
        (
            0,
            "UPDATE own_key_forms SET parts = x'' WHERE kind = 'openpgp'",
        ),
    ] {
        let world = World::new().await;
        let store = &world.store;
        for key in [0, 1] {
            let (key, _) = asked(store, Version { key, ..FIRST }).await;
            store
                .use_own_key(key, address("me@example.com"))
                .await
                .unwrap();
        }
        spoil(store, sql).await;
        // In the copy too, or the next change would take it from there.
        let copy = Connection::open(world.folder().join(file::COPY)).unwrap();
        copy.execute_batch(&format!("PRAGMA ignore_check_constraints = ON; {sql}"))
            .unwrap();
        drop(copy);
        let keys = store.own_keys().await.unwrap();
        assert_eq!(keys.len(), 2);
        for own in &keys {
            let is_damaged = own.key == reference(number);
            assert_eq!(own.is_damaged, is_damaged, "{sql}");
            assert!(own.addresses.contains(&(address("me@example.com"), true)));
            let read = store.own_key(own.id).await;
            if is_damaged {
                let error = read.unwrap_err();
                assert!(
                    matches!(&error, StoreError::KeyDamaged(name) if *name == name_of(number)),
                    "{error:?}"
                );
                assert!(!error.suggests_moving_aside());
            } else {
                read.unwrap();
            }
        }
        store.own_key_work().await.unwrap();
        // The backup takes its place, with what the user had chosen for it. If its passphrase can't be kept, it stays named.
        let backup = Version {
            key: number,
            version: 5,
            passphrase: 5,
        };
        let (id, form) = id(store
            .add_own_key(new_key(backup, NewPassphrase::Saved))
            .await
            .unwrap());
        assert!(keys.iter().any(|own| own.id == id));
        store.own_key_failed(form).await.unwrap();
        let still = store.own_keys().await.unwrap();
        assert!(
            still
                .iter()
                .any(|own| own.key == reference(number) && own.is_damaged)
        );
        assert!(matches!(
            store.own_key(id).await,
            Err(StoreError::KeyDamaged(_))
        ));
        asked(store, backup).await;
        assert_eq!(world.look(number).await.unwrap().1, backup);
        let whole = store.own_keys().await.unwrap();
        assert!(whole.iter().all(
            |own| !own.is_damaged && own.addresses.contains(&(address("me@example.com"), true))
        ));
    }
}

/// Without its name nothing can be said of a key but in the log; the others go on.
#[tokio::test]
async fn a_key_without_a_name_does_not_hide_the_others() {
    let world = World::new().await;
    for key in [0, 1] {
        asked(&world.store, Version { key, ..FIRST }).await;
    }
    spoil(
        &world.store,
        "UPDATE own_keys SET name = x'00' WHERE kind = 'smime'",
    )
    .await;
    assert_eq!(world.store.own_keys().await.unwrap().len(), 1);
    assert!(world.look(0).await.unwrap().2);
}

#[test]
fn addresses_are_taken_only_as_they_are_compared() {
    for right in [
        "me@example.com",
        "a.b+c@xn--bcher-kva.example",
        "\u{fc}@example.com",
    ] {
        assert_eq!(address(right).as_str(), right);
    }
    let long = format!("{}@example.com", "a".repeat(320));
    for wrong in [
        "",
        "me",
        "@example.com",
        "me@",
        "Me@example.com",
        "me@Example.com",
        "me@b\u{fc}cher.example",
        "m e@example.com",
        "a@b@example.com",
        "me\n@example.com",
        &long,
    ] {
        assert_eq!(wrong.parse::<KeyAddress>(), Err(NotAKeyAddress), "{wrong}");
    }
}

#[test]
fn a_check_sum_knows_where_each_part_ends() {
    let sum = check_sum(&[b"ab", b"c"]);
    assert_eq!(sum, check_sum(&[b"ab", b"c"]));
    for other in [&[&b"a"[..], b"bc"][..], &[b"abc"], &[b"ab", b"c", b""]] {
        assert_ne!(sum, check_sum(other));
    }
}

#[test]
fn names_and_forms_are_not_shown() {
    assert!(KeyName::new(&[1; 15]).is_none() && KeyName::new(&[1; 65]).is_none());
    assert_eq!(KeyName::new(&[1; 20]).unwrap().as_bytes(), [1; 20]);
    let new = new_key(FIRST, NewPassphrase::Asked);
    let shown = format!("{new:?}");
    // The hash of a certificate is as good as the certificate.
    let certificate = format!("{:?}", reference(1));
    assert_eq!(certificate, "KeyRef(Smime, ..)");
    assert!(
        !shown.contains("example.com") && !shown.contains("[0, 0") && shown.len() < 700,
        "{shown}"
    );
}

/// The same in the database and in its copy, and then a start.
async fn spoil_both(world: &mut World, sql: &'static str) {
    spoil(&world.store, sql).await;
    let copy = Connection::open(world.folder().join(file::COPY)).unwrap();
    copy.execute_batch(sql).unwrap();
    drop(copy);
    world.die().await;
}

async fn count_of_forms(world: &World) -> u32 {
    let count = world.store.call(|connection, path| {
        Db::new(connection, path).count("SELECT count(*) FROM own_key_forms", [])
    });
    count.await.unwrap()
}

#[tokio::test]
async fn what_a_key_was_before_is_named_from_the_newest_on() {
    let mut world = World::new().await;
    world.add(FIRST, NewPassphrase::Saved).await.unwrap();
    let (key, ..) = world.look(0).await.unwrap();
    let next = |version| Version { version, ..FIRST };
    for version in [2, 3] {
        world.change(key, next(version), None).await.unwrap();
    }
    world.die().await;
    let form = async |version| {
        let number = world.store.call(move |connection, path| {
            Db::new(connection, path).first(
                "SELECT id FROM own_key_forms ORDER BY number LIMIT 1 OFFSET ?1 - 1",
                [version],
                |row| row.get::<_, FormId>(0),
            )
        });
        number.await.unwrap().unwrap()
    };
    let [one, two, three] = [form(1).await, form(2).await, form(3).await];
    let work = async || world.store.own_key_work().await.unwrap().unproven;
    let is = |form, others: &[FormId]| UnprovenKey {
        key,
        form,
        others: others.to_vec(),
    };
    assert_eq!(work().await, [is(three, &[two, one])]);
    // Nothing goes: each is there to be tried again.
    world.store.own_key_went_back(three, two).await.unwrap();
    assert_eq!(world.look(0).await, Some((key, next(2), true)));
    assert_eq!(work().await, [is(two, &[three, one])]);
    world.store.own_key_went_back(two, one).await.unwrap();
    assert_eq!(world.look(0).await, Some((key, FIRST, true)));
    assert_eq!(work().await, [is(one, &[two, three])]);
    assert_eq!(world.store.own_key_lasted(one).await.unwrap(), one);
    assert_eq!(work().await, []);
}

/// Whoever says that the passphrase of a key in use is gone is not believed: it would never be deleted with the key.
#[tokio::test]
async fn an_entry_a_key_needs_goes_with_the_key() {
    let mut world = World::new().await;
    world.add(FIRST, NewPassphrase::Saved).await.unwrap();
    let (key, ..) = world.look(0).await.unwrap();
    let entry = world.store.own_key(key).await.unwrap().entry.unwrap();
    world.store.key_entry_is_gone(entry).await.unwrap();
    world.store.remove_own_key(key).await.unwrap();
    let work = world.store.own_key_work().await.unwrap();
    assert_eq!(work.unneeded, [entry]);
}

/// All that is left of a key is its name. The backup that is brought in fails, and it is still said that there was one.
#[tokio::test]
async fn a_backup_that_fails_leaves_the_name() {
    let mut world = World::new().await;
    world.add(FIRST, NewPassphrase::Saved).await.unwrap();
    let (key, ..) = world.look(0).await.unwrap();
    let before = world.store.own_keys().await.unwrap();
    spoil_both(&mut world, "DELETE FROM own_key_forms").await;
    let new = new_key(FIRST, NewPassphrase::Saved);
    let (_, form) = id(world.store.add_own_key(new).await.unwrap());
    world.store.own_key_failed(form).await.unwrap();
    let keys = world.store.own_keys().await.unwrap();
    assert!(matches!(&keys[..], [own] if own.id == key && own.is_damaged));
    assert_eq!(keys[0].addresses, before[0].addresses);
}

/// A key may be changed into one that has less. Then what it was before stays: only the user's own removal takes a private part away.
#[tokio::test]
async fn a_form_with_more_stays_beside_what_was_made_of_it() {
    let mut world = World::new().await;
    let (key, from) = asked(&world.store, FIRST).await;
    let next = Version {
        version: 2,
        ..FIRST
    };
    let mut form = next.form(KeyKind::OpenPgp);
    form.parts[0].is_missing = true;
    let changed = world.store.change_own_key(key, from, form, None, None);
    changed.await.unwrap();
    world.die().await;
    assert_eq!(count_of_forms(&world).await, 2);
    world.start().await.unwrap();
    assert_eq!(count_of_forms(&world).await, 2);
    let work = world.store.own_key_work().await.unwrap();
    assert_eq!(work.beside, [BesideForm { key, form: from }]);
    world.store.remove_own_key(key).await.unwrap();
    assert!(!world.is_in_a_file(&FIRST.text()));
}

/// Two forms had the same passphrase, and the first of them is gone. The other can't be read any more, but it was there: a file from
/// before the damage may bring it back.
#[tokio::test]
async fn a_passphrase_stays_for_a_form_that_can_not_be_read() {
    let mut world = World::new().await;
    world.add(FIRST, NewPassphrase::Saved).await.unwrap();
    let (key, ..) = world.look(0).await.unwrap();
    let next = Version {
        version: 2,
        ..FIRST
    };
    world.change(key, next, None).await.unwrap();
    world.die().await;
    world.start().await.unwrap();
    assert_eq!(count_of_forms(&world).await, 1);
    spoil_both(&mut world, "UPDATE own_key_forms SET entry_id = NULL").await;
    let work = world.store.own_key_work().await.unwrap();
    assert_eq!(work.unneeded, []);
}

/// It was removed, and is brought in again: from where it is written with is a new choice.
#[tokio::test]
async fn a_key_that_comes_again_is_not_used_by_itself() {
    let world = World::new().await;
    let is_used = async || {
        let keys = world.store.own_keys().await.unwrap();
        keys[0].addresses.iter().any(|(_, is_used)| *is_used)
    };
    let (key, _) = asked(&world.store, FIRST).await;
    let address = world.store.own_keys().await.unwrap()[0].addresses[0]
        .0
        .clone();
    assert!(!is_used().await);
    world.store.use_own_key(key, address).await.unwrap();
    assert!(is_used().await);
    world.store.remove_own_key(key).await.unwrap();
    asked(&world.store, FIRST).await;
    assert!(!is_used().await);
}

/// Who removes my-mail deletes by the names in [`Beside`]: everything of the keys is in their folder, with a name that is known as ours.
/// Nothing stands beside the mail but that folder, and nobody else may look into it. A link in its place is refused.
#[tokio::test]
async fn everything_of_the_keys_is_in_a_folder_of_their_own() {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("my-mail");
    let store = KeyStore::open(&data).await.unwrap();
    let names = |folder: &Path| -> Vec<String> {
        let all = std::fs::read_dir(folder).unwrap();
        all.map(|one| one.unwrap().file_name().into_string().unwrap())
            .collect()
    };
    assert_eq!(names(&data), ["keys"]);
    let folder = Beside::Keys.below(&data);
    assert_eq!(store.path(), folder.join(file::FILE));
    store.close().await.unwrap();
    // One damaged file, so that one is kept, too.
    damage::damage(&folder.join(file::FILE), 1, damage::How::Zeros);
    let store = KeyStore::open(&data).await.unwrap();
    assert_eq!(store.damaged_files().await.unwrap().len(), 1);
    let all = names(&folder);
    assert!(
        all.len() > 4 && all.iter().all(|name| file::is_name(name)),
        "{all:?}"
    );
    for not_ours in ["mail.db", "notes.txt", "keys", "keys./../x", "keys.db."] {
        assert!(!file::is_name(not_ours), "{not_ours}");
    }
    store.close().await.unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::{PermissionsExt as _, symlink};
        let rights = std::fs::metadata(&folder).unwrap().permissions().mode();
        assert_eq!(rights & 0o777, 0o700);
        let elsewhere = directory.path().join("elsewhere");
        std::fs::rename(&folder, &elsewhere).unwrap();
        symlink(&elsewhere, &folder).unwrap();
        let refused = KeyStore::open(&data).await;
        assert!(matches!(refused, Err(StoreError::SymbolicLink { .. })));
    }
}

/// A removal of my-mail asks whether there is a key of the user's, and does no harm to one that stays.
#[tokio::test]
async fn whether_a_key_of_ones_own_is_here_is_known_without_opening_the_store() {
    let mut world = World::new().await;
    let folder = world.folder();
    world.store.clone().close().await.unwrap();
    assert_eq!(
        has_own_keys(&folder),
        Precious::None,
        "nothing was ever saved"
    );
    assert_eq!(has_own_keys(&folder.join("elsewhere")), Precious::None);
    let nowhere = folder.join("elsewhere").join("keys");
    assert_eq!(has_own_keys(&nowhere), Precious::None);
    #[cfg(unix)]
    {
        // The way there leads over a link, as `/home` on some systems.
        let links = tempfile::tempdir().unwrap();
        let home = links.path().join("home");
        std::os::unix::fs::symlink(folder.parent().unwrap(), &home).unwrap();
        let there = home.join(folder.file_name().unwrap());
        assert_eq!(has_own_keys(&there), Precious::None);
    }

    world.store = KeyStore::open_in(&folder).await.unwrap();
    let theirs = others::new_peer(1, 1, None, 0, 5);
    world.store.keep_peer_key(theirs).await.unwrap();
    // Also in a log that nobody took in, as after a crash.
    world.die().await;
    let folder = world.folder();
    world.store.clone().close().await.unwrap();
    assert_eq!(
        has_own_keys(&folder),
        Precious::None,
        "somebody else's comes again"
    );

    world.store = KeyStore::open_in(&folder).await.unwrap();
    let (key, _) = asked(&world.store, FIRST).await;
    world.store.clone().close().await.unwrap();
    assert_eq!(has_own_keys(&folder), Precious::There);
    for alone in [file::FILE, file::COPY] {
        let other = world.directory.path().join(alone);
        std::fs::create_dir(&other).unwrap();
        std::fs::copy(folder.join(alone), other.join(alone)).unwrap();
        assert_eq!(has_own_keys(&other), Precious::There, "{alone}");
    }
    // One that can be read says it for all.
    std::fs::write(folder.join("keys.damaged-1.db"), b"?").unwrap();
    assert_eq!(has_own_keys(&folder), Precious::There);
    std::fs::remove_file(folder.join("keys.damaged-1.db")).unwrap();
    world.store = KeyStore::open_in(&folder).await.unwrap();
    assert_eq!(world.store.own_keys().await.unwrap()[0].id, key);
    world.store.remove_own_key(key).await.unwrap();
    world.store.clone().close().await.unwrap();
    assert_eq!(has_own_keys(&folder), Precious::None, "it was removed");
    // A page of zeros is a table without rows for SQLite, or none at all.
    let bytes = std::fs::read(folder.join(file::FILE)).unwrap();
    for page in 1..bytes.len() / 4096 {
        let mut damaged = bytes.clone();
        damaged[page * 4096..][..4096].fill(0);
        std::fs::write(folder.join(file::FILE), damaged).unwrap();
        assert_eq!(has_own_keys(&folder), Precious::Unknown, "page {page}");
    }
}

/// Before anything was released my-mail kept the keys beside the mail. They are left alone, whatever is done with those in the folder.
#[tokio::test]
async fn keys_beside_the_mail_are_not_touched() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("my-mail");
    let old = KeyStore::open_in(&data).await.unwrap();
    asked(&old, FIRST).await;
    old.close().await.unwrap();
    std::fs::write(data.join("keys.damaged-1.db"), b"kept").unwrap();
    let beside = || {
        let all = std::fs::read_dir(&data)
            .unwrap()
            .map(|file| file.unwrap().path());
        let files = all.filter(|path| path.is_file());
        files
            .map(|path| (std::fs::read(&path).unwrap(), path))
            .collect::<std::collections::BTreeSet<_>>()
    };
    let before = beside();
    assert!(before.len() >= 4);
    for _ in 0..2 {
        let new = KeyStore::open(&data).await.unwrap();
        let (key, _) = asked(&new, FIRST).await;
        new.remove_own_key(key).await.unwrap();
        delete_all_damaged(&new).await;
        new.close().await.unwrap();
        assert_eq!(before, beside());
    }
    let old = KeyStore::open_in(&data).await.unwrap();
    assert_eq!(old.own_keys().await.unwrap().len(), 1);
}
