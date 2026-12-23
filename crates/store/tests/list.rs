//! The message list and the folder pane's counts through the store's API: which counts are the
//! server's and which are counted here, the favourites across accounts, Focused and Other, and
//! what the window API refuses.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use common::{link, new_account, remote_folder, remote_message};
use my_mail_model::{
    AccountId, Classification, DeltaCursor, FlagStatus, FolderId, FolderRole, Grouping, ListFilter,
    ListScope, ListView, RemoteMessage, SortBy,
};
use my_mail_store::{
    FolderChange, FolderCounts, FolderPage, MAX_WINDOW, MessageChange, MessagePage, Store,
    StoreError, WindowStart,
};

fn done(text: &str) -> DeltaCursor {
    DeltaCursor::Done(link(text))
}

/// Adds an account with an Inbox (the server says 40 unread of 90), Drafts and Deleted Items, and
/// returns the account and the three folders.
async fn mailbox(store: &Store, number: u16) -> (AccountId, [FolderId; 3]) {
    let account = store.add_account(new_account(number)).await.unwrap();
    let mut inbox = remote_folder("inbox", FolderRole::Inbox);
    inbox.unread = 40;
    inbox.total = 90;
    let mut drafts = remote_folder("drafts", FolderRole::Drafts);
    drafts.total = 7;
    let added = store
        .apply_folder_page(
            account.id,
            FolderPage {
                changes: vec![
                    FolderChange::Upsert(inbox),
                    FolderChange::Upsert(drafts),
                    FolderChange::Upsert(remote_folder("deleted", FolderRole::DeletedItems)),
                ],
                cursor: done("f"),
            },
        )
        .await
        .unwrap()
        .added;
    (account.id, [added[0], added[1], added[2]])
}

async fn put(store: &Store, folder: FolderId, messages: Vec<RemoteMessage>, cursor: DeltaCursor) {
    store
        .apply_message_page(
            folder,
            MessagePage {
                changes: messages.into_iter().map(MessageChange::Upsert).collect(),
                cursor,
            },
        )
        .await
        .unwrap();
}

fn unread(server_id: &str, received_at: i64) -> RemoteMessage {
    let mut message = remote_message(server_id, received_at);
    message.read = false;
    message
}

#[tokio::test]
async fn folders_count_from_the_server_until_their_messages_are_synced() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).await.unwrap();
    let (account, [inbox, drafts, deleted]) = mailbox(&store, 1).await;
    let counts = store.account_counts(account).await.unwrap();
    assert_eq!(
        counts.folders,
        [
            FolderCounts {
                folder: inbox,
                unread: 40,
                total: 90,
                from_server: true
            },
            FolderCounts {
                folder: drafts,
                unread: 0,
                total: 7,
                from_server: true
            },
            FolderCounts {
                folder: deleted,
                unread: 0,
                total: 0,
                from_server: true
            },
        ]
    );
    assert_eq!(counts.collapsed_unread, 40);

    // Half a pass is not enough to count here.
    put(
        &store,
        inbox,
        vec![unread("a", 1)],
        DeltaCursor::Next(link("n")),
    )
    .await;
    assert!(store.account_counts(account).await.unwrap().folders[0].from_server);
    // But no count is less than what the list has: the server said none of Deleted Items.
    put(
        &store,
        deleted,
        vec![unread("x", 1), remote_message("y", 2)],
        DeltaCursor::Next(link("n")),
    )
    .await;
    assert_eq!(
        store.account_counts(account).await.unwrap().folders[2],
        FolderCounts {
            folder: deleted,
            unread: 1,
            total: 2,
            from_server: true
        }
    );
    put(
        &store,
        inbox,
        vec![unread("b", 2), remote_message("c", 3)],
        done("d"),
    )
    .await;
    let counts = store.account_counts(account).await.unwrap();
    assert_eq!(
        counts.folders[0],
        FolderCounts {
            folder: inbox,
            unread: 2,
            total: 3,
            from_server: false
        }
    );
    assert_eq!(counts.collapsed_unread, 2);
    // Starting over shows the server's counts again until the pass ends.
    store.restart_message_sync(inbox).await.unwrap();
    assert!(store.account_counts(account).await.unwrap().folders[0].from_server);
    assert_eq!(
        store
            .account_counts(AccountId::random())
            .await
            .unwrap()
            .folders,
        []
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn favourites_count_every_account_but_one_being_removed() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).await.unwrap();
    let flagged = |server_id: &str, received_at| {
        let mut message = unread(server_id, received_at);
        message.flag = FlagStatus::Flagged;
        message
    };
    let (_, [inbox_one, drafts_one, deleted_one]) = mailbox(&store, 1).await;
    let (_, [inbox_two, _, _]) = mailbox(&store, 2).await;
    let (removed, [inbox_three, _, _]) = mailbox(&store, 3).await;
    put(
        &store,
        inbox_one,
        vec![unread("a", 1), flagged("b", 2), remote_message("c", 3)],
        done("d"),
    )
    .await;
    put(&store, inbox_two, vec![unread("a", 1)], done("d")).await;
    put(&store, inbox_three, vec![flagged("x", 1)], done("d")).await;
    put(
        &store,
        drafts_one,
        vec![remote_message("draft", 1)],
        done("d"),
    )
    .await;
    // A flagged message in Deleted Items is no task any more.
    put(&store, deleted_one, vec![flagged("trash", 1)], done("d")).await;
    store.set_removal_pending(removed, true).await.unwrap();

    let counts = store.favourite_counts().await.unwrap();
    // Inboxes: 2 unread of the first, 1 of the second (counted here), not the third's.
    assert_eq!(counts.all_inboxes_unread, 3);
    // Drafts: 1 counted here for the first, the server's 7 for the second (not synced).
    assert_eq!(counts.drafts, 8);
    assert_eq!(counts.flagged, 1);
    let flagged_view = ListView::new(ListScope::Flagged);
    assert_eq!(store.list_count(flagged_view).await.unwrap(), 1);
    let all_inboxes = ListView {
        grouping: Grouping::Messages,
        ..ListView::new(ListScope::AllInboxes)
    };
    assert_eq!(store.list_count(all_inboxes).await.unwrap(), 4);
    let window = store
        .list_window(all_inboxes, WindowStart::Offset(0), 10)
        .await
        .unwrap();
    let ids: Vec<&str> = window
        .rows
        .iter()
        .map(|row| row.message.server_id.as_str())
        .collect();
    // Newest first across both inboxes; equal times by id, the later-written first.
    assert_eq!(ids, ["c", "b", "a", "a"]);
    assert_eq!(window.rows[2].message.folder, inbox_two);
    // Undo brings the third account back into the favourites.
    store.set_removal_pending(removed, false).await.unwrap();
    assert_eq!(store.favourite_counts().await.unwrap().flagged, 2);
    store.close().await.unwrap();
}

#[tokio::test]
async fn focused_and_other_are_counted_apart() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).await.unwrap();
    let (_, [inbox, _, _]) = mailbox(&store, 1).await;
    let other = |server_id: &str, received_at, read| {
        let mut message = remote_message(server_id, received_at);
        message.classification = Classification::Other;
        message.read = read;
        message
    };
    put(
        &store,
        inbox,
        vec![
            unread("focused", 1),
            other("o1", 2, false),
            other("o2", 3, false),
            other("o3", 4, false),
            other("o4", 5, true),
        ],
        done("d"),
    )
    .await;
    let inbox_view = ListView::new(ListScope::Folder(inbox));
    let other_unread = ListView {
        focus: Some(Classification::Other),
        filter: ListFilter::Unread,
        grouping: Grouping::Messages,
        ..inbox_view
    };
    // "Other · 3".
    assert_eq!(store.list_count(other_unread).await.unwrap(), 3);
    let focused = ListView {
        focus: Some(Classification::Focused),
        ..inbox_view
    };
    assert_eq!(store.list_count(focused).await.unwrap(), 1);
    assert_eq!(store.list_count(inbox_view).await.unwrap(), 5);
    store.close().await.unwrap();
}

#[tokio::test]
async fn to_me_finds_the_accounts_addresses_and_aliases() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).await.unwrap();
    let (account, [inbox, _, _]) = mailbox(&store, 1).await;
    let addressed = |server_id: &str, to: &str, cc: &str| {
        let mut message = remote_message(server_id, 1);
        message.to = vec![common::person("Someone")];
        message.to[0].address = my_mail_model::ClaimedAddress::new(to);
        message.cc = vec![common::person("Else")];
        message.cc[0].address = my_mail_model::ClaimedAddress::new(cc);
        message
    };
    put(
        &store,
        inbox,
        vec![
            addressed("to", "USER1@Example.com", "x@example.com"),
            addressed("cc", "x@example.com", "user1@example.com"),
            addressed("alias", "Alias@Example.com", "x@example.com"),
            addressed("list", "team@example.com", "x@example.com"),
        ],
        done("d"),
    )
    .await;
    let to_me = ListView {
        filter: ListFilter::ToMe,
        grouping: Grouping::Messages,
        ..ListView::new(ListScope::Folder(inbox))
    };
    assert_eq!(store.list_count(to_me).await.unwrap(), 2);
    store
        .set_account_addresses(account, vec!["alias@example.com".parse().unwrap()])
        .await
        .unwrap();
    assert_eq!(store.list_count(to_me).await.unwrap(), 3);
    store.close().await.unwrap();
}

#[tokio::test]
async fn reading_on_from_a_row_that_is_gone_starts_where_it_was() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).await.unwrap();
    let (_, [inbox, _, _]) = mailbox(&store, 1).await;
    put(
        &store,
        inbox,
        (0..10)
            .map(|n| remote_message(&format!("m{n}"), n))
            .collect(),
        done("d"),
    )
    .await;
    let view = ListView::new(ListScope::Folder(inbox));
    let first = store
        .list_window(view, WindowStart::Offset(0), 3)
        .await
        .unwrap();
    assert!(!first.more_before && first.more_after);
    let last = first.rows.last().unwrap().key.clone();
    assert_eq!(first.rows[2].message.server_id.as_str(), "m7");
    store
        .apply_message_page(
            inbox,
            MessagePage {
                changes: vec![MessageChange::Remove("m7".parse().unwrap())],
                cursor: done("d2"),
            },
        )
        .await
        .unwrap();
    let next = store
        .list_window(view, WindowStart::After(last.clone()), 3)
        .await
        .unwrap();
    let ids: Vec<&str> = next
        .rows
        .iter()
        .map(|row| row.message.server_id.as_str())
        .collect();
    assert_eq!(ids, ["m6", "m5", "m4"]);
    let before = store
        .list_window(view, WindowStart::Before(last), 3)
        .await
        .unwrap();
    let ids: Vec<&str> = before
        .rows
        .iter()
        .map(|row| row.message.server_id.as_str())
        .collect();
    assert_eq!(ids, ["m9", "m8"]);
    assert!(!before.more_before && before.more_after);
    store.close().await.unwrap();
}

#[tokio::test]
async fn windows_refuse_what_they_cannot_answer() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).await.unwrap();
    let (account, [inbox, _, _]) = mailbox(&store, 1).await;
    put(&store, inbox, vec![remote_message("m", 1)], done("d")).await;
    let view = ListView::new(ListScope::Folder(inbox));
    let error = store
        .list_window(view, WindowStart::Offset(0), MAX_WINDOW + 1)
        .await
        .unwrap_err();
    assert!(
        matches!(error, StoreError::WindowTooLarge { asked, max } if asked == MAX_WINDOW + 1 && max == MAX_WINDOW),
        "{error:?}"
    );
    let full = store
        .list_window(view, WindowStart::Offset(0), MAX_WINDOW)
        .await
        .unwrap();
    assert_eq!(full.rows.len(), 1);
    let key = full.rows[0].key.clone();
    let by_sender = ListView {
        sort: SortBy::From,
        ..view
    };
    let error = store
        .list_window(by_sender, WindowStart::After(key.clone()), 5)
        .await
        .unwrap_err();
    assert!(
        matches!(
            error,
            StoreError::RowKeyMismatch {
                key: SortBy::Date,
                list: SortBy::From
            }
        ),
        "{error:?}"
    );
    // The same key in the same sort, reversed, is fine: it places the row in either direction.
    let reversed = ListView {
        reversed: true,
        ..view
    };
    let window = store
        .list_window(reversed, WindowStart::After(key), 5)
        .await
        .unwrap();
    assert!(window.rows.is_empty() && window.more_before && !window.more_after);
    // A window of no rows still says what is around it.
    let empty = store
        .list_window(view, WindowStart::Offset(0), 0)
        .await
        .unwrap();
    assert!(empty.rows.is_empty() && !empty.more_before && empty.more_after);
    // Lists with no folder at all are empty, not errors.
    store.set_removal_pending(account, true).await.unwrap();
    let all = ListView::new(ListScope::AllInboxes);
    assert_eq!(store.list_count(all).await.unwrap(), 0);
    let window = store
        .list_window(all, WindowStart::Offset(0), 10)
        .await
        .unwrap();
    assert_eq!(window, my_mail_store::Window::default());
    // A folder that was removed is an error the list can show.
    store.set_removal_pending(account, false).await.unwrap();
    store
        .apply_folder_page(
            account,
            FolderPage {
                changes: vec![FolderChange::Remove("inbox".parse().unwrap())],
                cursor: done("f2"),
            },
        )
        .await
        .unwrap();
    let error = store
        .list_window(view, WindowStart::Offset(0), 10)
        .await
        .unwrap_err();
    assert!(
        matches!(error, StoreError::FolderNotFound { id } if id == inbox),
        "{error:?}"
    );
    store.close().await.unwrap();
}
