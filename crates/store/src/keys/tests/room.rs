//! Strangers' keys: floods of them, for one address and for thousands, and a model that knows what must stay.

use std::collections::BTreeSet;

use proptest::prelude::*;

use super::super::limits::{ALL, FOR_AN_ADDRESS, ONE};
use super::super::sealed::tests::packet_of;
use super::*;

const DAY: i64 = 24 * 60 * 60;

fn numbered(number: u32) -> KeyRef {
    let mut name = [0; 32];
    name[..4].copy_from_slice(&number.to_be_bytes());
    KeyRef::openpgp(KeyName::new(&name).unwrap())
}

fn sent(number: u32, address: &KeyAddress, day: i64) -> NewPeerKey {
    NewPeerKey {
        key: numbered(number),
        public: public(&number.to_be_bytes()),
        above: Vec::new(),
        from: None,
        addresses: vec![address.clone()],
        source: KeySource::Mail,
        at: at(day * DAY),
    }
}

fn with_size(mut new: NewPeerKey, size: usize) -> NewPeerKey {
    let rest = size - new.public.len() - 6;
    new.public.extend(packet_of(2, &vec![1; rest]));
    assert_eq!(new.public.len(), size);
    new
}

/// Keeps a key as the caller is to: what is offered and nobody needs goes, and then once more.
async fn keep(store: &KeyStore, new: NewPeerKey, needed: impl Fn(&KeyRef) -> bool) -> bool {
    let now = new.at;
    loop {
        match store.keep_peer_key(new.clone()).await.unwrap() {
            Kept::Here(_) => return true,
            Kept::NoRoom(offered) if offered.is_empty() => return false,
            Kept::NoRoom(offered) => {
                assert!(offered.iter().all(|one| !one.addresses.is_empty()));
                let keys = offered.into_iter().map(|one| one.key);
                let (needed, mut free): (Vec<_>, Vec<_>) = keys.partition(&needed);
                // One is enough for one.
                free.truncate(1);
                store.peer_keys_needed(needed, now).await.unwrap();
                store.let_go_peer_keys(free, now).await.unwrap();
            }
        }
    }
}

async fn is_here(store: &KeyStore, number: u32) -> bool {
    store.peer_key(numbered(number)).await.unwrap().is_some()
}

#[tokio::test]
async fn a_flood_for_one_address_pushes_out_only_strangers() {
    let world = World::new().await;
    let store = &world.store;
    let mateo = address("mateo@example.com");
    for number in 0..7 {
        // Those with something to them don't count, so there are never four strangers yet.
        assert!(keep(store, sent(number, &mateo, 0), |_| false).await);
        let key = numbered(number);
        let day = at(DAY);
        match number {
            0 => {
                let same = KeyWord::Same;
                store
                    .say_of_peer_key(mateo.clone(), key, same, day)
                    .await
                    .unwrap();
            }
            1 => {
                let other = KeyWord::Other;
                store
                    .say_of_peer_key(mateo.clone(), key, other, day)
                    .await
                    .unwrap();
            }
            2 => store.choose_peer_key(key, true).await.unwrap(),
            3 => store.peer_key_used(key, day).await.unwrap(),
            4 => {
                let seen = store.peer_key_seen(mateo.clone(), key, KeySource::Domain, day);
                seen.await.unwrap();
                let fetched = NewPeerKey {
                    source: KeySource::Domain,
                    from: Some(store.peer_key(numbered(4)).await.unwrap().unwrap().revision),
                    ..sent(4, &mateo, 1)
                };
                assert!(keep(store, fetched, |_| false).await);
            }
            _ => {}
        }
    }
    // 5 is what a message is signed with; 6 is nobody's.
    for number in 100..200 {
        let is_needed = |key: &KeyRef| *key == numbered(5);
        assert!(keep(store, sent(number, &mateo, 2), is_needed).await);
    }
    for number in 0..6 {
        assert!(is_here(store, number).await, "{number}");
    }
    assert!(!is_here(store, 6).await);
    let all = store.peer_keys_of(mateo.clone()).await.unwrap().len();
    assert_eq!(all, 6 + FOR_AN_ADDRESS as usize);
    // Said by mistake, or too late: what the user has to do with stays, and what is needed.
    let late = (0..6).map(numbered).collect();
    assert_eq!(store.let_go_peer_keys(late, at(2 * DAY)).await.unwrap(), 0);
    for number in 0..6 {
        assert!(is_here(store, number).await, "{number}");
    }
    // The newest strangers are the ones that are left, and nothing is remembered of the others.
    assert!(is_here(store, 199).await && !is_here(store, 100).await);
    assert_eq!(store.peer_records(None).await.unwrap().len(), all);
    // If every one is needed, there is no room, and nothing changes.
    let before = store.peer_keys_of(mateo.clone()).await.unwrap().len();
    assert!(!keep(store, sent(300, &mateo, 2), |_| true).await || before < 20);
    // A year later nobody has written with the third.
    let old = store.unseen_peer_keys(at(400 * DAY)).await.unwrap();
    assert!(old.iter().any(|one| one.key == numbered(3)));
    assert!(old.iter().all(|one| one.addresses == [mateo.clone()]));
    for stays in [0, 1, 2, 4] {
        assert!(old.iter().all(|one| one.key != numbered(stays)), "{stays}");
    }
}

/// Another address for a key that is here counts as another key for that address.
#[tokio::test]
async fn seeing_a_key_with_an_address_needs_room_too() {
    let world = World::new().await;
    let store = &world.store;
    let mateo = address("mateo@example.com");
    for number in 0..FOR_AN_ADDRESS {
        assert!(keep(store, sent(number, &mateo, 0), |_| false).await);
    }
    let other = address("other@example.com");
    assert!(keep(store, sent(50, &other, 0), |_| false).await);
    let source = KeySource::MailOfAnother;
    let seen = store.peer_key_seen(mateo.clone(), numbered(50), source, at(DAY));
    let Kept::NoRoom(offered) = seen.await.unwrap() else {
        panic!("there are four")
    };
    assert_eq!(offered.len(), FOR_AN_ADDRESS as usize);
    let records = store.peer_records(Some(mateo.clone())).await.unwrap();
    assert_eq!(records.len(), FOR_AN_ADDRESS as usize);
    // One that is there already is only seen again.
    let seen = store.peer_key_seen(mateo, numbered(0), KeySource::Mail, at(DAY));
    assert_eq!(seen.await.unwrap(), Kept::Here(()));
    // No key with a thousand addresses either.
    let mut room = true;
    for number in 0..150 {
        let address = address(&format!("a{number}@example.com"));
        let seen = store.peer_key_seen(address, numbered(50), source, at(DAY));
        room = seen.await.unwrap() == Kept::Here(());
    }
    assert!(!room);
    assert_eq!(store.peer_records(None).await.unwrap().len(), 104);
}

#[tokio::test]
async fn a_strangers_key_is_not_too_large() {
    let world = World::new().await;
    let store = &world.store;
    let mateo = address("mateo@example.com");
    let one = usize::try_from(ONE).unwrap();
    let largest = with_size(sent(1, &mateo, 0), one);
    assert!(keep(store, largest, |_| false).await);
    let larger = with_size(sent(2, &mateo, 0), one + 1);
    let refused = store.keep_peer_key(larger.clone()).await.unwrap();
    assert_eq!(refused, Kept::NoRoom(Vec::new()));
    // One the user brought in may be.
    let own = NewPeerKey {
        source: KeySource::File,
        ..larger
    };
    assert!(keep(store, own, |_| false).await);
}

/// A thousand people with a key each, larger together than all may be.
#[tokio::test]
async fn a_flood_from_thousands_stays_within_its_room() {
    let world = World::new().await;
    let store = &world.store;
    let size = 400_000;
    let room = u32::try_from(ALL).unwrap() / size;
    let mateo = address("mateo@example.com");
    assert!(keep(store, sent(0, &mateo, 0), |_| false).await);
    store
        .withdraw_key(KeyWithdrawal {
            key: numbered(7),
            why: WhyWithdrawn::Retired,
            since: None,
            source: KeySource::Mail,
            learnt_at: at(0),
        })
        .await
        .unwrap();
    let is_needed = |key: &KeyRef| *key == numbered(0);
    for number in 1..=room + 40 {
        let from = address(&format!("a{number}@example.com"));
        let day = i64::from(number) / 10;
        let new = with_size(sent(number, &from, day), size as usize);
        assert!(keep(store, new, is_needed).await, "{number}");
    }
    assert!(is_here(store, 0).await);
    assert!(!is_here(store, 1).await && is_here(store, room + 40).await);
    let kept = store.call(|connection, path| {
        Db::new(connection, path).count(
            "SELECT sum(length(public) + length(above)) FROM peer_keys",
            [],
        )
    });
    let kept = i64::from(kept.await.unwrap());
    assert!(
        kept > ALL - 2 * i64::from(size) && kept <= ALL + 1000,
        "{kept}"
    );
    let withdrawn = store.key_withdrawal(numbered(7)).await.unwrap();
    assert!(withdrawn.is_some());
}

#[derive(Debug, Clone, Copy)]
enum Act {
    Keep(u32, usize, KeySource),
    Say(u32, usize, KeyWord),
    Choose(u32, bool),
    Use(u32),
    /// A message signed with it comes or goes.
    Sign(u32, bool),
    /// So many days go by.
    Wait(i64),
    /// What wasn't seen for long goes.
    Clean,
}

fn act() -> impl Strategy<Value = Act> {
    let key = 0_u32..16;
    let source = prop_oneof![
        6 => Just(KeySource::Mail),
        3 => Just(KeySource::MailOfAnother),
        1 => Just(KeySource::PublicList),
    ];
    let word = prop_oneof![
        Just(KeyWord::Nothing),
        Just(KeyWord::Same),
        Just(KeyWord::Other)
    ];
    prop_oneof![
        8 => (key.clone(), 0_usize..2, source).prop_map(|(key, who, source)| Act::Keep(key, who, source)),
        2 => (key.clone(), 0_usize..2, word).prop_map(|(key, who, word)| Act::Say(key, who, word)),
        1 => (key.clone(), any::<bool>()).prop_map(|(key, is)| Act::Choose(key, is)),
        1 => key.clone().prop_map(Act::Use),
        2 => (key, any::<bool>()).prop_map(|(key, is)| Act::Sign(key, is)),
        2 => (1_i64..200).prop_map(Act::Wait),
        1 => Just(Act::Clean),
    ]
}

/// What is known of a key that is here.
#[derive(Default, Clone)]
struct Known {
    is_fetched: bool,
    is_chosen: bool,
    used: Option<i64>,
    words: BTreeMap<usize, KeyWord>,
}

impl Known {
    fn must_stay(&self, day: i64, is_signed: bool) -> bool {
        self.is_fetched
            || self.is_chosen
            || is_signed
            || self.used.is_some_and(|used| day - used < 365)
            || self.words.values().any(|word| *word != KeyWord::Nothing)
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 48, ..ProptestConfig::default() })]

    /// Whatever comes, a key somebody has to do with is here until he says otherwise, and of the others there are few.
    #[test]
    fn what_must_stay_stays(acts in proptest::collection::vec(act(), 1..60)) {
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        runtime.block_on(async {
            let people = [address("mateo@example.com"), address("ines@example.org")];
            let world = World::new().await;
            let store = &world.store;
            let mut known: BTreeMap<u32, Known> = BTreeMap::new();
            let (mut signed, mut ever_signed) = (BTreeSet::new(), BTreeSet::new());
            let mut day = 1000;
            for act in acts {
                let now = at(day * DAY);
                let needed = |key: &KeyRef| signed.iter().any(|number| numbered(*number) == *key);
                match act {
                    Act::Keep(number, who, source) => {
                        let here = store.peer_key(numbered(number)).await.unwrap();
                        let new = NewPeerKey {
                            from: here.map(|here| here.revision),
                            source,
                            ..sent(number, &people[who], day)
                        };
                        let is_kept = keep(store, new, needed).await;
                        if is_kept {
                            let one = known.entry(number).or_default();
                            one.is_fetched |= source == KeySource::PublicList;
                            one.words.entry(who).or_insert(KeyWord::Nothing);
                        } else {
                            prop_assert!(source != KeySource::PublicList);
                        }
                    }
                    Act::Say(number, who, word) => {
                        let said = store
                            .say_of_peer_key(people[who].clone(), numbered(number), word, now)
                            .await;
                        let seen = known.get_mut(&number).and_then(|one| one.words.get_mut(&who));
                        match seen {
                            Some(seen) => {
                                said.unwrap();
                                *seen = word;
                            }
                            None => prop_assert!(said.is_err()),
                        }
                    }
                    Act::Choose(number, is_chosen) => {
                        let done = store.choose_peer_key(numbered(number), is_chosen).await;
                        prop_assert_eq!(done.is_ok(), known.contains_key(&number));
                        if let Some(one) = known.get_mut(&number) {
                            one.is_chosen = is_chosen;
                        }
                    }
                    Act::Use(number) => {
                        store.peer_key_used(numbered(number), now).await.unwrap();
                        if let Some(one) = known.get_mut(&number) {
                            one.used = Some(day);
                        }
                    }
                    Act::Sign(number, is_here) => {
                        if is_here && known.contains_key(&number) {
                            signed.insert(number);
                            ever_signed.insert(number);
                        } else {
                            signed.remove(&number);
                        }
                    }
                    Act::Wait(days) => day += days,
                    Act::Clean => {
                        let old = store.unseen_peer_keys(now).await.unwrap();
                        let keys = old.into_iter().map(|one| one.key);
                        let (needed, free): (Vec<_>, Vec<_>) = keys.partition(needed);
                        store.peer_keys_needed(needed, now).await.unwrap();
                        store.let_go_peer_keys(free, now).await.unwrap();
                    }
                }
                let mut gone = Vec::new();
                for (number, one) in &known {
                    if !is_here(store, *number).await {
                        prop_assert!(!one.must_stay(day, signed.contains(number)), "{number} is gone");
                        gone.push(*number);
                    }
                }
                for number in gone {
                    known.remove(&number);
                }
                // With every stranger's key that comes there are few of them for its address. Whether one was once needed is
                // remembered for a while, so those aren't counted here.
                let is_strangers = |number: &u32, one: &Known| {
                    !ever_signed.contains(number) && !one.must_stay(day, false)
                };
                if let Act::Keep(number, who, _) = act
                    && known.get(&number).is_some_and(|one| is_strangers(&number, one))
                {
                    let few = known
                        .iter()
                        .filter(|(number, one)| {
                            one.words.contains_key(&who) && is_strangers(number, one)
                        })
                        .count();
                    prop_assert!(few <= FOR_AN_ADDRESS as usize, "{few}");
                }
            }
            Ok(())
        })?;
    }
}
