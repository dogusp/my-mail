//! What the user made of the folder pane: the folders among the favourites, in the order they
//! were added or moved to, and which accounts and folders are collapsed; on the store's thread.
//!
//! Both are kept here and not in the settings file because they are about rows of this database:
//! they go with the folder or the account they name (`ON DELETE CASCADE`), and stay while an
//! account's removal can still be undone. A folder keeps its id when it is renamed, moved or read
//! again from the start, so it stays a favourite.

use std::collections::HashSet;
use std::path::Path;

use my_mail_model::{AccountId, FolderId};
use rusqlite::{Connection, OptionalExtension as _, TransactionBehavior};

use crate::{StoreError, folders};

/// A row of the folder pane that can be collapsed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PaneRow {
    /// An account.
    Account(AccountId),
    /// A folder.
    Folder(FolderId),
}

/// The accounts and folders that are collapsed. Everything else is expanded.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Collapsed {
    /// The accounts.
    pub accounts: HashSet<AccountId>,
    /// The folders.
    pub folders: HashSet<FolderId>,
}

/// The favourite folders, in their order.
pub(crate) fn favourites(
    connection: &Connection,
    path: &Path,
) -> Result<Vec<FolderId>, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let ids = connection
        .prepare_cached("SELECT folder_id FROM favourite_folders ORDER BY position")
        .map_err(sqlite)?
        .query_map([], |row| row.get::<_, i64>(0))
        .map_err(sqlite)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sqlite)?;
    Ok(ids.into_iter().filter_map(FolderId::from_raw).collect())
}

/// Puts `folder` at the end of the favourites, or takes it out. One that is there keeps its
/// place.
pub(crate) fn set_favourite(
    connection: &mut Connection,
    path: &Path,
    folder: FolderId,
    favourite: bool,
) -> Result<(), StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(sqlite)?;
    folders::require(&transaction, path, folder)?;
    let sql = if favourite {
        "INSERT INTO favourite_folders (folder_id, position) \
         SELECT ?1, coalesce(max(position), 0) + 1 FROM favourite_folders WHERE true \
         ON CONFLICT (folder_id) DO NOTHING"
    } else {
        "DELETE FROM favourite_folders WHERE folder_id = ?1"
    };
    transaction.execute(sql, [folder.raw()]).map_err(sqlite)?;
    transaction.commit().map_err(sqlite)
}

/// Two favourites change places. Nothing happens when one is not among them (any more).
pub(crate) fn swap_favourites(
    connection: &mut Connection,
    path: &Path,
    one: FolderId,
    other: FolderId,
) -> Result<(), StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(sqlite)?;
    let place = |folder: FolderId| {
        transaction
            .query_row(
                "SELECT position FROM favourite_folders WHERE folder_id = ?1",
                [folder.raw()],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .map_err(sqlite)
    };
    if let (Some(first), Some(second)) = (place(one)?, place(other)?) {
        let put = |folder: FolderId, position: i64| {
            transaction
                .execute(
                    "UPDATE favourite_folders SET position = ?2 WHERE folder_id = ?1",
                    [folder.raw(), position],
                )
                .map_err(sqlite)
        };
        // No two have the same place, not even for a moment; places start at 1.
        put(one, 0)?;
        put(other, first)?;
        put(one, second)?;
    }
    transaction.commit().map_err(sqlite)
}

/// What is collapsed.
pub(crate) fn collapsed(connection: &Connection, path: &Path) -> Result<Collapsed, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let accounts = connection
        .prepare_cached("SELECT account_id FROM collapsed_accounts")
        .map_err(sqlite)?
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(sqlite)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sqlite)?;
    let folders = connection
        .prepare_cached("SELECT folder_id FROM collapsed_folders")
        .map_err(sqlite)?
        .query_map([], |row| row.get::<_, i64>(0))
        .map_err(sqlite)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sqlite)?;
    let accounts = accounts
        .iter()
        .map(|id| {
            id.parse().map_err(|_| StoreError::InvalidRow {
                path: path.to_path_buf(),
                table: "collapsed_accounts",
                column: "account_id",
            })
        })
        .collect::<Result<_, _>>()?;
    Ok(Collapsed {
        accounts,
        folders: folders.into_iter().filter_map(FolderId::from_raw).collect(),
    })
}

/// Collapses or expands `row`.
pub(crate) fn set_collapsed(
    connection: &mut Connection,
    path: &Path,
    row: PaneRow,
    collapsed: bool,
) -> Result<(), StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(sqlite)?;
    match row {
        PaneRow::Account(account) => {
            folders::require_account(&transaction, path, account)?;
            let sql = if collapsed {
                "INSERT INTO collapsed_accounts (account_id) VALUES (?1) \
                 ON CONFLICT (account_id) DO NOTHING"
            } else {
                "DELETE FROM collapsed_accounts WHERE account_id = ?1"
            };
            transaction.execute(sql, [account.to_string()])
        }
        PaneRow::Folder(folder) => {
            folders::require(&transaction, path, folder)?;
            let sql = if collapsed {
                "INSERT INTO collapsed_folders (folder_id) VALUES (?1) \
                 ON CONFLICT (folder_id) DO NOTHING"
            } else {
                "DELETE FROM collapsed_folders WHERE folder_id = ?1"
            };
            transaction.execute(sql, [folder.raw()])
        }
    }
    .map_err(sqlite)?;
    transaction.commit().map_err(sqlite)
}

#[cfg(test)]
mod tests {
    use my_mail_model::{DeltaCursor, FolderName, FolderRole, Timestamp};

    use super::*;
    use crate::accounts;
    use crate::folders::{FolderChange, FolderPage};
    use crate::testing::{add_account, add_folders, database, path, remote_folder};

    fn folders_of(connection: &mut Connection, account: AccountId) -> Vec<FolderId> {
        let folder = |name| remote_folder(name, FolderRole::Regular);
        add_folders(
            connection,
            account,
            vec![folder("a"), folder("b"), folder("c")],
        )
    }

    fn set(connection: &mut Connection, folder: FolderId, favourite: bool) {
        set_favourite(connection, path(), folder, favourite).unwrap();
    }

    fn collapse(connection: &mut Connection, row: PaneRow, on: bool) {
        set_collapsed(connection, path(), row, on).unwrap();
    }

    #[test]
    fn favourites_keep_the_order_they_were_added_in() {
        let mut connection = database();
        let account = add_account(&mut connection, 1).id;
        let ids = folders_of(&mut connection, account);
        assert_eq!(favourites(&connection, path()).unwrap(), []);
        set(&mut connection, ids[2], true);
        set(&mut connection, ids[0], true);
        set(&mut connection, ids[1], true);
        // Once more changes nothing.
        set(&mut connection, ids[2], true);
        assert_eq!(
            favourites(&connection, path()).unwrap(),
            [ids[2], ids[0], ids[1]]
        );
        set(&mut connection, ids[2], false);
        set(&mut connection, ids[2], false);
        set(&mut connection, ids[2], true);
        assert_eq!(
            favourites(&connection, path()).unwrap(),
            [ids[0], ids[1], ids[2]]
        );
    }

    #[test]
    fn two_favourites_change_places() {
        let mut connection = database();
        let account = add_account(&mut connection, 1).id;
        let ids = folders_of(&mut connection, account);
        for id in &ids {
            set(&mut connection, *id, true);
        }
        let mut swap = |one, other| {
            swap_favourites(&mut connection, path(), one, other).unwrap();
            favourites(&connection, path()).unwrap()
        };
        assert_eq!(swap(ids[2], ids[0]), [ids[2], ids[1], ids[0]]);
        assert_eq!(swap(ids[2], ids[1]), [ids[1], ids[2], ids[0]]);
        assert_eq!(swap(ids[1], ids[1]), [ids[1], ids[2], ids[0]]);
        set(&mut connection, ids[2], false);
        swap_favourites(&mut connection, path(), ids[2], ids[0]).unwrap();
        assert_eq!(favourites(&connection, path()).unwrap(), [ids[1], ids[0]]);
    }

    #[test]
    fn what_is_collapsed_is_kept_until_it_is_expanded() {
        let mut connection = database();
        let account = add_account(&mut connection, 1).id;
        let ids = folders_of(&mut connection, account);
        assert_eq!(
            collapsed(&connection, path()).unwrap(),
            Collapsed::default()
        );
        for _ in 0..2 {
            collapse(&mut connection, PaneRow::Account(account), true);
            collapse(&mut connection, PaneRow::Folder(ids[1]), true);
        }
        let expected = Collapsed {
            accounts: HashSet::from([account]),
            folders: HashSet::from([ids[1]]),
        };
        assert_eq!(collapsed(&connection, path()).unwrap(), expected);
        for _ in 0..2 {
            collapse(&mut connection, PaneRow::Account(account), false);
            collapse(&mut connection, PaneRow::Folder(ids[1]), false);
        }
        assert_eq!(
            collapsed(&connection, path()).unwrap(),
            Collapsed::default()
        );
    }

    #[test]
    fn a_renamed_folder_stays_and_a_removed_one_goes() {
        let mut connection = database();
        let account = add_account(&mut connection, 1).id;
        let ids = folders_of(&mut connection, account);
        for id in &ids {
            set(&mut connection, *id, true);
            collapse(&mut connection, PaneRow::Folder(*id), true);
        }
        let mut renamed = remote_folder("a", FolderRole::Regular);
        renamed.name = FolderName::new("Another name");
        let page = FolderPage {
            changes: vec![
                FolderChange::Upsert(renamed),
                FolderChange::Remove("b".parse().unwrap()),
            ],
            cursor: DeltaCursor::Done("later".parse().unwrap()),
        };
        folders::apply(
            &mut connection,
            path(),
            account,
            page,
            Timestamp::from_unix_millis(0),
        )
        .unwrap();
        assert_eq!(favourites(&connection, path()).unwrap(), [ids[0], ids[2]]);
        assert_eq!(
            collapsed(&connection, path()).unwrap().folders,
            HashSet::from([ids[0], ids[2]])
        );
    }

    #[test]
    fn a_removed_account_takes_its_rows_along() {
        let mut connection = database();
        let gone = add_account(&mut connection, 1).id;
        let kept = add_account(&mut connection, 2).id;
        let mut expected = Vec::new();
        for account in [gone, kept] {
            let ids = folders_of(&mut connection, account);
            set(&mut connection, ids[0], true);
            collapse(&mut connection, PaneRow::Account(account), true);
            expected = vec![ids[0]];
        }
        accounts::remove(&mut connection, path(), gone).unwrap();
        assert_eq!(favourites(&connection, path()).unwrap(), expected);
        assert_eq!(
            collapsed(&connection, path()).unwrap().accounts,
            HashSet::from([kept])
        );
    }

    #[test]
    fn what_is_not_there_is_an_error() {
        let mut connection = database();
        let folder = FolderId::from_raw(9).unwrap();
        let account = AccountId::random();
        for on in [true, false] {
            for error in [
                set_favourite(&mut connection, path(), folder, on).unwrap_err(),
                set_collapsed(&mut connection, path(), PaneRow::Folder(folder), on).unwrap_err(),
            ] {
                assert!(
                    matches!(error, StoreError::FolderNotFound { id } if id == folder),
                    "{error:?}"
                );
            }
            let row = PaneRow::Account(account);
            let error = set_collapsed(&mut connection, path(), row, on).unwrap_err();
            assert!(
                matches!(error, StoreError::NotFound { id } if id == account),
                "{error:?}"
            );
        }
    }
}
