//! Random sequences of operations on the accounts, checked step by step against a model: a plain
//! list that does what the store promises.

// Helpers outside #[test] functions may unwrap too: a failure there is a failing test.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use common::new_account;
use my_mail_model::{Account, AccountId, DisplayName};
use my_mail_store::{Store, StoreError};
use proptest::prelude::*;

#[derive(Debug, Clone)]
enum Operation {
    /// Add the account with this identity number (a small range, so repeats happen).
    Add(u16),
    /// Remove the account at this index of the list (modulo its length).
    Remove(usize),
    /// Remove an id that was never added.
    RemoveUnknown,
    /// Rename the account at this index.
    Rename(usize, String),
    /// Reorder by sorting on these keys (one per account, cycled).
    Reorder(Vec<u8>),
    /// Reorder with one account left out (when there is one).
    ReorderMissingOne,
    /// Mark the removal of the account at this index pending, or take the mark away.
    SetRemovalPending(usize, bool),
}

fn operation() -> impl Strategy<Value = Operation> {
    prop_oneof![
        4 => (0..12_u16).prop_map(Operation::Add),
        2 => any::<usize>().prop_map(Operation::Remove),
        1 => Just(Operation::RemoveUnknown),
        2 => (any::<usize>(), ".{0,20}").prop_map(|(index, name)| Operation::Rename(index, name)),
        2 => proptest::collection::vec(any::<u8>(), 1..12).prop_map(Operation::Reorder),
        1 => Just(Operation::ReorderMissingOne),
        2 => (any::<usize>(), any::<bool>()).prop_map(|(index, pending)| Operation::SetRemovalPending(index, pending)),
    ]
}

/// What the list should be: the accounts in order, as the store returned them.
struct Model {
    accounts: Vec<Account>,
}

impl Model {
    fn renumber(&mut self) {
        for (position, account) in (0_u32..).zip(&mut self.accounts) {
            account.position = position;
        }
    }
}

/// Marks or unmarks the removal of the account at `index` (any index when there is none: then an
/// unknown account, which is not found).
async fn set_removal_pending(
    store: &Store,
    model: &mut Model,
    index: usize,
    pending: bool,
) -> Result<(), TestCaseError> {
    if model.accounts.is_empty() {
        let unknown = AccountId::random();
        let error = store.set_removal_pending(unknown, true).await.unwrap_err();
        let not_found = matches!(error, StoreError::NotFound { id } if id == unknown);
        prop_assert!(not_found, "pending removal of an unknown id: {:?}", error);
        return Ok(());
    }
    let index = index % model.accounts.len();
    let changed = store
        .set_removal_pending(model.accounts[index].id, pending)
        .await
        .unwrap();
    model.accounts[index].removal_pending = pending;
    prop_assert_eq!(&changed, &model.accounts[index]);
    Ok(())
}

async fn run(operations: Vec<Operation>) -> Result<(), TestCaseError> {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path().join("my-mail")).await.unwrap();
    let mut model = Model {
        accounts: Vec::new(),
    };

    for operation in operations {
        match operation {
            Operation::Add(number) => {
                let new = new_account(number);
                let existing = model
                    .accounts
                    .iter()
                    .find(|account| account.identity == new.identity)
                    .map(|account| account.id);
                match (store.add_account(new).await, existing) {
                    (Ok(account), None) => {
                        prop_assert_eq!(account.position as usize, model.accounts.len());
                        model.accounts.push(account);
                    }
                    (Err(StoreError::AlreadyAdded { existing: found }), Some(expected)) => {
                        prop_assert_eq!(found, expected);
                    }
                    (result, expected) => {
                        prop_assert!(false, "add: {result:?}, expected existing {expected:?}");
                    }
                }
            }
            Operation::Remove(index) if !model.accounts.is_empty() => {
                let index = index % model.accounts.len();
                let expected = model.accounts.remove(index);
                let removed = store.remove_account(expected.id).await.unwrap();
                prop_assert_eq!(removed, expected);
                model.renumber();
            }
            Operation::Remove(_) | Operation::RemoveUnknown => {
                let unknown = AccountId::random();
                let error = store.remove_account(unknown).await.unwrap_err();
                let not_found = matches!(error, StoreError::NotFound { id } if id == unknown);
                prop_assert!(not_found, "remove of an unknown id: {:?}", error);
            }
            Operation::Rename(index, name) if !model.accounts.is_empty() => {
                let index = index % model.accounts.len();
                let name = DisplayName::new(&name);
                let renamed = store
                    .rename_account(model.accounts[index].id, name.clone())
                    .await
                    .unwrap();
                model.accounts[index].display_name = name;
                prop_assert_eq!(&renamed, &model.accounts[index]);
            }
            Operation::Rename(..) => {}
            Operation::Reorder(keys) => {
                let mut keyed: Vec<(u8, usize, Account)> = model
                    .accounts
                    .drain(..)
                    .enumerate()
                    .map(|(index, account)| (keys[index % keys.len()], index, account))
                    .collect();
                keyed.sort_by_key(|(key, index, _)| (*key, *index));
                model.accounts = keyed.into_iter().map(|(_, _, account)| account).collect();
                model.renumber();
                let order = model.accounts.iter().map(|account| account.id).collect();
                let reordered = store.reorder_accounts(order).await.unwrap();
                prop_assert_eq!(&reordered, &model.accounts);
            }
            Operation::SetRemovalPending(index, pending) => {
                set_removal_pending(&store, &mut model, index, pending).await?;
            }
            Operation::ReorderMissingOne => {
                let mut order: Vec<AccountId> =
                    model.accounts.iter().map(|account| account.id).collect();
                if order.pop().is_some() {
                    let error = store.reorder_accounts(order).await.unwrap_err();
                    let mismatch = matches!(error, StoreError::OrderMismatch);
                    prop_assert!(mismatch, "reorder without one: {:?}", error);
                }
            }
        }
        // After every step the store and the model agree, and positions are 0..n.
        let listed = store.accounts().await.unwrap();
        prop_assert_eq!(&listed, &model.accounts);
        for (expected, account) in (0_u32..).zip(&listed) {
            prop_assert_eq!(account.position, expected);
        }
    }

    // And the same holds after the database is closed and opened again.
    store.close().await.unwrap();
    let store = Store::open(root.path().join("my-mail")).await.unwrap();
    prop_assert_eq!(store.accounts().await.unwrap(), model.accounts);
    store.close().await.unwrap();
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, ..ProptestConfig::default() })]

    #[test]
    fn the_account_list_matches_the_model(operations in proptest::collection::vec(operation(), 0..40)) {
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        runtime.block_on(run(operations))?;
    }
}
