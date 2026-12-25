//! Files as other computers, backups and a second my-mail leave them: what a reviewer tried against the rule of the bringings-in.

use super::super::records::Found;
use super::damage::withdrawal;
use super::joined::now;
use super::restored::{SECOND, files, lay, remove};
use super::rows::{FIRST, asked};
use super::*;

async fn go(world: &mut World, main: &[u8], copy: &[u8]) {
    let folder = lay(world, main, copy).await;
    world.store = KeyStore::open_in(&folder).await.unwrap();
}

/// One bit in the middle of the first `what` is wrong.
fn flip(bytes: &[u8], what: &[u8]) -> Vec<u8> {
    let mut bytes = bytes.to_vec();
    let at = bytes
        .windows(what.len())
        .position(|part| part == what)
        .unwrap();
    bytes[at + what.len() / 2] ^= 1;
    bytes
}

/// A copy with all the right records, and still a removed key between them.
#[tokio::test]
async fn what_is_left_of_a_removed_key_in_a_file_that_comes_goes() {
    let mut world = World::new().await;
    asked(&world.store, FIRST).await;
    asked(&world.store, SECOND).await;
    let old = files(&mut world).await;
    let aside = world.directory.path().join("theirs");
    std::fs::write(&aside, &old.main).unwrap();
    remove(&world, FIRST.key).await;
    let ours = files(&mut world).await;
    let all = now(&world).await;
    // As another computer leaves it whose disk was full: removed, noted, not wiped.
    {
        let connection = Connection::open(&aside).unwrap();
        connection
            .pragma_update_and_check(None, "journal_mode", "DELETE", |_| Ok(()))
            .unwrap();
        connection
            .pragma_update_and_check(None, "secure_delete", 0, |_| Ok(()))
            .unwrap();
        let db = Db::new(&connection, &aside);
        let there = Found::read(db).all;
        all.write(db, &there).unwrap();
        db.run("UPDATE key_steps SET has_remains = 1", []).unwrap();
    }
    let theirs = std::fs::read(&aside).unwrap();
    let text = FIRST.text();
    assert!(
        theirs
            .windows(text.len())
            .any(|part| part == text.as_bytes()),
        "no remains were made"
    );
    go(&mut world, &ours.main, &theirs).await;
    let in_copy = world.is_in_a_file(&text);
    go(&mut world, &theirs, &ours.copy).await;
    let in_main = world.is_in_a_file(&text);
    assert!(
        !in_copy && !in_main,
        "still there, brought as copy {in_copy}, as database {in_main}"
    );
}
/// One wrong bit in whose key it was, in the newer file. Nobody can tell any more which key was meant, so the older word holds; but the
/// file is kept, and the user hears of it.
#[tokio::test]
async fn a_word_against_nobody_knows_which_key_is_kept() {
    let mut world = World::new().await;
    for why in [WhyWithdrawn::Retired, WhyWithdrawn::Unsafe] {
        world.store.withdraw_key(withdrawal(8, why)).await.unwrap();
    }
    let new = files(&mut world).await;
    let mut older = World::new().await;
    older
        .store
        .withdraw_key(withdrawal(8, WhyWithdrawn::Retired))
        .await
        .unwrap();
    let old = files(&mut older).await;
    let brought = flip(&new.copy, &[8; 32]);
    go(&mut world, &old.main, &brought).await;
    let found = world.store.key_withdrawal(reference(8)).await.unwrap();
    assert!(found.is_some());
    let aside = world.store.damaged_files().await.unwrap();
    assert!(aside.len() == 1 && std::fs::read(&aside[0]).unwrap() == brought);
}
/// Removed while a second my-mail reads.
#[tokio::test(flavor = "multi_thread")]
async fn a_key_removed_while_another_my_mail_has_it_open_is_gone_after_the_next_start() {
    let mut world = World::new().await;
    asked(&world.store, FIRST).await;
    asked(&world.store, SECOND).await;
    let other = KeyStore::open_in(world.folder()).await.unwrap();
    other.own_keys().await.unwrap();
    remove(&world, FIRST.key).await;
    let at_once = world.is_in_a_file(&FIRST.text());
    world.store.clone().close().await.unwrap();
    other.close().await.unwrap();
    world.store = KeyStore::open_in(world.folder()).await.unwrap();
    let later = world.is_in_a_file(&FIRST.text());
    assert!(
        !at_once && !later,
        "at once {at_once}, after a start {later}"
    );
}

/// The folder and all in it, with whatever rights the folder above and the process give.
#[cfg(unix)]
#[tokio::test]
async fn nobody_else_reads_the_folder_whatever_rights_it_came_with() {
    use std::os::unix::fs::PermissionsExt as _;
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("my-mail");
    std::fs::create_dir(&data).unwrap();
    std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o777)).unwrap();
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let keys = data.join("keys");
    for _ in 0..2 {
        let store = KeyStore::open(&data).await.unwrap();
        let _ = store
            .add_own_key(new_key(FIRST, NewPassphrase::Asked))
            .await
            .unwrap();
        assert_eq!(mode(&keys), 0o700);
        for file in std::fs::read_dir(&keys).unwrap() {
            let file = file.unwrap().path();
            assert_eq!(mode(&file), 0o600, "{file:?}");
        }
        store.close().await.unwrap();
        // As a backup gives them back.
        std::fs::set_permissions(&keys, std::fs::Permissions::from_mode(0o755)).unwrap();
        for file in std::fs::read_dir(&keys).unwrap() {
            std::fs::set_permissions(file.unwrap().path(), std::fs::Permissions::from_mode(0o644))
                .unwrap();
        }
    }
}
