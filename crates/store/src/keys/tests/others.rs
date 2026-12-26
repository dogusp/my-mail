//! The keys of others: a history made up at random against a plain model, and what no history may do.

use std::collections::BTreeSet;

use super::super::sealed::tests::packet_of;

use proptest::prelude::*;

use super::*;

/// The form of a private key that anybody can read.
pub(super) fn in_the_open() -> Vec<u8> {
    let key = [
        &[4, 0, 0, 0, 1, 27][..],
        &[7; 32],
        &[0],
        b"PRIVATE-KEY-IN-THE-OPEN",
    ]
    .concat();
    packet_of(5, &key)
}

const PEOPLE: [&str; 2] = ["mateo@example.com", "ines@example.org"];

pub(super) fn new_peer(
    key: u8,
    version: u32,
    from: Option<i64>,
    person: usize,
    second: i64,
) -> NewPeerKey {
    let key_ref = reference(key);
    let public = match key_ref.kind() {
        KeyKind::OpenPgp => public(format!("public {key} v{version}").as_bytes()),
        KeyKind::Smime => certificate(key),
    };
    NewPeerKey {
        above: match key_ref.kind() {
            KeyKind::OpenPgp => Vec::new(),
            KeyKind::Smime => vec![certified(b"above")],
        },
        key: key_ref,
        public,
        from,
        addresses: vec![address(PEOPLE[person])],
        source: KeySource::Mail,
        at: at(second),
    }
}

fn withdrawal(key: u8, why: WhyWithdrawn, second: i64) -> KeyWithdrawal {
    KeyWithdrawal {
        key: reference(key),
        why,
        since: (second % 2 == 0).then(|| at(1000 - second)),
        source: KeySource::PublicList,
        learnt_at: at(second),
    }
}

#[derive(Debug, Clone, Copy)]
enum Act {
    Keep(u8, usize),
    Outdated(u8),
    See(u8, usize),
    Say(u8, usize, KeyWord),
    Remove(u8),
    Withdraw(u8, WhyWithdrawn),
    Restart,
}

fn act() -> impl Strategy<Value = Act> {
    let key = 0_u8..3;
    let person = 0..PEOPLE.len();
    let word = prop_oneof![
        Just(KeyWord::Nothing),
        Just(KeyWord::Same),
        Just(KeyWord::Other)
    ];
    let why = prop_oneof![
        Just(WhyWithdrawn::Unsafe),
        Just(WhyWithdrawn::Other),
        Just(WhyWithdrawn::Retired)
    ];
    prop_oneof![
        4 => (key.clone(), person.clone()).prop_map(|(key, person)| Act::Keep(key, person)),
        1 => key.clone().prop_map(Act::Outdated),
        2 => (key.clone(), person.clone()).prop_map(|(key, person)| Act::See(key, person)),
        3 => (key.clone(), person, word).prop_map(|(key, person, word)| Act::Say(key, person, word)),
        2 => key.clone().prop_map(Act::Remove),
        2 => (key, why).prop_map(|(key, why)| Act::Withdraw(key, why)),
        1 => Just(Act::Restart),
    ]
}

/// What a record is to say: first seen, last seen, the word and when it was said.
type Seen = (i64, i64, KeyWord, Option<i64>);

#[derive(Default)]
struct Model {
    /// The public half, where the revision was, and when it was seen first.
    keys: BTreeMap<u8, (Vec<u8>, i64, i64)>,
    records: BTreeMap<(usize, u8), Seen>,
    withdrawn: BTreeMap<u8, KeyWithdrawal>,
}

impl Model {
    fn see(&mut self, person: usize, key: u8, second: i64) {
        let seen =
            self.records
                .entry((person, key))
                .or_insert((second, second, KeyWord::Nothing, None));
        seen.1 = second;
    }

    async fn act(&mut self, all: &mut World, act: Act, second: i64) {
        let store = all.store.clone();
        let not_found = |result| matches!(result, Err(StoreError::KeyNotFound));
        match act {
            Act::Keep(key, person) => {
                let from = self.keys.get(&key).map(|known| known.1);
                let version = u32::try_from(second).unwrap();
                let new = new_peer(key, version, from, person, second);
                let Kept::Here(revision) = store.keep_peer_key(new.clone()).await.unwrap() else {
                    panic!("there is room")
                };
                assert_ne!(Some(revision), from);
                let first = self.keys.get(&key).map_or(second, |known| known.2);
                self.keys.insert(key, (new.public, revision, first));
                self.see(person, key, second);
            }
            Act::Outdated(key) => {
                // As if there were none, or another than there is: nothing is written.
                let from = (!self.keys.contains_key(&key)).then_some(1);
                let result = store.keep_peer_key(new_peer(key, 0, from, 0, second)).await;
                assert!(matches!(result, Err(StoreError::KeyChanged)), "{result:?}");
            }
            Act::See(key, person) => {
                let source = KeySource::Domain;
                let seen = store
                    .peer_key_seen(address(PEOPLE[person]), reference(key), source, at(second))
                    .await;
                if self.keys.contains_key(&key) {
                    assert_eq!(seen.unwrap(), Kept::Here(()));
                    self.see(person, key, second);
                } else {
                    // It is to be kept first. What was noted of it is kept up.
                    assert!(matches!(seen, Err(StoreError::KeyNotFound)));
                    if self.records.contains_key(&(person, key)) {
                        self.see(person, key, second);
                    }
                }
            }
            Act::Say(key, person, word) => {
                let said = store
                    .say_of_peer_key(address(PEOPLE[person]), reference(key), word, at(second))
                    .await;
                match self.records.get_mut(&(person, key)) {
                    Some(seen) => {
                        said.unwrap();
                        seen.2 = word;
                        seen.3 = (word != KeyWord::Nothing).then_some(second);
                    }
                    None => assert!(not_found(said)),
                }
            }
            Act::Remove(key) => {
                let removed = store.remove_peer_key(reference(key)).await;
                if self.keys.remove(&key).is_some() {
                    removed.unwrap();
                    self.records
                        .retain(|(_, of), seen| *of != key || seen.2 == KeyWord::Other);
                } else {
                    assert!(not_found(removed));
                }
            }
            Act::Withdraw(key, why) => {
                let new = withdrawal(key, why, second);
                store.withdraw_key(new.clone()).await.unwrap();
                let known = self.withdrawn.entry(key).or_insert_with(|| new.clone());
                let rank = |why| match why {
                    WhyWithdrawn::Retired => 0,
                    WhyWithdrawn::Other => 1,
                    WhyWithdrawn::Unsafe => 2,
                };
                let is_worse = rank(why) > rank(known.why);
                let is_earlier = known.why == why
                    && new
                        .since
                        .is_some_and(|new| known.since.is_none_or(|known| new < known));
                if is_worse || is_earlier {
                    *known = new;
                }
            }
            Act::Restart => all.die().await,
        }
    }

    async fn compare(&self, store: &KeyStore) {
        for key in 0..3 {
            let kept = store.peer_key(reference(key)).await.unwrap();
            let known = kept
                .as_ref()
                .map(|kept| (kept.public.clone(), kept.revision, kept.first_seen));
            let expected = self.keys.get(&key).cloned();
            let expected = expected.map(|(public, revision, first)| (public, revision, at(first)));
            assert_eq!(known, expected);
            let withdrawn = store.key_withdrawal(reference(key)).await.unwrap();
            assert_eq!(withdrawn.as_ref(), self.withdrawn.get(&key));
            if let Some(kept) = kept {
                assert_eq!(kept.withdrawal, withdrawn);
                assert_eq!(kept.above.len(), usize::from(key % 2 == 1));
            }
        }
        let mut seen: Vec<(String, KeyName, Seen)> = Vec::new();
        for record in store.peer_records(None).await.unwrap() {
            let second = |at: Timestamp| at.unix_millis() / 1000;
            seen.push((
                record.address.as_str().to_owned(),
                record.name,
                (
                    second(record.first_seen),
                    second(record.last_seen),
                    record.found,
                    record.found_at.map(second),
                ),
            ));
        }
        seen.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
        let mut expected: Vec<_> = self
            .records
            .iter()
            .map(|((person, key), seen)| (PEOPLE[*person].to_owned(), name_of(*key), *seen))
            .collect();
        expected.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
        assert_eq!(seen, expected);
        for (person, text) in PEOPLE.iter().enumerate() {
            let of = store.peer_keys_of(address(text)).await.unwrap();
            let of: BTreeSet<KeyRef> = of.into_iter().map(|key| key.key).collect();
            let expected = self
                .records
                .keys()
                .filter(|(who, key)| *who == person && self.keys.contains_key(key));
            let expected = expected.map(|(_, key)| reference(*key));
            assert_eq!(of, expected.collect());
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, ..ProptestConfig::default() })]

    #[test]
    fn what_is_known_of_others_is_what_happened(
        acts in proptest::collection::vec(act(), 1..30)
    ) {
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        runtime.block_on(async {
            let mut world = World::new().await;
            let mut model = Model::default();
            for (second, act) in (100..).zip(acts) {
                model.act(&mut world, act, second).await;
                model.compare(&world.store).await;
                assert!(world.is_copy_right().await);
            }
        });
    }
}

#[tokio::test]
async fn a_withdrawal_can_not_be_taken_away_by_any_statement() {
    let world = World::new().await;
    let unsafe_one = withdrawal(0, WhyWithdrawn::Unsafe, 20);
    world.store.withdraw_key(unsafe_one.clone()).await.unwrap();
    for sql in [
        "DELETE FROM withdrawn_keys",
        "UPDATE withdrawn_keys SET why = 'retired'",
        "UPDATE withdrawn_keys SET name = x'00112233445566778899aabbccddeeff'",
        "UPDATE withdrawn_keys SET kind = 'smime', certificate = zeroblob(32)",
        "INSERT OR REPLACE INTO withdrawn_keys SELECT kind, name, certificate, 'retired', 9, 'mail', 9, check_sum FROM withdrawn_keys",
        "REPLACE INTO withdrawn_keys SELECT kind, name, certificate, 'retired', 9, 'mail', 9, check_sum FROM withdrawn_keys",
        "UPDATE OR REPLACE withdrawn_keys SET why = 'retired'",
    ] {
        let result = world
            .store
            .call(move |connection, path| {
                connection
                    .execute_batch(sql)
                    .map_err(|error| StoreError::from_sqlite(path, error))
            })
            .await;
        let error = result.unwrap_err();
        let source = std::error::Error::source(&error).unwrap().to_string();
        assert!(source.contains("never forgotten"), "{sql}: {source}");
    }
    let kept = world.store.key_withdrawal(reference(0)).await.unwrap();
    assert_eq!(kept, Some(unsafe_one));
}

#[tokio::test]
async fn one_certificate_goes_and_the_other_with_the_same_key_keeps_the_record() {
    let world = World::new().await;
    let person = address(PEOPLE[0]);
    let mut keys = Vec::new();
    for number in [1, 2] {
        let public = certified(&[number]);
        let key = KeyRef::smime(&[9; 300], &public);
        let new = NewPeerKey {
            key: key.clone(),
            public,
            ..new_peer(1, 1, None, 0, 5)
        };
        world.store.keep_peer_key(new).await.unwrap();
        keys.push(key);
    }
    let count = || async { world.store.peer_records(None).await.unwrap().len() };
    assert_eq!(count().await, 1);
    let same = KeyWord::Same;
    world
        .store
        .say_of_peer_key(person.clone(), keys[0].clone(), same, at(6))
        .await
        .unwrap();
    // One is taken back, the other isn't.
    let taken_back = KeyWithdrawal {
        key: keys[0].clone(),
        ..withdrawal(1, WhyWithdrawn::Retired, 7)
    };
    world.store.withdraw_key(taken_back).await.unwrap();
    let kept = world.store.peer_keys_of(person).await.unwrap();
    assert!(kept[0].withdrawal.is_some() && kept[1].withdrawal.is_none());
    world.store.remove_peer_key(keys[0].clone()).await.unwrap();
    assert_eq!(count().await, 1);
    world.store.remove_peer_key(keys[1].clone()).await.unwrap();
    assert_eq!(count().await, 0);
    let kept = world.store.key_withdrawal(keys[0].clone()).await.unwrap();
    assert!(kept.is_some());
}

/// Who has a key has it in every certificate. One that is only no longer used says nothing of another.
#[tokio::test]
async fn an_unsafe_key_is_unsafe_in_every_certificate() {
    let world = World::new().await;
    let of = |certificate| KeyRef::smime(&[9; 300], &certified(&[certificate]));
    let withdrawn = |certificate, why, second| KeyWithdrawal {
        key: of(certificate),
        ..withdrawal(1, why, second)
    };
    let store = &world.store;
    let first = withdrawn(1, WhyWithdrawn::Retired, 5);
    store.withdraw_key(first.clone()).await.unwrap();
    assert_eq!(store.key_withdrawal(of(1)).await.unwrap(), Some(first));
    assert_eq!(store.key_withdrawal(of(2)).await.unwrap(), None);
    let worse = withdrawn(3, WhyWithdrawn::Unsafe, 6);
    store.withdraw_key(worse.clone()).await.unwrap();
    for certificate in [1, 2, 3] {
        let found = store.key_withdrawal(of(certificate)).await.unwrap();
        assert_eq!(found.as_ref(), Some(&worse), "{certificate}");
    }
    let own = withdrawn(2, WhyWithdrawn::Unsafe, 7);
    store.withdraw_key(own.clone()).await.unwrap();
    assert_eq!(store.key_withdrawal(of(2)).await.unwrap(), Some(own));
    let other = KeyRef::smime(&[8; 300], &certified(&[1]));
    assert_eq!(store.key_withdrawal(other).await.unwrap(), None);
}

/// Somebody renews with the same key, and the old certificate is taken back without a word about the key: the new one is as good as before.
#[tokio::test]
async fn any_other_reason_counts_for_that_certificate_alone() {
    let world = World::new().await;
    let of = |certificate| KeyRef::smime(&[9; 300], &certified(&[certificate]));
    let withdrawn = |certificate, why, second| KeyWithdrawal {
        key: of(certificate),
        source: KeySource::Authority,
        ..withdrawal(1, why, second)
    };
    let store = &world.store;
    let old = withdrawn(1, WhyWithdrawn::Other, 5);
    store.withdraw_key(old.clone()).await.unwrap();
    // A better reason doesn't take its place, whether it comes from us or in a statement.
    let retired = withdrawn(1, WhyWithdrawn::Retired, 4);
    store.withdraw_key(retired).await.unwrap();
    let found = store.key_withdrawal(of(1)).await.unwrap();
    assert_eq!(found, Some(old));
    assert_eq!(store.key_withdrawal(of(2)).await.unwrap(), None);
    let better = store.call(|connection, path| {
        connection
            .execute_batch("UPDATE withdrawn_keys SET why = 'retired'")
            .map_err(|error| StoreError::from_sqlite(path, error))
    });
    better.await.unwrap_err();
    // Its issuer finds out that somebody has the key. Now it is lost in both.
    let stolen = withdrawn(1, WhyWithdrawn::Unsafe, 7);
    store.withdraw_key(stolen.clone()).await.unwrap();
    for certificate in [1, 2] {
        let found = store.key_withdrawal(of(certificate)).await.unwrap();
        assert_eq!(found.as_ref(), Some(&stolen), "{certificate}");
    }
}

/// What can't be read of it may have been the worst, and a better reason that comes then is no error.
#[tokio::test]
async fn any_other_reason_that_can_not_be_read_is_the_worst() {
    let world = World::new().await;
    let store = &world.store;
    let new = withdrawal(1, WhyWithdrawn::Other, 5);
    store.withdraw_key(new).await.unwrap();
    rows::spoil(store, "UPDATE withdrawn_keys SET learnt_at = 1").await;
    let retired = withdrawal(1, WhyWithdrawn::Retired, 6);
    store.withdraw_key(retired).await.unwrap();
    let found = store.key_withdrawal(reference(1)).await.unwrap().unwrap();
    assert_eq!(
        (found.why, found.source),
        (WhyWithdrawn::Unsafe, KeySource::Unknown)
    );
}

/// By these it is seen that whoever vouched for a certificate may not do so any more.
#[tokio::test]
async fn the_certificates_that_were_taken_back_are_told() {
    let world = World::new().await;
    let store = &world.store;
    assert_eq!(store.withdrawn_certificates().await.unwrap(), []);
    let of = |certificate| KeyRef::smime(&[9; 300], &certified(&[certificate]));
    let withdrawn = |key, why| KeyWithdrawal {
        key,
        source: KeySource::Authority,
        ..withdrawal(1, why, 5)
    };
    // One of OpenPGP isn't among them.
    let pgp = withdrawal(2, WhyWithdrawn::Unsafe, 5);
    store.withdraw_key(pgp).await.unwrap();
    let mut expected = vec![
        (of(1), WhyWithdrawn::Retired),
        (of(2), WhyWithdrawn::Unsafe),
    ];
    for (key, why) in &expected {
        let new = withdrawn(key.clone(), *why);
        store.withdraw_key(new).await.unwrap();
    }
    let told = store.withdrawn_certificates().await.unwrap();
    expected.sort_by(|one, other| one.0.certificate().cmp(other.0.certificate()));
    assert_eq!(told, expected);
    let found = store.key_withdrawal(of(2)).await.unwrap().unwrap();
    assert_eq!(found.source, KeySource::Authority);
    // The same again changes nothing, so nobody is told.
    let before = *store.written().borrow();
    let again = withdrawn(of(2), WhyWithdrawn::Unsafe);
    store.withdraw_key(again).await.unwrap();
    assert_eq!(store.withdrawn_certificates().await.unwrap(), told);
    assert_eq!(*store.written().borrow(), before);
    // A worse reason is another list.
    let worse = withdrawn(of(1), WhyWithdrawn::Unsafe);
    store.withdraw_key(worse).await.unwrap();
    assert_ne!(store.withdrawn_certificates().await.unwrap(), told);
}

/// Only the copy still has what it was: then it was that, and nothing is in doubt once the two were read together.
#[tokio::test]
async fn a_withdrawal_that_the_copy_has_is_not_in_doubt() {
    let world = World::new().await;
    let store = &world.store;
    let first = withdrawal(1, WhyWithdrawn::Retired, 5);
    store.withdraw_key(first).await.unwrap();
    rows::spoil(store, "UPDATE withdrawn_keys SET why = 'whatever'").await;
    let found = store.key_withdrawal(reference(1)).await.unwrap().unwrap();
    assert_eq!(found.source, KeySource::Unknown);
    let earlier = withdrawal(1, WhyWithdrawn::Retired, 6);
    store.withdraw_key(earlier.clone()).await.unwrap();
    let found = store.key_withdrawal(reference(1)).await.unwrap();
    assert_eq!(found, Some(earlier));
}

/// Whatever of it can't be read, in the database and in its copy, it stays, and is the worst.
#[tokio::test]
async fn a_withdrawal_that_can_not_be_read_counts() {
    for sql in [
        "UPDATE withdrawn_keys SET withdrawn_at = 5",
        "UPDATE withdrawn_keys SET source = 'nobody'",
        "UPDATE withdrawn_keys SET learnt_at = 1",
        "UPDATE withdrawn_keys SET why = 'whatever'",
        "UPDATE withdrawn_keys SET check_sum = x''",
        "DROP TRIGGER withdrawn_keys_get_no_better; UPDATE withdrawn_keys SET certificate = x'07'",
    ] {
        let world = World::new().await;
        let store = &world.store;
        let retired = withdrawal(1, WhyWithdrawn::Retired, 5);
        store.withdraw_key(retired).await.unwrap();
        rows::spoil(store, sql).await;
        let copy = Connection::open(world.folder().join(file::COPY)).unwrap();
        copy.execute_batch("PRAGMA ignore_check_constraints = ON")
            .unwrap();
        copy.execute_batch(sql).unwrap();
        drop(copy);
        let found = store.key_withdrawal(reference(1)).await.unwrap().unwrap();
        assert_eq!(
            (found.why, found.source),
            (WhyWithdrawn::Unsafe, KeySource::Unknown),
            "{sql}"
        );
        // It may have been the worst, so a better reason doesn't take its place.
        let retired = withdrawal(1, WhyWithdrawn::Retired, 6);
        store.withdraw_key(retired).await.unwrap();
        let found = store.key_withdrawal(reference(1)).await.unwrap().unwrap();
        assert_eq!(found.why, WhyWithdrawn::Unsafe, "{sql}");
        assert_eq!(store.key_withdrawal(reference(3)).await.unwrap(), None);
    }
}

#[tokio::test]
async fn what_can_not_be_read_of_others_is_passed_over() {
    let world = World::new().await;
    let store = &world.store;
    for key in [0, 1, 2] {
        store
            .keep_peer_key(new_peer(key, 1, None, 0, 1))
            .await
            .unwrap();
    }
    let person = || address(PEOPLE[0]);
    let same = store.say_of_peer_key(person(), reference(1), KeyWord::Same, at(2));
    same.await.unwrap();
    // The first can't be read, the second has another certificate than its name says.
    rows::spoil(
        store,
        "UPDATE peer_keys SET above = x'300501' WHERE name = x'0000000000000000000000000000000000000000000000000000000000000000'; \
         UPDATE peer_keys SET public = x'3000' WHERE kind = 'smime'; \
         UPDATE peer_records SET found = 'perhaps', found_at = 7",
    )
    .await;
    let kept = store.peer_keys_of(person()).await.unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].key, reference(2));
    for key in [0, 1] {
        let error = store.peer_key(reference(key)).await.unwrap_err();
        assert!(matches!(error, StoreError::KeyDamaged(_)), "{error:?}");
    }
    // What the user said can't be read: it may have been that the key is not theirs. Of the others the check sum still says that
    // nothing was said.
    let records = store.peer_records(Some(person())).await.unwrap();
    let found = |key| records.iter().find(|one| one.name == name_of(key)).unwrap();
    assert_eq!(found(1).found, KeyWord::Other);
    assert_eq!(found(2).found, KeyWord::Nothing);
    rows::spoil(
        store,
        "UPDATE peer_records SET address = 'Nobody' WHERE kind = 'smime'",
    )
    .await;
    assert_eq!(store.peer_records(None).await.unwrap().len(), 2);
}

#[tokio::test]
async fn the_best_place_a_key_was_seen_in_is_what_counts() {
    let world = World::new().await;
    let store = &world.store;
    let mut from = None;
    for (source, best) in [
        (KeySource::MailOfAnother, KeySource::MailOfAnother),
        (KeySource::Domain, KeySource::Domain),
        (KeySource::Mail, KeySource::Domain),
        (KeySource::File, KeySource::File),
    ] {
        let new = NewPeerKey {
            source,
            ..new_peer(0, 1, from, 0, 1)
        };
        let Kept::Here(revision) = store.keep_peer_key(new).await.unwrap() else {
            panic!("there is room")
        };
        from = Some(revision);
        let kept = store.peer_key(reference(0)).await.unwrap().unwrap();
        assert_eq!(kept.source, best);
        let records = store.peer_records(None).await.unwrap();
        assert_eq!(records[0].source, best);
    }
}

#[tokio::test]
async fn what_can_not_be_a_key_is_refused() {
    let world = World::new().await;
    let pgp_key = pgp;
    let pgp = || new_peer(0, 1, None, 0, 1);
    let smime = || new_peer(1, 1, None, 0, 1);
    for wrong in [
        NewPeerKey {
            public: Vec::new(),
            ..pgp()
        },
        NewPeerKey {
            public: vec![1; MAX_KEY + 1],
            ..pgp()
        },
        NewPeerKey {
            above: vec![certified(b"above")],
            ..pgp()
        },
        // A private key, sealed or in the open; one behind the public one; and words.
        NewPeerKey {
            public: pgp_key(b"x"),
            ..pgp()
        },
        NewPeerKey {
            public: in_the_open(),
            ..pgp()
        },
        NewPeerKey {
            public: [public(b"x"), in_the_open()].concat(),
            ..pgp()
        },
        NewPeerKey {
            public: b"public".to_vec(),
            ..pgp()
        },
        // Another certificate than the one it is named by.
        NewPeerKey {
            public: certificate(3),
            ..smime()
        },
        // No whole certificate, two in one, and too much together.
        NewPeerKey {
            above: vec![certified(b"above")[..5].to_vec()],
            ..smime()
        },
        NewPeerKey {
            above: vec![[certified(b"a"), certified(b"b")].concat()],
            ..smime()
        },
        NewPeerKey {
            above: vec![pkcs8(b"x")],
            ..smime()
        },
        NewPeerKey {
            above: vec![certified(&vec![0; MAX_KEY])],
            ..smime()
        },
    ] {
        let error = world.store.keep_peer_key(wrong).await.unwrap_err();
        assert!(matches!(error, StoreError::KeyUnfit), "{error:?}");
    }
    assert_eq!(world.store.peer_records(None).await.unwrap(), []);
    assert!(!world.is_in_a_file("IN-THE-OPEN"));
    // The largest there is, which the user brought in.
    let mut largest = public(b"x");
    largest.extend(packet_of(2, &vec![1; MAX_KEY - largest.len() - 6]));
    assert_eq!(largest.len(), MAX_KEY);
    let largest = NewPeerKey {
        public: largest,
        source: KeySource::File,
        ..pgp()
    };
    let kept = world.store.keep_peer_key(largest).await.unwrap();
    assert!(matches!(kept, Kept::Here(_)));
}

/// Everything of one person goes at once and is given back; what another address has of the same key stays.
#[tokio::test]
async fn a_person_is_removed_and_another_with_the_same_key_stays() {
    let mut world = World::new().await;
    let store = world.store.clone();
    let [mateo, ines] = PEOPLE.map(address);
    // The first key is of both, the next two of Mateo alone.
    for (key, person) in [(0, 0), (1, 0), (2, 0)] {
        store
            .keep_peer_key(new_peer(key, 1, None, person, 5))
            .await
            .unwrap();
    }
    let seen = store.peer_key_seen(ines.clone(), reference(0), KeySource::Mail, at(6));
    seen.await.unwrap();
    for (key, word) in [(1, KeyWord::Same), (2, KeyWord::Other)] {
        store
            .say_of_peer_key(mateo.clone(), reference(key), word, at(7))
            .await
            .unwrap();
    }
    let taken_back = withdrawal(1, WhyWithdrawn::Unsafe, 8);
    store.withdraw_key(taken_back.clone()).await.unwrap();
    let marks = store.peer_key_marks().await.unwrap();
    let marks: Vec<_> = marks
        .iter()
        .map(|one| (&one.key, &one.withdrawal))
        .collect();
    let [first, second, third] = [0, 1, 2].map(reference);
    let expected = [
        (&first, &None),
        (&second, &Some(taken_back.clone())),
        (&third, &None),
    ];
    assert_eq!(marks, expected);

    let keys = store.peer_keys_of(mateo.clone()).await.unwrap();
    let records = store.peer_records(Some(mateo.clone())).await.unwrap();
    let removed = store.remove_peer(mateo.clone()).await.unwrap();
    assert_eq!(removed, RemovedPeer { keys, records });
    let again = store.remove_peer(mateo.clone()).await;
    assert!(matches!(again, Err(StoreError::KeyNotFound)), "{again:?}");
    drop(store);
    world.die().await;
    let store = &world.store;
    let left = store.peer_key_marks().await.unwrap();
    assert_eq!(
        left.iter().map(|one| &one.key).collect::<Vec<_>>(),
        [&first]
    );
    let hers = store.peer_records(Some(ines)).await.unwrap();
    assert_eq!(hers.len(), 1);
    // That it isn't his is still known, and that one was taken back.
    let his = store.peer_records(Some(mateo)).await.unwrap();
    let his: Vec<_> = his.iter().map(|one| (one.found, one.source)).collect();
    assert_eq!(his, [(KeyWord::Other, KeySource::Mail)]);
    let withdrawn = store.key_withdrawal(second).await.unwrap();
    assert_eq!(withdrawn, Some(taken_back));
    assert!(world.is_copy_right().await);
}

/// "They don't" on a full disk: until it is written, or the user says otherwise, nobody takes the key for theirs.
#[tokio::test]
async fn a_key_whose_refusal_was_not_written_counts_as_refused() {
    let world = World::new().await;
    let store = &world.store;
    store
        .keep_peer_key(new_peer(1, 1, None, 0, 1))
        .await
        .unwrap();
    let mateo = address(PEOPLE[0]);
    let say = async |word| {
        let said = store.say_of_peer_key(mateo.clone(), reference(1), word, at(5));
        said.await
    };
    let found = async || {
        let all = store.peer_records(Some(mateo.clone())).await.unwrap();
        let everybody = store.peer_records(None).await.unwrap();
        assert_eq!(all, everybody);
        (all[0].found, all[0].found_at)
    };
    let is_full = async |is_so: bool| {
        let sql = if is_so {
            "CREATE TEMP TRIGGER full BEFORE INSERT ON main.peer_records BEGIN SELECT RAISE(ABORT, 'full'); END; \
             CREATE TEMP TRIGGER full_too BEFORE UPDATE ON main.peer_records BEGIN SELECT RAISE(ABORT, 'full'); END;"
        } else {
            "DROP TRIGGER full; DROP TRIGGER full_too;"
        };
        let done = store.call(move |connection, _| {
            connection.execute_batch(sql).unwrap();
            Ok(())
        });
        done.await.unwrap();
    };
    say(KeyWord::Same).await.unwrap();
    is_full(true).await;
    assert!(say(KeyWord::Other).await.is_err());
    assert_eq!(found().await, (KeyWord::Other, None));
    // "They match" that isn't written changes nothing.
    assert!(say(KeyWord::Same).await.is_err());
    assert_eq!(found().await.0, KeyWord::Other);
    // Another handle of the same store knows it, too.
    let other = store.clone();
    let there = other.peer_records(None).await.unwrap();
    assert_eq!(there[0].found, KeyWord::Other);
    is_full(false).await;
    say(KeyWord::Same).await.unwrap();
    assert_eq!(found().await, (KeyWord::Same, Some(at(5))));
    // Of a key that was never seen there is nothing to refuse.
    let never = store.say_of_peer_key(mateo.clone(), reference(2), KeyWord::Other, at(6));
    assert!(matches!(never.await, Err(StoreError::KeyNotFound)));
    assert!(store.refused.lock().unwrap().is_empty());
}
