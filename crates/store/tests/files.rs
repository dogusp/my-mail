//! The database's files: where they go, their permissions, and every way a file can be unusable.

// Helpers outside #[test] functions may unwrap too: a failure there is a failing test.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::fs;
use std::future::Future as _;
use std::path::Path;

use common::{mode, new_account, permissions_are_ignored, set_mode};
use my_mail_store::{APPLICATION_ID, SCHEMA_VERSION, Store, StoreError};
use rusqlite::Connection;

fn database_in(directory: &Path) -> std::path::PathBuf {
    directory.join("mail.db")
}

#[tokio::test]
async fn a_new_store_creates_private_directories_and_files() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("data").join("my-mail");
    let store = Store::open(&directory).await.unwrap();
    let database = database_in(&directory);
    assert_eq!(store.path(), database);

    // Created parents are private too, as the XDG specification asks.
    assert_eq!(mode(&root.path().join("data")), 0o700);
    assert_eq!(mode(&directory), 0o700);
    assert_eq!(mode(&database), 0o600);
    // While the store is open, SQLite's write-ahead log and its index exist beside it.
    store.add_account(new_account(1)).await.unwrap();
    for suffix in ["-wal", "-shm"] {
        let side = directory.join(format!("mail.db{suffix}"));
        assert_eq!(mode(&side), 0o600, "{suffix}");
    }
    store.close().await.unwrap();
}

#[tokio::test]
async fn existing_files_lose_access_for_others() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("my-mail");
    Store::open(&directory)
        .await
        .unwrap()
        .close()
        .await
        .unwrap();

    let database = database_in(&directory);
    let wal = directory.join("mail.db-wal");
    fs::write(&wal, b"").unwrap();
    set_mode(&directory, 0o755);
    set_mode(&database, 0o644);
    set_mode(&wal, 0o666);
    // A parent my-mail does not own keeps its mode.
    set_mode(root.path(), 0o755);

    let store = Store::open(&directory).await.unwrap();
    assert_eq!(mode(&directory), 0o700);
    assert_eq!(mode(&database), 0o600);
    assert_eq!(mode(&wal), 0o600);
    assert_eq!(mode(root.path()), 0o755);
    store.close().await.unwrap();
}

#[tokio::test]
async fn a_relative_directory_is_refused() {
    let error = Store::open("relative/my-mail").await.unwrap_err();
    assert!(
        matches!(&error, StoreError::RelativeDirectory { path } if path == Path::new("relative/my-mail")),
        "{error:?}"
    );
}

#[tokio::test]
async fn a_read_only_parent_directory_is_a_read_only_error() {
    let root = tempfile::tempdir().unwrap();
    if permissions_are_ignored(root.path()) {
        return;
    }
    let parent = root.path().join("data");
    fs::create_dir(&parent).unwrap();
    set_mode(&parent, 0o500);
    let directory = parent.join("my-mail");
    let error = Store::open(&directory).await.unwrap_err();
    set_mode(&parent, 0o700);
    assert!(
        matches!(&error, StoreError::ReadOnly { path, .. } if *path == directory),
        "{error:?}"
    );
    assert!(!directory.exists());
}

#[tokio::test]
async fn a_read_only_directory_without_a_database_is_a_read_only_error() {
    let root = tempfile::tempdir().unwrap();
    if permissions_are_ignored(root.path()) {
        return;
    }
    let directory = root.path().join("my-mail");
    fs::create_dir(&directory).unwrap();
    set_mode(&directory, 0o500);
    let error = Store::open(&directory).await.unwrap_err();
    set_mode(&directory, 0o700);
    assert!(
        matches!(&error, StoreError::ReadOnly { path, .. } if *path == database_in(&directory)),
        "{error:?}"
    );
}

#[tokio::test]
async fn a_read_only_directory_with_a_database_is_a_read_only_error() {
    let root = tempfile::tempdir().unwrap();
    if permissions_are_ignored(root.path()) {
        return;
    }
    let directory = root.path().join("my-mail");
    let store = Store::open(&directory).await.unwrap();
    store.add_account(new_account(1)).await.unwrap();
    store.close().await.unwrap();
    let before = fs::read(database_in(&directory)).unwrap();

    set_mode(&directory, 0o500);
    let error = Store::open(&directory).await.unwrap_err();
    set_mode(&directory, 0o700);
    assert!(
        matches!(&error, StoreError::ReadOnly { path, .. } if *path == database_in(&directory)),
        "{error:?}"
    );
    assert_eq!(fs::read(database_in(&directory)).unwrap(), before);
}

#[tokio::test]
async fn a_read_only_database_file_is_a_read_only_error() {
    let root = tempfile::tempdir().unwrap();
    if permissions_are_ignored(root.path()) {
        return;
    }
    let directory = root.path().join("my-mail");
    Store::open(&directory)
        .await
        .unwrap()
        .close()
        .await
        .unwrap();
    let database = database_in(&directory);
    set_mode(&database, 0o400);
    let error = Store::open(&directory).await.unwrap_err();
    assert!(
        matches!(&error, StoreError::ReadOnly { path, .. } if *path == database),
        "{error:?}"
    );
    // The user's choice to make it read-only is kept.
    assert_eq!(mode(&database), 0o400);
}

#[tokio::test]
async fn a_file_that_is_not_a_database_is_corrupt_and_left_alone() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("my-mail");
    fs::create_dir(&directory).unwrap();
    let database = database_in(&directory);
    let garbage = b"This is a text file, not a database. ".repeat(200);
    fs::write(&database, &garbage).unwrap();

    let error = Store::open(&directory).await.unwrap_err();
    assert!(
        matches!(&error, StoreError::Corrupt { path, .. } if *path == database),
        "{error:?}"
    );
    assert!(error.suggests_moving_aside());
    assert_eq!(fs::read(&database).unwrap(), garbage);
    assert!(!directory.join("mail.db-wal").exists());
}

#[tokio::test]
async fn a_damaged_database_is_corrupt() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("my-mail");
    let store = Store::open(&directory).await.unwrap();
    for number in 0..20 {
        store.add_account(new_account(number)).await.unwrap();
    }
    store.close().await.unwrap();

    // Page 2 is the root of the accounts table (page 1 is the schema). Overwrite it.
    let database = database_in(&directory);
    let mut bytes = fs::read(&database).unwrap();
    let page_size = usize::from(u16::from_be_bytes([bytes[16], bytes[17]]));
    assert!(bytes.len() >= 2 * page_size, "the table has its own page");
    bytes[page_size..2 * page_size].fill(0xA5);
    fs::write(&database, &bytes).unwrap();

    let error = match Store::open(&directory).await {
        Err(error) => error,
        Ok(store) => store.accounts().await.unwrap_err(),
    };
    assert!(
        matches!(&error, StoreError::Corrupt { path, .. } if *path == database),
        "{error:?}"
    );
}

#[tokio::test]
async fn an_empty_file_becomes_a_new_database() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("my-mail");
    fs::create_dir(&directory).unwrap();
    fs::write(database_in(&directory), b"").unwrap();
    let store = Store::open(&directory).await.unwrap();
    assert_eq!(store.accounts().await.unwrap(), []);
    store.close().await.unwrap();
}

/// Makes `mail.db` in `directory` with `setup` run on a plain SQLite connection.
fn foreign_database(directory: &Path, setup: &str) -> Vec<u8> {
    fs::create_dir_all(directory).unwrap();
    let connection = Connection::open(database_in(directory)).unwrap();
    connection.execute_batch(setup).unwrap();
    drop(connection);
    fs::read(database_in(directory)).unwrap()
}

#[tokio::test]
async fn another_programs_database_is_refused_and_left_alone() {
    for setup in [
        "CREATE TABLE notes (text TEXT); INSERT INTO notes VALUES ('keep me');",
        "PRAGMA application_id = 42;",
        &format!("PRAGMA application_id = {APPLICATION_ID}; PRAGMA user_version = -3;"),
    ] {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("my-mail");
        let before = foreign_database(&directory, setup);
        let error = Store::open(&directory).await.unwrap_err();
        assert!(
            matches!(&error, StoreError::NotMyMail { path } if *path == database_in(&directory)),
            "{setup}: {error:?}"
        );
        assert!(error.suggests_moving_aside());
        assert_eq!(
            fs::read(database_in(&directory)).unwrap(),
            before,
            "{setup}"
        );
    }
}

#[tokio::test]
async fn a_database_from_a_newer_version_is_refused_and_left_alone() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("my-mail");
    let newer = SCHEMA_VERSION + 1;
    let before = foreign_database(
        &directory,
        &format!(
            "PRAGMA application_id = {APPLICATION_ID}; PRAGMA user_version = {newer}; \
             CREATE TABLE accounts (id TEXT); CREATE TABLE future (x INTEGER);"
        ),
    );
    let error = Store::open(&directory).await.unwrap_err();
    assert!(
        matches!(
            &error,
            StoreError::TooNew { path, found, supported }
                if *path == database_in(&directory) && *found == newer && *supported == SCHEMA_VERSION
        ),
        "{error:?}"
    );
    assert!(!error.suggests_moving_aside());
    assert_eq!(fs::read(database_in(&directory)).unwrap(), before);
}

#[tokio::test]
async fn a_new_database_is_marked_as_mine_at_the_current_version() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("my-mail");
    Store::open(&directory)
        .await
        .unwrap()
        .close()
        .await
        .unwrap();
    let connection = Connection::open(database_in(&directory)).unwrap();
    let application_id: i32 = connection
        .pragma_query_value(None, "application_id", |row| row.get(0))
        .unwrap();
    let version: u32 = connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    let journal: String = connection
        .pragma_query_value(None, "journal_mode", |row| row.get(0))
        .unwrap();
    assert_eq!(application_id, APPLICATION_ID);
    assert_eq!(version, SCHEMA_VERSION);
    assert_eq!(journal, "wal");
}

#[tokio::test]
async fn accounts_survive_closing_and_reopening() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("my-mail");
    let store = Store::open(&directory).await.unwrap();
    let first = store.add_account(new_account(1)).await.unwrap();
    let second = store.add_account(new_account(2)).await.unwrap();
    store.close().await.unwrap();
    // Closing checkpointed the log into the database and removed it.
    assert!(!directory.join("mail.db-wal").exists());

    let store = Store::open(&directory).await.unwrap();
    assert_eq!(store.accounts().await.unwrap(), [first, second]);
    store.close().await.unwrap();
}

#[tokio::test]
async fn dropping_every_handle_closes_the_database() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("my-mail");
    let store = Store::open(&directory).await.unwrap();
    store.add_account(new_account(1)).await.unwrap();
    let wal = directory.join("mail.db-wal");
    assert!(wal.exists());
    drop(store);
    // The store's thread closes the connection on its own, which removes the log.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while wal.exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "the database stayed open"
        );
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn an_abandoned_open_leaves_a_whole_database_behind() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("my-mail");
    // Give up on the open at its first wait; the store's thread finishes opening on its own and,
    // finding nobody to hand the store to, closes the database again.
    let mut opening = Box::pin(Store::open(&directory));
    let first_poll =
        std::future::poll_fn(|context| std::task::Poll::Ready(opening.as_mut().poll(context)))
            .await;
    assert!(
        first_poll.is_pending(),
        "the open was still waiting for its thread"
    );
    drop(opening);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let store = loop {
        // Opening again succeeds once the first open has created the database or not; either
        // way the result is one valid database.
        match Store::open(&directory).await {
            Ok(store) => break store,
            Err(StoreError::Busy { .. }) if std::time::Instant::now() < deadline => {}
            Err(other) => panic!("{other:?}"),
        }
    };
    assert_eq!(store.accounts().await.unwrap(), []);
    store.close().await.unwrap();
    // The abandoned open's thread closes its connection too: the log goes away once the last
    // connection is closed.
    let wal = directory.join("mail.db-wal");
    while wal.exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "the abandoned database stayed open"
        );
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn many_processes_creating_the_database_at_once_agree() {
    // Each open is its own connection on its own thread, as separate processes would be; they
    // race to create, mark and migrate the same new file.
    for _ in 0..10 {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("my-mail");
        let opens: Vec<_> = (0..8)
            .map(|_| tokio::spawn(Store::open(directory.clone())))
            .collect();
        let mut stores = Vec::new();
        for open in opens {
            stores.push(open.await.unwrap().unwrap());
        }
        let added = stores[3].add_account(new_account(1)).await.unwrap();
        for store in &stores {
            assert_eq!(
                store.accounts().await.unwrap(),
                std::slice::from_ref(&added)
            );
        }
    }
}

/// Opens a plain connection to a new, empty database in `directory` and holds a read
/// transaction on it, as another process reading the file would.
fn hold_a_read_lock(directory: &Path) -> Connection {
    fs::create_dir_all(directory).unwrap();
    let reader = Connection::open(database_in(directory)).unwrap();
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM sqlite_schema;")
        .unwrap();
    reader
}

#[tokio::test]
async fn a_reader_that_lets_go_only_delays_the_open() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("my-mail");
    let reader = hold_a_read_lock(&directory);
    let started = std::time::Instant::now();
    let release = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        reader.execute_batch("COMMIT").unwrap();
    });
    let store = Store::open(&directory).await.unwrap();
    release.join().unwrap();
    assert!(started.elapsed() >= std::time::Duration::from_millis(250));
    assert_eq!(store.accounts().await.unwrap(), []);
    store.close().await.unwrap();
}

#[tokio::test]
async fn a_reader_that_never_lets_go_makes_the_open_busy() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("my-mail");
    let reader = hold_a_read_lock(&directory);
    let started = std::time::Instant::now();
    let error = Store::open(&directory).await.unwrap_err();
    assert!(
        matches!(&error, StoreError::Busy { path, .. } if *path == database_in(&directory)),
        "{error:?}"
    );
    // It waited the whole busy timeout (five seconds) first.
    assert!(started.elapsed() >= std::time::Duration::from_secs(4));
    drop(reader);
    Store::open(&directory)
        .await
        .unwrap()
        .close()
        .await
        .unwrap();
}
