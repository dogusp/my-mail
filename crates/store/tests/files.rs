//! The database's files: where they go, their permissions, and every way a file can be unusable.

// Helpers outside #[test] functions may unwrap too: a failure there is a failing test.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::fs;
use std::future::Future as _;
use std::path::Path;
use std::sync::Arc;

use common::test_files::{
    allow_writing, assert_open, assert_private, can_forbid, forbid_writing, is_forbidden,
    link_file, link_folder, open_up,
};
use common::{link, new_account, remote_folder, remote_message};
use my_mail_model::{DeltaCursor, FolderRole, MessageId};
use my_mail_search::{Calendar, Query, Weekday};
use my_mail_store::{
    APPLICATION_ID, BodyKind, FolderChange, FolderPage, Keeping, KeptBody, MailQuery,
    MessageChange, MessagePage, SCHEMA_VERSION, SearchOrder, Store, StoreError,
};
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
    assert_private(&root.path().join("data"));
    assert_private(&directory);
    assert_private(&database);
    // While the store is open, SQLite's write-ahead log and its index exist beside it.
    store.add_account(new_account(1)).await.unwrap();
    for suffix in ["-wal", "-shm"] {
        let side = directory.join(format!("mail.db{suffix}"));
        assert_private(&side);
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
    open_up(&directory);
    open_up(&database);
    open_up(&wal);
    // A parent my-mail does not own keeps its mode.
    open_up(root.path());

    let store = Store::open(&directory).await.unwrap();
    assert_private(&directory);
    assert_private(&database);
    assert_private(&wal);
    assert_open(root.path());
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
    let parent = root.path().join("data");
    fs::create_dir(&parent).unwrap();
    if !can_forbid(&parent) {
        return;
    }
    forbid_writing(&parent);
    let directory = parent.join("my-mail");
    let error = Store::open(&directory).await.unwrap_err();
    allow_writing(&parent);
    assert!(
        matches!(&error, StoreError::ReadOnly { path, .. } if *path == directory),
        "{error:?}"
    );
    assert!(!directory.exists());
}

#[tokio::test]
async fn a_read_only_directory_without_a_database_is_a_read_only_error() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("my-mail");
    fs::create_dir(&directory).unwrap();
    if !can_forbid(&directory) {
        return;
    }
    forbid_writing(&directory);
    let error = Store::open(&directory).await.unwrap_err();
    allow_writing(&directory);
    assert!(
        matches!(&error, StoreError::ReadOnly { path, .. } if *path == database_in(&directory)),
        "{error:?}"
    );
}

#[tokio::test]
async fn a_read_only_directory_with_a_database_is_a_read_only_error() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("my-mail");
    let store = Store::open(&directory).await.unwrap();
    store.add_account(new_account(1)).await.unwrap();
    store.close().await.unwrap();
    let before = fs::read(database_in(&directory)).unwrap();

    if !can_forbid(&directory) {
        return;
    }
    forbid_writing(&directory);
    let error = Store::open(&directory).await.unwrap_err();
    allow_writing(&directory);
    assert!(
        matches!(&error, StoreError::ReadOnly { path, .. } if *path == database_in(&directory)),
        "{error:?}"
    );
    assert_eq!(fs::read(database_in(&directory)).unwrap(), before);
}

#[tokio::test]
async fn a_read_only_database_file_is_a_read_only_error() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("my-mail");
    Store::open(&directory)
        .await
        .unwrap()
        .close()
        .await
        .unwrap();
    let database = database_in(&directory);
    if !can_forbid(&database) {
        return;
    }
    forbid_writing(&database);
    let error = Store::open(&directory).await.unwrap_err();
    assert!(
        matches!(&error, StoreError::ReadOnly { path, .. } if *path == database),
        "{error:?}"
    );
    // The user's choice to make it read-only is kept.
    assert!(is_forbidden(&database));
    allow_writing(&database);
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

/// Writes a message with its text and a draft with a file through `directory`, closes the store, and finds
/// all of it again through the same path.
async fn write_and_find_again(directory: &Path) {
    let first = Store::open(directory).await.unwrap();
    assert_eq!(
        first.path(),
        database_in(directory),
        "named as it was given"
    );
    let account = first.add_account(new_account(1)).await.unwrap().id;
    let inbox = first
        .apply_folder_page(
            account,
            FolderPage {
                changes: vec![FolderChange::Upsert(remote_folder(
                    "inbox",
                    FolderRole::Inbox,
                ))],
                cursor: DeltaCursor::Done(link("folders")),
            },
        )
        .await
        .unwrap()
        .added[0];
    first
        .apply_message_page(
            inbox,
            MessagePage {
                changes: vec![MessageChange::Upsert(remote_message("one", 1_000))],
                cursor: DeltaCursor::Done(link("messages")),
            },
        )
        .await
        .unwrap();
    let id = search(&first, "subject").await[0];
    let revision = first.message_to_read(id).await.unwrap().unwrap().revision;
    let body = KeptBody {
        kind: BodyKind::Text,
        content: "the lighthouse".into(),
        reply_to: Vec::new(),
        bcc: Vec::new(),
        web_link: None,
        attachments: Vec::new(),
        meeting: None,
    };
    let kept = first.keep_body(id, revision, Arc::new(body)).await.unwrap();
    assert_eq!(kept, Keeping::Kept);
    let copy = first
        .copy_for_draft(&mut &b"a file"[..], 100, &|| true)
        .unwrap();
    assert_eq!(copy.size(), 6);
    first.close().await.unwrap();

    let again = Store::open(directory).await.unwrap();
    assert_eq!(search(&again, "lighthouse").await, [id]);
    let (body, _) = again.body(id).await.unwrap().unwrap();
    assert_eq!(body.content, "the lighthouse");
    again.close().await.unwrap();
}

async fn search(store: &Store, text: &str) -> Vec<MessageId> {
    while store.index_waiting().await.unwrap() {}
    let query = MailQuery {
        query: Query::parse(text),
        calendar: Calendar::system(Weekday::Monday),
    };
    store
        .find_messages(query, SearchOrder::Newest, 10)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_link_on_the_way_to_the_data_folder_is_followed() {
    let root = tempfile::tempdir().unwrap();
    let disk = root.path().join("disk");
    fs::create_dir(&disk).unwrap();
    link_folder(&disk, &root.path().join("home")).unwrap();
    // The data folder and one above it do not exist yet, as on the first start.
    write_and_find_again(&root.path().join("home").join("share").join("my-mail")).await;
    let real = disk.join("share").join("my-mail");
    assert_private(&real);
    for name in ["mail.db", "bodies", "drafts"] {
        assert!(real.join(name).exists(), "{name}");
    }
}

#[tokio::test]
async fn a_linked_data_folder_is_followed() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("disk")).unwrap();
    let directory = root.path().join("my-mail");
    // A relative link, as `ln -s` makes them.
    link_folder(Path::new("disk"), &directory).unwrap();
    write_and_find_again(&directory).await;
    assert!(root.path().join("disk").join("mail.db").is_file());
    assert!(fs::symlink_metadata(&directory).unwrap().is_symlink());
}

#[tokio::test]
async fn behind_a_linked_folder_the_database_itself_is_still_no_link() {
    let root = tempfile::tempdir().unwrap();
    let disk = root.path().join("disk");
    fs::create_dir(&disk).unwrap();
    let directory = root.path().join("my-mail");
    link_folder(&disk, &directory).unwrap();
    link_file(&root.path().join("other.db"), &disk.join("mail.db")).unwrap();
    let error = Store::open(&directory).await.unwrap_err();
    assert!(
        matches!(&error, StoreError::SymbolicLink { path } if *path == database_in(&directory)),
        "{error:?}"
    );
    assert!(!root.path().join("other.db").exists());
}

#[tokio::test]
async fn an_error_behind_a_link_does_not_name_where_it_leads() {
    let root = tempfile::tempdir().unwrap();
    let disk = root.path().join("private-disk");
    fs::create_dir(&disk).unwrap();
    let directory = root.path().join("my-mail");
    link_folder(&disk, &directory).unwrap();
    let store = Store::open(&directory).await.unwrap();

    // A file where the folder of the copies should be.
    fs::write(disk.join("drafts"), b"").unwrap();
    let copy = store
        .copy_for_draft(&mut &b"a file"[..], 100, &|| true)
        .unwrap_err();
    assert!(!format!("{copy:?}").contains("private-disk"), "{copy:?}");
    let named = format!("{:?}", directory.join("drafts"));
    assert!(
        format!("{copy:?}").contains(named.trim_matches('"')),
        "{copy:?}"
    );
    store.close().await.unwrap();

    // SQLite's own words name the file as it was opened.
    fs::remove_file(disk.join("mail.db")).unwrap();
    fs::write(
        disk.join("mail.db"),
        b"this is no database at all, only words",
    )
    .unwrap();
    let damaged = Store::open(&directory).await.unwrap_err();
    assert_eq!(damaged.path(), Some(database_in(&directory).as_path()));
    assert!(
        !format!("{damaged:?}").contains("private-disk"),
        "{damaged:?}"
    );
}
