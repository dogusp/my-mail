//! Every order of steps, stopped after each of them, with every mood of the credential store.

use super::*;

/// What the user asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wish {
    /// Key 2, made or brought in.
    New(NewPassphrase),
    /// Another passphrase for the key that is there, or, with none, the same one.
    Change(Option<NewPassphrase>),
    Remove,
}

const WISHES: [Wish; 6] = [
    Wish::New(NewPassphrase::Saved),
    Wish::New(NewPassphrase::Asked),
    Wish::Change(Some(NewPassphrase::Saved)),
    Wish::Change(Some(NewPassphrase::Asked)),
    Wish::Change(None),
    Wish::Remove,
];

const MOODS: [Mood; 4] = [Mood::Good, Mood::Locked, Mood::Full, Mood::Forgetful];

/// A world with a key that was there before: `key`, first version, passphrase 1, saved for certain.
async fn world(key: u8) -> (World, OwnKeyId, Version) {
    let mut world = World::new().await;
    let first = Version {
        key,
        version: 1,
        passphrase: 1,
    };
    let told = world.add(first, NewPassphrase::Saved).await.unwrap();
    assert_eq!(told, Told::Saved);
    world.die().await;
    world.start().await.unwrap();
    let (id, version, opens) = world.look(key).await.unwrap();
    assert!(opens && version == first);
    (world, id, first)
}

/// Does what is wished for. `None` if it came to no end.
async fn wish(world: &mut World, wish: Wish, id: OwnKeyId, first: Version) -> Option<Told> {
    let new = Version {
        key: first.key + 2,
        version: 1,
        passphrase: 7,
    };
    let changed = |passphrase| Version {
        version: 2,
        passphrase,
        ..first
    };
    let result = match wish {
        Wish::New(passphrase) => world.add(new, passphrase).await,
        Wish::Change(None) => world.change(id, changed(first.passphrase), None).await,
        Wish::Change(passphrase) => world.change(id, changed(2), passphrase).await,
        Wish::Remove => world.remove(id).await.map(|()| Told::Saved),
    };
    match result {
        Ok(told) => Some(told),
        Err(Halt::Stopped) => None,
        Err(Halt::Store(error)) => panic!("{error:?}"),
    }
}

/// What must be true after a start with a credential store that answers.
async fn assert_whole(world: &World, wish: Wish, mood: Mood, told: Option<Told>, first: Version) {
    let when = format!("{wish:?}, {mood:?}, {told:?}");
    let old = world.look(first.key).await;
    let changed = Version {
        version: 2,
        passphrase: if wish == Wish::Change(None) { 1 } else { 2 },
        ..first
    };
    let forgets = mood == Mood::Forgetful;
    match wish {
        Wish::New(passphrase) => {
            let (_, version, opens) = old.expect(&when);
            assert!(opens && version == first, "{when}");
            let new = world.look(first.key + 2).await;
            // It is there and opens, or it isn't there. What the credential store forgot of a new key nobody else knows.
            if let Some((_, version, opens)) = new {
                let is_lost = forgets && passphrase == NewPassphrase::Saved && told.is_some();
                assert_eq!(opens, !is_lost, "{when}");
                assert_eq!(version.version, 1);
            }
            if let Some(told) = told {
                assert_eq!(new.is_some(), told == Told::Saved, "{when}");
            }
        }
        Wish::Change(passphrase) => {
            let (_, version, opens) = old.expect(&when);
            assert!(opens, "{when}: {version:?}");
            assert!(version == first || version == changed, "{when}");
            let is_lost = forgets && passphrase == Some(NewPassphrase::Saved);
            if told == Some(Told::Saved) && !is_lost {
                assert_eq!(version, changed, "{when}");
            }
            if told == Some(Told::NotSaved) || is_lost {
                assert_eq!(version, first, "{when}");
            }
        }
        Wish::Remove => {
            if told.is_some() {
                assert!(old.is_none(), "{when}");
            }
            match old {
                None => assert!(!world.is_in_a_file(&first.text()), "{when}"),
                Some((_, version, opens)) => assert!(opens && version == first, "{when}"),
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_after_any_step_leaves_a_key_that_opens() {
    let mut stops = 0;
    for (wished, mood) in WISHES
        .iter()
        .flat_map(|wish| MOODS.iter().map(move |mood| (*wish, *mood)))
    {
        for first_stop in 0.. {
            assert!(first_stop < 1000, "it never ends");
            let (mut world, id, first) = world(u8::from(first_stop % 2 == 1)).await;
            world.keyring.mood = mood;
            world.left.set(Some(first_stop));
            let told = wish(&mut world, wished, id, first).await;
            let was_whole = world.left.get() != Some(0) || told.is_some();
            world.die().await;
            // The start is stopped as well, once after each of its steps; then it is let through.
            for second_stop in 0.. {
                assert!(second_stop < 1000, "it never ends");
                world.left.set(Some(second_stop));
                let start = world.start().await;
                let is_through = start.is_ok();
                assert!(
                    is_through || matches!(start, Err(Halt::Stopped)),
                    "{start:?}"
                );
                if is_through {
                    break;
                }
                stops += 1;
                world.die().await;
            }
            // Whatever the credential store was like meanwhile, now it answers.
            if mood == Mood::Locked {
                if wished != Wish::Remove {
                    let (_, version, opens) = {
                        world.keyring.mood = Mood::Good;
                        world.look(first.key).await.unwrap()
                    };
                    assert!(opens, "{version:?}: nothing was judged while it was locked");
                }
                world.keyring.mood = Mood::Good;
                world.die().await;
                world.start().await.unwrap();
            }
            world.keyring.mood = Mood::Good;
            assert_whole(&world, wished, mood, told, first).await;
            world.assert_no_loose_ends().await;
            // And again changes nothing.
            world.die().await;
            world.start().await.unwrap();
            assert_whole(&world, wished, mood, told, first).await;
            if was_whole && told.is_some() {
                break;
            }
        }
    }
    assert!(stops > 40, "{stops}");
}

#[tokio::test]
async fn what_is_coming_is_offered_to_nobody() {
    let (world, id, first) = world(0).await;
    let coming = Version {
        version: 2,
        passphrase: 2,
        ..first
    };
    let from = world.store.own_key(id).await.unwrap().id;
    let form = coming.form(KeyKind::OpenPgp);
    let added = world
        .store
        .change_own_key(id, from, form, Some(NewPassphrase::Saved), None)
        .await
        .unwrap();
    assert!(matches!(added, AddedKey::Coming { key, .. } if key == id));
    assert_eq!(world.look(0).await.unwrap().1, first);
    let new = Version { key: 2, ..coming };
    let new = new_key(new, NewPassphrase::Saved);
    let AddedKey::Coming { key, form, .. } = world.store.add_own_key(new).await.unwrap() else {
        panic!("it has no passphrase yet");
    };
    assert_eq!(world.store.own_keys().await.unwrap().len(), 1);
    let not_found = |error| matches!(error, StoreError::KeyNotFound);
    assert!(not_found(world.store.own_key(key).await.unwrap_err()));
    let me = address("me@example.com");
    assert!(not_found(
        world.store.use_own_key(key, me).await.unwrap_err()
    ));
    assert!(!world.store.own_key_backed_up(form, at(9)).await.unwrap());
    // Nor is it work, as long as whoever makes it is at it.
    assert_eq!(
        world.store.own_key_work().await.unwrap(),
        OwnKeyWork::default()
    );
}

#[tokio::test]
async fn a_second_my_mail_leaves_nothing_behind_either() {
    let (mut one, _, _) = world(0).await;
    let new = Version {
        key: 2,
        version: 1,
        passphrase: 5,
    };
    let added = one
        .store
        .add_own_key(new_key(new, NewPassphrase::Saved))
        .await
        .unwrap();
    let AddedKey::Coming { form, entry, .. } = added else {
        panic!("{added:?}")
    };
    // The other starts before the first has saved the passphrase, takes the key for unfinished, and cleans up.
    let other = KeyStore::open_in(one.folder()).await.unwrap();
    let work = other.own_key_work().await.unwrap();
    assert!(
        work.unfinished
            .iter()
            .any(|one| one.form == form && one.is_new)
    );
    other.own_key_failed(form).await.unwrap();
    assert_eq!(other.own_key_work().await.unwrap().unneeded, [entry]);
    other.key_entry_is_gone(entry).await.unwrap();
    // The first goes on, hears that it came to nothing, and takes its entry back.
    assert_eq!(one.finish(added, 5).await.unwrap(), Told::NotSaved);
    let proved = one.store.own_key_proved(form).await;
    assert!(matches!(proved, Err(StoreError::KeyNotFound)));
    one.assert_no_loose_ends().await;
    assert!(one.look(2).await.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn two_that_change_one_key_do_not_lose_each_others_change() {
    let (world, id, first) = world(0).await;
    let other = KeyStore::open_in(world.folder()).await.unwrap();
    let from = world.store.own_key(id).await.unwrap().id;
    let change = |store: KeyStore, version: u32| async move {
        let form = Version { version, ..first }.form(KeyKind::OpenPgp);
        store.change_own_key(id, from, form, None, None).await
    };
    let (one, two) = tokio::join!(change(world.store.clone(), 2), change(other, 3));
    let (won, lost, version) = if one.is_ok() {
        (one, two, 2)
    } else {
        (two, one, 3)
    };
    assert!(matches!(won, Ok(AddedKey::Ready { .. })), "{won:?}");
    assert!(matches!(lost, Err(StoreError::KeyChanged)), "{lost:?}");
    assert_eq!(world.look(0).await.unwrap().1.version, version);
}

/// The database may not grow beyond a number of pages, which is raised one by one.
#[tokio::test(flavor = "multi_thread")]
async fn a_full_disk_leaves_the_key_as_it_was() {
    for wished in WISHES {
        let mut refused = 0;
        for room in 0.. {
            assert!(room < 1000, "it never ends");
            let (mut world, id, first) = world(0).await;
            let limit = move |pages: Option<i64>| {
                move |connection: &mut Connection, _: &Path| {
                    // What was freed before is room as well.
                    connection.execute_batch("VACUUM").unwrap();
                    let now: i64 = connection
                        .pragma_query_value(None, "page_count", |row| row.get(0))
                        .unwrap();
                    let most = pages.map_or(1_000_000, |more| now + more);
                    connection
                        .pragma_update_and_check(None, "max_page_count", most, |_| Ok(()))
                        .unwrap();
                    Ok(())
                }
            };
            world.store.call(limit(Some(room))).await.unwrap();
            let new = Version {
                key: if matches!(wished, Wish::New(_)) { 2 } else { 0 },
                version: if matches!(wished, Wish::New(_)) { 1 } else { 2 },
                passphrase: if wished == Wish::Change(None) { 1 } else { 2 },
            };
            let result = match wished {
                Wish::New(passphrase) => world.add(new, passphrase).await,
                Wish::Change(passphrase) => world.change(id, new, passphrase).await,
                Wish::Remove => world.remove(id).await.map(|()| Told::Saved),
            };
            let told = match result {
                Ok(told) => Some(told),
                Err(Halt::Store(StoreError::DiskFull { .. })) => None,
                Err(error) => panic!("{error:?}"),
            };
            // Removing needs no room.
            assert!(told.is_some() || wished != Wish::Remove);
            world.store.call(limit(None)).await.unwrap();
            if told.is_none() {
                refused += 1;
                let (_, version, opens) = world.look(0).await.unwrap();
                assert!(opens && version == first, "{wished:?}, {room}");
            }
            world.die().await;
            world.start().await.unwrap();
            assert_whole(&world, wished, Mood::Good, told, first).await;
            world.assert_no_loose_ends().await;
            if told.is_some() {
                break;
            }
        }
        assert!(
            refused > 0 || wished == Wish::Remove,
            "{wished:?}: {refused}"
        );
    }
}

/// Set in the child: the folder of its database.
#[cfg(unix)]
const CHILD: &str = "MY_MAIL_STORE_KEYS_CHILD";
#[cfg(unix)]
const REFUSED: i32 = 7;

/// Set in the child: what it does, one of [`ACTS`].
#[cfg(unix)]
const ACT: &str = "MY_MAIL_STORE_KEYS_ACT";
/// The copy is written before the change is done and is larger than what the log grows by. So that the log is cut too, one change goes without it.
#[cfg(unix)]
const ACTS: [&str; 3] = ["change", "change without the copy", "remove"];

/// The child: changes a key or removes another, and says by its end whether it could.
#[cfg(unix)]
#[test]
fn keys_child() {
    let Some(folder) = std::env::var_os(CHILD) else {
        return;
    };
    // Being killed is the point of it: no core dump each time.
    #[cfg(target_os = "linux")]
    rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let result = runtime.block_on(async {
        let store = KeyStore::open_in(Path::new(&folder)).await?;
        for own in store.own_keys().await? {
            let stored = store.own_key(own.id).await?;
            let version = Version::read(&stored.form);
            let is_removal = std::env::var(ACT).unwrap() == "remove";
            if is_removal != (version.key == 1) {
                continue;
            }
            if is_removal {
                store.remove_own_key(own.id).await?;
            } else {
                let next = Version {
                    version: 2,
                    ..version
                };
                let form = next.form(KeyKind::OpenPgp);
                store
                    .change_own_key(own.id, stored.id, form, None, None)
                    .await?;
            }
        }
        store.close().await
    });
    // The process ends here, before the harness writes anything against the limit.
    std::process::exit(match result {
        Ok(()) => 0,
        Err(StoreError::DiskFull { .. } | StoreError::Sqlite { .. } | StoreError::Io { .. }) => {
            REFUSED
        }
        Err(_) => 1,
    });
}

/// No file may grow beyond a limit, which is raised little by little: a death in the middle of every write, the last one
/// written in part; or, where the write only fails, a disk that is full there.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_death_in_the_middle_of_any_write_leaves_whole_keys() {
    use std::os::unix::process::ExitStatusExt as _;

    let (mut world, _, first) = world(0).await;
    let second = Version { key: 1, ..first };
    world.add(second, NewPassphrase::Saved).await.unwrap();
    world.die().await;
    world.start().await.unwrap();
    world.store.clone().close().await.unwrap();
    let source = world.folder();
    let size = std::fs::metadata(source.join("keys.db")).unwrap().len() / 512;
    let ways = [("", true), ("trap '' XFSZ; ", false)];
    for (act, (trap, dies)) in ACTS.into_iter().flat_map(|act| ways.map(|way| (act, way))) {
        let (mut cut, mut whole) = (0, 0);
        // A quarter of a page each time while the log grows; then where the database itself is written.
        for limit in (0..160).step_by(2).chain((160..size + 200).step_by(40)) {
            world.opened += 1;
            let folder = world.folder();
            std::fs::create_dir(&folder).unwrap();
            for file in ["keys.db", "keys.copy.db"] {
                std::fs::copy(source.join(file), folder.join(file)).unwrap();
            }
            if act == ACTS[1] {
                std::fs::create_dir(folder.join("keys.copy.new")).unwrap();
            }
            let status = std::process::Command::new("sh")
                .arg("-c")
                .arg(format!("{trap}ulimit -f {limit}; exec \"$0\" \"$@\""))
                .arg(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "keys::tests::orders::keys_child",
                    "--test-threads=1",
                ])
                .env(CHILD, &folder)
                .env(ACT, act)
                .output()
                .unwrap()
                .status;
            let when = format!("{act}, {limit} blocks, {status}");
            let is_cut = if dies {
                assert!(status.success() || status.signal().is_some(), "{when}");
                !status.success()
            } else {
                assert!(matches!(status.code(), Some(0 | REFUSED)), "{when}");
                status.code() == Some(REFUSED)
            };
            world.store = KeyStore::open_in(&folder).await.unwrap();
            let work = world.store.own_key_work().await.unwrap();
            assert_eq!(work.unfinished, [], "{when}");
            let (_, version, opens) = world.look(0).await.expect(&when);
            assert!(opens && version.passphrase == 1, "{when}");
            let removed = world.look(1).await;
            match &removed {
                None => assert!(!world.is_in_a_file(&second.text()), "{when}"),
                Some((_, version, opens)) => assert!(*opens && *version == second, "{when}"),
            }
            // Only the one that was to change has.
            let is_removal = act == ACTS[2];
            assert!(is_removal || removed.is_some(), "{when}");
            assert!(!is_removal || version.version == 1, "{when}");
            if is_cut {
                cut += 1;
            } else {
                let is_done = if is_removal {
                    removed.is_none()
                } else {
                    version.version == 2
                };
                assert!(is_done, "{when}");
                whole += 1;
            }
            world.store.clone().close().await.unwrap();
            std::fs::remove_dir_all(&folder).unwrap();
        }
        eprintln!("{act}, dies: {dies}: cut {cut}, whole {whole}");
        assert!(cut > 0 && whole > 0, "{act}: {cut} {whole}");
    }
}
