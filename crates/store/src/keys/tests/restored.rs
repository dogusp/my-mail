//! Files that come from different days: one brought back from a backup, one without its log, two that went on apart, two that have
//! nothing to do with each other; with a stop after every step.

use super::computers::is_in_use;
use super::damage::{How, damage, delete_all_damaged, kept, person, stopped_after, withdrawal};
use super::joined::now;
use super::others::new_peer;
use super::rows::{FIRST, asked, id, spoil};
use super::*;

pub(super) const SECOND: Version = Version { key: 1, ..FIRST };
pub(super) const THIRD: Version = Version { key: 6, ..FIRST };
pub(super) const REMOVED: Version = Version { key: 3, ..FIRST };
/// Somebody else's, whom the user knows something about.
pub(super) const OTHERS: u8 = 4;

/// The two files as they were at one moment.
pub(super) struct Files {
    pub(super) main: Vec<u8>,
    pub(super) copy: Vec<u8>,
}

/// What lies in the folder, with my-mail closed for that moment.
pub(super) async fn files(world: &mut World) -> Files {
    world.store.clone().close().await.unwrap();
    let read = |name| std::fs::read(world.folder().join(name)).unwrap();
    let files = Files {
        main: read(file::FILE),
        copy: read(file::COPY),
    };
    world.store = KeyStore::open_in(world.folder()).await.unwrap();
    files
}

/// A new folder with these, and my-mail closed.
pub(super) async fn lay(world: &mut World, main: &[u8], copy: &[u8]) -> std::path::PathBuf {
    world.store.clone().close().await.unwrap();
    world.opened += 1;
    let folder = world.folder();
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join(file::FILE), main).unwrap();
    std::fs::write(folder.join(file::COPY), copy).unwrap();
    folder
}

/// Every private half that is here of this key, whatever it is to it.
async fn forms_of(world: &World, key: u8) -> Vec<Vec<u8>> {
    let (key, ..) = world.look(key).await.unwrap();
    let forms = world.store.call(move |connection, path| {
        Db::new(connection, path).all(
            "SELECT sealed FROM own_key_forms WHERE key_id = ?1",
            [key],
            |row| row.get(0),
        )
    });
    forms.await.unwrap()
}

pub(super) async fn is_unsafe(world: &World, key: u8) -> bool {
    let found = world.store.key_withdrawal(reference(key)).await.unwrap();
    found.is_some_and(|one| one.why == WhyWithdrawn::Unsafe)
}

async fn change(world: &World, version: Version) {
    let (key, ..) = world.look(version.key).await.unwrap();
    let from = world.store.own_key(key).await.unwrap().id;
    let form = version.form(reference(version.key).kind());
    let changed = world.store.change_own_key(key, from, form, None, None);
    changed.await.unwrap();
}

pub(super) async fn remove(world: &World, key: u8) {
    let (key, ..) = world.look(key).await.unwrap();
    world.store.remove_own_key(key).await.unwrap();
}

/// The first and the third key, and somebody who is known.
pub(super) async fn begun() -> World {
    let world = World::new().await;
    asked(&world.store, FIRST).await;
    asked(&world.store, REMOVED).await;
    let new = new_peer(OTHERS, 1, None, 0, 1);
    world.store.keep_peer_key(new).await.unwrap();
    world
}

/// What the user did after the backup: another key, one removed, one taken back, and one that is somebody else's.
pub(super) async fn gone_on(world: &World) {
    asked(&world.store, SECOND).await;
    remove(world, REMOVED.key).await;
    let taken = withdrawal(8, WhyWithdrawn::Unsafe);
    world.store.withdraw_key(taken).await.unwrap();
    let said = world
        .store
        .say_of_peer_key(person(), reference(OTHERS), KeyWord::Other, at(5));
    said.await.unwrap();
}

pub(super) async fn assert_gone_on(world: &World, when: &str) {
    for own in [FIRST, SECOND] {
        let found = world.look(own.key).await.map(|(_, version, _)| version);
        assert_eq!(found, Some(own), "{when}");
    }
    assert_eq!(world.look(REMOVED.key).await, None, "{when}");
    assert!(is_unsafe(world, 8).await, "{when}");
    let records = world.store.peer_records(Some(person())).await.unwrap();
    assert!(
        records.iter().any(|one| one.found == KeyWord::Other),
        "{when}"
    );
    assert!(world.is_copy_right().await, "{when}");
}

/// Opens it with a stop after every step, and again with one after a few, and looks at what is there then.
async fn at_every_stop(
    world: &mut World,
    (main, copy): (&[u8], &[u8]),
    look: impl AsyncFn(&mut World, &str),
) {
    let mut stops = 0;
    for steps in 0.. {
        assert!(steps < 300, "it never ends");
        let folder = lay(world, main, copy).await;
        let again = folder.clone();
        let is_through = stopped_after(steps, move || file::open(&again).unwrap());
        let again = folder.clone();
        stopped_after(steps % 5, move || file::open(&again).map(drop));
        world.store = KeyStore::open_in(&folder).await.unwrap();
        look(world, &format!("after {steps} steps")).await;
        // It is done once.
        let before = world.store.damaged_files().await.unwrap();
        world.store.clone().close().await.unwrap();
        world.store = KeyStore::open_in(&folder).await.unwrap();
        look(world, &format!("after {steps} steps, and again")).await;
        assert_eq!(world.store.damaged_files().await.unwrap(), before);
        if is_through {
            break;
        }
        stops += 1;
    }
    assert!(stops > 2, "{stops}");
}

fn names(files: &[std::path::PathBuf]) -> Vec<&str> {
    let names = files.iter().map(|file| file.file_name().unwrap());
    names.map(|name| name.to_str().unwrap()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_older_database_does_not_take_the_place_of_a_newer_copy() {
    let mut world = begun().await;
    let old = files(&mut world).await;
    gone_on(&world).await;
    let new = files(&mut world).await;
    let before = old.main.clone();
    at_every_stop(&mut world, (&old.main, &new.copy), async |world, when| {
        assert_gone_on(world, when).await;
        // All of the older one is in it, but what was removed since.
        assert_eq!(kept(world).await, 0, "{when}");
        assert!(!world.is_in_a_file(&REMOVED.text()), "{when}");
        // Others' keys aren't in the copy, and stay.
        let known = world.store.peer_key(reference(OTHERS)).await.unwrap();
        assert!(known.is_some(), "{when}");
    })
    .await;
    assert_eq!(before, old.main);
    remove(&world, 0).await;
    assert!(!world.is_in_a_file(&FIRST.text()));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_older_copy_brings_nothing_back() {
    let mut world = begun().await;
    let old = files(&mut world).await;
    gone_on(&world).await;
    let new = files(&mut world).await;
    at_every_stop(&mut world, (&new.main, &old.copy), async |world, when| {
        assert_gone_on(world, when).await;
        assert_eq!(kept(world).await, 0, "{when}");
        assert!(!world.is_in_a_file(&REMOVED.text()), "{when}");
    })
    .await;
}

/// As a disk leaves it that lost what was written last, or a backup that took the file alone.
#[tokio::test]
async fn a_database_without_its_log_takes_the_rest_from_the_copy() {
    let mut world = begun().await;
    world.store.clone().close().await.unwrap();
    world.store = KeyStore::open_in(world.folder()).await.unwrap();
    gone_on(&world).await;
    let read = |name| std::fs::read(world.folder().join(name)).unwrap();
    let (main, copy) = (read(file::FILE), read(file::COPY));
    let folder = lay(&mut world, &main, &copy).await;
    world.store = KeyStore::open_in(&folder).await.unwrap();
    assert_gone_on(&world, "without the log").await;
}

/// Both were changed after the backup: no key goes but one the user removed, and nothing is good again that was taken back.
#[tokio::test(flavor = "multi_thread")]
async fn two_that_went_apart_are_put_together() {
    let mut world = begun().await;
    let taken = |key, why| withdrawal(key, why);
    let retired = taken(9, WhyWithdrawn::Retired);
    world.store.withdraw_key(retired).await.unwrap();
    let old = files(&mut world).await;
    gone_on(&world).await;
    let here = Version {
        version: 2,
        ..FIRST
    };
    change(&world, here).await;
    let one = files(&mut world).await;

    let folder = lay(&mut world, &old.main, &old.copy).await;
    world.store = KeyStore::open_in(&folder).await.unwrap();
    asked(&world.store, THIRD).await;
    // The same key as on the other side, brought in on this one too, in another form.
    let also = Version {
        version: 4,
        ..SECOND
    };
    asked(&world.store, also).await;
    let there = Version {
        version: 3,
        ..FIRST
    };
    change(&world, there).await;
    for one in [
        taken(9, WhyWithdrawn::Unsafe),
        taken(10, WhyWithdrawn::Unsafe),
    ] {
        world.store.withdraw_key(one).await.unwrap();
    }
    let other = files(&mut world).await;

    // Whichever file is which, what was written later is the key.
    for (main, copy) in [(&one.main, &other.copy), (&other.main, &one.copy)] {
        at_every_stop(&mut world, (main, copy), async |world, when| {
            for own in [there, also, THIRD] {
                let found = world.look(own.key).await.map(|(_, version, _)| version);
                assert_eq!(found, Some(own), "{when}");
            }
            assert_eq!(world.look(REMOVED.key).await, None, "{when}");
            for key in [8, 9, 10] {
                assert!(is_unsafe(world, key).await, "{key} {when}");
            }
            let records = world.store.peer_records(Some(person())).await.unwrap();
            assert!(records.iter().any(|one| one.found == KeyWord::Other));
            // Each as it was on the other side is there too.
            for versions in [[here, there], [SECOND, also]] {
                let forms = forms_of(world, versions[0].key).await;
                for version in versions {
                    let sealed = version.form(reference(version.key).kind()).sealed;
                    assert!(forms.contains(&sealed), "{version:?} {when}");
                }
            }
            assert_eq!(kept(world).await, 0, "{when}");
            assert!(world.is_copy_right().await, "{when}");
        })
        .await;
    }
}

/// An older database, in which the key is still what it was before. Its passphrase goes when nothing needs it any more, and not sooner.
#[tokio::test]
async fn a_passphrase_goes_with_its_form() {
    let mut world = World::new().await;
    world.add(FIRST, NewPassphrase::Saved).await.unwrap();
    world.start().await.unwrap();
    let old = files(&mut world).await;
    let (key, ..) = world.look(0).await.unwrap();
    let next = Version {
        version: 2,
        passphrase: 2,
        ..FIRST
    };
    let changed = world.change(key, next, Some(NewPassphrase::Saved)).await;
    assert_eq!(changed.unwrap(), Told::Saved);
    let new = files(&mut world).await;
    let folder = lay(&mut world, &old.main, &new.copy).await;
    world.store = KeyStore::open_in(&folder).await.unwrap();
    assert_eq!(world.store.own_key_work().await.unwrap().unneeded, []);
    assert_eq!(world.keyring.kept.len(), 2);
    world.start().await.unwrap();
    assert_eq!(world.look(0).await.map(|found| found.1), Some(next));
    assert_eq!(world.keyring.kept.len(), 1);
    world.assert_no_loose_ends().await;
    // The older one again: it brings back neither the form nor the entry.
    let new = files(&mut world).await;
    let folder = lay(&mut world, &old.main, &new.copy).await;
    world.store = KeyStore::open_in(&folder).await.unwrap();
    world.start().await.unwrap();
    assert_eq!(world.look(0).await, Some((key, next, true)));
    assert!(!world.is_in_a_file(&FIRST.text()));
    world.assert_no_loose_ends().await;
}

/// The copy lost a form. The database has all that can be read of it, and nobody can say what else there was: it is written again, and
/// kept.
#[tokio::test]
async fn a_copy_that_can_not_say_what_it_lost_is_kept() {
    let mut world = begun().await;
    let new = files(&mut world).await;
    let folder = lay(&mut world, &new.main, &new.copy).await;
    let copy = Connection::open(folder.join(file::COPY)).unwrap();
    copy.execute_batch(
        "UPDATE own_key_forms SET sealed = x'00' WHERE rowid = (SELECT max(rowid) FROM own_key_forms)",
    )
    .unwrap();
    drop(copy);
    let before = std::fs::read(folder.join(file::COPY)).unwrap();
    for _ in 0..2 {
        world.store = KeyStore::open_in(&folder).await.unwrap();
        let files = world.store.damaged_files().await.unwrap();
        assert_eq!(names(&files), ["keys.damaged-1.copy.db"]);
        assert_eq!(std::fs::read(&files[0]).unwrap(), before);
        assert!(world.is_copy_right().await);
        for own in [FIRST, REMOVED] {
            assert_eq!(world.look(own.key).await.map(|found| found.1), Some(own));
        }
        world.store.clone().close().await.unwrap();
    }
    world.store = KeyStore::open_in(&folder).await.unwrap();
}

/// Two that never had anything to do with each other: nothing says which is right, so both are.
#[tokio::test]
async fn two_of_different_keys_become_one() {
    let mut world = begun().await;
    let one = files(&mut world).await;
    let mut other = World::new().await;
    asked(&other.store, SECOND).await;
    let two = files(&mut other).await;
    let broken = spoiled(&one.main, FIRST.text().as_bytes());
    for (main, is_broken) in [(&one.main, false), (&broken, true)] {
        let folder = lay(&mut world, main, &two.copy).await;
        world.store = KeyStore::open_in(&folder).await.unwrap();
        for own in [SECOND, REMOVED] {
            assert_eq!(world.look(own.key).await.map(|found| found.1), Some(own));
        }
        let keys = world.store.own_keys().await.unwrap();
        let first = keys.iter().find(|own| own.key == reference(0)).unwrap();
        assert_eq!(first.is_damaged, is_broken);
        assert_eq!(kept(&world).await, usize::from(is_broken));
    }
}

#[tokio::test]
async fn a_copy_of_a_newer_my_mail_is_not_written_over() {
    let mut world = begun().await;
    let new = files(&mut world).await;
    let folder = lay(&mut world, &new.main, &new.copy).await;
    let copy = Connection::open(folder.join(file::COPY)).unwrap();
    copy.pragma_update(None, "user_version", 99).unwrap();
    copy.execute("UPDATE key_steps SET version = 99", [])
        .unwrap();
    drop(copy);
    let before = std::fs::read(folder.join(file::COPY)).unwrap();
    let Err(error) = KeyStore::open_in(&folder).await else {
        panic!("it was opened");
    };
    assert!(matches!(error, StoreError::TooNew { found: 99, .. }));
    assert_eq!(std::fs::read(folder.join(file::COPY)).unwrap(), before);
    world.store = KeyStore::open_in(world.directory.path().join("0"))
        .await
        .unwrap();
}

/// A key that was removed and brought in again is one key, whatever the copy says.
#[tokio::test]
async fn a_key_brought_in_again_is_there_once() {
    let mut world = World::new().await;
    asked(&world.store, FIRST).await;
    let old = files(&mut world).await;
    remove(&world, 0).await;
    let again = Version {
        version: 2,
        ..FIRST
    };
    asked(&world.store, again).await;
    let mut new = files(&mut world).await;
    // The row that says it was removed is damaged, so only its name tells that it is the same key.
    let folder = lay(&mut world, &new.main, &old.copy).await;
    world.store = KeyStore::open_in(&folder).await.unwrap();
    let sql = "UPDATE removed_births SET check_sum = zeroblob(32)";
    world
        .store
        .call(move |connection, path| Db::new(connection, path).run(sql, []))
        .await
        .unwrap();
    world.store.clone().close().await.unwrap();
    new.main = std::fs::read(folder.join(file::FILE)).unwrap();
    std::fs::write(folder.join(file::COPY), &old.copy).unwrap();
    world.store = KeyStore::open_in(&folder).await.unwrap();
    assert_eq!(world.store.own_keys().await.unwrap().len(), 1);
    assert_eq!(world.look(0).await.map(|found| found.1), Some(again));
    assert_eq!(kept(&world).await, 1);
    // And back again, from the backup beside the newer copy.
    let folder = lay(&mut world, &old.main, &new.copy).await;
    world.store = KeyStore::open_in(&folder).await.unwrap();
    assert_eq!(world.store.own_keys().await.unwrap().len(), 1);
    assert_eq!(world.look(0).await.map(|found| found.1), Some(again));
}

/// "Not theirs" is only in the copy, and the database is damaged somewhere else.
#[tokio::test]
async fn the_word_that_a_key_is_not_theirs_counts_from_either() {
    let mut world = begun().await;
    let old = files(&mut world).await;
    let say = |found| {
        world
            .store
            .say_of_peer_key(person(), reference(OTHERS), found, at(5))
    };
    say(KeyWord::Other).await.unwrap();
    let new = files(&mut world).await;
    for is_damaged in [false, true] {
        let folder = lay(&mut world, &old.main, &new.copy).await;
        if is_damaged {
            damage(&folder.join(file::FILE), 1, How::Zeros);
        }
        world.store = KeyStore::open_in(&folder).await.unwrap();
        let records = world.store.peer_records(Some(person())).await.unwrap();
        assert!(records.iter().any(|one| one.found == KeyWord::Other));
    }
    // On two sides at once: what was said later counts, whichever file it is in.
    for (is_later, word) in [(true, KeyWord::Same), (false, KeyWord::Other)] {
        let folder = lay(&mut world, &old.main, &old.copy).await;
        world.store = KeyStore::open_in(&folder).await.unwrap();
        set_clock(&world, (!is_later).then_some(1)).await;
        let right = world
            .store
            .say_of_peer_key(person(), reference(OTHERS), KeyWord::Same, at(6));
        right.await.unwrap();
        let right = files(&mut world).await;
        for (main, copy) in [(&new.main, &right.copy), (&right.main, &new.copy)] {
            let folder = lay(&mut world, main, copy).await;
            world.store = KeyStore::open_in(&folder).await.unwrap();
            let records = world.store.peer_records(Some(person())).await.unwrap();
            let found: Vec<_> = records.iter().map(|one| one.found).collect();
            assert_eq!(found, [word]);
        }
    }
}

/// The time as the store takes it, or the real one again.
pub(super) async fn set_clock(world: &World, time: Option<i64>) {
    let set = world.store.call(move |_, _| {
        records::CLOCK.set(time);
        Ok(())
    });
    set.await.unwrap();
}

/// What the user said of a key is taken back with the key, and no older file says it again.
#[tokio::test]
async fn that_a_key_is_theirs_does_not_come_back() {
    let mut world = begun().await;
    let say = |world: &World, found| {
        let store = world.store.clone();
        async move {
            let said = store.say_of_peer_key(person(), reference(OTHERS), found, at(5));
            said.await.unwrap();
        }
    };
    say(&world, KeyWord::Same).await;
    let old = files(&mut world).await;
    for is_removal in [false, true] {
        let folder = lay(&mut world, &old.main, &old.copy).await;
        world.store = KeyStore::open_in(&folder).await.unwrap();
        if is_removal {
            let removed = world.store.remove_peer_key(reference(OTHERS));
            removed.await.unwrap();
            assert_eq!(world.store.peer_records(None).await.unwrap(), []);
        } else {
            say(&world, KeyWord::Nothing).await;
        }
        let new = files(&mut world).await;
        for (main, copy) in [(&old.main, &new.copy), (&new.main, &old.copy)] {
            let folder = lay(&mut world, main, copy).await;
            world.store = KeyStore::open_in(&folder).await.unwrap();
            // The key itself may come again with mail, or from the older database.
            let again = new_peer(OTHERS, 1, None, 0, 7);
            let _ = world.store.keep_peer_key(again).await;
            let records = world.store.peer_records(None).await.unwrap();
            assert!(records.iter().all(|one| one.found == KeyWord::Nothing));
            assert!(!records.is_empty() || is_removal);
        }
    }
}

/// The new copy can't be put into its place. A key that was removed must not stay in the old one.
#[tokio::test]
async fn a_copy_that_can_not_be_replaced_goes_with_a_removed_key() {
    let world = begun().await;
    let refuse = |refuse| {
        move |_: &mut Connection, _: &Path| {
            file::NO_PLACE.set(refuse);
            Ok(())
        }
    };
    world.store.call(refuse(true)).await.unwrap();
    asked(&world.store, SECOND).await;
    assert!(world.folder().join(file::COPY).exists() && !world.is_copy_right().await);
    remove(&world, REMOVED.key).await;
    assert!(!world.folder().join(file::COPY).exists());
    assert!(!world.is_in_a_file(&REMOVED.text()));
    world.store.call(refuse(false)).await.unwrap();
    asked(&world.store, THIRD).await;
    assert!(world.is_copy_right().await);
}

#[cfg(unix)]
#[tokio::test]
async fn files_that_others_may_read_are_made_private_at_every_start() {
    use std::os::unix::fs::PermissionsExt as _;
    let mut world = begun().await;
    let folder = world.folder();
    damage_and_open(&mut world).await;
    world.store.clone().close().await.unwrap();
    let all = || {
        std::fs::read_dir(&folder)
            .unwrap()
            .map(|file| file.unwrap())
    };
    let mode = |file: &std::fs::DirEntry| file.metadata().unwrap().permissions().mode() & 0o777;
    for file in all() {
        std::fs::set_permissions(file.path(), std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    // A link in the place of one leads nowhere.
    let outside = world.directory.path().join("outside");
    std::fs::write(&outside, "somebody's").unwrap();
    std::fs::set_permissions(&outside, std::fs::Permissions::from_mode(0o644)).unwrap();
    std::os::unix::fs::symlink(&outside, folder.join("keys.link")).unwrap();
    world.store = KeyStore::open_in(&folder).await.unwrap();
    let mut seen = 0;
    for file in all().filter(|file| file.file_type().unwrap().is_file()) {
        assert_eq!(mode(&file) & 0o077, 0, "{:?}", file.file_name());
        seen += 1;
    }
    assert!(seen > 3 && kept(&world).await == 1);
    let outside = std::fs::metadata(outside).unwrap().permissions().mode();
    assert_eq!(outside & 0o777, 0o644);
}

#[cfg(unix)]
async fn damage_and_open(world: &mut World) {
    world.store.clone().close().await.unwrap();
    damage(&world.folder().join(file::FILE), 1, How::Zeros);
    world.store = KeyStore::open_in(world.folder()).await.unwrap();
}

/// Whoever has a chosen key could send it from any number of addresses.
#[tokio::test]
async fn a_chosen_key_takes_no_end_of_addresses_from_mail() {
    let world = World::new().await;
    let new = new_peer(0, 1, None, 0, 1);
    world.store.keep_peer_key(new).await.unwrap();
    let chosen = world.store.choose_peer_key(reference(0), true);
    chosen.await.unwrap();
    let from = |number: u32| address(&format!("a{number}@example.com"));
    for number in 0..150 {
        let seen = world
            .store
            .peer_key_seen(from(number), reference(0), KeySource::Mail, at(2));
        seen.await.unwrap();
    }
    let count = async || world.store.peer_records(None).await.unwrap().len();
    assert_eq!(count().await, 100);
    // An address that is known is seen again, one that was asked for is noted, and the key itself is still there.
    let seen = world
        .store
        .peer_key_seen(from(1), reference(0), KeySource::Mail, at(9));
    seen.await.unwrap();
    let known = world.store.peer_records(Some(from(1))).await.unwrap();
    assert_eq!(known[0].last_seen, at(9));
    let asked_for = world
        .store
        .peer_key_seen(from(500), reference(0), KeySource::Domain, at(9));
    asked_for.await.unwrap();
    assert_eq!(count().await, 101);
    assert!(world.store.peer_key(reference(0)).await.unwrap().is_some());
}

/// These bytes are something else, wherever they are.
pub(super) fn spoiled(bytes: &[u8], what: &[u8]) -> Vec<u8> {
    let mut bytes = bytes.to_vec();
    let mut at = 0;
    while let Some(found) = bytes[at..]
        .windows(what.len())
        .position(|part| part == what)
    {
        bytes[at + found + what.len() / 2] ^= 0x55;
        at += found + what.len();
    }
    bytes
}

/// The same bytes are lost in both files, and the user brings a backup of one of them back.
#[tokio::test]
async fn a_backup_after_a_loss_in_both_brings_it_back() {
    let mut world = begun().await;
    let taken = withdrawal(8, WhyWithdrawn::Unsafe);
    world.store.withdraw_key(taken).await.unwrap();
    let backup = files(&mut world).await;
    asked(&world.store, SECOND).await;
    let now = files(&mut world).await;
    let first = FIRST.text();
    for what in [first.as_bytes(), &[8; 32][..]] {
        let (main, copy) = (spoiled(&now.main, what), spoiled(&now.copy, what));
        let folder = lay(&mut world, &main, &copy).await;
        world.store = KeyStore::open_in(&folder).await.unwrap();
        let keys = world.store.own_keys().await.unwrap();
        let is_lost = keys.iter().any(|key| key.is_damaged) || !is_unsafe(&world, 8).await;
        assert!(is_lost, "the loss was not made");
        let after = files(&mut world).await;
        for (main, copy) in [(&backup.main, &after.copy), (&after.main, &backup.copy)] {
            let folder = lay(&mut world, main, copy).await;
            world.store = KeyStore::open_in(&folder).await.unwrap();
            for own in [FIRST, SECOND, REMOVED] {
                assert_eq!(world.look(own.key).await.map(|found| found.1), Some(own));
            }
            assert!(is_unsafe(&world, 8).await);
        }
    }
}

/// Each side got another part of the same key. The later one is the key, and the other waits until the two are put together.
#[tokio::test]
async fn two_parts_of_two_sides_both_stay() {
    let mut world = begun().await;
    let old = files(&mut world).await;
    let form = |version, parts: &[u8]| {
        let mut form = Version { version, ..FIRST }.form(KeyKind::OpenPgp);
        form.parts.extend(parts.iter().map(|part| KeyPart {
            name: name(*part),
            algorithm: 25,
            is_missing: false,
        }));
        form
    };
    let give = async |world: &World, form| {
        let keys = world.store.own_keys().await.unwrap();
        let key = keys.iter().find(|own| own.key == reference(0)).unwrap().id;
        let from = world.store.own_key(key).await.unwrap().id;
        let changed = world.store.change_own_key(key, from, form, None, None);
        changed.await.unwrap();
    };
    give(&world, form(2, &[70])).await;
    let one = files(&mut world).await;
    let folder = lay(&mut world, &old.main, &old.copy).await;
    world.store = KeyStore::open_in(&folder).await.unwrap();
    give(&world, form(3, &[80])).await;
    let two = files(&mut world).await;
    for (main, copy) in [(&one.main, &two.copy), (&two.main, &one.copy)] {
        let folder = lay(&mut world, main, copy).await;
        world.store = KeyStore::open_in(&folder).await.unwrap();
        let has = |world: &World, version| world.is_in_a_file(&Version { version, ..FIRST }.text());
        for _ in 0..2 {
            world.start().await.unwrap();
            assert!(!has(&world, 1), "both were made from it");
            assert!(has(&world, 2) && has(&world, 3));
        }
        let work = world.store.own_key_work().await.unwrap();
        assert_eq!((work.beside.len(), &work.unproven[..]), (1, &[][..]));
        let waiting = world.store.own_key_form(work.beside[0].form).await.unwrap();
        assert_eq!(Version::read(&waiting.form).version, 2);
        // Put together, and lasted: nothing waits any more.
        give(&world, form(4, &[70, 80])).await;
        world.start().await.unwrap();
        assert!(has(&world, 3), "it was written since this start");
        world.store.clone().close().await.unwrap();
        world.store = KeyStore::open_in(&folder).await.unwrap();
        world.start().await.unwrap();
        assert!(has(&world, 4) && !has(&world, 2) && !has(&world, 3));
        world.assert_no_loose_ends().await;
    }
}

/// Brought in on two computers that share the folder, joined, removed on one, and the other goes on.
#[tokio::test]
async fn a_key_of_two_sides_is_removed_once() {
    let mut world = begun().await;
    let old = files(&mut world).await;
    asked(&world.store, SECOND).await;
    let one = files(&mut world).await;
    let folder = lay(&mut world, &old.main, &old.copy).await;
    world.store = KeyStore::open_in(&folder).await.unwrap();
    asked(&world.store, SECOND).await;
    let two = files(&mut world).await;
    let folder = lay(&mut world, &one.main, &two.copy).await;
    world.store = KeyStore::open_in(&folder).await.unwrap();
    remove(&world, SECOND.key).await;
    let removed = files(&mut world).await;
    let folder = lay(&mut world, &two.main, &two.copy).await;
    world.store = KeyStore::open_in(&folder).await.unwrap();
    asked(&world.store, THIRD).await;
    let on = files(&mut world).await;
    for (main, copy) in [
        (&two.main, &removed.copy),
        (&removed.main, &on.copy),
        (&on.main, &removed.copy),
    ] {
        let folder = lay(&mut world, main, copy).await;
        world.store = KeyStore::open_in(&folder).await.unwrap();
        assert!(world.look(SECOND.key).await.is_none(), "it is back");
        assert!(!world.is_in_a_file(&SECOND.text()));
    }
    // Brought in again, it is there, and the removal of before doesn't count.
    asked(&world.store, SECOND).await;
    let again = files(&mut world).await;
    let folder = lay(&mut world, &removed.main, &again.copy).await;
    world.store = KeyStore::open_in(&folder).await.unwrap();
    assert!(world.look(SECOND.key).await.is_some());
}

/// Another computer removed the key, with its passphrase from its own credential store. The one here is another store: its entry goes too,
/// whichever of the two files has the removal, and also if the other one is damaged.
#[tokio::test]
async fn a_key_removed_elsewhere_leaves_no_passphrase_here() {
    for (removed_is_copy, is_damaged) in [(true, false), (false, false), (true, true)] {
        let mut world = World::new().await;
        world.add(SECOND, NewPassphrase::Saved).await.unwrap();
        asked(&world.store, FIRST).await;
        world.start().await.unwrap();
        let mut here = files(&mut world).await;
        let keyring = world.keyring.clone();
        assert_eq!(keyring.kept.len(), 1);
        remove(&world, SECOND.key).await;
        world.start().await.unwrap();
        assert!(world.keyring.kept.is_empty());
        let there = files(&mut world).await;
        world.keyring = keyring;
        if is_damaged {
            here.main = spoiled(&here.main, FIRST.text().as_bytes());
        }
        let folder = if removed_is_copy {
            lay(&mut world, &here.main, &there.copy).await
        } else {
            lay(&mut world, &there.main, &here.copy).await
        };
        world.store = KeyStore::open_in(&folder).await.unwrap();
        assert!(world.look(SECOND.key).await.is_none());
        let work = world.store.own_key_work().await.unwrap();
        assert_eq!(work.unneeded.len(), 1, "{removed_is_copy} {is_damaged}");
        world.start().await.unwrap();
        assert!(world.keyring.kept.is_empty());
        world.assert_no_loose_ends().await;
    }
}

/// A removed key takes the addresses it had with it. Brought in again it has those it comes with, whatever an older file says.
#[tokio::test]
async fn addresses_of_a_removed_key_do_not_come_back() {
    let mut world = World::new().await;
    asked(&world.store, FIRST).await;
    let old = files(&mut world).await;
    remove(&world, FIRST.key).await;
    let mut again = new_key(FIRST, NewPassphrase::Asked);
    again.addresses = vec![address("new@example.com")];
    world.store.add_own_key(again).await.unwrap();
    let new = files(&mut world).await;
    for (main, copy) in [(&old.main, &new.copy), (&new.main, &old.copy)] {
        let folder = lay(&mut world, main, copy).await;
        world.store = KeyStore::open_in(&folder).await.unwrap();
        let keys = world.store.own_keys().await.unwrap();
        let known: Vec<_> = keys[0]
            .addresses
            .iter()
            .map(|(address, _)| address.clone())
            .collect();
        assert_eq!(known, [address("new@example.com")]);
        assert_eq!(now(&world).await.addresses.len(), 1);
    }
}

/// The user chose a key that had been brought in on two computers. Whichever of the two bringings-in is removed elsewhere, the key goes on
/// as the other one, and so does the choice.
#[tokio::test]
async fn a_choice_holds_for_every_bringing_in_of_a_key() {
    let mut world = World::new().await;
    let empty = files(&mut world).await;
    asked(&world.store, FIRST).await;
    let one = files(&mut world).await;
    let folder = lay(&mut world, &empty.main, &empty.copy).await;
    world.store = KeyStore::open_in(&folder).await.unwrap();
    asked(&world.store, FIRST).await;
    let two = files(&mut world).await;
    let folder = lay(&mut world, &one.main, &two.copy).await;
    world.store = KeyStore::open_in(&folder).await.unwrap();
    let key = world.store.own_keys().await.unwrap()[0].clone();
    let address = key.addresses[0].0.clone();
    world.store.use_own_key(key.id, address).await.unwrap();
    let both = files(&mut world).await;
    for side in [&one, &two] {
        let folder = lay(&mut world, &side.main, &side.copy).await;
        world.store = KeyStore::open_in(&folder).await.unwrap();
        remove(&world, FIRST.key).await;
        let removed = files(&mut world).await;
        let folder = lay(&mut world, &both.main, &removed.copy).await;
        world.store = KeyStore::open_in(&folder).await.unwrap();
        let keys = world.store.own_keys().await.unwrap();
        assert_eq!(keys.len(), 1);
        assert!(keys[0].addresses.iter().any(|(_, is_used)| *is_used));
    }
}

/// A bringing-in that is written in one place alone is removed too, whichever place that is: the others may have been lost. An older file
/// with all of it doesn't bring the key back.
#[tokio::test]
async fn a_removal_finds_a_bringing_in_wherever_it_is_written() {
    const OTHER_NAME: &str = "UPDATE own_keys SET birth = zeroblob(16);";
    for (which, lost) in [
        "DELETE FROM own_keys; DELETE FROM own_key_addresses; DELETE FROM own_key_entries",
        "DELETE FROM own_key_forms; DELETE FROM own_key_entries",
        "DELETE FROM own_key_forms; DELETE FROM own_key_addresses",
    ]
    .into_iter()
    .enumerate()
    {
        let mut world = World::new().await;
        if which == 0 {
            // A passphrase that is saved has an entry, which would say it too.
            asked(&world.store, FIRST).await;
        } else {
            world.add(FIRST, NewPassphrase::Saved).await.unwrap();
            world.start().await.unwrap();
        }
        let (key, ..) = world.look(FIRST.key).await.unwrap();
        let old = files(&mut world).await;
        let copy = Connection::open(world.folder().join(file::COPY)).unwrap();
        copy.execute_batch(
            "DELETE FROM own_keys; DELETE FROM own_key_forms; DELETE FROM own_key_addresses; \
             DELETE FROM own_key_entries",
        )
        .unwrap();
        copy.close().unwrap();
        if which > 0 {
            spoil(&world.store, OTHER_NAME).await;
        }
        spoil(&world.store, lost).await;
        world.store.remove_own_key(key).await.unwrap();
        let new = files(&mut world).await;
        let folder = lay(&mut world, &old.main, &new.copy).await;
        world.store = KeyStore::open_in(&folder).await.unwrap();
        assert_eq!(world.store.own_keys().await.unwrap(), [], "{which}");
        assert_eq!(world.look(FIRST.key).await, None, "{which}");
    }
}

/// A key came and was used on another computer, and only its name is left there. Here it was still coming, and its passphrase was not kept.
/// So nothing is left that opens it; but it was a key, and stays named until a backup brings it back.
#[tokio::test]
async fn a_key_that_came_elsewhere_keeps_its_name_when_it_fails_here() {
    let mut world = World::new().await;
    asked(&world.store, SECOND).await;
    let new = new_key(FIRST, NewPassphrase::Saved);
    let (_, form) = id(world.store.add_own_key(new).await.unwrap());
    let coming = files(&mut world).await;
    world.store.own_key_proved(form).await.unwrap();
    let came = files(&mut world).await;
    let path = world.directory.path().join("came");
    std::fs::write(&path, &came.copy).unwrap();
    let copy = Connection::open(&path).unwrap();
    let gone = copy.execute("DELETE FROM own_key_forms WHERE id = ?1", [form]);
    assert_eq!(gone.unwrap(), 1);
    copy.close().unwrap();
    let folder = lay(&mut world, &coming.main, &coming.copy).await;
    world.store = KeyStore::open_in(&folder).await.unwrap();
    assert_eq!(world.store.own_keys().await.unwrap().len(), 1);
    // The other computer's copy arrives while my-mail runs.
    std::fs::copy(&path, folder.join(file::COPY)).unwrap();
    world.store.own_key_failed(form).await.unwrap();
    let keys = world.store.own_keys().await.unwrap();
    assert_eq!(keys.iter().filter(|key| key.is_damaged).count(), 1);
    assert_eq!(keys.len(), 2);
}

/// The same key was brought in on another computer too, whose copy arrives while my-mail runs. A removal takes both, or the key would be
/// back at once.
#[tokio::test]
async fn a_removal_takes_what_only_the_copy_knows_of_the_key() {
    let mut world = World::new().await;
    let empty = files(&mut world).await;
    asked(&world.store, FIRST).await;
    let theirs = files(&mut world).await;
    let folder = lay(&mut world, &empty.main, &empty.copy).await;
    world.store = KeyStore::open_in(&folder).await.unwrap();
    asked(&world.store, FIRST).await;
    std::fs::write(folder.join(file::COPY), &theirs.copy).unwrap();
    remove(&world, FIRST.key).await;
    assert_eq!(world.look(FIRST.key).await, None);
    assert!(!world.is_in_a_file(&FIRST.text()));
    let ours = files(&mut world).await;
    let folder = lay(&mut world, &theirs.main, &ours.copy).await;
    world.store = KeyStore::open_in(&folder).await.unwrap();
    assert_eq!(world.look(FIRST.key).await, None);
}

/// The bytes of a file that my-mail put aside, which is the only one.
async fn put_aside(world: &World) -> Vec<u8> {
    let files = world.store.damaged_files().await.unwrap();
    let [file] = files.as_slice() else {
        panic!("{files:?}")
    };
    std::fs::read(file).unwrap()
}

fn has(bytes: &[u8], words: &str) -> bool {
    bytes
        .windows(words.len())
        .any(|part| part == words.as_bytes())
}

/// A damaged file is put aside as it is, also when a key is seen in it that was removed: nobody knows what else is in it. my-mail itself
/// goes on without that key.
#[tokio::test]
async fn a_damaged_file_with_a_removed_key_stays() {
    let mut world = begun().await;
    let old = files(&mut world).await;
    remove(&world, REMOVED.key).await;
    let new = files(&mut world).await;
    let removed = REMOVED.text();
    for what in [FIRST.text(), removed.clone()] {
        let broken = [&old.main, &old.copy].map(|file| spoiled(file, what.as_bytes()));
        for (main, copy) in [(&broken[0], &new.copy), (&new.main, &broken[1])] {
            let folder = lay(&mut world, main, copy).await;
            world.store = KeyStore::open_in(&folder).await.unwrap();
            let aside = put_aside(&world).await;
            assert!([main, copy].contains(&&aside), "it was changed");
            assert!(!is_in_use(&world, &removed) && !is_in_use(&world, "<private key 3"));
            assert_eq!(world.look(0).await.map(|found| found.1), Some(FIRST));
            assert_eq!(world.look(REMOVED.key).await, None);
        }
    }
}

/// Several keys in one file: the removed one, one that can be read, and one that can't, which is nowhere else. It is kept for that one,
/// whether a byte in it is wrong or a newer or other program wrote what we don't know.
#[tokio::test]
async fn the_only_copy_of_another_key_does_not_go_with_a_removed_one() {
    const UNKNOWN: &str = "PRAGMA ignore_check_constraints = 1; PRAGMA journal_mode = DELETE;
        UPDATE own_key_forms SET kind = 'another' WHERE instr(sealed, CAST('";
    let mut world = begun().await;
    let common = files(&mut world).await;
    asked(&world.store, THIRD).await;
    let theirs = files(&mut world).await;
    let folder = lay(&mut world, &common.main, &common.copy).await;
    world.store = KeyStore::open_in(&folder).await.unwrap();
    remove(&world, REMOVED.key).await;
    let ours = files(&mut world).await;
    let of_another = |file: &[u8]| {
        let path = world.directory.path().join("another");
        std::fs::write(&path, file).unwrap();
        let connection = Connection::open(&path).unwrap();
        connection
            .execute_batch(&format!("{UNKNOWN}{}' AS BLOB))", THIRD.text()))
            .unwrap();
        assert_eq!(connection.changes(), 1);
        drop(connection);
        std::fs::read(path).unwrap()
    };
    let wrong_sum = |file: &[u8]| {
        // In the public half, so that the private one is there as it was.
        let mut bytes = file.to_vec();
        let text = THIRD.text();
        let at = bytes
            .windows(text.len())
            .position(|part| part == text.as_bytes())
            .unwrap();
        bytes[at + text.len()] ^= 1;
        bytes
    };
    let brought = [
        (wrong_sum(&theirs.main), true),
        (wrong_sum(&theirs.copy), false),
        (of_another(&theirs.main), true),
        (of_another(&theirs.copy), false),
    ];
    for (at, (file, is_main)) in brought.iter().enumerate() {
        let (main, copy) = if *is_main {
            (file, &ours.copy)
        } else {
            (&ours.main, file)
        };
        let folder = lay(&mut world, main, copy).await;
        world.store = KeyStore::open_in(&folder).await.unwrap();
        assert!(
            has(&put_aside(&world).await, &THIRD.text()),
            "the only copy is lost, {at}"
        );
        assert!(!is_in_use(&world, &REMOVED.text()), "{at}");
        assert_eq!(world.look(REMOVED.key).await, None, "{at}");
        assert_eq!(
            world.look(0).await.map(|found| found.1),
            Some(FIRST),
            "{at}"
        );
        // And it isn't a matter of the next start either.
        world.store.clone().close().await.unwrap();
        world.store = KeyStore::open_in(&folder).await.unwrap();
        assert!(has(&put_aside(&world).await, &THIRD.text()), "{at}");
    }
}

/// What isn't my-mail's at all, in the place of either file, with the bytes of the removed key in it.
#[tokio::test]
async fn a_foreign_file_with_a_removed_key_stays_as_it_is() {
    let mut world = begun().await;
    remove(&world, REMOVED.key).await;
    let ours = files(&mut world).await;
    let words = format!("{} and what else somebody wrote", REMOVED.text());
    let database = world.directory.path().join("foreign");
    let connection = Connection::open(&database).unwrap();
    connection
        .execute_batch("CREATE TABLE notes (words TEXT)")
        .unwrap();
    connection
        .execute("INSERT INTO notes VALUES (?1)", [&words])
        .unwrap();
    drop(connection);
    for foreign in [words.into_bytes(), std::fs::read(database).unwrap()] {
        for (main, copy) in [(&foreign, &ours.copy), (&ours.main, &foreign)] {
            let folder = lay(&mut world, main, copy).await;
            world.store = KeyStore::open_in(&folder).await.unwrap();
            assert!(put_aside(&world).await == foreign);
            assert_eq!(world.look(REMOVED.key).await, None);
            assert_eq!(world.look(0).await.map(|found| found.1), Some(FIRST));
        }
    }
}

/// my-mail ended when the damaged file was already put aside, and before the mended one was in its place. Then somebody brings another
/// file: that one isn't deleted for its number being taken.
#[tokio::test]
async fn a_file_that_comes_while_one_is_mended_is_not_deleted() {
    let mut world = begun().await;
    let old = files(&mut world).await;
    let folder = lay(&mut world, &old.main, &old.copy).await;
    std::fs::rename(folder.join(file::COPY), folder.join("keys.mended-1.db")).unwrap();
    std::fs::write(folder.join("keys.damaged-1.db"), b"the first").unwrap();
    std::fs::write(folder.join(file::FILE), b"the second").unwrap();
    std::fs::write(folder.join("keys.db-wal"), b"and its log").unwrap();
    world.store = KeyStore::open_in(&folder).await.unwrap();
    let kept = world.store.damaged_files().await.unwrap();
    let kept: Vec<_> = kept
        .iter()
        .map(|file| std::fs::read(file).unwrap())
        .collect();
    assert_eq!(kept, [&b"the first"[..], b"the second", b"and its log"]);
    assert_eq!(world.look(0).await.map(|found| found.1), Some(FIRST));
}

/// The new copy can't be put into its place, and the old one has a key that was removed: then it is better to have none for now.
#[tokio::test]
async fn an_old_copy_with_a_removed_key_goes_even_if_no_new_one_comes() {
    let mut world = begun().await;
    let old = files(&mut world).await;
    remove(&world, REMOVED.key).await;
    let new = files(&mut world).await;
    let folder = lay(&mut world, &new.main, &old.copy).await;
    assert!(world.is_in_a_file(&REMOVED.text()));
    file::NO_PLACE.set(true);
    let opened = file::open(&folder);
    file::NO_PLACE.set(false);
    drop(opened.unwrap());
    assert!(!folder.join(file::COPY).exists());
    assert!(!world.is_in_a_file(&REMOVED.text()));
    world.store = KeyStore::open_in(&folder).await.unwrap();
    assert!(world.is_copy_right().await);
    assert_eq!(world.look(REMOVED.key).await, None);
}

/// The same with a copy in which something else can't be read: that may be the only copy of another key. So it stays, with the removed one.
#[tokio::test]
async fn a_damaged_copy_with_a_removed_key_stays_if_it_can_not_be_put_aside() {
    let mut world = begun().await;
    let old = files(&mut world).await;
    remove(&world, REMOVED.key).await;
    let new = files(&mut world).await;
    let damaged = spoiled(&old.copy, FIRST.text().as_bytes());
    let folder = lay(&mut world, &new.main, &damaged).await;
    file::NO_MOVE.set(true);
    let opened = file::open(&folder);
    file::NO_MOVE.set(false);
    drop(opened.unwrap());
    assert!(std::fs::read(folder.join(file::COPY)).unwrap() == damaged);
    // Once it can be, it is.
    world.store = KeyStore::open_in(&folder).await.unwrap();
    assert!(put_aside(&world).await == damaged);
    assert!(world.is_copy_right().await);
}

/// A copy that can't be read is found while a key is removed. Nothing is removed then, and nothing of the copy is deleted: it is put aside,
/// and the user is asked first, as the key may still be in it.
#[tokio::test]
async fn at_a_removal_a_copy_that_can_not_be_read_is_asked_about() {
    let mut world = World::new().await;
    asked(&world.store, FIRST).await;
    let copy = Connection::open(world.folder().join(file::COPY)).unwrap();
    copy.execute_batch(
        "PRAGMA ignore_check_constraints = 1; UPDATE own_key_forms SET key_id = x'07'",
    )
    .unwrap();
    drop(copy);
    let set = |is| {
        move |_: &mut Connection, _: &Path| {
            file::NO_PLACE.set(is);
            Ok(())
        }
    };
    let (key, ..) = world.look(FIRST.key).await.unwrap();
    for has_no_place in [true, false] {
        world.store.call(set(has_no_place)).await.unwrap();
        let said = world.store.remove_own_key(key).await.unwrap_err();
        assert!(matches!(said, StoreError::KeyInDamagedFile), "{said:?}");
        assert!(world.look(FIRST.key).await.is_some());
        assert!(has(&put_aside(&world).await, &FIRST.text()));
    }
    delete_all_damaged(&world.store).await;
    world.store.remove_own_key(key).await.unwrap();
    assert!(!world.is_in_a_file(&FIRST.text()));
    world.die().await;
    assert_eq!(world.look(FIRST.key).await, None);
    assert!(world.is_copy_right().await);
}

/// A copy that was read in full goes at a removal even if the new one doesn't get its place: all else in it is in the database.
#[tokio::test]
async fn at_a_removal_a_copy_that_was_read_goes_even_if_no_new_one_comes() {
    let mut world = begun().await;
    let refuse = |_: &mut Connection, _: &Path| {
        file::NO_PLACE.set(true);
        Ok(())
    };
    world.store.call(refuse).await.unwrap();
    remove(&world, REMOVED.key).await;
    assert!(!world.folder().join(file::COPY).exists());
    assert!(!world.is_in_a_file(&REMOVED.text()));
    world.die().await;
    assert_eq!(kept(&world).await, 0);
    assert_eq!(world.look(0).await.map(|found| found.1), Some(FIRST));
}

/// One wrong letter in the words that describe the tables, which SQLite takes for a mistake in what it was asked.
#[tokio::test]
async fn a_wrong_letter_in_the_tables_is_damage() {
    let mut world = begun().await;
    gone_on(&world).await;
    let now = files(&mut world).await;
    for word in [
        "length(",
        "CHECK (",
        "CREATE TABLE",
        "STRICT",
        "own_key_forms",
        "key_id",
        "INTEGER",
        "PRIMARY KEY",
    ] {
        for (in_main, in_copy) in [(true, false), (false, true)] {
            let of = |file: &[u8], is_spoiled| {
                let other = spoiled(file, word.as_bytes());
                assert_ne!(other, file, "{word}");
                if is_spoiled { other } else { file.to_vec() }
            };
            let main = of(&now.main, in_main);
            let folder = lay(&mut world, &main, &of(&now.copy, in_copy)).await;
            world.store = KeyStore::open_in(&folder).await.expect(word);
            assert_gone_on(&world, word).await;
            // The copy is only read, and always written as a whole: where every row of it can still be read, it is as good as before.
            let kept = kept(&world).await;
            assert!(kept == 1 || kept == 0 && in_copy, "{word}, {kept}");
        }
    }
}

/// The first bytes of a file say how all of it is to be read. Any one of them may be wrong, in either file.
#[tokio::test]
async fn any_wrong_byte_at_the_start_is_damage() {
    let mut world = begun().await;
    gone_on(&world).await;
    let now = files(&mut world).await;
    for byte in 0..100 {
        for in_main in [true, false] {
            let when = format!("byte {byte}, {in_main}");
            let folder = lay(&mut world, &now.main, &now.copy).await;
            let name = if in_main { file::FILE } else { file::COPY };
            damage(&folder.join(name), 0, How::Byte(byte));
            world.store = KeyStore::open_in(&folder).await.expect(&when);
            assert_gone_on(&world, &when).await;
        }
    }
}

/// Every step says the version a second time.
#[tokio::test]
async fn the_version_is_there_twice() {
    let world = World::new().await;
    let read = world.store.call(|connection, path| {
        let db = Db::new(connection, path);
        let said = db.first("SELECT version FROM key_steps", [], |row| row.get(0))?;
        Ok(said.zip(db.first::<u32>("PRAGMA user_version", [], |row| row.get(0))?))
    });
    let latest = u32::try_from(MIGRATIONS.len()).unwrap();
    assert_eq!(read.await.unwrap(), Some((latest, latest)));
}

/// The copy is only read, and SQLite then says nothing of a wrong letter in what a table allows, nor of a value it forbids. It is not
/// taken for whole all the same.
#[tokio::test]
async fn what_sqlite_passes_over_in_a_copy_is_damage() {
    let mut world = World::new().await;
    asked(&world.store, FIRST).await;
    let all = files(&mut world).await;
    let changed = |sql: &str| {
        let path = world.directory.path().join("changed");
        std::fs::write(&path, &all.copy).unwrap();
        let connection = Connection::open(&path).unwrap();
        connection
            .execute_batch(&format!("PRAGMA ignore_check_constraints = 1; {sql}"))
            .unwrap();
        connection.close().unwrap();
        std::fs::read(&path).unwrap()
    };
    let spoilt = [
        spoiled(&all.copy, b"CHECK (length(check_sum) = 32)"),
        spoiled(&all.copy, b"has_remains IN (0, 1)"),
        changed("UPDATE key_steps SET has_remains = 7"),
        changed("UPDATE key_steps SET version = version + 1"),
        changed("UPDATE key_steps SET count = -1"),
        changed("DELETE FROM key_steps"),
        changed("CREATE TABLE others (id INTEGER PRIMARY KEY)"),
    ];
    for (which, copy) in spoilt.iter().enumerate() {
        assert!(*copy != all.copy);
        let folder = lay(&mut world, &all.main, copy).await;
        world.store = KeyStore::open_in(&folder).await.unwrap();
        assert!(put_aside(&world).await == *copy, "{which}");
        assert_eq!(world.look(0).await.map(|found| found.1), Some(FIRST));
        assert!(world.is_copy_right().await);
    }
}
