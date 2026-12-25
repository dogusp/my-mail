//! The `folders` table: an account's folders, written from the server's folder delta, on the
//! store's thread.
//!
//! A page of the delta is applied in one transaction with the cursor it ends at (see `sync.rs`).
//! A folder is found again by its server id within its account, so it keeps its [`FolderId`]
//! however often the server sends it; a removed folder takes its subfolders (the server does not
//! promise to report them) and its messages with it (`ON DELETE CASCADE`). A page's removals are
//! applied after its upserts, so a subfolder the page moves out of a removed folder stays. Each
//! role but `regular` belongs to one folder per account: a folder given a role another folder
//! holds takes it over, and the other becomes a regular folder.
//!
//! What the user confirmed about the roles stands over what a page says (`roles.rs`).
//!
//! What the user changed about a folder stays shown over what the server says until the server has it,
//! and a folder the server removes gives back first what only the user put into it (`actions/organise.rs`).

use std::path::Path;

use my_mail_model::{
    AccountId, CategoryName, DeltaCursor, Folder, FolderId, FolderName, FolderRole, RemoteFolder,
    ServerId, Timestamp, Whereabouts,
};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use tracing::debug;

use crate::StoreError;
use crate::actions::labels::Shown;
use crate::actions::{Touched, organise, pace};
use crate::db::Db;
use crate::sync::{self, Scope, SyncState};
use crate::{ids, own_client, roles};

const TABLE: &str = "folders";

const SELECT: &str = "SELECT id, account_id, server_id, parent_server_id, name, role, \
     unread_count, total_count, is_hidden FROM folders";

/// One change in a page of the folder delta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderChange {
    /// The folder is new or changed: it is written as given.
    Upsert(RemoteFolder),
    /// As [`Self::Upsert`], from a server whose folders have a path that changes when they are renamed: with that path.
    /// The folder's id is a token my-mail made for it.
    UpsertAt(RemoteFolder, String),
    /// The folder is gone (deleted, or no longer visible): it is removed with its subfolders
    /// and their messages.
    Remove(ServerId),
    /// The folder is gone from the list and its mail is not: the account is followed by its labels from now on, and the folder is the label of this
    /// name. As [`Self::Remove`], but what the user did there goes on.
    BecameLabel(ServerId, CategoryName),
}

/// A page of an account's folder delta, in the server's order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderPage {
    /// The changes, applied in this order.
    pub changes: Vec<FolderChange>,
    /// Where the sync goes on from after this page.
    pub cursor: DeltaCursor,
}

/// What applying a page of the folder delta changed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FoldersApplied {
    /// Folders that were not there before.
    pub added: Vec<FolderId>,
    /// Folders that were there and were written again.
    pub changed: Vec<FolderId>,
    /// Folders removed, by the page (with their subfolders) or by the end of a full pass, with
    /// their messages.
    pub removed: Vec<FolderId>,
    /// Whether the page ended a full pass (see [`SyncState::full_pass`]).
    pub completed_full_pass: bool,
    /// Whether a folder is said to be gone and others were in it, as far as is known here. They may have been taken out before, which only a
    /// round that begins now is sure to say: until its end all of them stay.
    pub again: bool,
    /// Messages that went back to where the server has them, because the folder the user moved
    /// them to is gone.
    pub touched: Touched,
}

/// A role's name in the `role` column.
pub(crate) fn role_to_column(role: FolderRole) -> &'static str {
    match role {
        FolderRole::Inbox => "inbox",
        FolderRole::Drafts => "drafts",
        FolderRole::SentItems => "sent_items",
        FolderRole::DeletedItems => "deleted_items",
        FolderRole::JunkEmail => "junk_email",
        FolderRole::Archive => "archive",
        FolderRole::Regular => "regular",
    }
}

/// Whether the rows of a folder with this `role` column show whom a message is to.
pub(crate) fn shows_recipients(role: &str) -> bool {
    matches!(
        role_from_column(role),
        Some(FolderRole::SentItems | FolderRole::Drafts)
    )
}

pub(crate) fn role_from_column(text: &str) -> Option<FolderRole> {
    Some(match text {
        "inbox" => FolderRole::Inbox,
        "drafts" => FolderRole::Drafts,
        "sent_items" => FolderRole::SentItems,
        "deleted_items" => FolderRole::DeletedItems,
        "junk_email" => FolderRole::JunkEmail,
        "archive" => FolderRole::Archive,
        "regular" => FolderRole::Regular,
        _ => return None,
    })
}

/// A `folders` row as SQLite returns it, before its values are checked.
struct RawRow {
    id: i64,
    account_id: String,
    server_id: String,
    parent_server_id: Option<String>,
    name: String,
    role: String,
    unread: i64,
    total: i64,
    hidden: i64,
}

impl RawRow {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            account_id: row.get(1)?,
            server_id: row.get(2)?,
            parent_server_id: row.get(3)?,
            name: row.get(4)?,
            role: row.get(5)?,
            unread: row.get(6)?,
            total: row.get(7)?,
            hidden: row.get(8)?,
        })
    }

    fn into_folder(self, path: &Path) -> Result<Folder, StoreError> {
        let invalid = |column| StoreError::InvalidRow {
            path: path.to_path_buf(),
            table: TABLE,
            column,
        };
        Ok(Folder {
            id: FolderId::from_raw(self.id).ok_or_else(|| invalid("id"))?,
            account: self.account_id.parse().map_err(|_| invalid("account_id"))?,
            server_id: self.server_id.parse().map_err(|_| invalid("server_id"))?,
            parent: self
                .parent_server_id
                .map(|parent| parent.parse())
                .transpose()
                .map_err(|_| invalid("parent_server_id"))?,
            name: FolderName::new(&self.name),
            role: role_from_column(&self.role).ok_or_else(|| invalid("role"))?,
            unread: u32::try_from(self.unread).map_err(|_| invalid("unread_count"))?,
            total: u32::try_from(self.total).map_err(|_| invalid("total_count"))?,
            hidden: match self.hidden {
                0 => false,
                1 => true,
                _ => return Err(invalid("is_hidden")),
            },
        })
    }
}

/// Every folder of `account`, in the order they were first written.
pub(crate) fn list(
    connection: &Connection,
    path: &Path,
    account: AccountId,
) -> Result<Vec<Folder>, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let mut statement = connection
        .prepare_cached(&format!("{SELECT} WHERE account_id = ?1 ORDER BY id"))
        .map_err(sqlite)?;
    let rows = statement
        .query_map([account.to_string()], RawRow::read)
        .map_err(sqlite)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sqlite)?;
    rows.into_iter().map(|row| row.into_folder(path)).collect()
}

/// The folder with `id`, if there is one.
pub(crate) fn get(
    connection: &Connection,
    path: &Path,
    id: FolderId,
) -> Result<Option<Folder>, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    connection
        .prepare_cached(&format!("{SELECT} WHERE id = ?1"))
        .map_err(sqlite)?
        .query_row([id.raw()], RawRow::read)
        .optional()
        .map_err(sqlite)?
        .map(|row| row.into_folder(path))
        .transpose()
}

/// The folder with `id`, or [`StoreError::FolderNotFound`].
pub(crate) fn require(
    connection: &Connection,
    path: &Path,
    id: FolderId,
) -> Result<Folder, StoreError> {
    get(connection, path, id)?.ok_or(StoreError::FolderNotFound { id })
}

/// The folder of `account` whose list shows a message that is in `place`.
pub(crate) fn at(
    db: Db<'_>,
    account: &str,
    place: &Whereabouts,
) -> Result<Option<Folder>, StoreError> {
    let id: Option<i64> = match place {
        Whereabouts::Folder(id) => db.first(
            "SELECT id FROM folders WHERE account_id = ?1 AND server_id = ?2",
            [account, id.as_str()],
            |row| row.get(0),
        )?,
        Whereabouts::Places(places) => Shown::of(db, account)?.folder(*places),
    };
    id.and_then(FolderId::from_raw)
        .map(|id| require(db.connection, db.path, id))
        .transpose()
}

/// Fails with [`StoreError::NotFound`] when there is no account `account`.
pub(crate) fn require_account(
    connection: &Connection,
    path: &Path,
    account: AccountId,
) -> Result<(), StoreError> {
    let found: Option<i64> = connection
        .prepare_cached("SELECT 1 FROM accounts WHERE id = ?1")
        .map_err(|error| StoreError::from_sqlite(path, error))?
        .query_row([account.to_string()], |row| row.get(0))
        .optional()
        .map_err(|error| StoreError::from_sqlite(path, error))?;
    found
        .map(|_| ())
        .ok_or(StoreError::NotFound { id: account })
}

/// Where the folder sync of `account` stands.
pub(crate) fn sync_state(
    connection: &Connection,
    path: &Path,
    account: AccountId,
) -> Result<SyncState, StoreError> {
    Ok(
        sync::read(connection, path, Scope::FolderList, &account.to_string())?
            .map(|row| row.state)
            .unwrap_or_default(),
    )
}

/// Starts the folder sync of `account` over (see `sync.rs`).
pub(crate) fn restart_sync(
    connection: &mut Connection,
    path: &Path,
    account: AccountId,
) -> Result<(), StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(sqlite)?;
    require_account(&transaction, path, account)?;
    sync::restart(&transaction, path, Scope::FolderList, &account.to_string())?;
    transaction.commit().map_err(sqlite)
}

/// Applies a page of the folder delta of `account` in one transaction.
pub(crate) fn apply(
    connection: &mut Connection,
    path: &Path,
    account: AccountId,
    page: FolderPage,
    now: Timestamp,
) -> Result<FoldersApplied, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(sqlite)?;
    require_account(&transaction, path, account)?;
    let key = account.to_string();
    pace::heard(Db::new(&transaction, path), &key)?;
    let state = sync::begin_page(&transaction, path, Scope::FolderList, &key)?;
    let mut applied = FoldersApplied::default();
    let mut removals = Vec::new();
    let mut labels = Vec::new();
    let mut all_mail = None;
    if !matches!(state.state.cursor, Some(DeltaCursor::Next(_))) {
        // This round began after they were said to be gone.
        Db::new(&transaction, path).run(
            "UPDATE folders SET leaving = 2 WHERE account_id = ?1 AND leaving = 1",
            [&key],
        )?;
    }
    for change in page.changes {
        match change {
            change @ (FolderChange::Upsert(_) | FolderChange::UpsertAt(..)) => {
                let (folder, address) = match change {
                    FolderChange::UpsertAt(folder, address) => (folder, Some(address)),
                    FolderChange::Upsert(folder) => (folder, None),
                    FolderChange::Remove(_) | FolderChange::BecameLabel(..) => continue,
                };
                let is_archive = folder.role == FolderRole::Archive;
                let (id, added) = upsert(&transaction, path, &key, &folder, state.pass)?;
                if let Some(address) = address {
                    let db = Db::new(&transaction, path);
                    ids::write_address(db, &key, folder.server_id.as_str(), &address)?;
                }
                if is_archive {
                    all_mail = Some(id.raw());
                }
                if added {
                    applied.added.push(id);
                } else {
                    applied.changed.push(id);
                }
            }
            FolderChange::Remove(server_id) => removals.push(server_id),
            FolderChange::BecameLabel(server_id, label) => {
                removals.push(server_id.clone());
                labels.push((server_id, label));
            }
        }
    }
    let db = Db::new(&transaction, path);
    own_client::folders_became_labels(db, &key, &labels, all_mail, now, &mut applied.touched)?;
    let is_last = matches!(page.cursor, DeltaCursor::Done(_));
    take_leave(db, &key, &removals, is_last, now, &mut applied)?;
    let (pass, was_full_pass) = (state.pass, state.state.full_pass);
    applied.completed_full_pass = sync::end_page(
        &transaction,
        path,
        Scope::FolderList,
        &key,
        state,
        page.cursor,
        now,
    )?;
    if applied.completed_full_pass {
        // A folder made here that the server has not named yet is not one it no longer has.
        let unseen = db.all(
            "SELECT server_id FROM folders WHERE account_id = ?1 AND sync_mark < ?2 \
             AND id NOT IN (SELECT folder_id FROM folder_changes WHERE created = 1)",
            params![key, pass],
            |row| row.get::<_, String>(0),
        )?;
        let mut gone = Vec::new();
        for server_id in unseen {
            // One that was seen under another parent stays, whatever becomes of the old one.
            for id in organise::going_with(db, &key, &server_id, now, &mut applied.touched)? {
                if !gone.contains(&id)
                    && db.exists(
                        "SELECT 1 FROM folders WHERE id = ?1 AND sync_mark < ?2",
                        params![id, pass],
                    )?
                {
                    gone.push(id);
                }
            }
        }
        remove(db, &gone, now, &mut applied)?;
    }
    // Only when all are known: in the middle of a full pass one may still come.
    if applied.completed_full_pass || !was_full_pass {
        roles::drop_gone(db, &key)?;
    }
    transaction.commit().map_err(sqlite)?;
    debug!(
        added = applied.added.len(),
        changed = applied.changed.len(),
        removed = applied.removed.len(),
        completed = applied.completed_full_pass,
        "folder changes applied"
    );
    Ok(applied)
}

/// The server says that the folders `removals` of `account` are gone. One that others are in, as far as is known here, stays with them until a
/// round has ended that began after that: another device may have taken them out before, and what is in them would be lost here.
fn take_leave(
    db: Db<'_>,
    account: &str,
    removals: &[ServerId],
    is_last: bool,
    now: Timestamp,
    applied: &mut FoldersApplied,
) -> Result<(), StoreError> {
    for server_id in removals {
        organise::leaves(db, account, server_id.as_str())?;
    }
    if is_last {
        // What is in them still, after a round that would have said otherwise, went with them.
        let left = db.all(
            "SELECT server_id FROM folders WHERE account_id = ?1 AND leaving = 2",
            [account],
            |row| row.get::<_, String>(0),
        )?;
        for server_id in left {
            let gone = organise::going_with(db, account, &server_id, now, &mut applied.touched)?;
            remove(db, &gone, now, applied)?;
        }
    }
    for server_id in removals {
        // The folder and every folder under it, by the parents stored now.
        let gone =
            organise::going_with(db, account, server_id.as_str(), now, &mut applied.touched)?;
        if organise::all_leave(db, &gone)? {
            remove(db, &gone, now, applied)?;
        }
    }
    applied.again = db.exists(
        "SELECT 1 FROM folders WHERE account_id = ?1 AND leaving > 0",
        [account],
    )?;
    Ok(())
}

/// Deletes the folders `gone`, which the server no longer has, with their messages.
fn remove(
    db: Db<'_>,
    gone: &[i64],
    now: Timestamp,
    applied: &mut FoldersApplied,
) -> Result<(), StoreError> {
    organise::before_removal(db, gone, now, &mut applied.touched)?;
    for id in gone {
        if db.run("DELETE FROM folders WHERE id = ?1", [id])? > 0 {
            applied.removed.extend(FolderId::from_raw(*id));
        }
    }
    Ok(())
}

/// Writes one folder of the server's list outside of a page. Answers its number.
pub(crate) fn write_one(
    db: Db<'_>,
    account: &str,
    folder: &RemoteFolder,
) -> Result<i64, StoreError> {
    upsert(db.connection, db.path, account, folder, 0).map(|(id, _)| id.raw())
}

/// Writes `folder` into the account keyed `account`, and returns its id and whether it is new.
fn upsert(
    connection: &Connection,
    path: &Path,
    account: &str,
    folder: &RemoteFolder,
    pass: i64,
) -> Result<(FolderId, bool), StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let existing: Option<i64> = connection
        .prepare_cached("SELECT id FROM folders WHERE account_id = ?1 AND server_id = ?2")
        .map_err(sqlite)?
        .query_row(params![account, folder.server_id.as_str()], |row| {
            row.get(0)
        })
        .optional()
        .map_err(sqlite)?;
    let db = Db::new(connection, path);
    // New to us, or the folder made here that the server has now.
    let (existing, adopted) = if existing.is_some() {
        (existing, false)
    } else {
        let id = organise::adopt(db, account, folder)?;
        (id, id.is_some())
    };
    // By the id it has now, which the folder made here got just before.
    let role = roles::effective(db, account, &folder.server_id, folder.role)?;
    let (is_special, role) = (role != FolderRole::Regular, role_to_column(role));
    if is_special {
        connection
            .prepare_cached(
                "UPDATE folders SET role = 'regular' \
                 WHERE account_id = ?1 AND role = ?2 AND server_id <> ?3",
            )
            .map_err(sqlite)?
            .execute(params![account, role, folder.server_id.as_str()])
            .map_err(sqlite)?;
    }
    let (name, parent, hidden) = match existing {
        Some(id) => organise::heard(db, id, folder)?,
        None => (
            folder.name.as_str().to_owned(),
            folder.parent.as_ref().map(|id| id.as_str().to_owned()),
            folder.hidden,
        ),
    };
    let values = params![
        account,
        folder.server_id.as_str(),
        parent,
        name,
        role,
        folder.unread,
        folder.total,
        i64::from(hidden),
        pass
    ];
    let invalid_id = || StoreError::InvalidRow {
        path: path.to_path_buf(),
        table: TABLE,
        column: "id",
    };
    if let Some(id) = existing {
        connection
            .prepare_cached(
                "UPDATE folders SET parent_server_id = ?3, name = ?4, role = ?5, \
                 unread_count = ?6, total_count = ?7, is_hidden = ?8, sync_mark = ?9, leaving = 0 \
                 WHERE account_id = ?1 AND server_id = ?2",
            )
            .map_err(sqlite)?
            .execute(values)
            .map_err(sqlite)?;
        organise::heard_written(db, id)?;
        Ok((FolderId::from_raw(id).ok_or_else(invalid_id)?, adopted))
    } else {
        let id: i64 = connection
            .prepare_cached(
                "INSERT INTO folders (account_id, server_id, parent_server_id, name, role, \
                 unread_count, total_count, is_hidden, sync_mark) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) RETURNING id",
            )
            .map_err(sqlite)?
            .query_row(values, |row| row.get(0))
            .map_err(sqlite)?;
        Ok((FolderId::from_raw(id).ok_or_else(invalid_id)?, true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{add_account, add_folders, database, path, remote_folder};

    #[test]
    fn values_my_mail_never_writes_are_invalid_rows() {
        let cases: [(&str, &dyn rusqlite::ToSql); 10] = [
            ("is_hidden", &2_i64),
            ("id", &-1_i64),
            ("account_id", &"not-a-guid"),
            ("server_id", &"has space"),
            ("parent_server_id", &"has space"),
            ("role", &"robot"),
            ("unread_count", &-1_i64),
            ("total_count", &-1_i64),
            ("unread_count", &(i64::from(u32::MAX) + 1)),
            ("total_count", &(i64::from(u32::MAX) + 1)),
        ];
        for (column, value) in cases {
            let mut connection = database();
            let account = add_account(&mut connection, 1);
            add_folders(
                &mut connection,
                account.id,
                vec![remote_folder("inbox", FolderRole::Inbox)],
            );
            connection
                .execute_batch("PRAGMA ignore_check_constraints = ON; PRAGMA foreign_keys = OFF;")
                .unwrap();
            connection
                .execute(&format!("UPDATE folders SET {column} = ?1"), [value])
                .unwrap();
            let listed = if column == "account_id" {
                let mut statement = connection
                    .prepare(&format!("{SELECT} WHERE id IS NOT NULL"))
                    .unwrap();
                let raw = statement.query_row([], RawRow::read).unwrap();
                raw.into_folder(path()).map(|_| ())
            } else {
                list(&connection, path(), account.id).map(|_| ())
            };
            let error = listed.unwrap_err();
            assert!(
                matches!(error, StoreError::InvalidRow { table: "folders", column: c, .. } if c == column),
                "{column}: {error:?}"
            );
        }
    }

    #[test]
    fn stored_names_are_cleaned_when_read() {
        let mut connection = database();
        let account = add_account(&mut connection, 1);
        let ids = add_folders(
            &mut connection,
            account.id,
            vec![remote_folder("inbox", FolderRole::Inbox)],
        );
        connection
            .execute("UPDATE folders SET name = ' Two\nlines\u{202E} '", [])
            .unwrap();
        let folder = get(&connection, path(), ids[0]).unwrap().unwrap();
        assert_eq!(folder.name.as_str(), "Two lines");
        assert!(
            get(&connection, path(), FolderId::from_raw(999).unwrap())
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            require(&connection, path(), FolderId::from_raw(999).unwrap()),
            Err(StoreError::FolderNotFound { .. })
        ));
    }

    #[test]
    fn roles_have_stable_names() {
        for role in [
            FolderRole::Inbox,
            FolderRole::Drafts,
            FolderRole::SentItems,
            FolderRole::DeletedItems,
            FolderRole::JunkEmail,
            FolderRole::Archive,
            FolderRole::Regular,
        ] {
            assert_eq!(role_from_column(role_to_column(role)), Some(role));
        }
        assert_eq!(role_from_column("Inbox"), None);
        assert_eq!(role_from_column(""), None);
    }
}
