//! Random histories: keys are made, changed and removed while my-mail ends anywhere and the credential store fails, forgets
//! and is locked. Whatever happened, **a key that was once certain opens until it is removed**, and what the user was told
//! is so.

use proptest::prelude::*;

use super::*;

const KEYS: u8 = 3;

#[derive(Debug, Clone, Copy)]
enum What {
    Add(u8, NewPassphrase),
    Change(u8, Option<NewPassphrase>),
    Remove(u8),
    Nothing,
}

#[derive(Debug, Clone, Copy)]
struct Turn {
    what: What,
    mood: Mood,
    /// After how many steps my-mail ends, if it doesn't get to the end.
    stop: Option<usize>,
    /// How the credential store is at the start after it, and where that ends.
    start: Option<(Mood, Option<usize>)>,
}

/// What is known of a key.
#[derive(Debug, Default, Clone)]
struct Known {
    /// It opens for certain, as this.
    certain: Option<Version>,
    /// It may be one of these, by what came after: with whether that would last.
    maybe: Vec<(Version, bool)>,
}

fn mood() -> impl Strategy<Value = Mood> {
    prop_oneof![
        4 => Just(Mood::Good),
        1 => Just(Mood::Locked),
        1 => Just(Mood::Full),
        1 => Just(Mood::Forgetful),
    ]
}

fn turn() -> impl Strategy<Value = Turn> {
    let place = prop_oneof![3 => Just(NewPassphrase::Saved), 1 => Just(NewPassphrase::Asked)];
    let what = prop_oneof![
        3 => (0..KEYS, place.clone()).prop_map(|(key, place)| What::Add(key, place)),
        5 => (0..KEYS, proptest::option::of(place)).prop_map(|(key, place)| What::Change(key, place)),
        1 => (0..KEYS).prop_map(What::Remove),
        1 => Just(What::Nothing),
    ];
    let start = proptest::option::weighted(0.4, (mood(), proptest::option::of(0_usize..6)));
    (
        what,
        mood(),
        proptest::option::weighted(0.4, 0_usize..7),
        start,
    )
        .prop_map(|(what, mood, stop, start)| Turn {
            what,
            mood,
            stop,
            start,
        })
}

struct Model {
    world: World,
    known: Vec<Option<Known>>,
    next: u32,
}

impl Model {
    /// Whether a form would still open after another start.
    async fn lasts(&self, id: OwnKeyId) -> bool {
        let stored = self.world.store.own_key(id).await.unwrap();
        stored
            .entry
            .is_none_or(|entry| self.world.keyring.kept.contains_key(&entry.to_string()))
    }

    async fn act(&mut self, turn: Turn) {
        self.world.keyring.mood = turn.mood;
        self.world.left.set(turn.stop);
        let durable = turn.mood != Mood::Forgetful;
        self.next += 1;
        let (key, version, lasts, result) = match turn.what {
            What::Nothing => return,
            What::Add(key, place) => {
                let version = Version {
                    key,
                    version: self.next,
                    passphrase: self.next,
                };
                let lasts = durable || place == NewPassphrase::Asked;
                (key, version, lasts, self.world.add(version, place).await)
            }
            What::Change(key, place) => {
                let mood = std::mem::replace(&mut self.world.keyring.mood, Mood::Good);
                let Some((id, now, _)) = self.world.look(key).await else {
                    return;
                };
                let lasts = match place {
                    None => self.lasts(id).await,
                    Some(NewPassphrase::Asked) => true,
                    Some(NewPassphrase::Saved) => durable,
                };
                self.world.keyring.mood = mood;
                let version = Version {
                    version: self.next,
                    passphrase: place.map_or(now.passphrase, |_| self.next),
                    ..now
                };
                let changed = self.world.change(id, version, place).await;
                (key, version, lasts, changed)
            }
            What::Remove(key) => {
                let mood = std::mem::replace(&mut self.world.keyring.mood, Mood::Good);
                let Some((id, ..)) = self.world.look(key).await else {
                    return;
                };
                self.world.keyring.mood = mood;
                match self.world.remove(id).await {
                    Ok(()) => self.known[usize::from(key)] = None,
                    Err(Halt::Stopped) => {
                        // Before its first step nothing has happened; after it the key is gone.
                        if turn.stop != Some(0) {
                            self.known[usize::from(key)] = None;
                        }
                    }
                    Err(Halt::Store(error)) => panic!("{error:?}"),
                }
                return;
            }
        };
        let known = &mut self.known[usize::from(key)];
        match result {
            Ok(Told::Saved) if lasts => {
                *known = Some(Known {
                    certain: Some(version),
                    maybe: Vec::new(),
                });
            }
            Ok(Told::Saved) => known.get_or_insert_default().maybe.push((version, false)),
            Ok(Told::NotSaved) => {}
            Err(Halt::Stopped) => known.get_or_insert_default().maybe.push((version, lasts)),
            Err(Halt::Store(error)) => panic!("{error:?}"),
        }
    }

    async fn restart(&mut self, mood: Mood, stop: Option<usize>) {
        self.world.die().await;
        self.world.keyring.mood = mood;
        self.world.left.set(stop);
        let result = self.world.start().await;
        assert!(matches!(result, Ok(()) | Err(Halt::Stopped)), "{result:?}");
        if result.is_err() {
            self.world.die().await;
        }
        self.world.left.set(None);
    }

    /// A start that comes to its end, with a credential store that answers; and what must be true then.
    async fn settle(&mut self) {
        self.restart(Mood::Good, None).await;
        for key in 0..KEYS {
            let found = self.world.look(key).await;
            let known = &mut self.known[usize::from(key)];
            let Some(was) = known.clone() else {
                assert_eq!(found, None, "it was removed, or never there");
                continue;
            };
            let Some((id, version, opens)) = found else {
                assert_eq!(was.certain, None, "a key is gone");
                *known = None;
                continue;
            };
            if opens {
                let may_be = was.certain == Some(version) || was.maybe.contains(&(version, true));
                assert!(may_be, "{version:?} is none of {was:?}");
                *known = Some(Known {
                    certain: Some(version),
                    maybe: Vec::new(),
                });
            } else {
                assert_eq!(was.certain, None, "{version:?} doesn't open");
                // The credential store forgot what nobody else knew. The user removes it.
                assert!(
                    was.maybe.contains(&(version, false)),
                    "{version:?}, {was:?}"
                );
                self.world.remove(id).await.unwrap();
                *known = None;
            }
        }
        self.world.assert_no_loose_ends().await;
        // Of what is gone nothing is left in a file.
        let there: Vec<Version> = {
            let mut there = Vec::new();
            for key in 0..KEYS {
                there.extend(self.world.look(key).await.map(|(_, version, _)| version));
            }
            there
        };
        for key in 0..KEYS {
            if !there.iter().any(|version| version.key == key) {
                assert!(!self.world.is_in_a_file(&format!("<private key {key} ")));
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 96, ..ProptestConfig::default() })]

    #[test]
    fn a_key_that_was_certain_opens_until_it_is_removed(
        turns in proptest::collection::vec(turn(), 1..14)
    ) {
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        runtime.block_on(async {
            let mut model = Model {
                world: World::new().await,
                known: vec![None; usize::from(KEYS)],
                next: 0,
            };
            for turn in turns {
                model.act(turn).await;
                let stopped = model.world.left.get() == Some(0);
                match turn.start {
                    Some((mood, stop)) => {
                        model.restart(mood, stop).await;
                        model.settle().await;
                    }
                    None if stopped => model.settle().await,
                    None => {}
                }
            }
            model.settle().await;
        });
    }
}
