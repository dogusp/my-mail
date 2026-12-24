//! The accounts through the store's public API: every operation, every error, closing, and many
//! callers at once.

// Helpers outside #[test] functions may unwrap too: a failure there is a failing test.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::collections::HashSet;

use common::new_account;
use my_mail_model::{
    AccountId, AppRegistration, DisplayName, IdentityKey, NewAccount, TenantId, Timestamp,
};
use my_mail_store::{Store, StoreError};

async fn open() -> (tempfile::TempDir, Store) {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path().join("my-mail")).await.unwrap();
    (root, store)
}

fn ids(accounts: &[my_mail_model::Account]) -> Vec<AccountId> {
    accounts.iter().map(|account| account.id).collect()
}

fn positions(accounts: &[my_mail_model::Account]) -> Vec<u32> {
    accounts.iter().map(|account| account.position).collect()
}

#[tokio::test]
async fn a_new_store_has_no_accounts() {
    let (_root, store) = open().await;
    assert_eq!(store.accounts().await.unwrap(), []);
    assert_eq!(store.account(AccountId::random()).await.unwrap(), None);
}

#[tokio::test]
async fn added_accounts_come_back_in_order_with_their_fields() {
    let (_root, store) = open().await;
    let before = Timestamp::now();
    let personal = NewAccount::microsoft(
        IdentityKey {
            tenant_id: TenantId::PERSONAL_ACCOUNTS,
            object_id: "00000000-0000-0000-0123-456789abcdef".parse().unwrap(),
        },
        "someone@outlook.example".parse().unwrap(),
        DisplayName::new("Someone"),
        AppRegistration::MyMail,
    );
    let mut organisation = new_account(2);
    organisation.registration = AppRegistration::Organisation {
        client_id: "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee".parse().unwrap(),
        tenant_id: common::TENANT.parse().unwrap(),
    };

    let first = store.add_account(personal.clone()).await.unwrap();
    let second = store.add_account(organisation.clone()).await.unwrap();
    let after = Timestamp::now();

    for (account, new, position) in [(&first, &personal, 0), (&second, &organisation, 1)] {
        assert_eq!(account.kind(), new.kind());
        assert!(!account.removal_pending);
        assert_eq!(account.identity, new.identity);
        assert_eq!(account.address, new.address);
        assert_eq!(account.display_name, new.display_name);
        assert_eq!(account.registration, new.registration);
        assert_eq!(account.position, position);
        assert!(before <= account.added_at && account.added_at <= after);
    }
    assert_ne!(first.id, second.id);
    assert_eq!(
        store.accounts().await.unwrap(),
        [first.clone(), second.clone()]
    );
    assert_eq!(store.account(first.id).await.unwrap(), Some(first));
    assert_eq!(store.account(second.id).await.unwrap(), Some(second));
}

#[tokio::test]
async fn adding_the_same_identity_again_names_the_existing_account() {
    let (_root, store) = open().await;
    let existing = store.add_account(new_account(1)).await.unwrap();
    // Same directory and user; everything else different.
    let mut again = new_account(1);
    again.address = "renamed@example.com".parse().unwrap();
    again.display_name = DisplayName::new("Another name");
    again.registration = AppRegistration::Organisation {
        client_id: "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee".parse().unwrap(),
        tenant_id: common::TENANT.parse().unwrap(),
    };
    let error = store.add_account(again).await.unwrap_err();
    assert!(
        matches!(error, StoreError::AlreadyAdded { existing: id } if id == existing.id),
        "{error:?}"
    );
    assert_eq!(store.accounts().await.unwrap(), [existing]);
}

#[tokio::test]
async fn the_same_user_in_another_directory_is_another_account() {
    let (_root, store) = open().await;
    let first = store.add_account(new_account(1)).await.unwrap();
    let mut guest = new_account(1);
    guest.identity = IdentityKey {
        tenant_id: "99999999-8888-4777-8666-555555555555".parse().unwrap(),
        ..*guest.identity.microsoft().unwrap()
    }
    .into();
    let second = store.add_account(guest).await.unwrap();
    assert_eq!(ids(&store.accounts().await.unwrap()), [first.id, second.id]);
}

#[tokio::test]
async fn renaming_changes_only_the_display_name() {
    let (_root, store) = open().await;
    let account = store.add_account(new_account(1)).await.unwrap();
    let renamed = store
        .rename_account(account.id, DisplayName::new("  Work\nmail "))
        .await
        .unwrap();
    assert_eq!(renamed.display_name.as_str(), "Work mail");
    assert_eq!(
        renamed,
        my_mail_model::Account {
            display_name: DisplayName::new("Work mail"),
            ..account.clone()
        }
    );
    assert_eq!(store.account(account.id).await.unwrap(), Some(renamed));

    let cleared = store
        .rename_account(account.id, DisplayName::default())
        .await
        .unwrap();
    assert_eq!(cleared.label(), "user1@example.com");
}

#[tokio::test]
async fn unknown_accounts_are_not_found() {
    let (_root, store) = open().await;
    store.add_account(new_account(1)).await.unwrap();
    let unknown = AccountId::random();
    let error = store
        .rename_account(unknown, DisplayName::new("x"))
        .await
        .unwrap_err();
    assert!(
        matches!(error, StoreError::NotFound { id } if id == unknown),
        "{error:?}"
    );
    let error = store.remove_account(unknown).await.unwrap_err();
    assert!(
        matches!(error, StoreError::NotFound { id } if id == unknown),
        "{error:?}"
    );
    assert_eq!(store.account(unknown).await.unwrap(), None);
    assert_eq!(store.accounts().await.unwrap().len(), 1);
}

#[tokio::test]
async fn reordering_follows_the_given_order() {
    let (_root, store) = open().await;
    let mut accounts = Vec::new();
    for number in 0..4 {
        accounts.push(store.add_account(new_account(number)).await.unwrap());
    }
    let order = vec![
        accounts[2].id,
        accounts[0].id,
        accounts[3].id,
        accounts[1].id,
    ];
    let reordered = store.reorder_accounts(order.clone()).await.unwrap();
    assert_eq!(ids(&reordered), order);
    assert_eq!(positions(&reordered), [0, 1, 2, 3]);
    assert_eq!(store.accounts().await.unwrap(), reordered);
    // The same order again changes nothing.
    assert_eq!(store.reorder_accounts(order).await.unwrap(), reordered);
}

#[tokio::test]
async fn an_order_that_does_not_match_the_accounts_changes_nothing() {
    let (_root, store) = open().await;
    let a = store.add_account(new_account(1)).await.unwrap();
    let b = store.add_account(new_account(2)).await.unwrap();
    let c = store.add_account(new_account(3)).await.unwrap();
    let wrong_orders = [
        vec![],
        vec![a.id, b.id],
        vec![a.id, b.id, c.id, AccountId::random()],
        vec![a.id, b.id, AccountId::random()],
        vec![a.id, a.id, b.id],
        vec![a.id, b.id, c.id, c.id],
    ];
    for order in wrong_orders {
        let error = store.reorder_accounts(order.clone()).await.unwrap_err();
        assert!(
            matches!(error, StoreError::OrderMismatch),
            "{order:?}: {error:?}"
        );
    }
    assert_eq!(store.accounts().await.unwrap(), [a, b, c]);
}

#[tokio::test]
async fn reordering_no_accounts_is_fine() {
    let (_root, store) = open().await;
    assert_eq!(store.reorder_accounts(Vec::new()).await.unwrap(), []);
}

#[tokio::test]
async fn removing_returns_the_account_and_closes_the_gap() {
    let (_root, store) = open().await;
    let mut accounts = Vec::new();
    for number in 0..4 {
        accounts.push(store.add_account(new_account(number)).await.unwrap());
    }
    let removed = store.remove_account(accounts[1].id).await.unwrap();
    assert_eq!(removed, accounts[1]);
    let left = store.accounts().await.unwrap();
    assert_eq!(ids(&left), [accounts[0].id, accounts[2].id, accounts[3].id]);
    assert_eq!(positions(&left), [0, 1, 2]);
    assert_eq!(store.account(removed.id).await.unwrap(), None);

    // The removed identity can be added again, as a new account at the end.
    let again = store.add_account(new_account(1)).await.unwrap();
    assert_ne!(again.id, removed.id);
    assert_eq!(again.position, 3);

    // Removing the first and the last keeps the positions whole as well.
    store.remove_account(accounts[0].id).await.unwrap();
    store.remove_account(again.id).await.unwrap();
    let left = store.accounts().await.unwrap();
    assert_eq!(ids(&left), [accounts[2].id, accounts[3].id]);
    assert_eq!(positions(&left), [0, 1]);
}

#[tokio::test]
async fn a_closed_store_refuses_requests_from_every_handle() {
    let (_root, store) = open().await;
    let other = store.clone();
    store.close().await.unwrap();
    let error = other.accounts().await.unwrap_err();
    assert!(matches!(error, StoreError::Closed), "{error:?}");
    let error = other.add_account(new_account(1)).await.unwrap_err();
    assert!(matches!(error, StoreError::Closed), "{error:?}");
    // Closing again is harmless.
    other.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn requests_queued_before_closing_are_answered_and_later_ones_refused() {
    let (_root, store) = open().await;
    let mut tasks = Vec::new();
    for number in 0..200 {
        let store = store.clone();
        tasks.push(tokio::spawn(async move {
            store.add_account(new_account(number)).await
        }));
    }
    let closers: Vec<_> = (0..3)
        .map(|_| {
            let store = store.clone();
            tokio::spawn(async move { store.close().await })
        })
        .collect();
    let mut added = 0;
    for task in tasks {
        match task.await.unwrap() {
            Ok(_) => added += 1,
            Err(StoreError::Closed) => {}
            Err(other) => panic!("{other:?}"),
        }
    }
    for closer in closers {
        closer.await.unwrap().unwrap();
    }
    // Whatever was answered with success is in the database.
    let reopened = Store::open(store.path().parent().unwrap()).await;
    drop(store);
    let reopened = reopened.unwrap();
    assert_eq!(reopened.accounts().await.unwrap().len(), added);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn many_callers_at_once_keep_the_list_consistent() {
    let (_root, store) = open().await;
    let tasks: Vec<_> = (0..256)
        .map(|number| {
            let store = store.clone();
            tokio::spawn(async move {
                let account = store.add_account(new_account(number)).await.unwrap();
                // Interleave reads and renames with the adds of the other tasks.
                let listed = store.accounts().await.unwrap();
                assert!(listed.iter().any(|item| item.id == account.id));
                store
                    .rename_account(account.id, DisplayName::new(&format!("Renamed {number}")))
                    .await
                    .unwrap();
                account.id
            })
        })
        .collect();
    let mut added = HashSet::new();
    for task in tasks {
        added.insert(task.await.unwrap());
    }
    let accounts = store.accounts().await.unwrap();
    assert_eq!(accounts.len(), 256);
    assert_eq!(accounts.iter().map(|a| a.id).collect::<HashSet<_>>(), added);
    assert_eq!(positions(&accounts), (0..256).collect::<Vec<_>>());
    assert!(
        accounts
            .iter()
            .all(|a| a.display_name.as_str().starts_with("Renamed "))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn racing_to_add_one_identity_adds_it_once() {
    let (_root, store) = open().await;
    let tasks: Vec<_> = (0..64)
        .map(|_| {
            let store = store.clone();
            tokio::spawn(async move { store.add_account(new_account(7)).await })
        })
        .collect();
    let mut winners = Vec::new();
    let mut existing = Vec::new();
    for task in tasks {
        match task.await.unwrap() {
            Ok(account) => winners.push(account.id),
            Err(StoreError::AlreadyAdded { existing: id }) => existing.push(id),
            Err(other) => panic!("{other:?}"),
        }
    }
    assert_eq!(winners.len(), 1);
    assert_eq!(existing.len(), 63);
    assert!(existing.iter().all(|id| *id == winners[0]));
    assert_eq!(ids(&store.accounts().await.unwrap()), winners);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn two_stores_on_one_database_share_it_safely() {
    // Two handles opened separately are two connections, as two processes would have.
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("my-mail");
    let (first, second) = tokio::join!(Store::open(&directory), Store::open(&directory));
    let stores = [first.unwrap(), second.unwrap()];
    // In turn: each such write is flushed to the disk while it holds the lock, and a disk with much to do can take longer for one than the
    // other store waits. Both at once, without the disk: `two_connections_add_at_the_same_time` in `accounts.rs`.
    for number in 0..20_u16 {
        let store = &stores[usize::from(number % 2)];
        store.add_account(new_account(number)).await.unwrap();
    }
    let seen_by_first = stores[0].accounts().await.unwrap();
    let seen_by_second = stores[1].accounts().await.unwrap();
    assert_eq!(seen_by_first, seen_by_second);
    assert_eq!(positions(&seen_by_first), (0..20).collect::<Vec<_>>());

    // An identity added through one is already there for the other.
    let error = stores[1].add_account(new_account(0)).await.unwrap_err();
    assert!(
        matches!(error, StoreError::AlreadyAdded { .. }),
        "{error:?}"
    );
}

#[test]
fn the_store_needs_no_runtime_drivers() {
    // The store's thread is its own and its futures only await channels, so a runtime without
    // I/O or timer drivers (or any other executor) can drive them.
    let root = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let store = runtime
        .block_on(Store::open(root.path().join("my-mail")))
        .unwrap();
    let account = runtime.block_on(store.add_account(new_account(1))).unwrap();
    assert_eq!(runtime.block_on(store.accounts()).unwrap(), [account]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_database_another_process_keeps_locked_is_busy() {
    let (_root, store) = open().await;
    // Another process takes the write lock and does not let go.
    let other = rusqlite::Connection::open(store.path()).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let started = std::time::Instant::now();
    let error = store.add_account(new_account(1)).await.unwrap_err();
    assert!(
        matches!(&error, StoreError::Busy { path, .. } if path == store.path()),
        "{error:?}"
    );
    // The store waited its busy timeout (five seconds) before giving up.
    assert!(
        started.elapsed() >= std::time::Duration::from_secs(4),
        "{:?}",
        started.elapsed()
    );
    // Reading still works while the other process writes (WAL), and once it lets go, so does
    // writing.
    assert_eq!(store.accounts().await.unwrap(), []);
    other.execute_batch("ROLLBACK").unwrap();
    store.add_account(new_account(1)).await.unwrap();
}

#[tokio::test]
async fn a_pending_add_is_hidden_until_confirmed_and_holds_its_identity() {
    let (_root, store) = open().await;
    let visible = store.add_account(new_account(1)).await.unwrap();
    let pending = store.add_pending_account(new_account(2)).await.unwrap();
    assert!(pending.removal_pending);
    assert_eq!(pending.position, 1);
    assert_eq!(
        store.accounts().await.unwrap(),
        [visible.clone(), pending.clone()]
    );
    // Its identity is taken: adding it again, pending or not, names it.
    for again in [
        store.add_account(new_account(2)).await,
        store.add_pending_account(new_account(2)).await,
    ] {
        assert!(
            matches!(again, Err(StoreError::AlreadyAdded { existing }) if existing == pending.id),
            "{again:?}"
        );
    }
    let confirmed = store.set_removal_pending(pending.id, false).await.unwrap();
    assert!(!confirmed.removal_pending);
    assert_eq!(confirmed.id, pending.id);
    assert_eq!(store.accounts().await.unwrap(), [visible, confirmed]);
}
