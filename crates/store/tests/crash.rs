//! A removal that is pending when my-mail dies survives it, and so does a sync in the middle of a
//! full pass: the test runs itself again as a child process that syncs some mail, marks a removal
//! pending, starts a full pass and then aborts (no destructor, no close, exactly what a crash
//! leaves behind), and the parent opens the database afterwards.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::path::PathBuf;
use std::process::Command;

use common::{link, new_account, remote_folder, remote_message, rows};
use my_mail_model::{DeltaCursor, FolderRole, ListScope, ListView};
use my_mail_store::{FolderChange, FolderPage, MessageChange, MessagePage, Store};

/// Gives `account` an Inbox holding `count` messages, and returns the Inbox.
async fn sync_mail(
    store: &Store,
    account: my_mail_model::AccountId,
    count: i64,
) -> my_mail_model::FolderId {
    let inbox = store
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
    store
        .apply_message_page(
            inbox,
            MessagePage {
                changes: (0..count)
                    .map(|n| MessageChange::Upsert(remote_message(&format!("m{n}"), n)))
                    .collect(),
                cursor: DeltaCursor::Done(link("messages")),
            },
        )
        .await
        .unwrap();
    inbox
}

/// Set in the child: the directory of the database it works on.
const CHILD: &str = "MY_MAIL_STORE_CRASH_CHILD";

/// The child: adds two accounts with mail, marks the first one's removal pending, starts the
/// second one's Inbox over and applies the first page of that full pass, starts adding a third
/// account (pending until confirmed) and dies at once.
#[tokio::test]
async fn crash_child() {
    let Some(directory) = std::env::var_os(CHILD) else {
        // Run as a normal test: nothing to do.
        return;
    };
    let store = Store::open(PathBuf::from(directory)).await.unwrap();
    let first = store.add_account(new_account(1)).await.unwrap();
    let second = store.add_account(new_account(2)).await.unwrap();
    sync_mail(&store, first.id, 30).await;
    let inbox = sync_mail(&store, second.id, 3).await;
    store.set_removal_pending(first.id, true).await.unwrap();
    store.restart_message_sync(inbox).await.unwrap();
    store
        .apply_message_page(
            inbox,
            MessagePage {
                changes: vec![MessageChange::Upsert(remote_message("m0", 0))],
                cursor: DeltaCursor::Next(link("resume-here")),
            },
        )
        .await
        .unwrap();
    store.add_pending_account(new_account(3)).await.unwrap();
    // Killed, as by the system: nothing is cleaned up, and no core dump is left behind.
    let own = rustix::process::getpid();
    rustix::process::kill_process(own, rustix::process::Signal::KILL).unwrap();
    unreachable!("the process was killed")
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
    // The interrupted full pass resumes where it stopped and still removes what it did not see.
    let inbox = store.folders(accounts[1].id).await.unwrap()[0].id;
    let state = store.message_sync_state(inbox).await.unwrap();
    assert!(state.full_pass);
    assert_eq!(state.cursor, Some(DeltaCursor::Next(link("resume-here"))));
    let applied = store
        .apply_message_page(
            inbox,
            MessagePage {
                changes: vec![MessageChange::Upsert(remote_message("m2", 2))],
                cursor: DeltaCursor::Done(link("messages-2")),
            },
        )
        .await
        .unwrap();
    assert!(applied.completed_full_pass);
    assert_eq!(applied.removed.len(), 1, "m1 was not seen by the pass");
    assert_eq!(
        store
            .list_count(ListView::new(ListScope::Folder(inbox)))
            .await
            .unwrap(),
        2
    );
    // Finishing the removals at the next start works on what the crash left, mail included.
    assert_eq!(rows(&directory, "messages"), 32);
    store.remove_account(accounts[0].id).await.unwrap();
    store.remove_account(accounts[2].id).await.unwrap();
    let left = store.accounts().await.unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].position, 0);
    assert_eq!(rows(&directory, "messages"), 2);
    assert_eq!(rows(&directory, "folders"), 1);
    store.close().await.unwrap();
}
