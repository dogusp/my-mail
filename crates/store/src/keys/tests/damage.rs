//! Damaged files: every page of the database, of its copy, and of both; a stop after every step of mending and of writing the copy;
//! and what is said and kept when something is lost.

use std::path::PathBuf;

use super::others::new_peer;
use super::rows::{FIRST, asked};
use super::*;

pub(super) const PAGE: usize = 4096;
/// Our own, one of each kind.
const OWN: [Version; 2] = [FIRST, Version { key: 1, ..FIRST }];
const UNSAFE: u8 = 4;
const RETIRED: u8 = 5;
const NOT_THEIRS: u8 = 2;
const COMPANY: u8 = 40;

pub(super) fn person() -> KeyAddress {
    address("mateo@example.com")
}

pub(super) fn withdrawal(key: u8, why: WhyWithdrawn) -> KeyWithdrawal {
    KeyWithdrawal {
        key: reference(key),
        why,
        since: Some(at(3)),
        source: KeySource::Mail,
        learnt_at: at(4),
    }
}

/// A world with something in every table, and its database closed, so that all of it is in the file.
async fn filled() -> World {
    let mut world = World::new().await;
    world.add(OWN[0], NewPassphrase::Saved).await.unwrap();
    asked(&world.store, OWN[1]).await;
    let (key, ..) = world.look(0).await.unwrap();
    let me = address("me@example.com");
    world.store.use_own_key(key, me).await.unwrap();
    for (key, why) in [
        (UNSAFE, WhyWithdrawn::Unsafe),
        (RETIRED, WhyWithdrawn::Retired),
    ] {
        world
            .store
            .withdraw_key(withdrawal(key, why))
            .await
            .unwrap();
    }
    for key in 2..12 {
        let mut new = new_peer(key, 1, None, 0, 1);
        new.source = KeySource::Domain;
        world.store.keep_peer_key(new).await.unwrap();
    }
    world
        .store
        .say_of_peer_key(person(), reference(NOT_THEIRS), KeyWord::Other, at(5))
        .await
        .unwrap();
    let keys = &world.store;
    keys.always_encrypt(person(), true).await.unwrap();
    let company = certificate(COMPANY);
    keys.trust_company(company, at(8)).await.unwrap();
    let asks = AskPassphrase::AtStart;
    keys.ask_for_passphrase(asks).await.unwrap();
    keys.choose_for_own_key(key, |choices| *choices = chosen())
        .await
        .unwrap();
    world.die().await;
    world.start().await.unwrap();
    world.store.clone().close().await.unwrap();
    world
}

fn chosen() -> KeyChoices {
    KeyChoices {
        is_made_here: true,
        goes_along: false,
        is_published: true,
        remind_at: Some(at(77)),
    }
}

/// What is there after another start with files that were damaged.
async fn assert_all_is_there(world: &mut World, when: &str) {
    // A changed number of an entry names none in the credential store. It is tidied up like every other nobody needs.
    world.start().await.expect(when);
    for own in OWN {
        let (_, version, opens) = world.look(own.key).await.expect(when);
        assert!(opens && version == own, "{when}: {version:?}");
    }
    let own = world.store.own_keys().await.unwrap();
    assert!(own.len() == 2 && own.iter().all(|own| !own.is_damaged));
    let used = (address("me@example.com"), true);
    assert_eq!(
        own.iter()
            .filter(|own| own.addresses.contains(&used))
            .count(),
        1
    );
    for (key, why) in [
        (UNSAFE, WhyWithdrawn::Unsafe),
        (RETIRED, WhyWithdrawn::Retired),
    ] {
        let found = world.store.key_withdrawal(reference(key)).await.unwrap();
        assert_eq!(found, Some(withdrawal(key, why)), "{when}");
    }
    assert!(is_not_theirs(world).await, "{when}");
    let all = world.store.always_encrypted(vec![person()]).await.unwrap();
    assert_eq!(all, [person()], "{when}");
    let asks = world.store.asks_for_passphrase().await.unwrap();
    assert_eq!(asks, AskPassphrase::AtStart, "{when}");
    let trusted = world.store.trusted_companies().await.unwrap();
    let trusted: Vec<_> = trusted
        .iter()
        .map(|one| (&one.certificate, one.since))
        .collect();
    assert_eq!(trusted, [(&certificate(COMPANY), at(8))], "{when}");
    assert_eq!(own.iter().filter(|own| own.choices == chosen()).count(), 1);
    assert!(world.is_copy_right().await, "{when}");
    world.assert_no_loose_ends().await;
}

async fn is_not_theirs(world: &World) -> bool {
    let records = world.store.peer_records(Some(person())).await.unwrap();
    records
        .iter()
        .any(|one| one.name == name_of(NOT_THEIRS) && one.found == KeyWord::Other)
}

#[derive(Debug, Clone, Copy)]
pub(super) enum How {
    /// Nothing but zeros, as after a file system was repaired.
    Zeros,
    /// Something else's.
    Other,
    /// One byte is another, at this place of the page.
    Byte(usize),
}

const HOWS: [How; 6] = [
    How::Zeros,
    How::Other,
    How::Byte(101),
    How::Byte(105),
    How::Byte(2000),
    How::Byte(4090),
];

pub(super) fn damage(file: &Path, page: usize, how: How) {
    let mut bytes = std::fs::read(file).unwrap();
    let place = &mut bytes[page * PAGE..(page + 1) * PAGE];
    match how {
        How::Zeros => place.fill(0),
        How::Other => place.fill(0xa7),
        How::Byte(at) => place[at] ^= 0x55,
    }
    std::fs::write(file, bytes).unwrap();
}

fn pages(file: &Path) -> usize {
    usize::try_from(std::fs::metadata(file).unwrap().len()).unwrap() / PAGE
}

/// The folder of a world whose database is closed, once more.
pub(super) fn copy_of(world: &mut World, source: &Path) -> PathBuf {
    world.opened += 1;
    let folder = world.folder();
    std::fs::create_dir(&folder).unwrap();
    for file in [file::FILE, file::COPY] {
        std::fs::copy(source.join(file), folder.join(file)).unwrap();
    }
    folder
}

pub(super) async fn kept(world: &World) -> usize {
    world.store.damaged_files().await.unwrap().len()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_page_in_one_of_the_two_loses_nothing() {
    let mut world = filled().await;
    let source = world.folder();
    for name in [file::FILE, file::COPY] {
        let mut mended = 0;
        for page in 0..pages(&source.join(name)) {
            for how in HOWS {
                let when = format!("{name}, page {page}, {how:?}");
                let folder = copy_of(&mut world, &source);
                damage(&folder.join(name), page, how);
                world.store = KeyStore::open_in(&folder).await.expect(&when);
                assert_all_is_there(&mut world, &when).await;
                let kept = kept(&world).await;
                assert!(kept <= 1, "{when}");
                mended += kept;
                // It is mended once.
                world.store.clone().close().await.unwrap();
                world.store = KeyStore::open_in(&folder).await.expect(&when);
                assert_all_is_there(&mut world, &when).await;
                assert_eq!(self::kept(&world).await, kept, "{when}");
                world.store.clone().close().await.unwrap();
                std::fs::remove_dir_all(&folder).unwrap();
            }
        }
        // More than half of it was noticed: the rest is room nobody uses, or somebody else's key.
        let all = pages(&source.join(name)) * HOWS.len();
        assert!(mended * 2 > all, "{mended} of {all}");
    }
}

/// What is in neither is named, and what they were is kept. Nothing is ever said to be gone, or good, that isn't.
#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_page_in_both_is_told() {
    let mut world = filled().await;
    let source = world.folder();
    let (first, second) = (
        pages(&source.join(file::FILE)),
        pages(&source.join(file::COPY)),
    );
    let (mut named, mut saved) = (0, 0);
    for page in 0..first {
        for other in 0..second {
            // All pairs, each in one way.
            let how = |number: usize| HOWS[number % 3];
            let when = format!("pages {page} and {other}");
            let folder = copy_of(&mut world, &source);
            damage(&folder.join(file::FILE), page, how(page + other));
            damage(&folder.join(file::COPY), other, how(page / 3 + other));
            world.store = KeyStore::open_in(&folder).await.expect(&when);
            let files = kept(&world).await;
            let keys = world.store.own_keys().await.unwrap();
            for own in OWN {
                let found = keys.iter().find(|key| key.key == reference(own.key));
                match found {
                    None => assert!(files == 2, "{when}: gone without a word"),
                    Some(key) if key.is_damaged => {
                        assert!(files == 2, "{when}");
                        named += 1;
                        let read = world.store.own_key(key.id).await;
                        assert!(matches!(read, Err(StoreError::KeyDamaged(_))), "{when}");
                    }
                    Some(_) => {
                        saved += 1;
                        let (_, version, opens) = world.look(own.key).await.expect(&when);
                        assert!(opens && version == own, "{when}");
                    }
                }
            }
            for key in [UNSAFE, RETIRED] {
                let found = world.store.key_withdrawal(reference(key)).await.unwrap();
                assert!(found.is_some() || files == 2, "{when}");
            }
            assert!(is_not_theirs(&world).await || files == 2, "{when}");
            assert!(world.is_copy_right().await, "{when}");
            world.store.clone().close().await.unwrap();
            std::fs::remove_dir_all(&folder).unwrap();
        }
    }
    eprintln!("{first} pages and {second}: {named} named, {saved} saved");
    assert!(named > 0 && saved > named * 5, "{named} {saved}");
}

/// Runs this in a thread that ends after some steps, and says whether it came to its end.
pub(super) fn stopped_after<T: Send + 'static>(
    steps: usize,
    work: impl FnOnce() -> T + Send + 'static,
) -> bool {
    let thread = std::thread::spawn(move || {
        file::STOP.set(Some(steps));
        drop(work());
    });
    thread.join().is_ok()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_while_it_is_mended_loses_nothing() {
    let mut world = filled().await;
    let source = world.folder();
    // With a log beside it, whose place the new one must not get.
    for with_log in [false, true] {
        let mut stops = 0;
        for steps in 0.. {
            assert!(steps < 300, "it never ends");
            let folder = copy_of(&mut world, &source);
            damage(&folder.join(file::FILE), 1, How::Zeros);
            if with_log {
                std::fs::write(folder.join("keys.db-wal"), vec![7; 5000]).unwrap();
            }
            let again = folder.clone();
            let is_through = stopped_after(steps, move || file::open(&again).unwrap());
            // And once more while it goes on.
            let again = folder.clone();
            stopped_after(steps % 5, move || file::open(&again).map(drop));
            world.store = KeyStore::open_in(&folder).await.unwrap();
            let when = format!("after {steps} steps");
            assert_all_is_there(&mut world, &when).await;
            assert!((1..=3).contains(&kept(&world).await), "{when}");
            assert!(!folder.join("keys.mended.new").exists());
            world.store.clone().close().await.unwrap();
            std::fs::remove_dir_all(&folder).unwrap();
            if is_through {
                break;
            }
            stops += 1;
        }
        assert!(stops > 10, "{stops}");
    }
}

/// SQLite takes a log for that of whatever file it lies beside. This one is whole, and another database's.
#[tokio::test(flavor = "multi_thread")]
async fn a_log_of_the_damaged_file_is_not_read_into_the_new_one() {
    let mut world = filled().await;
    let source = world.folder();
    let other = World::new().await;
    asked(&other.store, Version { key: 6, ..FIRST }).await;
    let log = std::fs::read(other.folder().join("keys.db-wal")).unwrap();
    assert!(log.len() > PAGE);
    let mut waited = 0;
    for steps in 0.. {
        assert!(steps < 300, "it never ends");
        let folder = copy_of(&mut world, &source);
        damage(&folder.join(file::FILE), 1, How::Zeros);
        let again = folder.clone();
        let is_through = stopped_after(steps, move || file::open(&again).unwrap());
        let is_waiting = folder.join("keys.mended-1.db").exists();
        if is_waiting {
            waited += 1;
            std::fs::write(folder.join("keys.db-wal"), &log).unwrap();
            world.store = KeyStore::open_in(&folder).await.unwrap();
            assert_all_is_there(&mut world, &format!("after {steps} steps")).await;
            assert_eq!(world.look(6).await, None);
            world.store.clone().close().await.unwrap();
        }
        std::fs::remove_dir_all(&folder).unwrap();
        if is_through {
            break;
        }
    }
    assert!(waited > 1, "{waited}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_while_the_copy_is_written_leaves_two_whole_files() {
    let stop = |steps| {
        move |_: &mut Connection, _: &Path| {
            file::STOP.set(steps);
            Ok(())
        }
    };
    for is_removal in [false, true] {
        let mut stops = 0;
        for steps in 0.. {
            assert!(steps < 300, "it never ends");
            let mut world = World::new().await;
            for own in OWN {
                asked(&world.store, own).await;
            }
            let (key, ..) = world.look(0).await.unwrap();
            let from = world.store.own_key(key).await.unwrap().id;
            let next = Version {
                version: 2,
                ..FIRST
            };
            world.store.call(stop(Some(steps))).await.unwrap();
            let done = if is_removal {
                world.store.remove_own_key(key).await
            } else {
                let form = next.form(KeyKind::OpenPgp);
                let changed = world.store.change_own_key(key, from, form, None, None);
                changed.await.map(drop)
            };
            world.store.call(stop(None)).await.unwrap();
            // Each file by itself: the other is gone.
            for lost in [None, Some(file::FILE), Some(file::COPY)] {
                world.die().await;
                if let Some(lost) = lost {
                    world.store.clone().close().await.unwrap();
                    std::fs::remove_file(world.folder().join(lost)).unwrap();
                    world.store = KeyStore::open_in(world.folder()).await.unwrap();
                }
                let (_, version, _) = world.look(1).await.unwrap();
                assert_eq!(version, OWN[1]);
                let found = world.look(0).await.map(|(_, version, _)| version);
                match (&done, is_removal) {
                    (Ok(()), true) => {
                        assert!(found.is_none() && !world.is_in_a_file(&FIRST.text()));
                    }
                    (Ok(()), false) => assert_eq!(found, Some(next)),
                    // It ended before it could say so. What it did may be done, and the key is whole in either way.
                    (Err(_), true) => assert!(found.is_none() || found == Some(FIRST)),
                    (Err(_), false) => assert!([Some(FIRST), Some(next)].contains(&found)),
                }
                assert_eq!(kept(&world).await, 0, "{is_removal}, {steps}");
                assert!(world.is_copy_right().await);
            }
            if done.is_ok() {
                break;
            }
            stops += 1;
        }
        assert!(stops > 4, "{stops}");
    }
}

/// All that are kept, as after a user who was asked about each.
pub(super) async fn delete_all_damaged(store: &KeyStore) {
    let files = store.look_at_damaged_files().await.unwrap();
    assert!(store.delete_damaged_files(files).await.unwrap());
}

/// What the user agreed to are the files he was asked about. One that is another by now, or has another beside it, is not deleted.
#[tokio::test]
async fn only_the_damaged_files_that_were_asked_about_are_deleted() {
    let mut world = filled().await;
    let folder = world.folder();
    damage(&folder.join(file::FILE), 1, How::Zeros);
    world.store = KeyStore::open_in(&folder).await.unwrap();
    let store = world.store.clone();
    let first = folder.join("keys.damaged-1.db");
    let second = folder.join("keys.damaged-2.db");
    std::fs::write(&second, "what is left of another").unwrap();
    let asked = store.look_at_damaged_files().await.unwrap();
    let names: Vec<&str> = asked.iter().map(|file| &file.name[..]).collect();
    assert_eq!(names, ["keys.damaged-1.db", "keys.damaged-2.db"]);
    assert_eq!(store.look_at_damaged_files().await.unwrap(), asked);
    let before = std::fs::read(&first).unwrap();
    let time = std::fs::metadata(&first).unwrap().modified().unwrap();

    // Repaired: as large as before, and with its old time.
    let mut repaired = before.clone();
    repaired[5000] ^= 1;
    std::fs::write(&first, &repaired).unwrap();
    let opened = std::fs::File::options().write(true).open(&first).unwrap();
    opened.set_modified(time).unwrap();
    drop(opened);
    assert!(!store.delete_damaged_files(asked.clone()).await.unwrap());
    assert_eq!(std::fs::read(&first).unwrap(), repaired);
    assert!(second.exists());

    // As it was again, but another came.
    std::fs::write(&first, &before).unwrap();
    let asked = store.look_at_damaged_files().await.unwrap();
    let third = folder.join("keys.damaged-3.db");
    std::fs::write(&third, "found just now").unwrap();
    assert!(!store.delete_damaged_files(asked.clone()).await.unwrap());
    assert!(first.exists() && second.exists() && third.exists());

    // One went, and with the new one there are as many as before.
    std::fs::remove_file(&second).unwrap();
    assert!(!store.delete_damaged_files(asked.clone()).await.unwrap());
    assert!(first.exists() && third.exists());
    std::fs::remove_file(&third).unwrap();
    assert!(!store.delete_damaged_files(asked).await.unwrap());
    assert!(first.exists());

    // Asked anew.
    let asked = store.look_at_damaged_files().await.unwrap();
    assert_eq!(asked.len(), 1);
    assert!(store.delete_damaged_files(asked).await.unwrap());
    let left = store.damaged_files().await.unwrap();
    assert_eq!(left, [] as [std::path::PathBuf; 0]);
}

/// While a damaged file is kept, nobody is told that a key is gone.
#[tokio::test]
async fn a_key_is_removed_when_no_damaged_file_is_left() {
    let mut world = filled().await;
    let folder = world.folder();
    damage(&folder.join(file::FILE), 1, How::Zeros);
    world.store = KeyStore::open_in(&folder).await.unwrap();
    let store = world.store.clone();
    let (key, ..) = world.look(0).await.unwrap();
    let files = store.damaged_files().await.unwrap();
    assert_eq!(
        files,
        [folder.canonicalize().unwrap().join("keys.damaged-1.db")]
    );
    let refused = store.remove_own_key(key).await;
    assert!(matches!(refused, Err(StoreError::KeyInDamagedFile)));
    assert!(world.look(0).await.is_some());
    delete_all_damaged(&store).await;
    delete_all_damaged(&store).await;
    store.remove_own_key(key).await.unwrap();
    assert!(world.look(0).await.is_none() && !world.is_in_a_file(&FIRST.text()));
}

/// Something is in the way of the copy. A new key is safe without it; a removed one would still be in it.
#[tokio::test]
async fn without_the_copy_a_key_can_come_and_not_go() {
    let mut world = World::new().await;
    asked(&world.store, OWN[0]).await;
    let way = world.folder().join("keys.copy.new");
    std::fs::create_dir(&way).unwrap();
    asked(&world.store, OWN[1]).await;
    assert!(!world.is_copy_right().await);
    let (key, ..) = world.look(0).await.unwrap();
    let refused = world.store.remove_own_key(key).await;
    // Windows says of a folder in the way that it may not be written.
    let is_told = matches!(
        refused,
        Err(StoreError::Io { .. } | StoreError::ReadOnly { .. })
    );
    assert!(is_told, "{refused:?}");
    assert!(world.look(0).await.is_some());
    // Once the way is free, the next start writes it.
    world.die().await;
    assert!(world.is_copy_right().await);
    let (key, ..) = world.look(0).await.unwrap();
    world.store.remove_own_key(key).await.unwrap();
    assert!(!world.is_in_a_file(&FIRST.text()));
}

/// SQLite sees nothing wrong with these: a key with another name or another number, a withdrawal that says less, a stranger's.
#[tokio::test]
async fn what_only_a_check_sum_notices_is_mended() {
    for sql in [
        "UPDATE own_keys SET name = randomblob(length(name)) WHERE kind = 'openpgp'",
        "UPDATE own_keys SET certificate = randomblob(32) WHERE kind = 'smime'",
        "UPDATE own_keys SET id = zeroblob(16) WHERE kind = 'openpgp'",
        "UPDATE own_keys SET birth = randomblob(16)",
        "UPDATE own_keys SET came = 0",
        "UPDATE own_keys SET added_at = added_at + 1",
        "UPDATE own_keys SET backed_up_at = 5",
        "UPDATE own_key_forms SET sealed = CAST(sealed || x'00' AS BLOB)",
        "UPDATE own_key_forms SET key_id = zeroblob(16)",
        "UPDATE own_key_forms SET number = 0",
        "UPDATE own_key_forms SET births = CAST(births || randomblob(16) AS BLOB)",
        "UPDATE own_key_forms SET backed_up_at = 5",
        "UPDATE own_key_forms SET entry_id = NULL WHERE entry_id IS NOT NULL",
        "UPDATE own_key_forms SET parts = CAST(parts || parts AS BLOB) WHERE kind = 'openpgp'",
        "UPDATE own_key_entries SET form_id = zeroblob(16)",
        "UPDATE own_key_entries SET births = zeroblob(16)",
        "UPDATE own_key_entries SET mark = zeroblob(16)",
        "UPDATE own_key_addresses SET birth = zeroblob(16)",
        "UPDATE own_key_addresses SET address = 'you@example.com' WHERE address = 'me@example.com'",
        "UPDATE own_key_uses SET key_id = zeroblob(16)",
        "UPDATE own_key_uses SET births = zeroblob(16)",
        "UPDATE key_choices SET goes_along = 1 - goes_along",
        "UPDATE key_choices SET birth = zeroblob(16)",
        "UPDATE key_choices SET remind_at = 5",
        "UPDATE key_settings SET asks = 0",
        "UPDATE key_settings SET number = number + 1",
        "UPDATE peer_choices SET is_always = 0",
        "UPDATE peer_choices SET number = number + 1",
        "UPDATE peer_choices SET address = NULL",
        "UPDATE trusted_companies SET certificate = CAST(certificate || x'00' AS BLOB)",
        "UPDATE trusted_companies SET since = since + 1",
        "UPDATE trusted_companies SET number = number + 1",
        "UPDATE trusted_companies SET id = zeroblob(32)",
        "UPDATE trusted_companies SET certificate = NULL, since = NULL",
        "UPDATE peer_records SET said = said + 1 WHERE said > 0",
        "UPDATE peer_records SET found = 'same' WHERE said > 0",
        "UPDATE withdrawn_keys SET withdrawn_at = withdrawn_at + 1",
        "UPDATE peer_records SET check_sum = zeroblob(32)",
        "UPDATE withdrawn_keys SET check_sum = zeroblob(32)",
    ] {
        let mut world = filled().await;
        let folder = world.folder();
        world.store = KeyStore::open_in(&folder).await.unwrap();
        rows::spoil(&world.store, sql).await;
        world.store.clone().close().await.unwrap();
        world.store = KeyStore::open_in(&folder).await.expect(sql);
        assert_eq!(kept(&world).await, 1, "{sql}");
        assert_all_is_there(&mut world, sql).await;
    }
}

/// What is damaged while my-mail runs is still whole in the copy, and no later change writes over that.
#[tokio::test]
async fn a_damaged_database_does_not_write_over_its_copy() {
    for sql in [
        "UPDATE own_key_forms SET sealed = x'00'",
        "UPDATE own_keys SET name = x'00'",
        "UPDATE withdrawn_keys SET learnt_at = 0",
    ] {
        let mut world = World::new().await;
        asked(&world.store, OWN[0]).await;
        let old = withdrawal(RETIRED, WhyWithdrawn::Retired);
        world.store.withdraw_key(old.clone()).await.unwrap();
        rows::spoil(&world.store, sql).await;
        asked(&world.store, OWN[1]).await;
        let new = withdrawal(UNSAFE, WhyWithdrawn::Unsafe);
        world.store.withdraw_key(new.clone()).await.unwrap();
        world.store.clone().close().await.unwrap();
        world.store = KeyStore::open_in(world.folder()).await.unwrap();
        assert_eq!(kept(&world).await, 1, "{sql}");
        for own in OWN {
            let (_, version, _) = world.look(own.key).await.expect(sql);
            assert_eq!(version, own);
        }
        for one in [old, new] {
            let found = world.store.key_withdrawal(one.key.clone()).await.unwrap();
            assert_eq!(found, Some(one), "{sql}");
        }
        assert!(world.is_copy_right().await);
    }
}

/// Others' keys aren't in the copy. A damaged page takes only those on it, not all after it.
#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_page_takes_no_more_of_others_than_is_on_it() {
    let mut world = World::new().await;
    for key in 0..200 {
        let new = NewPeerKey {
            source: KeySource::Domain,
            ..new_peer(key, 1, None, 0, 1)
        };
        world.store.keep_peer_key(new).await.unwrap();
    }
    world.store.clone().close().await.unwrap();
    let file = world.folder().join(file::FILE);
    let bytes = std::fs::read(&file).unwrap();
    let words = b"public 100 v1";
    let place = bytes.windows(words.len()).position(|part| part == words);
    let page = place.unwrap() / PAGE;
    let has = |part: &[u8]| part.windows(7).filter(|word| word == b"public ").count();
    let on_it = has(&bytes[page * PAGE..(page + 1) * PAGE]);
    assert!((1..100).contains(&on_it), "{on_it}");
    damage(&file, page, How::Zeros);
    world.store = KeyStore::open_in(world.folder()).await.unwrap();
    assert_eq!(kept(&world).await, 1);
    // Every other one is a certificate, which has no such words in it.
    let mut here = 0;
    for key in (0..200).step_by(2) {
        here += usize::from(
            world
                .store
                .peer_key(reference(key))
                .await
                .unwrap()
                .is_some(),
        );
    }
    assert_eq!(here, 100 - on_it);
}

/// The disk says it wrote, and wrote something else. The file that is there stays.
#[tokio::test]
async fn a_file_that_was_written_wrong_takes_no_place() {
    let mut world = filled().await;
    let folder = world.folder();
    let copy = std::fs::read(folder.join(file::COPY)).unwrap();
    // While it is mended, on a thread of ours, as the store starts its own.
    let source = folder.clone();
    let folder = copy_of(&mut world, &source);
    damage(&folder.join(file::FILE), 1, How::Zeros);
    let before = std::fs::read(folder.join(file::FILE)).unwrap();
    let wrong = |folder: PathBuf| {
        let thread = std::thread::spawn(move || {
            file::WRONG.set(true);
            file::open(&folder).map(drop)
        });
        thread.join().unwrap()
    };
    let refused = wrong(folder.clone());
    assert!(matches!(refused, Err(StoreError::Io { .. })), "{refused:?}");
    assert_eq!(std::fs::read(folder.join(file::FILE)).unwrap(), before);
    assert_eq!(std::fs::read(folder.join(file::COPY)).unwrap(), copy);
    world.store = KeyStore::open_in(&folder).await.unwrap();
    assert_all_is_there(&mut world, "after a wrong one").await;
    // With a change: the key is changed, and the copy is the one before. With a removal: nothing is.
    let is_wrong = |is_wrong| {
        move |_: &mut Connection, _: &Path| {
            file::WRONG.set(is_wrong);
            Ok(())
        }
    };
    delete_all_damaged(&world.store).await;
    world.store.call(is_wrong(true)).await.unwrap();
    let copy = std::fs::read(folder.join(file::COPY)).unwrap();
    asked(&world.store, Version { key: 6, ..FIRST }).await;
    let (key, ..) = world.look(1).await.unwrap();
    let refused = world.store.remove_own_key(key).await;
    assert!(matches!(refused, Err(StoreError::Io { .. })), "{refused:?}");
    assert_eq!(std::fs::read(folder.join(file::COPY)).unwrap(), copy);
    world.store.call(is_wrong(false)).await.unwrap();
    world.store.remove_own_key(key).await.unwrap();
    assert!(world.is_copy_right().await && world.look(1).await.is_none());
}

/// The database has more than its copy: what is whole in it counts, and the copy for the rest.
#[tokio::test]
async fn the_copy_counts_for_what_the_database_lost() {
    let next = Version {
        version: 2,
        ..FIRST
    };
    for is_lost in [false, true] {
        let mut world = World::new().await;
        asked(&world.store, FIRST).await;
        world
            .store
            .withdraw_key(withdrawal(RETIRED, WhyWithdrawn::Retired))
            .await
            .unwrap();
        std::fs::create_dir(world.folder().join("keys.copy.new")).unwrap();
        let (key, ..) = world.look(0).await.unwrap();
        let from = world.store.own_key(key).await.unwrap().id;
        let form = next.form(KeyKind::OpenPgp);
        world
            .store
            .change_own_key(key, from, form, None, None)
            .await
            .unwrap();
        asked(&world.store, OWN[1]).await;
        for key in [UNSAFE, RETIRED] {
            let new = withdrawal(key, WhyWithdrawn::Unsafe);
            world.store.withdraw_key(new).await.unwrap();
        }
        rows::spoil(
            &world.store,
            if is_lost {
                "UPDATE own_key_forms SET sealed = x'00' WHERE number = (SELECT max(number) FROM own_key_forms AS o WHERE o.key_id = own_key_forms.key_id)"
            } else {
                "UPDATE own_key_forms SET sealed = x'00' WHERE NOT number = (SELECT max(number) FROM own_key_forms AS o WHERE o.key_id = own_key_forms.key_id)"
            },
        )
        .await;
        let _ = std::fs::remove_dir(world.folder().join("keys.copy.new"));
        world.die().await;
        // The first is as it was before, from the copy; of the second there is only its name.
        let expected = if is_lost { FIRST } else { next };
        assert_eq!(world.look(0).await.unwrap().1, expected);
        let keys = world.store.own_keys().await.unwrap();
        let second = keys.iter().find(|own| own.key == reference(1)).unwrap();
        assert_eq!(second.is_damaged, is_lost);
        for key in [UNSAFE, RETIRED] {
            let found = world.store.key_withdrawal(reference(key)).await.unwrap();
            assert_eq!(found.unwrap().why, WhyWithdrawn::Unsafe);
        }
        // Named once and for all: it isn't mended again and again.
        assert_eq!(kept(&world).await, 1);
        world.store.clone().close().await.unwrap();
        world.store = KeyStore::open_in(world.folder()).await.unwrap();
        assert_eq!(kept(&world).await, 1);
        assert_eq!(world.store.own_keys().await.unwrap(), keys);
    }
}

/// What the key was before is better than nothing: it opens old mail. The passphrase of what can't be read stays, as a backup may
/// bring that form back.
#[tokio::test]
async fn a_key_goes_on_as_what_it_was_before() {
    const SPOIL: &str = "UPDATE own_key_forms SET public = x'00' WHERE number = (SELECT max(number) FROM own_key_forms AS o WHERE o.key_id = own_key_forms.key_id)";
    let mut world = World::new().await;
    world.add(FIRST, NewPassphrase::Saved).await.unwrap();
    let (key, ..) = world.look(0).await.unwrap();
    let next = Version {
        version: 2,
        passphrase: 2,
        ..FIRST
    };
    let told = world.change(key, next, Some(NewPassphrase::Saved)).await;
    assert_eq!(told.unwrap(), Told::Saved);
    rows::spoil(&world.store, SPOIL).await;
    // The copy is damaged in the same place.
    let copy = Connection::open(world.folder().join(file::COPY)).unwrap();
    copy.execute_batch(SPOIL).unwrap();
    drop(copy);
    world.die().await;
    world.start().await.unwrap();
    let (key, version, opens) = world.look(0).await.unwrap();
    assert!(opens && version == FIRST);
    assert_eq!(world.keyring.kept.len(), 2);
    // It goes with the key.
    delete_all_damaged(&world.store).await;
    world.remove(key).await.unwrap();
    assert_eq!(world.keyring.kept.len(), 0);
    world.assert_no_loose_ends().await;
}

#[tokio::test]
async fn a_key_that_was_only_coming_is_not_a_damaged_one() {
    let mut world = World::new().await;
    asked(&world.store, FIRST).await;
    let new = new_key(OWN[1], NewPassphrase::Saved);
    world.store.add_own_key(new).await.unwrap();
    let copy = std::fs::read(world.folder().join(file::COPY)).unwrap();
    world.die().await;
    world.store.clone().close().await.unwrap();
    std::fs::remove_file(world.folder().join(file::FILE)).unwrap();
    std::fs::write(world.folder().join(file::COPY), copy).unwrap();
    world.store = KeyStore::open_in(world.folder()).await.unwrap();
    // There was nothing to keep.
    assert_eq!(kept(&world).await, 0);
    let keys = world.store.own_keys().await.unwrap();
    assert!(keys.len() == 1 && !keys[0].is_damaged);
    assert_eq!(
        world.store.own_key_work().await.unwrap().unfinished.len(),
        1
    );
    world.start().await.unwrap();
    world.assert_no_loose_ends().await;
}

/// It is never written over, whoever put it there.
#[tokio::test]
async fn a_file_that_is_not_ours_is_kept() {
    for is_database in [false, true] {
        let world = World::new().await;
        let folder = world.directory.path().join("other");
        std::fs::create_dir(&folder).unwrap();
        let file = folder.join(file::FILE);
        if is_database {
            let other = Connection::open(&file).unwrap();
            other.execute_batch("CREATE TABLE theirs (x)").unwrap();
        } else {
            std::fs::write(&file, "no database, whatever its name").unwrap();
        }
        let before = std::fs::read(&file).unwrap();
        let store = KeyStore::open_in(&folder).await.unwrap();
        let kept = store.damaged_files().await.unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!(std::fs::read(&kept[0]).unwrap(), before);
        assert_eq!(store.own_keys().await.unwrap(), []);
    }
}

#[tokio::test]
async fn a_newer_file_is_left_alone() {
    let mut world = filled().await;
    let folder = world.folder();
    let newer = Connection::open(folder.join(file::FILE)).unwrap();
    newer.pragma_update(None, "user_version", 99).unwrap();
    newer
        .execute("UPDATE key_steps SET version = 99", [])
        .unwrap();
    drop(newer);
    let before = std::fs::read(folder.join(file::COPY)).unwrap();
    let error = KeyStore::open_in(&folder).await.unwrap_err();
    assert!(
        matches!(error, StoreError::TooNew { found: 99, .. }),
        "{error:?}"
    );
    assert_eq!(std::fs::read(folder.join(file::COPY)).unwrap(), before);
    world.opened += 1;
}

/// Two my-mails: the file isn't taken away under the hands of the one that has it open.
#[tokio::test]
async fn a_file_in_use_is_not_mended() {
    let world = World::new().await;
    asked(&world.store, FIRST).await;
    rows::spoil(&world.store, "UPDATE own_key_forms SET sealed = x'00'").await;
    let second = KeyStore::open_in(world.folder()).await.unwrap_err();
    assert!(matches!(second, StoreError::Busy { .. }), "{second:?}");
    assert!(second.is_about_keys());
    let folder = world.folder();
    world.store.clone().close().await.unwrap();
    // Closing answers before the thread has ended.
    let again = KeyStore::open_in(&folder).await.unwrap();
    let stored = again.own_keys().await.unwrap();
    assert!(!stored[0].is_damaged, "the copy had it");
}

#[cfg(unix)]
#[tokio::test]
async fn every_file_is_for_the_user_alone_and_no_link_is_followed() {
    use std::os::unix::fs::PermissionsExt as _;

    let mut world = filled().await;
    let folder = world.folder();
    damage(&folder.join(file::FILE), 1, How::Zeros);
    world.store = KeyStore::open_in(&folder).await.unwrap();
    asked(&world.store, Version { key: 6, ..FIRST }).await;
    let mut files = 0;
    for file in std::fs::read_dir(&folder).unwrap() {
        let file = file.unwrap();
        let mode = file.metadata().unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "{:?}", file.file_name());
        files += 1;
    }
    assert!(files >= 4, "{files}");
    world.store.clone().close().await.unwrap();
    // A link in the place of the copy is replaced, and what it leads to isn't touched.
    let elsewhere = world.directory.path().join("elsewhere");
    std::fs::write(&elsewhere, "theirs").unwrap();
    std::fs::remove_file(folder.join(file::COPY)).unwrap();
    std::os::unix::fs::symlink(&elsewhere, folder.join(file::COPY)).unwrap();
    world.store = KeyStore::open_in(&folder).await.unwrap();
    assert!(world.is_copy_right().await);
    assert_eq!(std::fs::read(&elsewhere).unwrap(), b"theirs");
    world.store.clone().close().await.unwrap();
    std::fs::remove_file(folder.join("keys.lock")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, folder.join("keys.lock")).unwrap();
    let error = KeyStore::open_in(&folder).await.unwrap_err();
    assert!(
        matches!(error, StoreError::SymbolicLink { .. }),
        "{error:?}"
    );
}
