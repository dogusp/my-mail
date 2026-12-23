//! What the user wrote is in the database when the call that wrote it returned, whatever happens after
//! that: the test runs itself again as a child process that writes a draft with a file, puts it in
//! the outbox and aborts (no destructor, no close), and the parent opens the database afterwards.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::io::Read as _;
use std::path::PathBuf;
use std::process::Command;

use common::new_account;
use my_mail_model::{SafeFileName, Timestamp};
use my_mail_store::{NewDraft, NewDraftFile, OutboxRow, Store};

/// Set in the child: the directory of the database it works on.
const CHILD: &str = "MY_MAIL_STORE_WRITING_CHILD";

#[tokio::test]
async fn writing_child() {
    let Some(directory) = std::env::var_os(CHILD) else {
        // Run as a normal test: nothing to do.
        return;
    };
    let store = Store::open(PathBuf::from(directory)).await.unwrap();
    let account = store.add_account(new_account(1)).await.unwrap().id;
    let new = NewDraft {
        account,
        key: "k".into(),
        fields: "{}".into(),
        body: "first".into(),
        server: None,
    };
    let id = store.add_draft(new).await.unwrap();
    let copy = store
        .copy_for_draft(&mut &b"a file"[..], 100, &|| true)
        .unwrap();
    let file = NewDraftFile {
        name: SafeFileName::new("a.txt"),
        media_type: String::new(),
        size: copy.size(),
        content_id: None,
        copy: Some(copy),
        server_id: None,
        origin: None,
    };
    store.add_draft_file(id, file).await.unwrap().unwrap();
    store
        .write_draft(id, "{\"a\":1}".into(), Some("second".into()))
        .await
        .unwrap();
    let row = OutboxRow {
        state: "sending:1".into(),
        attempts: 1,
        counted: 0,
        unanswered: true,
        uploads_pending: false,
        queued_at: Timestamp::from_unix_millis(7),
        agreed: store.draft(id).await.unwrap().unwrap().as_it_is(),
    };
    assert!(store.write_outbox(id, row).await.unwrap());
    // A copy no draft has yet.
    let left = store
        .copy_for_draft(&mut &b"left"[..], 100, &|| true)
        .unwrap();
    std::mem::forget(left);
    // Killed, as by the system: nothing is cleaned up, and no core dump is left behind.
    let own = rustix::process::getpid();
    rustix::process::kill_process(own, rustix::process::Signal::KILL).unwrap();
    unreachable!("the process was killed")
}

#[tokio::test]
async fn what_was_written_survives_a_crash() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("my-mail");
    let status = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "writing_child",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD, &directory)
        .status()
        .unwrap();
    assert!(!status.success(), "the child aborted");

    let store = Store::open(&directory).await.unwrap();
    let drafts = store.drafts().await.unwrap();
    assert_eq!(drafts.len(), 1);
    let (row, body) = store.whole_draft(drafts[0].id).await.unwrap().unwrap();
    assert_eq!(
        (row.fields.as_str(), body.as_str(), row.revision),
        ("{\"a\":1}", "second", 2)
    );
    let outbox = row.outbox.unwrap();
    assert_eq!((outbox.state.as_str(), outbox.attempts), ("sending:1", 1));
    let mut content = String::new();
    store
        .open_draft_file(row.files[0].stored.as_deref().unwrap())
        .unwrap()
        .read_to_string(&mut content)
        .unwrap();
    assert_eq!(content, "a file");
    let copies = || std::fs::read_dir(directory.join("drafts")).unwrap().count();
    assert_eq!(copies(), 2);
    store
        .tidy_drafts(Timestamp::from_unix_millis(0))
        .await
        .unwrap();
    assert_eq!(copies(), 1, "only the one nobody has goes");
}
