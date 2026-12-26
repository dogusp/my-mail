//! That joining two files loses nothing and brings nothing back: on any records, and on real files of any two histories with damage at
//! any place, in any order, stopped anywhere and as often as it likes.
//!
//! The promise, which is read from the records of the files as they were before:
//! - no form that a readable record holds is ever missing, unless a removal names all that it belongs to;
//! - no form of which a readable removal names that ever comes back, and its secret is in neither file.

use std::collections::BTreeMap;
use std::path::PathBuf;

use proptest::prelude::*;

use super::super::choices::{Always, Asks, Chosen, NameHash};
use super::super::companies::{CompanyId, Trusted, id_of};
use super::super::own::{Birth, KeyEntryId, OwnKeyId};
use super::super::peers::Word;
use super::super::records::{
    self, About, All, Births, Doubt, Entry, Form, Found, Number, Seen, Use,
};
use super::damage::{How, PAGE, damage, person, stopped_after, withdrawal};
use super::others::new_peer;
use super::restored::set_clock;
use super::rows::FIRST;
use super::*;

pub(super) fn some<T: Clone + std::fmt::Debug + 'static>(
    values: &[T],
) -> impl Strategy<Value = T> + use<T> {
    proptest::sample::select(values.to_vec())
}

fn number(number: u8) -> Number {
    [number; 16]
}

pub(super) fn id(key: u8) -> OwnKeyId {
    OwnKeyId::of(&reference(key))
}

fn births(numbers: &[u8]) -> Births {
    numbers.iter().map(|no| Birth(number(*no))).collect()
}

/// Every bringing-in is of one key: the even ones of the first, the others of the second.
fn abouts() -> impl Strategy<Value = BTreeMap<(OwnKeyId, Birth), About>> {
    let about = (
        0..6_u8,
        any::<bool>(),
        0..3_i64,
        proptest::option::of(0..3_i64),
    );
    proptest::collection::vec(about, 0..4).prop_map(|all| {
        let all = all
            .into_iter()
            .map(|(birth, came, added_at, backed_up_at)| {
                let about = About {
                    key: reference(birth % 2),
                    birth: Birth(number(birth)),
                    came,
                    added_at,
                    backed_up_at,
                };
                (about.id(), about)
            });
        all.collect()
    })
}

/// What a form with this number belongs to.
fn births_of(form: u8) -> Births {
    let of = form % 2;
    match form / 2 {
        0 => births(&[of]),
        1 => births(&[of, of + 2]),
        _ => births(&[of + 2, of + 4]),
    }
}

/// A form is the same wherever it is, but for how far it came.
fn forms() -> impl Strategy<Value = BTreeMap<FormId, Form>> {
    let form = (0..6_u8, 0..4_i64, proptest::option::of(0..3_i64));
    proptest::collection::vec(form, 0..5).prop_map(|all| {
        let all = all.into_iter().map(|(no, at, backed_up_at)| {
            let version = Version {
                key: no % 2,
                version: no.into(),
                passphrase: 1,
            };
            let key = reference(version.key);
            let form = Form {
                births: births_of(no),
                number: at,
                run: no.into(),
                added_at: (no % 3).into(),
                backed_up_at,
                stored: StoredForm {
                    id: FormId(number(no)),
                    form: version.form(key.kind()),
                    entry: None,
                },
                key,
            };
            (form.id(), form)
        });
        all.collect()
    })
}

fn withdrawals() -> impl Strategy<Value = BTreeMap<KeyRef, KeyWithdrawal>> {
    let one = (
        0..3_u8,
        some(&[
            WhyWithdrawn::Unsafe,
            WhyWithdrawn::Other,
            WhyWithdrawn::Retired,
        ]),
        proptest::option::of(0..3_i64),
        some(&[KeySource::Mail, KeySource::Domain, KeySource::Own]),
        0..3_i64,
    );
    proptest::collection::vec(one, 0..4).prop_map(|all| {
        let all = all.into_iter().map(|(key, why, since, source, learnt_at)| {
            let key = reference(key);
            let one = KeyWithdrawal {
                key: key.clone(),
                why,
                since: since.map(at),
                source,
                learnt_at: at(learnt_at),
            };
            (key, one)
        });
        all.collect()
    })
}

fn words() -> impl Strategy<Value = BTreeMap<records::Pair, (Word, Seen)>> {
    let word = prop_oneof![
        Just(Word::NONE),
        (1..4_i64, 0..3_i64, 0..3_usize).prop_map(|(said, at, found)| {
            let found = [KeyWord::Nothing, KeyWord::Same, KeyWord::Other][found];
            let found_at = (found != KeyWord::Nothing).then_some(at);
            Word {
                found,
                found_at,
                said,
            }
        }),
    ];
    let seen = prop_oneof![
        Just(Seen::FORGOTTEN),
        (
            some(&[KeySource::Mail, KeySource::Domain]),
            0..5_i64,
            0..5_i64
        )
            .prop_map(|(source, first, more)| Seen {
                source,
                first,
                last: first + more,
            }),
    ];
    proptest::collection::vec((0..2_u8, word, seen), 0..3).prop_map(|all| {
        let all = all.into_iter().map(|(key, word, seen)| {
            let pair = (person(), reference(key).kind(), name_of(key));
            (pair, (word, seen))
        });
        all.collect()
    })
}

type Choices = (
    BTreeMap<(OwnKeyId, Birth), Chosen>,
    Option<Asks>,
    BTreeMap<NameHash, Always>,
    BTreeMap<CompanyId, Trusted>,
);

fn choices() -> impl Strategy<Value = Choices> {
    let chosen = (1..4_i64, any::<[bool; 3]>(), proptest::option::of(0..3_i64)).prop_map(
        |(number, [is_made_here, goes_along, is_published], remind_at)| Chosen {
            number,
            choices: KeyChoices {
                is_made_here,
                goes_along,
                is_published,
                remind_at: remind_at.map(at),
            },
        },
    );
    let asks =
        (1..4_i64, some(&AskPassphrase::ALL)).prop_map(|(number, asks)| Asks { number, asks });
    let always = (1..4_i64, any::<bool>()).prop_map(|(number, is_on)| Always {
        number,
        is_on,
        address: is_on.then(person),
    });
    let trusted =
        proptest::collection::vec((0..2_u8, 1..4_i64, proptest::option::of(0..3_i64)), 0..3)
            .prop_map(|all| {
                let all = all.into_iter().map(|(no, number, since)| {
                    let company = since.map(|since| (certificate(no), since));
                    (id_of(&certificate(no)), Trusted { number, company })
                });
                all.collect()
            });
    (
        proptest::collection::btree_map(
            (0..6_u8).prop_map(|birth| (id(birth % 2), Birth(number(birth)))),
            chosen,
            0..3,
        ),
        proptest::option::of(asks),
        proptest::collection::btree_map((0..2_u8).prop_map(|one| [one; 32]), always, 0..3),
        trusted,
    )
}

/// Any records, as they can be in one file.
fn all() -> impl Strategy<Value = All> {
    let removed = proptest::collection::vec(0..6_u8, 0..3).prop_map(|all| births(&all));
    let who = || some(&[address("me@example.com"), address("also@example.com")]);
    let addresses = proptest::collection::btree_set(
        (0..6_u8, who()).prop_map(|(birth, who)| (id(birth % 2), who, Birth(number(birth)))),
        0..3,
    );
    let uses = proptest::collection::btree_map(
        (who(), some(&[KeyKind::OpenPgp, KeyKind::Smime])),
        (1..4_i64, 0..6_u8).prop_map(|(number, form)| Use {
            number,
            key: id(form % 2),
            births: births_of(form),
        }),
        0..3,
    );
    let gone = proptest::collection::btree_set((0..9_u8).prop_map(number), 0..3);
    let entries = proptest::collection::btree_set(
        (6..9_u8, 0..6_u8).prop_map(|(entry, form)| Entry {
            id: KeyEntryId(number(entry)),
            form: FormId(number(form)),
            key: id(form % 2),
            births: births_of(form),
            mark: number(entry),
        }),
        0..3,
    );
    let own = (abouts(), removed, addresses, uses, forms(), gone, entries);
    let doubts = proptest::collection::vec((0..3_u8, any::<bool>()), 0..3).prop_map(|all| {
        let all = all.into_iter().map(|(no, is_settled)| {
            let doubt = Doubt {
                id: number(no),
                subject: [no; 32],
                stands: [no; 32],
                computed: [0; 32],
                is_settled,
            };
            (doubt.id, doubt)
        });
        all.collect()
    });
    let passed = proptest::collection::btree_set((0..4_u8).prop_map(|sum| [sum; 32]), 0..2);
    (own, choices(), withdrawals(), words(), doubts, passed).prop_map(
        |(
            (keys, removed, addresses, uses, forms, gone, entries),
            (choices, asks, always, trusted),
            withdrawn,
            records,
            doubts,
            passed,
        )| {
            let all = All {
                keys,
                removed,
                addresses,
                choices,
                asks,
                always,
                trusted,
                uses,
                forms,
                gone,
                entries,
                withdrawn,
                records,
                doubts,
                passed,
            };
            // No file has what its own removals name.
            all.join(All::default())
        },
    )
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 2000, ..ProptestConfig::default() })]

    #[test]
    fn a_join_is_the_same_in_any_order_and_however_often(one in all(), two in all(), three in all()) {
        let join = |a: &All, b: &All| a.clone().join(b.clone());
        let both = join(&one, &two);
        prop_assert_eq!(&both, &join(&two, &one));
        prop_assert_eq!(&join(&both, &three), &join(&one, &join(&two, &three)));
        prop_assert_eq!(&join(&one, &one), &one);
        prop_assert_eq!(&join(&both, &one), &both);
        prop_assert_eq!(&join(&both, &both.for_copy()), &both);
    }

    /// Read back from a file it is what was written, also over something else.
    #[test]
    fn records_are_read_as_they_were_written(one in all(), two in all()) {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(&MIGRATIONS.concat()).unwrap();
        let path = PathBuf::from("/keys.db");
        let db = Db::new(&connection, &path);
        one.write(db, &All::default()).unwrap();
        let found = Found::read(db);
        prop_assert!(found.is_whole);
        prop_assert_eq!(&found.all, &one);
        let both = one.clone().join(two);
        both.write(db, &one).unwrap();
        prop_assert_eq!(Found::read(db).all, both);
    }
}

/// Something a user, or my-mail, does.
#[derive(Debug, Clone)]
enum Act {
    /// Brought in, with a passphrase the user knows.
    Add(u8),
    /// Brought in, and my-mail ended before its passphrase was kept.
    AddHalf(u8),
    /// Changed, perhaps with one part more.
    Change(u8, Option<u8>),
    BackUp(u8),
    Remove(u8),
    Use(u8),
    Withdraw(u8, WhyWithdrawn),
    Say(KeyWord),
    RemoveOthers,
    /// Sent along or not.
    Choose(u8, bool),
    /// "Always encrypt" to this one of two, or no longer.
    Always(u8, bool),
    Ask(AskPassphrase),
    /// This one of two may vouch for others, or no longer.
    Trust(u8, bool),
    /// Another start, with what is to be done then.
    Start,
}

fn act() -> impl Strategy<Value = Act> {
    let key = || 0..3_u8;
    prop_oneof![
        3 => key().prop_map(Act::Add),
        1 => key().prop_map(Act::AddHalf),
        3 => (key(), proptest::option::of(70..73_u8)).prop_map(|(key, part)| Act::Change(key, part)),
        1 => key().prop_map(Act::BackUp),
        2 => key().prop_map(Act::Remove),
        1 => key().prop_map(Act::Use),
        1 => (key(), some(&[WhyWithdrawn::Unsafe, WhyWithdrawn::Other, WhyWithdrawn::Retired]))
            .prop_map(|(key, why)| Act::Withdraw(key, why)),
        1 => some(&[KeyWord::Nothing, KeyWord::Same, KeyWord::Other]).prop_map(Act::Say),
        1 => Just(Act::RemoveOthers),
        1 => (key(), any::<bool>()).prop_map(|(key, along)| Act::Choose(key, along)),
        2 => (0..2_u8, any::<bool>()).prop_map(|(who, is_always)| Act::Always(who, is_always)),
        1 => some(&AskPassphrase::ALL).prop_map(Act::Ask),
        2 => (0..2_u8, any::<bool>()).prop_map(|(who, is_trusted)| Act::Trust(who, is_trusted)),
        2 => Just(Act::Start),
    ]
}

const OTHERS: u8 = 4;

async fn trusts(store: &KeyStore, who: u8, is_trusted: bool, version: u32) {
    let company = certificate(who);
    if is_trusted {
        let since = at(version.into());
        store.trust_company(company, since).await.unwrap();
    } else {
        store.distrust_company(id_of(&company)).await.unwrap();
    }
}

/// Does it, if it can be done. Every form has a version of its own.
async fn does(world: &mut World, act: &Act, version: u32) {
    let store = world.store.clone();
    let of = async |key: u8| -> Option<(OwnKeyId, StoredForm)> {
        let stored = store.own_key(id(key)).await.ok()?;
        Some((id(key), stored))
    };
    let this = |key| Version {
        key,
        version,
        ..FIRST
    };
    match act {
        Act::Add(key) => {
            let new = new_key(this(*key), NewPassphrase::Asked);
            store.add_own_key(new).await.unwrap();
        }
        Act::AddHalf(key) => {
            let new = new_key(this(*key), NewPassphrase::Saved);
            store.add_own_key(new).await.unwrap();
        }
        Act::Change(key, part) => {
            if let Some((own, stored)) = of(*key).await {
                let mut form = this(*key).form(reference(*key).kind());
                form.parts = stored.form.parts.clone();
                let is_pgp = reference(*key).kind() == KeyKind::OpenPgp;
                if let Some(part) = part.filter(|_| is_pgp) {
                    form.parts.push(KeyPart {
                        name: name(part),
                        algorithm: 25,
                        is_missing: false,
                    });
                }
                let changed = store.change_own_key(own, stored.id, form, None, None);
                changed.await.unwrap();
            }
        }
        Act::BackUp(key) => {
            if let Some((_, stored)) = of(*key).await {
                assert!(
                    store
                        .own_key_backed_up(stored.id, at(version.into()))
                        .await
                        .unwrap()
                );
            }
        }
        Act::Remove(key) => match store.remove_own_key(id(*key)).await {
            Ok(()) | Err(StoreError::KeyNotFound) => {}
            Err(error) => panic!("{error:?}"),
        },
        Act::Use(key) => {
            if of(*key).await.is_some() {
                let me = address("me@example.com");
                store.use_own_key(id(*key), me).await.unwrap();
            }
        }
        Act::Withdraw(key, why) => {
            store.withdraw_key(withdrawal(*key, *why)).await.unwrap();
        }
        Act::Say(found) => {
            let from = store.peer_key(reference(OTHERS)).await.unwrap();
            if from.is_none() {
                let new = new_peer(OTHERS, 1, None, 0, 1);
                store.keep_peer_key(new).await.unwrap();
            }
            let said =
                store.say_of_peer_key(person(), reference(OTHERS), *found, at(version.into()));
            said.await.unwrap();
        }
        Act::RemoveOthers => {
            let _ = store.remove_peer_key(reference(OTHERS)).await;
        }
        Act::Choose(key, along) => {
            let along = *along;
            let change = move |choices: &mut KeyChoices| choices.goes_along = along;
            match store.choose_for_own_key(id(*key), change).await {
                Ok(chosen) => assert_eq!(chosen.goes_along, along),
                Err(StoreError::KeyNotFound) => {}
                Err(error) => panic!("{error:?}"),
            }
        }
        Act::Always(who, is_always) => {
            let who = address(&format!("{who}@example.com"));
            store.always_encrypt(who, *is_always).await.unwrap();
        }
        Act::Ask(asks) => store.ask_for_passphrase(*asks).await.unwrap(),
        Act::Trust(who, is_trusted) => trusts(&store, *who, *is_trusted, version).await,
        Act::Start => {
            let folder = world.folder();
            store.close().await.unwrap();
            world.store = KeyStore::open_in(folder).await.unwrap();
            world.start().await.unwrap();
        }
    }
}

/// The two files, with my-mail closed.
#[derive(Debug, Clone)]
struct Files([Vec<u8>; 2]);

const NAMES: [&str; 2] = [file::FILE, file::COPY];

async fn closed(world: &World) -> Files {
    world.store.clone().close().await.unwrap();
    let read = |name| std::fs::read(world.folder().join(name)).unwrap();
    Files(NAMES.map(read))
}

fn lay(world: &mut World, files: [&[u8]; 2]) -> PathBuf {
    world.opened += 1;
    let folder = world.folder();
    std::fs::create_dir(&folder).unwrap();
    for (name, bytes) in NAMES.iter().zip(files) {
        std::fs::write(folder.join(name), bytes).unwrap();
    }
    folder
}

/// What can be read of a file, in a copy of it.
pub(super) fn read(world: &World, file: &Path) -> Found {
    let aside = world.directory.path().join("aside");
    let _ = std::fs::remove_dir_all(&aside);
    std::fs::create_dir(&aside).unwrap();
    let copy = aside.join("file");
    std::fs::copy(file, &copy).unwrap();
    let connection = Connection::open(&copy).unwrap();
    // As my-mail does: of a file whose tables are described wrongly the first question may fail, and the next is answered.
    file::read_all(Db::new(&connection, &copy)).unwrap()
}

pub(super) async fn now(world: &World) -> All {
    let read = world.store.call(|connection, path| {
        let found = Found::read(Db::new(connection, path));
        assert!(found.is_whole);
        Ok(found.all)
    });
    read.await.unwrap()
}

/// The promise, as it stands at the head of this file.
fn assert_kept(world: &World, before: &[All], after: &All) {
    let removed: Births = before.iter().flat_map(|one| one.removed.clone()).collect();
    for one in before {
        for (id, form) in &one.forms {
            let text = Version::read(&form.stored.form).text();
            if form.births.is_subset(&removed) {
                assert!(!after.forms.contains_key(id), "{text} is back");
                for name in [file::FILE, "keys.db-wal", file::COPY] {
                    let bytes = std::fs::read(world.folder().join(name)).unwrap_or_default();
                    let mut parts = bytes.windows(text.len());
                    assert!(
                        !parts.any(|part| part == text.as_bytes()),
                        "{text} in {name}"
                    );
                }
            } else {
                let found = after.forms.get(id);
                let found = found.unwrap_or_else(|| panic!("{text} is missing"));
                assert_eq!(found.stored, form.stored);
                assert!(found.number >= form.number && found.backed_up_at >= form.backed_up_at);
                for about in form.abouts().filter(|one| !removed.contains(&one.birth)) {
                    assert!(after.keys[&about.id()].came >= about.came);
                }
            }
        }
        for (id, about) in &one.keys {
            if !removed.contains(&about.birth) {
                assert!(after.keys[id].came >= about.came, "a key lost its name");
            }
        }
        for address in &one.addresses {
            assert!(removed.contains(&address.2) || after.addresses.contains(address));
        }
        assert!(one.removed.is_subset(&after.removed));
        for (which, used) in &one.uses {
            assert!(after.uses[which] >= *used);
        }
        for (id, chosen) in &one.choices {
            // Of a birth that came to nothing nothing is left.
            if after.keys.contains_key(id) {
                assert!(after.choices[id].number >= chosen.number);
            }
        }
        assert!(after.asks >= one.asks);
        for (who, always) in &one.always {
            assert!(after.always[who] >= *always, "mail may go out readable");
        }
        for (who, trusted) in &one.trusted {
            let now = &after.trusted[who];
            assert_eq!(
                *now,
                now.clone().join(trusted.clone()),
                "an older word counts"
            );
        }
        for (key, one) in &one.withdrawn {
            assert!(
                !one.is_before(&after.withdrawn[key]),
                "a withdrawal is weaker"
            );
        }
        for (pair, (word, _)) in &one.records {
            assert!(after.records[pair].0.rank() >= word.rank());
        }
        for (id, doubt) in &one.doubts {
            assert!(after.doubts[id].is_settled >= doubt.is_settled);
        }
    }
}

#[derive(Debug, Clone)]
struct Case {
    base: Vec<Act>,
    sides: [Vec<Act>; 2],
    /// Whether the second side has nothing to do with the first.
    is_apart: bool,
    /// Whether the clock stands still, so that both sides give the same numbers.
    is_still: bool,
    /// From which moment each of the two files is: the beginning, or the end of one of the sides.
    from: [usize; 2],
    /// Which file, where in it, and how.
    damages: Vec<(usize, prop::sample::Index, How)>,
    stops: Vec<usize>,
}

fn case() -> impl Strategy<Value = Case> {
    let acts = |most| proptest::collection::vec(act(), 0..most);
    let how = prop_oneof![
        Just(How::Zeros),
        Just(How::Other),
        (0..PAGE).prop_map(How::Byte)
    ];
    let damages = proptest::collection::vec((0..2_usize, any::<prop::sample::Index>(), how), 0..4);
    (
        acts(6),
        [acts(6), acts(6)],
        proptest::bool::weighted(0.2),
        any::<bool>(),
        [0..3_usize, 0..3_usize],
        damages,
        proptest::collection::vec(0..45_usize, 0..4),
    )
        .prop_map(
            |(base, sides, is_apart, is_still, from, damages, stops)| Case {
                base,
                sides,
                is_apart,
                is_still,
                from,
                damages,
                stops,
            },
        )
}

async fn holds(case: Case) {
    let mut world = World::new().await;
    let clock = case.is_still.then_some(1);
    let mut version = 0;
    let mut run = async |world: &mut World, acts: &[Act]| {
        for act in acts {
            version += 1;
            set_clock(world, clock).await;
            does(world, act, version).await;
        }
        closed(world).await
    };
    let base = run(&mut world, &case.base).await;
    let mut states = vec![base.clone()];
    for (side, acts) in case.sides.iter().enumerate() {
        let folder = if side == 1 && case.is_apart {
            world.opened += 1;
            world.folder()
        } else {
            lay(&mut world, [&base.0[0], &base.0[1]])
        };
        world.store = KeyStore::open_in(&folder).await.unwrap();
        states.push(run(&mut world, acts).await);
    }
    let [main, copy] = case.from;
    let folder = lay(&mut world, [&states[main].0[0], &states[copy].0[1]]);
    for (file, page, how) in &case.damages {
        let file = folder.join(NAMES[*file]);
        let pages = usize::try_from(std::fs::metadata(&file).unwrap().len()).unwrap() / PAGE;
        damage(&file, page.index(pages), *how);
    }
    let before = NAMES.map(|name| read(&world, &folder.join(name)));
    let unread = before.iter().filter(|found| !found.is_whole).count();
    for stop in &case.stops {
        let folder = folder.clone();
        stopped_after(*stop, move || file::open(&folder).map(drop));
    }
    world.store = KeyStore::open_in(&folder).await.unwrap();
    let after = now(&world).await;
    let read_before = before.map(|found| found.all);
    assert_kept(&world, &read_before, &after);
    assert!(world.is_copy_right().await);
    let kept = world.store.damaged_files().await.unwrap();
    if case.damages.is_empty() {
        assert_eq!(kept, [] as [PathBuf; 0]);
    }
    // Whatever is seen in it, what can't be read in full is put aside and never deleted.
    assert!(kept.len() >= unread, "{unread}");
    // It is done once, and nothing of it depends on which file is which.
    let files = closed(&world).await;
    world.store = KeyStore::open_in(&folder).await.unwrap();
    assert_eq!(now(&world).await, after);
    assert_eq!(world.store.damaged_files().await.unwrap(), kept);
    world.store.clone().close().await.unwrap();
    let folder = lay(&mut world, [&files.0[1], &files.0[0]]);
    world.store = KeyStore::open_in(&folder).await.unwrap();
    assert_eq!(now(&world).await, after);
    if case.damages.is_empty() {
        world.store.clone().close().await.unwrap();
        let folder = lay(&mut world, [&states[copy].0[1], &states[main].0[0]]);
        world.store = KeyStore::open_in(&folder).await.unwrap();
        assert_eq!(now(&world).await, after);
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 96, ..ProptestConfig::default() })]

    #[test]
    fn nothing_is_lost_and_nothing_comes_back(case in case()) {
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        runtime.block_on(holds(case));
    }
}
