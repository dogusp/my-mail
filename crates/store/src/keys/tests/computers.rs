//! Histories by chance of two and three computers. Each has files and a credential store of its own, and a clock that may be wrong; files
//! are carried from one to another, and old ones brought back; my-mail ends anywhere.
//!
//! What must be so, whatever happened, and **in whatever order all the files are joined at the end**, some of them damaged:
//! - the result is the same;
//! - every private key that ever came to be is there with all its parts, unless every bringing-in of it was removed by the user;
//! - nothing that was removed is there, in any file;
//! - nothing said against a key has become milder;
//! - what a computer could open before files were joined it can open after it, unless that was removed.

use proptest::prelude::*;

use super::super::records::{self, All, Births, Found};
use super::damage::{How, PAGE, damage, person, withdrawal};
use super::joined::{id, now, read, some};
use super::others::new_peer;
use super::restored::{files, lay, set_clock};
use super::*;

const KEYS: u8 = 2;
const OTHERS: u8 = 4;

#[derive(Debug, Clone, Copy)]
enum What {
    /// Brought in, also into a key that is here.
    BringIn(u8, NewPassphrase, Option<u8>),
    /// Changed, perhaps with another passphrase, or without one of its parts.
    Change(u8, Option<NewPassphrase>, bool),
    Remove(u8),
    Use(u8),
    Withdraw(u8, WhyWithdrawn),
    Say(KeyWord),
    /// Another start.
    Start,
    /// One of the files there ever were, by its number, lies in the place of one here. True: of the database.
    Carry(prop::sample::Index, bool),
    /// The clock is set, to a time that may be wrong.
    Clock(i64),
}

#[derive(Debug, Clone, Copy)]
struct Turn {
    computer: usize,
    what: What,
    mood: Mood,
    /// After how many steps my-mail ends, if it doesn't get to the end.
    stop: Option<usize>,
}

fn turn() -> impl Strategy<Value = Turn> {
    let place = || {
        some(&[
            NewPassphrase::Saved,
            NewPassphrase::Saved,
            NewPassphrase::Asked,
        ])
    };
    let part = proptest::option::weighted(0.4, 70..73_u8);
    let what = prop_oneof![
        3 => (0..KEYS, place(), part).prop_map(|(key, place, part)| What::BringIn(key, place, part)),
        4 => (0..KEYS, proptest::option::of(place()), proptest::bool::weighted(0.1))
            .prop_map(|(key, place, has_less)| What::Change(key, place, has_less)),
        1 => (0..KEYS).prop_map(What::Remove),
        1 => (0..KEYS).prop_map(What::Use),
        1 => (0..KEYS, some(&[WhyWithdrawn::Unsafe, WhyWithdrawn::Other, WhyWithdrawn::Retired]))
            .prop_map(|(key, why)| What::Withdraw(key, why)),
        1 => some(&[KeyWord::Nothing, KeyWord::Same, KeyWord::Other]).prop_map(What::Say),
        3 => Just(What::Start),
        4 => (any::<prop::sample::Index>(), any::<bool>())
            .prop_map(|(file, is_main)| What::Carry(file, is_main)),
        1 => some(&[1, 2_000_000_000_000, 4_000_000_000_000]).prop_map(What::Clock),
    ];
    let mood = prop_oneof![
        6 => Just(Mood::Good),
        1 => Just(Mood::Locked),
        1 => Just(Mood::Full),
        1 => Just(Mood::Forgetful),
    ];
    let stop = proptest::option::weighted(0.25, 0_usize..7);
    (0..3_usize, what, mood, stop).prop_map(|(computer, what, mood, stop)| Turn {
        computer,
        what,
        mood,
        stop,
    })
}

struct Computer {
    world: World,
    clock: Option<i64>,
}

impl Computer {
    async fn starts(&mut self, mood: Mood, stop: Option<usize>) {
        self.world.keyring.fleeting.clear();
        self.world.keyring.mood = mood;
        self.world.left.set(stop);
        set_clock(&self.world, self.clock).await;
        let result = self.world.start().await;
        assert!(matches!(result, Ok(()) | Err(Halt::Stopped)), "{result:?}");
        self.world.left.set(None);
    }

    /// Lays a file in the place of one of its own, and starts.
    async fn gets(&mut self, file: &[u8], is_main: bool, mood: Mood, stop: Option<usize>) {
        let before = self.opening().await;
        let own = files(&mut self.world).await;
        let (main, copy) = if is_main {
            (file, &own.copy[..])
        } else {
            (&own.main[..], file)
        };
        let folder = lay(&mut self.world, main, copy).await;
        self.world.store = KeyStore::open_in(&folder).await.unwrap();
        self.starts(mood, stop).await;
        self.starts(Mood::Good, None).await;
        self.assert_still_opens(&before).await;
    }

    /// What it can open now, whatever happens at the next start: each key with what its form belongs to.
    async fn opening(&mut self) -> Vec<(u8, Births)> {
        self.starts(Mood::Good, None).await;
        let all = now(&self.world).await;
        let mut found = Vec::new();
        for key in 0..KEYS {
            if let Some(form) = self.what_opens(key).await {
                found.push((key, all.forms[&form].births.clone()));
            }
        }
        found
    }

    /// The key as it is now, if it opens.
    async fn what_opens(&self, key: u8) -> Option<FormId> {
        let form = self.world.store.own_key(id(key)).await.ok()?;
        (self.world.opens(&form) == Some(true)).then_some(form.id)
    }

    async fn assert_still_opens(&self, before: &[(u8, Births)]) {
        let all = now(&self.world).await;
        for (key, births) in before {
            if !all.are_removed(births) {
                let is_open = self.what_opens(*key).await.is_some();
                assert!(is_open, "key {key} opened, and doesn't any more");
            }
        }
    }

    async fn does(&mut self, what: What, version: u32) -> Result<(), Halt> {
        let this = |key| Version {
            key,
            version,
            passphrase: version,
        };
        let world = &mut self.world;
        match what {
            What::BringIn(key, place, part) => {
                let version = this(key);
                let mut form = version.form(reference(key).kind());
                if reference(key).kind() == KeyKind::OpenPgp {
                    form.parts.extend(part.map(part_of));
                }
                let there = world.store.own_key(id(key)).await;
                let added = if let Ok(there) = there {
                    // Put together: it has everything of both.
                    for part in there.form.parts {
                        if !form.parts.iter().any(|one| one.name == part.name) {
                            form.parts.push(part);
                        }
                    }
                    let brought =
                        world
                            .store
                            .bring_into_own_key(id(key), there.id, form, Some(place), None);
                    brought.await?
                } else {
                    let new = NewOwnKey {
                        form,
                        ..new_key(version, place)
                    };
                    world.store.add_own_key(new).await?
                };
                world.finish(added, version.passphrase).await.map(drop)
            }
            What::Change(key, place, has_less) => {
                let Ok(there) = world.store.own_key(id(key)).await else {
                    return Ok(());
                };
                let was = Version::read(&there.form);
                let version = Version {
                    version,
                    passphrase: place.map_or(was.passphrase, |_| version),
                    ..was
                };
                let mut form = version.form(reference(key).kind());
                form.parts = there.form.parts;
                if has_less && form.parts.len() > 1 {
                    form.parts.pop();
                }
                let changed = world
                    .store
                    .change_own_key(id(key), there.id, form, place, None);
                let changed = changed.await?;
                world.finish(changed, version.passphrase).await.map(drop)
            }
            What::Remove(key) => match world.remove(id(key)).await {
                Err(Halt::Store(StoreError::KeyNotFound)) => Ok(()),
                done => done,
            },
            What::Use(key) => {
                if world.store.own_key(id(key)).await.is_ok() {
                    let me = address("me@example.com");
                    world.store.use_own_key(id(key), me).await?;
                }
                Ok(())
            }
            What::Withdraw(key, why) => Ok(world.store.withdraw_key(withdrawal(key, why)).await?),
            What::Say(found) => {
                if world.store.peer_key(reference(OTHERS)).await?.is_none() {
                    let new = new_peer(OTHERS, 1, None, 0, 1);
                    world.store.keep_peer_key(new).await?;
                }
                let said = world.store.say_of_peer_key(
                    person(),
                    reference(OTHERS),
                    found,
                    at(version.into()),
                );
                Ok(said.await?)
            }
            What::Start | What::Carry(..) | What::Clock(_) => Ok(()),
        }
    }
}

fn part_of(part: u8) -> KeyPart {
    KeyPart {
        name: name(part),
        algorithm: 25,
        is_missing: false,
    }
}

/// What is known of everything there ever was.
#[derive(Default)]
struct Ever {
    /// Every form that came to be a key, with its parts and what it belonged to.
    came: Vec<(OwnKeyId, String, Vec<KeyName>, Births)>,
    removed: Births,
}

impl Ever {
    fn sees(&mut self, all: &All) {
        self.removed.extend(all.removed.iter().copied());
        for form in all.forms.values().filter(|form| form.number > 0) {
            let one = (
                OwnKeyId::of(&form.key),
                Version::read(&form.stored.form).text(),
                here(form),
                form.births.clone(),
            );
            if !self.came.contains(&one) {
                self.came.push(one);
            }
        }
    }
}

fn here(form: &records::Form) -> Vec<KeyName> {
    let parts = form.stored.form.parts.iter();
    parts
        .filter(|part| !part.is_missing)
        .map(|part| part.name.clone())
        .collect()
}

#[derive(Debug, Clone)]
struct Case {
    computers: usize,
    /// Whether they begin with the same files.
    is_common: bool,
    turns: Vec<Turn>,
    /// Which of the files at the end, which page, and how.
    damages: Vec<(usize, prop::sample::Index, How)>,
}

fn case() -> impl Strategy<Value = Case> {
    let how = prop_oneof![
        Just(How::Zeros),
        Just(How::Other),
        (0..PAGE).prop_map(How::Byte)
    ];
    let damages = proptest::collection::vec((0..3_usize, any::<prop::sample::Index>(), how), 0..3);
    (
        2..=3_usize,
        any::<bool>(),
        proptest::collection::vec(turn(), 1..22),
        prop_oneof![Just(Vec::new()), damages],
    )
        .prop_map(|(computers, is_common, turns, damages)| Case {
            computers,
            is_common,
            turns,
            damages,
        })
}

/// All of these, one after the other, as a database and its copy.
async fn join_in_order(world: &mut World, files: &[&[u8]]) -> All {
    let mut main = files[0].to_vec();
    for (turn, next) in files[1..].iter().enumerate() {
        // Whichever of the two is the database.
        let (one, two) = if turn == 1 {
            (*next, &main[..])
        } else {
            (&main[..], *next)
        };
        let folder = lay(world, one, two).await;
        let is_unread = !read(world, &folder.join(file::FILE)).is_whole;
        world.store = KeyStore::open_in(&folder).await.unwrap();
        // Whatever is seen in it, what can't be read in full is put aside and never deleted.
        assert!(!is_unread || !kept(world).is_empty());
        main = super::restored::files(world).await.main;
    }
    now(world).await
}

const ORDERS: [&[usize]; 6] = [
    &[0, 1, 2],
    &[2, 1, 0],
    &[1, 0, 2],
    &[1, 2, 0],
    &[0, 2, 1],
    &[2, 0, 1],
];

async fn holds(case: Case) {
    let mut computers = Vec::new();
    let mut ever = Ever::default();
    // Every file there ever was.
    let mut history: Vec<Vec<u8>> = Vec::new();
    for number in 0..case.computers {
        let mut world = World::new().await;
        if case.is_common {
            if number == 0 {
                let version = Version {
                    key: 0,
                    version: 900,
                    passphrase: 900,
                };
                world.add(version, NewPassphrase::Saved).await.unwrap();
                history.push(files(&mut world).await.main);
            } else {
                let folder = lay(&mut world, &history[0], &history[0]).await;
                world.store = KeyStore::open_in(&folder).await.unwrap();
            }
        }
        computers.push(Computer { world, clock: None });
    }
    if case.is_common {
        // As after a move to another machine: each has the passphrase.
        let ring = computers[0].world.keyring.clone();
        for computer in &mut computers[1..] {
            computer.world.keyring = ring.clone();
        }
    }
    for (number, turn) in case.turns.iter().enumerate() {
        let computer = &mut computers[turn.computer % case.computers];
        let version = 1 + u32::try_from(number).unwrap();
        set_clock(&computer.world, computer.clock).await;
        match turn.what {
            What::Start => {
                computer.world.die().await;
                computer.starts(turn.mood, turn.stop).await;
            }
            What::Carry(file, is_main) if !history.is_empty() => {
                let file = history[file.index(history.len())].clone();
                computer.gets(&file, is_main, turn.mood, turn.stop).await;
            }
            What::Clock(time) => computer.clock = Some(time),
            what => {
                computer.world.keyring.mood = turn.mood;
                computer.world.left.set(turn.stop);
                let done = computer.does(what, version).await;
                assert!(matches!(done, Ok(()) | Err(Halt::Stopped)), "{done:?}");
                if done.is_err() {
                    computer.world.die().await;
                }
                computer.world.left.set(None);
            }
        }
        ever.sees(&now(&computer.world).await);
        let after = files(&mut computer.world).await;
        history.extend([after.main, after.copy]);
    }
    let mut last = Vec::new();
    for computer in &mut computers {
        ever.sees(&now(&computer.world).await);
        last.push(files(&mut computer.world).await.main);
    }
    let whole = last.clone();
    let mut world = World::new().await;
    let aside = world.directory.path().join("last");
    for (file, page, how) in &case.damages {
        let bytes = &mut last[file % case.computers];
        std::fs::write(&aside, &bytes).unwrap();
        damage(&aside, page.index(bytes.len() / PAGE), *how);
        *bytes = std::fs::read(&aside).unwrap();
    }
    let found = |bytes: &[u8]| -> Found {
        std::fs::write(&aside, bytes).unwrap();
        read(&world, &aside)
    };
    let before: Vec<Found> = last.iter().map(|bytes| found(bytes)).collect();
    let undamaged: Vec<Found> = whole.iter().map(|bytes| found(bytes)).collect();
    let mut result: Option<All> = None;
    for order in ORDERS {
        let order = order.iter().filter(|number| **number < case.computers);
        let order: Vec<&[u8]> = order.map(|number| &last[*number][..]).collect();
        let mut joined = join_in_order(&mut world, &order).await;
        assert!(world.is_copy_right().await);
        if case.damages.is_empty() {
            assert_nothing_missing(&joined, &ever);
        }
        assert_as_read(&world, &joined, &before);
        assert_nothing_milder(&world, &before, &undamaged).await;
        // Which passphrases are to be deleted is each computer's own.
        joined.entries.clear();
        let first = result.get_or_insert_with(|| joined.clone());
        assert_eq!(*first, joined, "it depends on the order");
    }
    if case.damages.is_empty() {
        for computer in &mut computers {
            for file in &last {
                computer.gets(file, false, Mood::Good, None).await;
            }
        }
    }
}

/// Of whole files: every key there ever was.
fn assert_nothing_missing(joined: &All, ever: &Ever) {
    assert_eq!(joined.removed, ever.removed);
    for (key, text, parts, births) in &ever.came {
        if births.is_subset(&ever.removed) {
            continue;
        }
        let forms = joined.forms.values().filter(|form| form.number > 0);
        let mut forms = forms.filter(|form| OwnKeyId::of(&form.key) == *key);
        assert!(
            forms.any(|form| {
                let here = here(form);
                parts.iter().all(|part| here.contains(part))
            }),
            "{text} is missing, and nothing has all of it"
        );
    }
}

fn is_kept(file: &Path) -> bool {
    let name = file.file_name().unwrap().to_str().unwrap();
    name.starts_with("keys.damaged-")
}

/// The damaged files that are kept.
fn kept(world: &World) -> Vec<std::path::PathBuf> {
    let all = std::fs::read_dir(world.folder()).unwrap();
    let all = all.map(|file| file.unwrap().path());
    all.filter(|file| is_kept(file)).collect()
}

/// Whether these words are in any other file.
pub(super) fn is_in_use(world: &World, words: &str) -> bool {
    std::fs::read_dir(world.folder()).unwrap().any(|file| {
        let file = file.unwrap().path();
        !is_kept(&file)
            && std::fs::read(file)
                .unwrap()
                .windows(words.len())
                .any(|part| part == words.as_bytes())
    })
}

/// Of files in which something may be damaged: all that can be read of them, and nothing that was removed.
fn assert_as_read(world: &World, joined: &All, before: &[Found]) {
    let removed: Births = (before.iter())
        .flat_map(|one| one.all.removed.iter().copied())
        .collect();
    let forms = before.iter().flat_map(|one| one.all.forms.values());
    for form in forms {
        let is_removed = form.births.is_subset(&removed);
        assert_eq!(joined.forms.contains_key(&form.id()), !is_removed);
        let text = Version::read(&form.stored.form).text();
        // A change that kept its content has the same words in it.
        let is_elsewhere =
            (joined.forms.values()).any(|other| Version::read(&other.stored.form).text() == text);
        assert!(!is_removed || is_elsewhere || !is_in_use(world, &text));
    }
    for about in before.iter().flat_map(|one| one.all.keys.values()) {
        let is_there = joined.keys.contains_key(&about.id());
        assert_eq!(is_there, !removed.contains(&about.birth));
    }
}

/// A key somebody said something against, in a file that still shows that something was said, is not better now.
async fn assert_nothing_milder(world: &World, before: &[Found], undamaged: &[Found]) {
    for key in 0..KEYS {
        let subject = records::subject_of_withdrawal(reference(key).kind(), &name_of(key));
        let was_unsafe = before.iter().zip(undamaged).any(|(file, whole)| {
            let said = whole.all.withdrawn.get(&reference(key));
            let shows = file.all.withdrawn.contains_key(&reference(key))
                || file.all.doubts.values().any(|one| one.subject == subject);
            shows && said.is_some_and(|one| one.why == WhyWithdrawn::Unsafe)
        });
        let found = world.store.key_withdrawal(reference(key)).await.unwrap();
        let is_unsafe = found.is_some_and(|one| one.why == WhyWithdrawn::Unsafe);
        assert!(is_unsafe || !was_unsafe, "key {key} is better now");
    }
    let pair = (person(), reference(OTHERS).kind(), name_of(OTHERS));
    let subject = records::subject_of_word(&pair);
    let last = undamaged
        .iter()
        .filter_map(|file| file.all.records.get(&pair))
        .max_by_key(|(word, _)| word.rank());
    let is_shown = before.iter().zip(undamaged).any(|(file, whole)| {
        let shows = file.all.records.contains_key(&pair)
            || file.all.doubts.values().any(|one| one.subject == subject);
        shows && whole.all.records.get(&pair).map(|one| one.0) == last.map(|one| one.0)
    });
    if is_shown && last.is_some_and(|(word, _)| word.found == KeyWord::Other) {
        let records = world.store.peer_records(Some(person())).await.unwrap();
        assert!(records.iter().any(|one| one.found == KeyWord::Other));
    }
}

/// How many, as each takes seconds. `KEY_HISTORIES` asks for more.
fn histories() -> u32 {
    let asked = std::env::var("KEY_HISTORIES").ok();
    asked.map_or(24, |asked| asked.parse().unwrap())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: histories(), ..ProptestConfig::default() })]

    #[test]
    fn computers_that_go_apart_lose_nothing(case in case()) {
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        runtime.block_on(holds(case));
    }
}

/// One wrong letter in the words that describe the tables: whether that file is the database or the copy, the same can be read of it, and
/// a letter in a rule or a trigger takes no key with it.
#[tokio::test]
async fn a_wrong_letter_about_the_tables_is_the_same_in_both_places() {
    let mut world = World::new().await;
    let empty = files(&mut world).await.main;
    let version = Version {
        key: 0,
        version: 1,
        passphrase: 1,
    };
    world.add(version, NewPassphrase::Saved).await.unwrap();
    let whole = files(&mut world).await.main;
    let find = |words: &str| {
        let words = words.as_bytes();
        let found = whole.windows(words.len()).position(|part| part == words);
        found.unwrap()
    };
    let harmless = [
        find("(length(certificate) =") + 12,
        find("WHEN new.kind <> old.kind OR") + 17,
    ];
    let all = (0..whole.len()).step_by(PAGE).filter(|page| {
        let page = &whole[*page..page + PAGE];
        page.windows(7).any(|part| part == b"CREATE ")
    });
    let all = all.flat_map(|page| (page + 100..page + PAGE).step_by(331));
    for at in harmless.into_iter().chain(all) {
        let mut spoilt = whole.clone();
        spoilt[at] ^= 0x55;
        let mut database = join_in_order(&mut world, &[&spoilt, &empty]).await;
        let mut copy = join_in_order(&mut world, &[&empty, &spoilt]).await;
        database.entries.clear();
        copy.entries.clear();
        assert_eq!(database, copy, "{at}");
        assert!(!harmless.contains(&at) || database.forms.len() == 1);
    }
}

/// One that takes over what another belonged to is made anew, under a number that is the same each time. When what it was made of comes
/// again beside it, it is not let go in favour of itself.
#[tokio::test]
async fn a_form_is_not_let_go_for_itself() {
    let brings = |computer, stop| Turn {
        computer,
        what: What::BringIn(0, NewPassphrase::Saved, None),
        mood: Mood::Good,
        stop,
    };
    holds(Case {
        computers: 2,
        is_common: false,
        turns: vec![brings(1, Some(1)), brings(0, None)],
        damages: Vec::new(),
    })
    .await;
}
