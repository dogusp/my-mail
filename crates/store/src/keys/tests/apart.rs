//! Two computers, or one and its backup, that went their own ways: what a reviewer found when attacking the first rule of joining, and
//! what the second one promises.

use super::damage::{kept, person, withdrawal};
use super::restored::{
    OTHERS, REMOVED, SECOND, THIRD, assert_gone_on, begun, files, gone_on, is_unsafe, lay, remove,
    set_clock, spoiled,
};
use super::rows::{FIRST, asked};
use super::*;

const NEXT: Version = Version {
    version: 2,
    passphrase: 2,
    ..FIRST
};

/// my-mail with these two files.
async fn go(world: &mut World, main: &[u8], copy: &[u8]) {
    let folder = lay(world, main, copy).await;
    world.store = KeyStore::open_in(&folder).await.unwrap();
}

async fn there(world: &World) -> Option<(Version, bool)> {
    let found = world.look(0).await;
    found.map(|(_, version, opens)| (version, opens))
}

async fn words(world: &World) -> Vec<KeyWord> {
    let records = world.store.peer_records(Some(person())).await.unwrap();
    records.iter().map(|one| one.found).collect()
}

async fn say(world: &World, found: KeyWord, second: i64) {
    let said = world
        .store
        .say_of_peer_key(person(), reference(OTHERS), found, at(second));
    said.await.unwrap();
}

/// One has the new passphrase and lets the form before go; the other hasn't, and goes back. Joined, both forms are there, and each
/// computer has one that it can open.
#[tokio::test]
async fn each_side_uses_the_form_it_can_open() {
    let mut world = World::new().await;
    world.add(FIRST, NewPassphrase::Saved).await.unwrap();
    let old_ring = world.keyring.clone();
    let (key, ..) = world.look(0).await.unwrap();
    let changed = world.change(key, NEXT, Some(NewPassphrase::Saved)).await;
    assert_eq!(changed.unwrap(), Told::Saved);
    let common = files(&mut world).await;
    world.start().await.unwrap();
    assert_eq!(there(&world).await, Some((NEXT, true)));
    assert!(!world.is_in_a_file(&FIRST.text()));
    let one = files(&mut world).await;
    let new_ring = std::mem::replace(&mut world.keyring, old_ring);
    go(&mut world, &common.main, &common.copy).await;
    world.start().await.unwrap();
    assert_eq!(there(&world).await, Some((FIRST, true)));
    let two = files(&mut world).await;
    let old_ring = world.keyring.clone();
    for (main, copy) in [(&one.main, &two.copy), (&two.main, &one.copy)] {
        for (ring, opens) in [(&old_ring, FIRST), (&new_ring, NEXT)] {
            go(&mut world, main, copy).await;
            assert!(world.is_in_a_file(&FIRST.text()) && world.is_in_a_file(&NEXT.text()));
            assert_eq!(kept(&world).await, 0);
            world.keyring = ring.clone();
            world.start().await.unwrap();
            assert_eq!(there(&world).await, Some((opens, true)));
        }
    }
}

/// What they have in common is the moment between writing the form and proving it.
#[tokio::test]
async fn a_form_that_failed_there_and_came_here_stays() {
    let mut world = World::new().await;
    let new = new_key(FIRST, NewPassphrase::Saved);
    let AddedKey::Coming { form, .. } = world.store.add_own_key(new).await.unwrap() else {
        panic!("it has no passphrase yet")
    };
    let common = files(&mut world).await;
    world.store.own_key_proved(form).await.unwrap();
    let one = files(&mut world).await;
    go(&mut world, &common.main, &common.copy).await;
    world.start().await.unwrap();
    assert!(!world.is_in_a_file(&FIRST.text()), "it never came here");
    let two = files(&mut world).await;
    for (main, copy) in [(&one.main, &two.copy), (&two.main, &one.copy)] {
        go(&mut world, main, copy).await;
        assert_eq!(there(&world).await, Some((FIRST, false)));
    }
}

/// Brought in on both sides, each by itself; removed on one, which never heard of the other. No clock has a say in it.
#[tokio::test]
async fn a_removal_takes_only_what_was_there_to_be_seen() {
    for (mine, theirs) in [(1000, 2000), (2000, 1000)] {
        let mut world = begun().await;
        let old = files(&mut world).await;
        set_clock(&world, Some(mine)).await;
        asked(&world.store, SECOND).await;
        remove(&world, SECOND.key).await;
        let one = files(&mut world).await;
        go(&mut world, &old.main, &old.copy).await;
        set_clock(&world, Some(theirs)).await;
        asked(&world.store, SECOND).await;
        let two = files(&mut world).await;
        for (main, copy) in [(&one.main, &two.copy), (&two.main, &one.copy)] {
            go(&mut world, main, copy).await;
            assert!(world.look(SECOND.key).await.is_some());
        }
        // Seen together, both go, from every file of either side.
        remove(&world, SECOND.key).await;
        let gone = files(&mut world).await;
        for side in [&one, &two] {
            go(&mut world, &gone.main, &side.copy).await;
            assert!(world.look(SECOND.key).await.is_none());
            assert!(!world.is_in_a_file(&SECOND.text()));
        }
    }
}

/// Changes one row of the copy so that its check sum isn't right any more.
fn in_copy(folder: &Path, sql: &str) {
    let connection = Connection::open(folder.join(file::COPY)).unwrap();
    assert_eq!(connection.execute(sql, []).unwrap(), 1);
}

/// What was said last is damaged, and an older, better word can be read: it doesn't know of the other. It counts as the worst until the
/// user decides, and then the same damage says nothing any more.
#[tokio::test]
async fn a_doubt_does_not_give_way_to_an_older_better_word() {
    let mut world = begun().await;
    let of_eight = |why| world.store.withdraw_key(withdrawal(8, why));
    of_eight(WhyWithdrawn::Retired).await.unwrap();
    say(&world, KeyWord::Same, 4).await;
    let old = files(&mut world).await;
    let unsafe_one = withdrawal(8, WhyWithdrawn::Unsafe);
    world.store.withdraw_key(unsafe_one).await.unwrap();
    say(&world, KeyWord::Other, 5).await;
    let new = files(&mut world).await;
    let folder = lay(&mut world, &old.main, &new.copy).await;
    in_copy(
        &folder,
        "UPDATE withdrawn_keys SET learnt_at = learnt_at + 1",
    );
    in_copy(&folder, "UPDATE peer_records SET found_at = found_at + 1");
    let damaged = std::fs::read(folder.join(file::COPY)).unwrap();
    for (main, copy) in [(&old.main, &damaged), (&damaged, &old.copy)] {
        go(&mut world, main, copy).await;
        assert!(is_unsafe(&world, 8).await);
        assert_eq!(words(&world).await, [KeyWord::Other]);
        // An older file again changes nothing in it.
        let now = files(&mut world).await;
        go(&mut world, &now.main, &old.copy).await;
        assert!(is_unsafe(&world, 8).await);
        assert_eq!(words(&world).await, [KeyWord::Other]);
        // The very record that was damaged says more than the doubt.
        let again = files(&mut world).await;
        go(&mut world, &again.main, &new.copy).await;
        let found = world.store.key_withdrawal(reference(8)).await.unwrap();
        assert_eq!(found, Some(withdrawal(8, WhyWithdrawn::Unsafe)));
        // The user decides, on the side that never heard of it.
        go(&mut world, &again.main, &again.copy).await;
        world.store.say_key_is_good(reference(8)).await.unwrap();
        say(&world, KeyWord::Same, 6).await;
        let retired = Some(withdrawal(8, WhyWithdrawn::Retired));
        let decided = files(&mut world).await;
        for (main, copy) in [
            (&decided.main, &decided.copy),
            (&decided.main, &damaged),
            (&damaged, &decided.copy),
            (&again.main, &decided.copy),
        ] {
            go(&mut world, main, copy).await;
            let found = world.store.key_withdrawal(reference(8)).await.unwrap();
            assert_eq!(found, retired);
            assert_eq!(words(&world).await, [KeyWord::Same]);
        }
    }
}

/// Nothing is in doubt where the other file has the very record that is damaged, also when a later one took its place.
#[tokio::test]
async fn damage_that_the_other_file_makes_good_leaves_no_doubt() {
    let mut world = begun().await;
    let retired = withdrawal(8, WhyWithdrawn::Retired);
    world.store.withdraw_key(retired.clone()).await.unwrap();
    say(&world, KeyWord::Same, 4).await;
    let old = files(&mut world).await;
    say(&world, KeyWord::Nothing, 5).await;
    say(&world, KeyWord::Same, 6).await;
    let new = files(&mut world).await;
    for column in ["said = said + 1", "check_sum = zeroblob(32)"] {
        let folder = lay(&mut world, &new.main, &old.copy).await;
        in_copy(&folder, &format!("UPDATE peer_records SET {column}"));
        in_copy(
            &folder,
            "UPDATE withdrawn_keys SET check_sum = zeroblob(32)",
        );
        world.store = KeyStore::open_in(&folder).await.unwrap();
        assert_eq!(words(&world).await, [KeyWord::Same], "{column}");
        let found = world.store.key_withdrawal(reference(8)).await.unwrap();
        assert_eq!(found, Some(retired.clone()));
    }
}

/// That the user decided is damaged too: then it is in doubt again.
#[tokio::test]
async fn a_damaged_decision_is_none() {
    let mut world = begun().await;
    let retired = withdrawal(8, WhyWithdrawn::Unsafe);
    world.store.withdraw_key(retired).await.unwrap();
    let now = files(&mut world).await;
    let spoil = |folder: &Path, sql: &str| {
        for name in [file::FILE, file::COPY] {
            let connection = Connection::open(folder.join(name)).unwrap();
            assert_eq!(connection.execute(sql, []).unwrap(), 1);
        }
    };
    let folder = lay(&mut world, &now.main, &now.copy).await;
    spoil(&folder, "UPDATE withdrawn_keys SET withdrawn_at = 7");
    world.store = KeyStore::open_in(&folder).await.unwrap();
    let found = world.store.key_withdrawal(reference(8)).await.unwrap();
    assert!(found.is_some_and(|one| one.source == KeySource::Unknown));
    world.store.say_key_is_good(reference(8)).await.unwrap();
    assert!(!is_unsafe(&world, 8).await);
    // While my-mail runs, and at the next start.
    super::rows::spoil(&world.store, "UPDATE doubts SET check_sum = zeroblob(32)").await;
    assert!(is_unsafe(&world, 8).await);
    world.store.say_key_is_good(reference(8)).await.unwrap();
    assert!(!is_unsafe(&world, 8).await);
    let now = files(&mut world).await;
    let folder = lay(&mut world, &now.main, &now.copy).await;
    for name in [file::FILE, file::COPY] {
        let connection = Connection::open(folder.join(name)).unwrap();
        let sql = "UPDATE doubts SET check_sum = zeroblob(32), computed = zeroblob(32)";
        connection.execute(sql, []).unwrap();
    }
    world.store = KeyStore::open_in(&folder).await.unwrap();
    assert!(is_unsafe(&world, 8).await);
}

/// A damaged key keeps its name when bringing in its backup fails, also with no copy.
#[tokio::test]
async fn the_name_of_a_damaged_key_stays_without_a_copy() {
    let mut world = begun().await;
    let now = files(&mut world).await;
    let text = FIRST.text();
    let [main, copy] = [&now.main, &now.copy].map(|file| spoiled(file, text.as_bytes()));
    go(&mut world, &main, &copy).await;
    let is_named = async |world: &World| {
        let keys = world.store.own_keys().await.unwrap();
        keys.iter()
            .any(|key| key.is_damaged && key.key == reference(0))
    };
    for is_row_damaged in [false, true] {
        if is_row_damaged {
            super::rows::spoil(&world.store, "UPDATE own_keys SET added_at = 77").await;
        }
        std::fs::remove_file(world.folder().join(file::COPY)).unwrap();
        let new = new_key(FIRST, NewPassphrase::Saved);
        let AddedKey::Coming { form, .. } = world.store.add_own_key(new).await.unwrap() else {
            panic!("it has no passphrase yet")
        };
        let _ = std::fs::remove_file(world.folder().join(file::COPY));
        world.store.own_key_failed(form).await.unwrap();
        assert!(is_named(&world).await, "{is_row_damaged}");
    }
}

/// Run with TMPDIR on a tiny disk (`target/agents/confine/full.sh`). It is really full, at every amount of room.
#[tokio::test]
#[ignore = "needs a tiny disk"]
async fn a_disk_that_is_full_loses_nothing() {
    let mut outcomes = [0; 2];
    for room in (0..400_000).step_by(4096) {
        let mut world = begun().await;
        let start = files(&mut world).await;
        go(&mut world, &start.main, &start.copy).await;
        let folder = world.folder();
        let block = world.directory.path().join("block");
        let mut file = File::create(&block).unwrap();
        while std::io::Write::write_all(&mut file, &[1_u8; 4096]).is_ok() {}
        let length = file.metadata().unwrap().len();
        file.set_len(length.saturating_sub(room)).unwrap();
        let (key, ..) = world.look(0).await.unwrap();
        let from = world.store.own_key(key).await.unwrap().id;
        let form = NEXT.form(KeyKind::OpenPgp);
        let changed = world.store.change_own_key(key, from, form, None, None);
        let is_changed = changed.await.is_ok();
        let gone = world.look(REMOVED.key).await.unwrap().0;
        let is_removed = world.store.remove_own_key(gone).await.is_ok();
        outcomes[usize::from(is_changed && is_removed)] += 1;
        let _ = world.store.clone().close().await;
        // Still full at the next start, and then not.
        if let Ok(store) = KeyStore::open_in(&folder).await {
            let _ = store.close().await;
        }
        drop(file);
        std::fs::remove_file(&block).unwrap();
        world.store = KeyStore::open_in(&folder).await.unwrap();
        let expected = if is_changed { NEXT } else { FIRST };
        assert_eq!(there(&world).await, Some((expected, true)), "room {room}");
        let is_gone = world.look(REMOVED.key).await.is_none();
        assert_eq!(is_gone, is_removed, "room {room}");
        assert!(!is_removed || !world.is_in_a_file(&REMOVED.text()));
    }
    assert!(outcomes[0] > 3 && outcomes[1] > 3, "{outcomes:?}");
}

/// Asks until it has its turn. The lock goes to whoever asks first when it is free, so on a slow disk others can be first for longer than
/// my-mail waits. It says [`StoreError::Busy`] then, and has changed nothing.
async fn in_turn<T>(ask: impl AsyncFn() -> Result<T, StoreError>) -> T {
    loop {
        match ask().await {
            Err(StoreError::Busy { .. }) => {}
            answer => return answer.unwrap(),
        }
    }
}

/// Two my-mails at once, one of which starts again and again. Nothing waits for ever, and nothing is lost.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_at_once_come_to_an_end() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("0");
    let open = async || in_turn(async || KeyStore::open_in(&path).await).await;
    open().await.close().await.unwrap();
    let one = async |first: u8, starts_again: bool| {
        let mut store = open().await;
        for turn in 0..12_u8 {
            let key = first + 2 * turn;
            let new = new_key(Version { key, ..FIRST }, NewPassphrase::Asked);
            let added = in_turn(async || store.add_own_key(new.clone()).await).await;
            assert!(!matches!(added, AddedKey::HereAlready { .. }), "{added:?}");
            let taken = withdrawal(key, WhyWithdrawn::Unsafe);
            in_turn(async || store.withdraw_key(taken.clone()).await).await;
            in_turn(async || store.own_key_work().await).await;
            if starts_again {
                store.close().await.unwrap();
                store = open().await;
            }
        }
        store.close().await.unwrap();
    };
    let all = async { tokio::join!(one(20, true), one(60, false), one(100, true)) };
    let limit = std::time::Duration::from_secs(90);
    tokio::time::timeout(limit, all).await.expect("it hangs");
    let store = open().await;
    let keys = store.own_keys().await.unwrap();
    assert_eq!(keys.len(), 36);
    assert!(keys.iter().all(|key| key.withdrawal.is_some()));
    let damaged = store.damaged_files().await.unwrap();
    assert!(
        damaged.is_empty(),
        "nobody took a whole file for a damaged one"
    );
}

/// An older database is laid over the open one.
#[cfg(unix)]
#[tokio::test]
async fn restored_while_it_runs_nothing_is_lost() {
    let mut world = begun().await;
    let old = files(&mut world).await;
    gone_on(&world).await;
    let new = world.folder().join("brought");
    std::fs::write(&new, &old.main).unwrap();
    std::fs::rename(&new, world.folder().join(file::FILE)).unwrap();
    let limit = std::time::Duration::from_secs(30);
    let store = world.store.clone();
    let went = tokio::time::timeout(limit, async {
        let more = store
            .add_own_key(new_key(THIRD, NewPassphrase::Asked))
            .await;
        let _ = store.close().await;
        more.is_ok()
    });
    let is_added = went.await.expect("it hangs");
    let opened = tokio::time::timeout(limit, KeyStore::open_in(world.folder()));
    world.store = opened.await.expect("it hangs").unwrap();
    assert_gone_on(&world, "restored while it ran").await;
    assert!(!is_added || world.look(THIRD.key).await.is_some());
}

/// An old, weak passphrase doesn't stay for ever without a word: the form under it goes where the new one was opened, after another
/// start, and on every other computer once that has opened the new one itself.
#[tokio::test]
async fn an_old_passphrase_goes_everywhere_once_the_new_one_opened_there() {
    for place in [NewPassphrase::Asked, NewPassphrase::Saved] {
        let mut world = World::new().await;
        world.add(FIRST, NewPassphrase::Saved).await.unwrap();
        world.start().await.unwrap();
        let theirs = files(&mut world).await;
        let their_ring = world.keyring.clone();
        let (key, ..) = world.look(0).await.unwrap();
        world.change(key, NEXT, Some(place)).await.unwrap();
        world.start().await.unwrap();
        assert!(world.is_in_a_file(&FIRST.text()), "nothing is proven yet");
        world.die().await;
        assert!(world.is_in_a_file(&FIRST.text()), "nor by the start alone");
        world.start().await.unwrap();
        assert!(!world.is_in_a_file(&FIRST.text()));
        world.assert_no_loose_ends().await;
        let mine = files(&mut world).await;
        let ring = std::mem::replace(&mut world.keyring, their_ring);
        // The other computer gets the file.
        go(&mut world, &theirs.main, &mine.copy).await;
        assert!(world.is_in_a_file(&FIRST.text()) && world.is_in_a_file(&NEXT.text()));
        // As long as its credential store has no word of the new one, it goes on with the old.
        if place == NewPassphrase::Saved {
            world.start().await.unwrap();
            assert_eq!(there(&world).await, Some((FIRST, true)));
            go(&mut world, &theirs.main, &mine.copy).await;
            world.keyring.kept.extend(ring.kept);
        }
        world.start().await.unwrap();
        assert_eq!(there(&world).await, Some((NEXT, true)));
        assert!(!world.is_in_a_file(&FIRST.text()));
        world.assert_no_loose_ends().await;
    }
}

/// It is brought in again after its removal, as something new: no older file takes it, and none brings the removed one back.
#[tokio::test]
async fn a_key_brought_in_again_stays_and_the_removed_one_goes() {
    let mut world = World::new().await;
    let again = Version {
        version: 2,
        ..FIRST
    };
    asked(&world.store, FIRST).await;
    let first = files(&mut world).await;
    remove(&world, 0).await;
    let removed = files(&mut world).await;
    asked(&world.store, again).await;
    let last = files(&mut world).await;
    for older in [&first, &removed] {
        for (main, copy) in [(&last.main, &older.copy), (&older.main, &last.copy)] {
            go(&mut world, main, copy).await;
            assert_eq!(there(&world).await, Some((again, true)));
            assert!(!world.is_in_a_file(&FIRST.text()));
        }
    }
    // Also through a third, that only knows the beginning and the removal.
    go(&mut world, &first.main, &removed.copy).await;
    let third = files(&mut world).await;
    go(&mut world, &third.main, &last.copy).await;
    assert_eq!(there(&world).await, Some((again, true)));
}

/// A backup, or a disk that was put back, beside what is there now.
#[tokio::test]
async fn an_older_file_neither_brings_back_nor_takes_away() {
    let mut world = begun().await;
    let old = files(&mut world).await;
    gone_on(&world).await;
    let now = files(&mut world).await;
    for (main, copy) in [(&old.main, &now.copy), (&now.main, &old.copy)] {
        go(&mut world, main, copy).await;
        assert_gone_on(&world, "beside an older file").await;
        assert!(!world.is_in_a_file(&REMOVED.text()));
        world.start().await.unwrap();
        world.assert_no_loose_ends().await;
    }
}

/// The key was brought in on two computers. One of the two forms goes, as the other has all of it, and that one then stands for both: a
/// removal by somebody who only knew the first takes neither.
#[tokio::test]
async fn a_form_takes_over_what_the_other_belonged_to() {
    let other = Version {
        version: 5,
        ..FIRST
    };
    let mut world = World::new().await;
    asked(&world.store, FIRST).await;
    let one = files(&mut world).await;
    remove(&world, 0).await;
    let one_removed = files(&mut world).await;
    let mut there_too = World::new().await;
    asked(&there_too.store, other).await;
    let two = files(&mut there_too).await;
    remove(&there_too, 0).await;
    let two_removed = files(&mut there_too).await;
    let mut results = Vec::new();
    for (main, copy) in [(&one.main, &two.copy), (&two.main, &one.copy)] {
        go(&mut world, main, copy).await;
        world.start().await.unwrap();
        assert_eq!(there(&world).await, Some((other, true)));
        assert!(!world.is_in_a_file(&FIRST.text()));
        world.assert_no_loose_ends().await;
        let joined = files(&mut world).await;
        let key = world.store.own_keys().await.unwrap()[0].id;
        results.push(world.store.own_key(key).await.unwrap().id);
        for removed in [&one_removed, &two_removed] {
            go(&mut world, &joined.main, &removed.copy).await;
            assert_eq!(there(&world).await, Some((other, true)));
        }
        go(&mut world, &joined.main, &one_removed.copy).await;
        let half = files(&mut world).await;
        go(&mut world, &half.main, &two_removed.copy).await;
        assert_eq!(there(&world).await, None);
        assert!(!world.is_in_a_file(&other.text()));
    }
    // Both computers made the same of it, so it doesn't go back and forth between them.
    assert_eq!(results[0], results[1]);
}

/// A file is brought in for a key that is here already. That is a bringing-in of its own, if it comes to something.
#[tokio::test]
async fn what_was_brought_into_a_key_outlives_the_removal_of_the_first() {
    let mut world = World::new().await;
    let (key, from) = asked(&world.store, FIRST).await;
    let me = address("me@example.com");
    world.store.use_own_key(key, me.clone()).await.unwrap();
    let old = files(&mut world).await;
    remove(&world, 0).await;
    let removed = files(&mut world).await;
    go(&mut world, &old.main, &old.copy).await;
    let form = NEXT.form(KeyKind::OpenPgp);
    let bring = |passphrase| {
        let form = form.clone();
        world
            .store
            .bring_into_own_key(key, from, form, passphrase, None)
    };
    let AddedKey::Coming { form: coming, .. } = bring(Some(NewPassphrase::Saved)).await.unwrap()
    else {
        panic!("it has no passphrase yet")
    };
    world.store.own_key_failed(coming).await.unwrap();
    world.sweep().await.unwrap();
    world.assert_no_loose_ends().await;
    // It came to nothing, so the removal takes the key.
    let failed = files(&mut world).await;
    go(&mut world, &failed.main, &removed.copy).await;
    assert_eq!(there(&world).await, None);
    go(&mut world, &old.main, &old.copy).await;
    world
        .store
        .bring_into_own_key(key, from, form.clone(), None, None)
        .await
        .unwrap();
    let brought = files(&mut world).await;
    for (main, copy) in [
        (&brought.main, &removed.copy),
        (&removed.main, &brought.copy),
    ] {
        go(&mut world, main, copy).await;
        assert_eq!(there(&world).await, Some((NEXT, true)));
        assert!(!world.is_in_a_file(&FIRST.text()));
        let own = world.store.own_keys().await.unwrap().remove(0);
        // The addresses are those it had. With which key is written was chosen for the one that was removed.
        let addresses = [(address("also@example.com"), false), (me.clone(), false)];
        assert_eq!(own.addresses, addresses);
    }
    // Everything that is seen of it goes with a removal here.
    remove(&world, 0).await;
    let gone = files(&mut world).await;
    go(&mut world, &gone.main, &brought.copy).await;
    assert_eq!(there(&world).await, None);
}
