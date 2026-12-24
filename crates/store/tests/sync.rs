//! Folders and messages written from the server's delta pages through the store's API: what a
//! page adds, changes, moves and removes; full passes that start over and resume after my-mail
//! stopped; and an account's removal taking everything of its with it.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use common::{link, new_account, person, remote_folder, remote_message, rows};
use my_mail_model::{
    DeltaCursor, FolderId, FolderName, FolderRole, ListScope, ListView, MAX_RECIPIENTS, Mailbox,
    Timestamp,
};
use my_mail_store::{
    FolderChange, FolderPage, MessageChange, MessagePage, Store, StoreError, SyncState, WindowStart,
};

fn done(text: &str) -> DeltaCursor {
    DeltaCursor::Done(link(text))
}

fn next(text: &str) -> DeltaCursor {
    DeltaCursor::Next(link(text))
}

fn upserts(folders: Vec<my_mail_model::RemoteFolder>, cursor: DeltaCursor) -> FolderPage {
    FolderPage {
        changes: folders.into_iter().map(FolderChange::Upsert).collect(),
        cursor,
    }
}

fn message_page(messages: Vec<my_mail_model::RemoteMessage>, cursor: DeltaCursor) -> MessagePage {
    MessagePage {
        changes: messages.into_iter().map(MessageChange::Upsert).collect(),
        cursor,
    }
}

/// The server ids of every message in `folder`, newest first.
async fn server_ids(store: &Store, folder: FolderId) -> Vec<String> {
    let view = ListView {
        grouping: my_mail_model::Grouping::Messages,
        ..ListView::new(ListScope::Folder(folder))
    };
    store
        .list_window(view, WindowStart::Offset(0), 1000)
        .await
        .unwrap()
        .rows
        .into_iter()
        .map(|row| row.message.server_id.to_string())
        .collect()
}

#[tokio::test]
async fn a_folder_page_adds_changes_and_removes_folders() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).await.unwrap();
    let account = store.add_account(new_account(1)).await.unwrap();
    assert_eq!(
        store.folder_sync_state(account.id).await.unwrap(),
        SyncState::default()
    );
    let mut child = remote_folder("child", FolderRole::Regular);
    child.parent = Some("inbox".parse().unwrap());
    child.unread = 3;
    child.total = 9;
    let applied = store
        .apply_folder_page(
            account.id,
            upserts(
                vec![
                    remote_folder("inbox", FolderRole::Inbox),
                    child,
                    remote_folder("old", FolderRole::Regular),
                ],
                done("folders-1"),
            ),
        )
        .await
        .unwrap();
    assert_eq!(applied.added.len(), 3);
    assert!(applied.changed.is_empty() && applied.removed.is_empty());
    assert!(applied.completed_full_pass, "the first sync is a full pass");
    let folders = store.folders(account.id).await.unwrap();
    assert_eq!(
        folders.iter().map(|folder| folder.id).collect::<Vec<_>>(),
        applied.added
    );
    assert_eq!(folders[1].parent.as_ref().unwrap().as_str(), "inbox");
    assert_eq!((folders[1].unread, folders[1].total), (3, 9));
    assert_eq!(folders[0].role, FolderRole::Inbox);
    assert_eq!(folders[0].account, account.id);
    let state = store.folder_sync_state(account.id).await.unwrap();
    assert_eq!(state.cursor, Some(done("folders-1")));
    assert!(!state.full_pass && state.is_complete());
    assert!(state.synced_at.is_some());

    // The next round renames one, removes one and leaves the third alone.
    let mut renamed = remote_folder("child", FolderRole::Regular);
    renamed.name = FolderName::new("Renamed\u{202E}");
    let applied = store
        .apply_folder_page(
            account.id,
            FolderPage {
                changes: vec![
                    FolderChange::Upsert(renamed),
                    FolderChange::Remove("old".parse().unwrap()),
                    FolderChange::Remove("never-there".parse().unwrap()),
                ],
                cursor: done("folders-2"),
            },
        )
        .await
        .unwrap();
    assert_eq!(applied.changed, [folders[1].id]);
    assert_eq!(applied.removed, [folders[2].id]);
    assert!(applied.added.is_empty() && !applied.completed_full_pass);
    let after = store.folders(account.id).await.unwrap();
    assert_eq!(after.len(), 2);
    assert_eq!(after[1].id, folders[1].id, "a folder keeps its id");
    assert_eq!(after[1].name.as_str(), "Renamed");
    assert_eq!(after[1].parent, None);
    assert_eq!(store.folder(folders[2].id).await.unwrap(), None);
    assert_eq!(
        store.folder(folders[0].id).await.unwrap().unwrap(),
        folders[0]
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn a_role_moves_to_the_folder_that_takes_it() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).await.unwrap();
    let account = store.add_account(new_account(1)).await.unwrap();
    let other = store.add_account(new_account(2)).await.unwrap();
    for id in [account.id, other.id] {
        store
            .apply_folder_page(
                id,
                upserts(vec![remote_folder("first", FolderRole::Archive)], done("d")),
            )
            .await
            .unwrap();
    }
    store
        .apply_folder_page(
            account.id,
            upserts(
                vec![remote_folder("second", FolderRole::Archive)],
                done("d2"),
            ),
        )
        .await
        .unwrap();
    let roles: Vec<FolderRole> = store
        .folders(account.id)
        .await
        .unwrap()
        .iter()
        .map(|folder| folder.role)
        .collect();
    assert_eq!(roles, [FolderRole::Regular, FolderRole::Archive]);
    // Another account's folder of the same role is not touched.
    assert_eq!(
        store.folders(other.id).await.unwrap()[0].role,
        FolderRole::Archive
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn pages_for_unknown_accounts_and_folders_change_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).await.unwrap();
    let unknown = my_mail_model::AccountId::random();
    let error = store
        .apply_folder_page(
            unknown,
            upserts(vec![remote_folder("a", FolderRole::Inbox)], done("d")),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(error, StoreError::NotFound { id } if id == unknown),
        "{error:?}"
    );
    let error = store.restart_folder_sync(unknown).await.unwrap_err();
    assert!(matches!(error, StoreError::NotFound { .. }), "{error:?}");
    assert_eq!(store.folders(unknown).await.unwrap(), []);
    let folder = FolderId::from_raw(77).unwrap();
    let error = store
        .apply_message_page(
            folder,
            message_page(vec![remote_message("m", 1)], done("d")),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(error, StoreError::FolderNotFound { id } if id == folder),
        "{error:?}"
    );
    let error = store.restart_message_sync(folder).await.unwrap_err();
    assert!(
        matches!(error, StoreError::FolderNotFound { .. }),
        "{error:?}"
    );
    assert_eq!(
        store.message_sync_state(folder).await.unwrap(),
        SyncState::default()
    );
    let error = store
        .list_count(ListView::new(ListScope::Folder(folder)))
        .await
        .unwrap_err();
    assert!(
        matches!(error, StoreError::FolderNotFound { .. }),
        "{error:?}"
    );
    assert_eq!(rows(directory.path(), "folders"), 0);
    assert_eq!(rows(directory.path(), "messages"), 0);
    assert_eq!(rows(directory.path(), "folder_list_sync"), 0);
    store.close().await.unwrap();
}

#[tokio::test]
async fn messages_are_added_changed_moved_and_removed_by_server_id() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).await.unwrap();
    let account = store.add_account(new_account(1)).await.unwrap();
    let other_account = store.add_account(new_account(2)).await.unwrap();
    let folders = store
        .apply_folder_page(
            account.id,
            upserts(
                vec![
                    remote_folder("inbox", FolderRole::Inbox),
                    remote_folder("archive", FolderRole::Archive),
                ],
                done("f"),
            ),
        )
        .await
        .unwrap()
        .added;
    let (inbox, archive) = (folders[0], folders[1]);
    let elsewhere = store
        .apply_folder_page(
            other_account.id,
            upserts(vec![remote_folder("inbox", FolderRole::Inbox)], done("f")),
        )
        .await
        .unwrap()
        .added[0];

    let applied = store
        .apply_message_page(
            inbox,
            message_page(
                vec![
                    remote_message("a", 1),
                    remote_message("b", 2),
                    remote_message("c", 3),
                ],
                done("m1"),
            ),
        )
        .await
        .unwrap();
    assert_eq!(applied.added.len(), 3);
    assert!(applied.completed_full_pass);
    // The same server id in another account is another message.
    let theirs = store
        .apply_message_page(
            elsewhere,
            message_page(vec![remote_message("a", 1)], done("m")),
        )
        .await
        .unwrap();
    assert_eq!(theirs.added.len(), 1);
    assert_ne!(theirs.added[0], applied.added[0]);

    // "a" is read on another device, "b" moved to Archive (the server keeps its id), "c" deleted.
    let mut changed = remote_message("a", 1);
    changed.read = false;
    let moved = store
        .apply_message_page(
            archive,
            message_page(vec![remote_message("b", 2)], done("a1")),
        )
        .await
        .unwrap();
    assert_eq!(
        moved.changed,
        [applied.added[1]],
        "a moved message keeps its id"
    );
    assert_eq!(moved.moved_from, [inbox]);
    assert_eq!(moved.added, []);
    let later = store
        .apply_message_page(
            inbox,
            MessagePage {
                changes: vec![
                    MessageChange::Upsert(changed),
                    // The inbox's delta reports the move after it happened: nothing to remove
                    // here any more, and the message in Archive stays.
                    MessageChange::Remove("b".parse().unwrap()),
                    MessageChange::Remove("c".parse().unwrap()),
                    MessageChange::Remove("unknown".parse().unwrap()),
                ],
                cursor: done("m2"),
            },
        )
        .await
        .unwrap();
    assert_eq!(later.changed, [applied.added[0]]);
    assert_eq!(later.removed, [applied.added[2]]);
    assert!(later.moved_from.is_empty() && !later.completed_full_pass);
    assert_eq!(server_ids(&store, inbox).await, ["a"]);
    assert_eq!(server_ids(&store, archive).await, ["b"]);
    let a = store.message(applied.added[0]).await.unwrap().unwrap();
    assert!(!a.read);
    assert_eq!((a.folder, a.account), (inbox, account.id));
    let b = store.message(applied.added[1]).await.unwrap().unwrap();
    assert_eq!(b.folder, archive);
    assert_eq!(store.message(applied.added[2]).await.unwrap(), None);
    assert_eq!(server_ids(&store, elsewhere).await, ["a"]);
    store.close().await.unwrap();
}

#[tokio::test]
async fn a_summary_carries_the_first_recipients_and_every_field() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).await.unwrap();
    let account = store.add_account(new_account(1)).await.unwrap();
    let folder = store
        .apply_folder_page(
            account.id,
            upserts(vec![remote_folder("inbox", FolderRole::Inbox)], done("f")),
        )
        .await
        .unwrap()
        .added[0];
    let mut message = remote_message("full", 10);
    message.conversation = Some("conversation".parse().unwrap());
    message.sender = Some(person("Delegate"));
    message.from = Some(Mailbox::default());
    message.to = (0..MAX_RECIPIENTS + 5)
        .map(|n| person(&format!("To{n}")))
        .collect();
    message.cc = (0..MAX_RECIPIENTS + 5)
        .map(|n| person(&format!("Cc{n}")))
        .collect();
    message.sent_at = Some(Timestamp::from_unix_millis(9));
    message.draft = true;
    message.flag = my_mail_model::FlagStatus::Complete;
    message.importance = my_mail_model::Importance::Low;
    message.has_attachments = true;
    message.meeting = Some(my_mail_model::MeetingMessage::Response);
    message.classification = my_mail_model::Classification::Other;
    message.size = Some(u64::MAX);
    let id = store
        .apply_message_page(folder, message_page(vec![message.clone()], done("m")))
        .await
        .unwrap()
        .added[0];
    let summary = store.message(id).await.unwrap().unwrap();
    assert_eq!(summary.to, message.to[..3]);
    assert_eq!(summary.to_count, u32::try_from(MAX_RECIPIENTS).unwrap());
    assert_eq!(summary.conversation, message.conversation);
    assert_eq!(summary.from, Some(Mailbox::default()));
    assert_eq!(summary.sender, message.sender);
    assert_eq!(summary.subject, message.subject);
    assert_eq!(summary.preview, message.preview);
    assert_eq!(summary.received_at, message.received_at);
    assert_eq!(summary.sent_at, message.sent_at);
    assert!(summary.draft && !summary.is_invitation());
    assert_eq!(summary.flag, message.flag);
    assert_eq!(summary.importance, message.importance);
    assert!(summary.has_attachments);
    assert_eq!(summary.meeting, message.meeting);
    assert_eq!(summary.classification, message.classification);
    assert_eq!(summary.size, Some(u64::try_from(i64::MAX).unwrap()));
    assert_eq!(
        rows(directory.path(), "recipients"),
        i64::try_from(2 * MAX_RECIPIENTS).unwrap()
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn a_full_pass_keeps_what_it_sees_and_removes_the_rest_across_a_restart() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).await.unwrap();
    let account = store.add_account(new_account(1)).await.unwrap();
    let folders = store
        .apply_folder_page(
            account.id,
            upserts(
                vec![
                    remote_folder("inbox", FolderRole::Inbox),
                    remote_folder("gone", FolderRole::Regular),
                ],
                done("f1"),
            ),
        )
        .await
        .unwrap()
        .added;
    let (inbox, gone) = (folders[0], folders[1]);
    let first = store
        .apply_message_page(
            inbox,
            message_page(
                vec![remote_message("keep", 1), remote_message("drop", 2)],
                done("m1"),
            ),
        )
        .await
        .unwrap();
    store
        .apply_message_page(gone, message_page(vec![remote_message("x", 1)], done("g1")))
        .await
        .unwrap();

    // The server says the delta link expired: start over. The first page arrives, then my-mail
    // stops.
    store.restart_message_sync(inbox).await.unwrap();
    let state = store.message_sync_state(inbox).await.unwrap();
    assert!(state.full_pass && state.cursor.is_none() && !state.is_complete());
    assert!(
        state.synced_at.is_some(),
        "the last finished round is remembered"
    );
    let page = store
        .apply_message_page(
            inbox,
            message_page(vec![remote_message("keep", 1)], next("n1")),
        )
        .await
        .unwrap();
    assert_eq!(page.changed, [first.added[0]]);
    assert!(!page.completed_full_pass);
    assert_eq!(
        server_ids(&store, inbox).await,
        ["drop", "keep"],
        "nothing removed mid-pass"
    );
    store.close().await.unwrap();

    let store = Store::open(directory.path()).await.unwrap();
    let state = store.message_sync_state(inbox).await.unwrap();
    assert_eq!(state.cursor, Some(next("n1")));
    assert!(state.full_pass);
    let last = store
        .apply_message_page(
            inbox,
            message_page(vec![remote_message("new", 3)], done("m2")),
        )
        .await
        .unwrap();
    assert!(last.completed_full_pass);
    assert_eq!(last.removed, [first.added[1]]);
    assert_eq!(server_ids(&store, inbox).await, ["new", "keep"]);
    let kept = store.message(first.added[0]).await.unwrap().unwrap();
    assert_eq!(kept.server_id.as_str(), "keep", "the message kept its id");

    // The folder list starts over too: the pass sees only the inbox, so the other folder and
    // its messages go when it ends.
    store.restart_folder_sync(account.id).await.unwrap();
    let applied = store
        .apply_folder_page(
            account.id,
            upserts(vec![remote_folder("inbox", FolderRole::Inbox)], done("f2")),
        )
        .await
        .unwrap();
    assert!(applied.completed_full_pass);
    assert_eq!(applied.changed, [inbox]);
    assert_eq!(applied.removed, [gone]);
    assert_eq!(store.folder(gone).await.unwrap(), None);
    assert_eq!(rows(directory.path(), "message_sync"), 1);
    assert_eq!(server_ids(&store, inbox).await, ["new", "keep"]);
    assert_eq!(rows(directory.path(), "messages"), 2);
    store.close().await.unwrap();
}

#[tokio::test]
async fn removing_an_account_removes_everything_it_had() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).await.unwrap();
    let account = store.add_account(new_account(1)).await.unwrap();
    let kept = store.add_account(new_account(2)).await.unwrap();
    store
        .set_account_addresses(account.id, vec!["alias@example.com".parse().unwrap()])
        .await
        .unwrap();
    // The removed account holds more than one purge chunk.
    let removed_count = i64::try_from(my_mail_store::PURGE_CHUNK).unwrap() + 50;
    for (id, count) in [(account.id, removed_count), (kept.id, 50)] {
        let folder = store
            .apply_folder_page(
                id,
                upserts(vec![remote_folder("inbox", FolderRole::Inbox)], done("f")),
            )
            .await
            .unwrap()
            .added[0];
        store
            .apply_message_page(
                folder,
                message_page(
                    (0..count)
                        .map(|n| remote_message(&format!("m{n}"), n))
                        .collect(),
                    done("m"),
                ),
            )
            .await
            .unwrap();
    }
    assert_eq!(rows(directory.path(), "messages"), removed_count + 50);
    // The removal waits for its Undo first, as in the core; the mail stays meanwhile.
    store.set_removal_pending(account.id, true).await.unwrap();
    assert_eq!(rows(directory.path(), "messages"), removed_count + 50);
    store.remove_account(account.id).await.unwrap();
    for (table, left) in [
        ("folders", 1),
        ("messages", 50),
        ("recipients", 50),
        ("folder_list_sync", 1),
        ("message_sync", 1),
        ("account_addresses", 1),
    ] {
        assert_eq!(rows(directory.path(), table), left, "{table}");
    }
    assert_eq!(store.folders(account.id).await.unwrap(), []);
    assert_eq!(store.folders(kept.id).await.unwrap().len(), 1);
    store.close().await.unwrap();
}

#[tokio::test]
async fn known_messages_are_those_in_the_folder() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).await.unwrap();
    let mut inboxes = Vec::new();
    for number in 1..3 {
        let account = store.add_account(new_account(number)).await.unwrap();
        let folders = vec![
            remote_folder("inbox", FolderRole::Inbox),
            remote_folder("archive", FolderRole::Archive),
        ];
        let page = upserts(folders, done("f"));
        let added = store.apply_folder_page(account.id, page).await.unwrap();
        inboxes.push((added.added[0], added.added[1]));
    }
    let [(inbox, archive), (other_inbox, _)] = inboxes[..] else {
        unreachable!()
    };
    // The same ids in the other account's folders are not this one's.
    for (folder, id) in [(inbox, "here"), (archive, "there"), (other_inbox, "there")] {
        let page = message_page(vec![remote_message(id, 1)], done("m"));
        store.apply_message_page(folder, page).await.unwrap();
    }
    let asked = || ["here", "there", "nowhere"].map(|id| id.parse().unwrap());
    let known = async |folder| {
        let known = store.known_messages(folder, asked().to_vec()).await;
        let known: Vec<String> = known.unwrap().iter().map(ToString::to_string).collect();
        known
    };
    assert_eq!(known(inbox).await, ["here"]);
    assert_eq!(known(archive).await, ["there"]);
    assert_eq!(known(FolderId::from_raw(999).unwrap()).await, [""; 0]);
    store.close().await.unwrap();
}

/// An account with an Inbox and an Archive.
async fn two_folders(store: &Store) -> (FolderId, FolderId) {
    let account = store.add_account(new_account(1)).await.unwrap();
    let folders = vec![
        remote_folder("inbox", FolderRole::Inbox),
        remote_folder("archive", FolderRole::Archive),
    ];
    let page = upserts(folders, done("f"));
    let added = store
        .apply_folder_page(account.id, page)
        .await
        .unwrap()
        .added;
    (added[0], added[1])
}

#[tokio::test]
async fn an_update_neither_moves_a_message_nor_makes_one() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).await.unwrap();
    let (inbox, archive) = two_folders(&store).await;
    let page = message_page(vec![remote_message("m", 1)], done("a"));
    store.apply_message_page(archive, page).await.unwrap();
    let update = |id: &str| MessageChange::Update {
        server_id: id.parse().unwrap(),
        patch: my_mail_model::MessagePatch {
            read: Some(true),
            ..my_mail_model::MessagePatch::default()
        },
    };
    let page = MessagePage {
        changes: vec![update("m"), update("unknown")],
        cursor: done("i"),
    };
    let applied = store.apply_message_page(inbox, page).await.unwrap();
    let nothing = my_mail_store::MessagesApplied {
        skipped: 2,
        in_full_pass: true,
        completed_full_pass: true,
        ..Default::default()
    };
    assert_eq!(applied, nothing);
    assert_eq!(server_ids(&store, archive).await, ["m"]);
    assert_eq!(server_ids(&store, inbox).await, [""; 0]);
    store.close().await.unwrap();
}

#[tokio::test]
async fn a_missing_message_is_kept_in_mind_until_it_is_written_or_gone() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).await.unwrap();
    let (inbox, archive) = two_folders(&store).await;
    let at = Timestamp::from_unix_millis;
    let missing = |id: &str, retry: i64| MessageChange::Missing {
        server_id: id.parse().unwrap(),
        retry_at: at(retry),
    };
    let page = |changes| MessagePage {
        changes,
        cursor: done("i"),
    };
    // One is in the Archive too, and stays there meanwhile.
    let there = message_page(vec![remote_message("b", 1)], done("a"));
    store.apply_message_page(archive, there).await.unwrap();
    let news = vec![missing("c", 30), missing("b", 20), missing("a", 10)];
    let applied = store.apply_message_page(inbox, page(news)).await.unwrap();
    assert!(applied.added.is_empty() && applied.changed.is_empty());
    assert_eq!(server_ids(&store, archive).await, ["b"]);
    store.close().await.unwrap();

    let store = Store::open(directory.path()).await.unwrap();
    let due = async |folder, now, limit| -> Vec<(String, u32)> {
        let due = store
            .missing_messages(folder, at(now), limit)
            .await
            .unwrap();
        due.iter()
            .map(|one| (one.server_id.to_string(), one.tries))
            .collect()
    };
    let named = |id: &str, tries| (id.to_owned(), tries);
    assert_eq!(due(inbox, 9, 10).await, []);
    assert_eq!(due(inbox, 20, 10).await, [named("a", 1), named("b", 1)]);
    assert_eq!(due(inbox, 99, 1).await, [named("a", 1)]);
    assert_eq!(due(archive, 99, 10).await, []);
    // They were noted while the clock was set ahead by days.
    let days_before = due(inbox, -200_000_000, 10).await;
    assert_eq!(days_before, [named("a", 1), named("b", 1), named("c", 1)]);

    let again = page(vec![
        missing("a", 50),
        MessageChange::Upsert(remote_message("b", 1)),
        MessageChange::Remove("c".parse().unwrap()),
    ]);
    store.apply_message_page(inbox, again).await.unwrap();
    assert_eq!(due(inbox, 49, 10).await, []);
    assert_eq!(due(inbox, 50, 10).await, [named("a", 2)]);
    assert_eq!(server_ids(&store, inbox).await, ["b"]);
    assert_eq!(server_ids(&store, archive).await, [""; 0]);
    store.close().await.unwrap();
}
