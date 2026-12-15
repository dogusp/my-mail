//! A removal that is pending when my-mail dies survives it: the test runs itself again as a child
//! process that marks a removal pending and then aborts (no destructor, no close, exactly what a
//! crash or a power cut leaves behind), and the parent opens the database afterwards.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::path::PathBuf;
use std::process::Command;

use common::new_account;
use my_mail_store::Store;

/// Set in the child: the directory of the database it works on.
const CHILD: &str = "MY_MAIL_STORE_CRASH_CHILD";

/// The child: adds two accounts, marks the first one's removal pending, starts adding a third
/// (pending until confirmed) and dies at once.
#[tokio::test]
async fn crash_child() {
    let Some(directory) = std::env::var_os(CHILD) else {
        // Run as a normal test: nothing to do.
        return;
    };
    let store = Store::open(PathBuf::from(directory)).await.unwrap();
    let first = store.add_account(new_account(1)).await.unwrap();
    store.add_account(new_account(2)).await.unwrap();
    store.set_removal_pending(first.id, true).await.unwrap();
    store.add_pending_account(new_account(3)).await.unwrap();
    std::process::abort();
}

#[tokio::test]
async fn a_pending_removal_survives_a_crash() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("my-mail");
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "crash_child", "--nocapture", "--test-threads=1"])
        .env(CHILD, &directory)
        .status()
        .unwrap();
    assert!(!status.success(), "the child aborted");

    let store = Store::open(&directory).await.unwrap();
    let accounts = store.accounts().await.unwrap();
    assert_eq!(accounts.len(), 3);
    assert!(accounts[0].removal_pending, "the mark survived the crash");
    assert!(!accounts[1].removal_pending);
    assert!(
        accounts[2].removal_pending,
        "the unconfirmed add is pending"
    );
    assert_eq!(
        accounts.iter().map(|a| a.position).collect::<Vec<_>>(),
        [0, 1, 2]
    );
    // Finishing the removals at the next start works on what the crash left.
    store.remove_account(accounts[0].id).await.unwrap();
    store.remove_account(accounts[2].id).await.unwrap();
    let left = store.accounts().await.unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].position, 0);
    store.close().await.unwrap();
}
