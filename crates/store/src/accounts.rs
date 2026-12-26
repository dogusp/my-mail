//! The `accounts` table: reading and writing accounts, on the store's thread; and the
//! `account_addresses` an account receives mail at (its own address, and the aliases the sync
//! learns), which the "To me" filter looks for.
//!
//! The positions of `n` accounts are always `0..n`: adding appends, removing closes the gap,
//! reordering assigns them anew. Every change is one write transaction, taken at its start
//! (`BEGIN IMMEDIATE`), so a check and the write that depends on it see the same accounts even
//! when another process writes too.

use std::collections::HashSet;
use std::path::Path;
use std::str::FromStr;

use my_mail_model::{
    Account, AccountId, AccountKind, AppRegistration, ClaimedAddress, ConfirmedFolders,
    DisplayName, EmailAddress, Identity, IdentityKey, IdentityProvider, MailAccess, NewAccess,
    NewAccount, ParseIdentityError, Timestamp,
};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use tracing::warn;

use crate::db::Db;
use crate::{StoreError, dav_servers, entries, parcels, providers, roles};

const TABLE: &str = "accounts";

/// Whether the user gave the account its name, or it was taken from their own mail ([`name_from_sent`]): it is looked for once, and what the
/// user wrote stays, an empty name too.
pub(crate) const IS_NAMED: &str = "ALTER TABLE accounts ADD COLUMN is_named INTEGER NOT NULL DEFAULT 0 CHECK (is_named IN (0, 1));";

const SELECT: &str = "SELECT id, kind, tenant_id, object_id, address, display_name, \
     registration_client_id, registration_tenant_id, added_at, position, removal_pending, \
     provider, identity, access FROM accounts";

/// The order the list is read in. Positions are unique; the rest only makes the order total
/// should a hand-edited file ever repeat one.
const ORDER: &str = " ORDER BY position, added_at, id";

/// An `accounts` row as SQLite returns it, before its values are checked.
struct RawRow {
    id: String,
    kind: Option<String>,
    tenant_id: Option<String>,
    object_id: Option<String>,
    address: String,
    display_name: String,
    registration_client_id: Option<String>,
    registration_tenant_id: Option<String>,
    added_at: i64,
    position: i64,
    removal_pending: i64,
    provider: String,
    identity: Option<String>,
    access: String,
}

impl RawRow {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            kind: row.get(1)?,
            tenant_id: row.get(2)?,
            object_id: row.get(3)?,
            address: row.get(4)?,
            display_name: row.get(5)?,
            registration_client_id: row.get(6)?,
            registration_tenant_id: row.get(7)?,
            added_at: row.get(8)?,
            position: row.get(9)?,
            removal_pending: row.get(10)?,
            provider: row.get(11)?,
            identity: row.get(12)?,
            access: row.get(13)?,
        })
    }

    /// Whether this version can say who this is. Microsoft's ids are looked at with the rest of the row.
    fn is_readable(&self) -> bool {
        self.provider == IdentityProvider::Microsoft.as_str() || self.other_identity().is_ok()
    }

    /// Who an account is that is not at Microsoft.
    fn other_identity(&self) -> Result<Identity, ParseIdentityError> {
        let key = self.identity.as_deref().unwrap_or_default();
        Identity::from_parts(&self.provider, key)
    }

    /// Who an account at Microsoft is.
    fn microsoft_identity(&self) -> Result<IdentityKey, &'static str> {
        fn id<T: FromStr>(value: Option<&String>, column: &'static str) -> Result<T, &'static str> {
            value.and_then(|text| text.parse().ok()).ok_or(column)
        }
        let identity = IdentityKey {
            tenant_id: id(self.tenant_id.as_ref(), "tenant_id")?,
            object_id: id(self.object_id.as_ref(), "object_id")?,
        };
        // The kind follows from the tenant; a row that says otherwise was not written by us.
        if self.kind.as_deref() == kind_column(identity.kind()) {
            Ok(identity)
        } else {
            Err("kind")
        }
    }

    fn into_account(self, path: &Path) -> Result<Account, StoreError> {
        let invalid = |column| StoreError::InvalidRow {
            path: path.to_path_buf(),
            table: TABLE,
            column,
        };
        let identity = if self.provider == IdentityProvider::Microsoft.as_str() {
            self.microsoft_identity()
                .map(Identity::from)
                .map_err(invalid)?
        } else {
            self.other_identity().map_err(|_| invalid("identity"))?
        };
        let access = MailAccess::from_name(&self.access).ok_or_else(|| invalid("access"))?;
        let registration = match (self.registration_client_id, self.registration_tenant_id) {
            (None, None) => AppRegistration::MyMail,
            (Some(client_id), Some(tenant_id)) => AppRegistration::Organisation {
                client_id: client_id
                    .parse()
                    .map_err(|_| invalid("registration_client_id"))?,
                tenant_id: tenant_id
                    .parse()
                    .map_err(|_| invalid("registration_tenant_id"))?,
            },
            (None, Some(_)) => return Err(invalid("registration_client_id")),
            (Some(_), None) => return Err(invalid("registration_tenant_id")),
        };
        let removal_pending = match self.removal_pending {
            0 => false,
            1 => true,
            _ => return Err(invalid("removal_pending")),
        };
        Ok(Account {
            id: self.id.parse().map_err(|_| invalid("id"))?,
            identity,
            address: self.address.parse().map_err(|_| invalid("address"))?,
            display_name: DisplayName::new(&self.display_name),
            registration,
            access,
            added_at: Timestamp::from_unix_millis(self.added_at),
            position: u32::try_from(self.position).map_err(|_| invalid("position"))?,
            removal_pending,
        })
    }
}

/// The word for the two kinds Microsoft has. The others follow from the identity and the address, and have none.
fn kind_column(kind: AccountKind) -> Option<&'static str> {
    match kind {
        AccountKind::WorkOrSchool => Some("work_or_school"),
        AccountKind::Personal => Some("personal"),
        AccountKind::Gmail | AccountKind::GoogleWorkspace | AccountKind::MailServer => None,
    }
}

fn registration_columns(registration: AppRegistration) -> (Option<String>, Option<String>) {
    match registration {
        AppRegistration::MyMail => (None, None),
        AppRegistration::Organisation {
            client_id,
            tenant_id,
        } => (Some(client_id.to_string()), Some(tenant_id.to_string())),
    }
}

/// SQLite's number for `synchronous = FULL`. `NORMAL` is 1 and `EXTRA` 3.
const FULL: i64 = 2;

/// Runs `write` with at least `synchronous = FULL` on the connection, then goes back to what it had: for what
/// nobody else can say again after a power cut. A `FULL` commit also flushes every commit before it.
///
/// What the user did (a message moved, a time to snooze to) is only here until the server has it, and
/// what is about to be sent is noted before, so that after a power cut it is asked about and not
/// sent blindly. The writes that decide whether an account exists or is being removed (adding it, marking or
/// unmarking its removal, deleting it) go together with a keyring write outside the database. In
/// WAL mode with `NORMAL`, a power cut may undo the last commits, which would separate the two: an
/// account confirmed after its refresh token was saved could come back hidden, or a removal could
/// come back after its keyring entry was deleted. `FULL` syncs the log at the commit, so what the
/// caller was told is on the disk before it touches the keyring. Without a write-ahead log the connection has `EXTRA`
/// already (`database::flush_as_needed`), and stays with it. A failure to go back is ignored: the connection then
/// stays safer than needed.
pub(crate) fn durably<T>(
    connection: &mut Connection,
    path: &Path,
    write: impl FnOnce(&mut Connection) -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let before: i64 = connection
        .pragma_query_value(None, "synchronous", |row| row.get(0))
        .map_err(sqlite)?;
    let is_enough = before >= FULL;
    if !is_enough {
        connection
            .pragma_update(None, "synchronous", FULL)
            .map_err(sqlite)?;
    }
    #[cfg(test)]
    record_synchronous(connection);
    let result = write(connection);
    if !is_enough {
        let _ = connection.pragma_update(None, "synchronous", before);
    }
    result
}

#[cfg(test)]
thread_local! {
    /// The `synchronous` setting the last durable write on this thread ran with.
    pub(crate) static SYNCHRONOUS: std::cell::Cell<Option<i64>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn record_synchronous(connection: &Connection) {
    let value = connection
        .pragma_query_value(None, "synchronous", |row| row.get(0))
        .ok();
    SYNCHRONOUS.with(|cell| cell.set(value));
}

fn write_transaction<'c>(
    connection: &'c mut Connection,
    path: &Path,
) -> Result<Transaction<'c>, StoreError> {
    connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|error| StoreError::from_sqlite(path, error))
}

/// Every account, in the user's order. One this version cannot read ([`RawRow::is_readable`]) is left out and stays as
/// it is, with its place and its mail: it must not take the others with it.
pub(crate) fn list(connection: &Connection, path: &Path) -> Result<Vec<Account>, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let mut statement = connection
        .prepare_cached(&format!("{SELECT}{ORDER}"))
        .map_err(sqlite)?;
    let rows = statement
        .query_map([], RawRow::read)
        .map_err(sqlite)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sqlite)?;
    let all = rows.len();
    let readable: Vec<_> = rows.into_iter().filter(RawRow::is_readable).collect();
    if readable.len() < all {
        warn!(
            count = all - readable.len(),
            "accounts of a provider this version does not know are left out"
        );
    }
    readable
        .into_iter()
        .map(|row| row.into_account(path))
        .collect()
}

/// The ids of all accounts in order, also of those [`list`] leaves out: they have positions too.
fn every_id(connection: &Connection, path: &Path) -> Result<Vec<AccountId>, StoreError> {
    let db = crate::db::Db::new(connection, path);
    db.all(&format!("SELECT id FROM accounts{ORDER}"), [], |row| {
        row.get::<_, String>(0)
    })?
    .into_iter()
    .map(|id| id.parse().map_err(|_| db.invalid(TABLE, "id")))
    .collect()
}

/// The account with `id`, if there is one that [`list`] has.
pub(crate) fn get(
    connection: &Connection,
    path: &Path,
    id: AccountId,
) -> Result<Option<Account>, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    connection
        .prepare_cached(&format!("{SELECT} WHERE id = ?1"))
        .map_err(sqlite)?
        .query_row([id.to_string()], RawRow::read)
        .optional()
        .map_err(sqlite)?
        .filter(RawRow::is_readable)
        .map(|row| row.into_account(path))
        .transpose()
}

fn require(connection: &Connection, path: &Path, id: AccountId) -> Result<Account, StoreError> {
    get(connection, path, id)?.ok_or(StoreError::NotFound { id })
}

/// Adds `new` at the end of the list, with a new id and `added_at` as its time; with `pending`,
/// its removal is pending from the start (it stays hidden until it is confirmed).
pub(crate) fn add(
    connection: &mut Connection,
    path: &Path,
    new: NewAccount,
    added_at: Timestamp,
    pending: bool,
) -> Result<Account, StoreError> {
    durably(connection, path, |connection| {
        insert(connection, path, new, added_at, pending)
    })
}

fn insert(
    connection: &mut Connection,
    path: &Path,
    new: NewAccount,
    added_at: Timestamp,
    pending: bool,
) -> Result<Account, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let transaction = write_transaction(connection, path)?;
    // One with a password is who its servers say, whatever else was given.
    let identity = match (&new.identity, &new.access) {
        (Identity::Mailbox(_), NewAccess::Imap { mail, .. }) => mail.mailbox().into(),
        (identity, _) => identity.clone(),
    };
    let provider = identity.provider().as_str();
    let ids = identity.microsoft();
    let tenant_id = ids.map(|ids| ids.tenant_id.to_string());
    let object_id = ids.map(|ids| ids.object_id.to_string());
    let key = ids.is_none().then(|| identity.key());
    let existing: Option<String> = transaction
        .prepare_cached(
            "SELECT id FROM accounts WHERE provider = ?1 AND identity IS ?2 AND tenant_id IS ?3 AND object_id IS ?4",
        )
        .map_err(sqlite)?
        .query_row(params![provider, key, tenant_id, object_id], |row| row.get(0))
        .optional()
        .map_err(sqlite)?;
    if let Some(existing) = existing {
        let existing = existing.parse().map_err(|_| StoreError::InvalidRow {
            path: path.to_path_buf(),
            table: TABLE,
            column: "id",
        })?;
        return Err(StoreError::AlreadyAdded { existing });
    }
    let count: i64 = transaction
        .query_row("SELECT count(*) FROM accounts", [], |row| row.get(0))
        .map_err(sqlite)?;
    // Positions are 0..count, so the count is the next one. More than four billion accounts
    // cannot be numbered; SQLite cannot hold them in the first place.
    let position = u32::try_from(count).map_err(|_| StoreError::InvalidRow {
        path: path.to_path_buf(),
        table: TABLE,
        column: "position",
    })?;
    let account = Account {
        id: AccountId::random(),
        identity,
        address: new.address,
        display_name: new.display_name,
        registration: new.registration,
        access: new.access.access(),
        added_at,
        position,
        removal_pending: pending,
    };
    let (client_id, client_tenant_id) = registration_columns(account.registration);
    transaction
        .prepare_cached(
            "INSERT INTO accounts (id, kind, tenant_id, object_id, address, display_name, \
             registration_client_id, registration_tenant_id, added_at, position, \
             removal_pending, provider, identity, access) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        )
        .map_err(sqlite)?
        .execute(params![
            account.id.to_string(),
            kind_column(account.kind()),
            tenant_id,
            object_id,
            account.address.as_str(),
            account.display_name.as_str(),
            client_id,
            client_tenant_id,
            account.added_at.unix_millis(),
            account.position,
            i64::from(account.removal_pending),
            provider,
            key,
            account.access.as_str(),
        ])
        .map_err(sqlite)?;
    let db = crate::db::Db::new(&transaction, path);
    if let NewAccess::Imap { mail, dav } = &new.access {
        providers::write_servers(db, account.id, mail)?;
        if let Some(capabilities) = &new.capabilities {
            providers::write_capabilities(db, account.id, capabilities)?;
        }
        // Last: whether it has a calendar and contacts follows from these servers alone.
        dav_servers::write(db, account.id, dav, false)?;
    } else if let Some(capabilities) = &new.capabilities {
        providers::write_capabilities(db, account.id, capabilities)?;
    }
    if !new.permissions.is_empty() {
        providers::write_permissions(db, account.id, &new.permissions)?;
    }
    if new.folders != ConfirmedFolders::default() {
        roles::write(db, account.id, &new.folders)?;
    }
    insert_address(&transaction, path, account.id, &account.address)?;
    entries::forget(db, &account.identity)?;
    transaction.commit().map_err(sqlite)?;
    Ok(account)
}

/// Files `address` as one the account `id` receives mail at, in the form recipients are
/// compared in ([`ClaimedAddress::key`]).
fn insert_address(
    connection: &Connection,
    path: &Path,
    id: AccountId,
    address: &EmailAddress,
) -> Result<(), StoreError> {
    connection
        .prepare_cached(
            "INSERT OR IGNORE INTO account_addresses (account_id, address_key) VALUES (?1, ?2)",
        )
        .and_then(|mut statement| {
            statement.execute(params![id.to_string(), ClaimedAddress::from(address).key()])
        })
        .map_err(|error| StoreError::from_sqlite(path, error))?;
    Ok(())
}

/// Makes the addresses the account `id` receives mail at its own address and `aliases`, and
/// returns how many there are now.
pub(crate) fn set_addresses(
    connection: &mut Connection,
    path: &Path,
    id: AccountId,
    aliases: &[EmailAddress],
) -> Result<usize, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let transaction = write_transaction(connection, path)?;
    let account = require(&transaction, path, id)?;
    transaction
        .prepare_cached("DELETE FROM account_addresses WHERE account_id = ?1")
        .map_err(sqlite)?
        .execute([id.to_string()])
        .map_err(sqlite)?;
    for address in std::iter::once(&account.address).chain(aliases) {
        insert_address(&transaction, path, id, address)?;
    }
    let count: i64 = transaction
        .query_row(
            "SELECT count(*) FROM account_addresses WHERE account_id = ?1",
            [id.to_string()],
            |row| row.get(0),
        )
        .map_err(sqlite)?;
    transaction.commit().map_err(sqlite)?;
    // At most 1 + aliases.len() rows exist; a negative count is impossible.
    Ok(usize::try_from(count).unwrap_or(0))
}

/// The addresses the account `id` receives mail at, in comparison form, sorted.
#[cfg(test)]
pub(crate) fn address_keys(connection: &Connection, id: AccountId) -> Vec<String> {
    let mut statement = connection
        .prepare(
            "SELECT address_key FROM account_addresses WHERE account_id = ?1 ORDER BY address_key",
        )
        .unwrap();
    statement
        .query_map([id.to_string()], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// Gives the account `id` a new display name.
pub(crate) fn rename(
    connection: &mut Connection,
    path: &Path,
    id: AccountId,
    name: &DisplayName,
) -> Result<Account, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let transaction = write_transaction(connection, path)?;
    let changed = transaction
        .prepare_cached("UPDATE accounts SET display_name = ?2, is_named = 1 WHERE id = ?1")
        .map_err(sqlite)?
        .execute(params![id.to_string(), name.as_str()])
        .map_err(sqlite)?;
    if changed == 0 {
        return Err(StoreError::NotFound { id });
    }
    let account = require(&transaction, path, id)?;
    transaction.commit().map_err(sqlite)?;
    Ok(account)
}

/// How many of the newest sent mails are looked through for a name.
const LOOKED_THROUGH: usize = 100;

/// Gives the account the name its newest sent mail is from, when it has none and the user never said that it is to have none. Only the
/// folder of sent mail counts: anybody can write "from" this address. `None` when there is nothing to change.
pub(crate) fn name_from_sent(
    connection: &mut Connection,
    path: &Path,
    id: AccountId,
) -> Result<Option<Account>, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let transaction = write_transaction(connection, path)?;
    let nameless: Option<String> = transaction
        .prepare_cached(
            "SELECT address FROM accounts WHERE id = ?1 AND display_name = '' AND is_named = 0",
        )
        .map_err(sqlite)?
        .query_row([id.to_string()], |row| row.get(0))
        .optional()
        .map_err(sqlite)?;
    let Some(address) = nameless else {
        return Ok(None);
    };
    let found = {
        let mut statement = transaction
            .prepare_cached(
                "SELECT m.from_address, m.from_name FROM folders AS f \
                 JOIN messages AS m ON m.folder_id = f.id \
                 WHERE f.account_id = ?1 AND f.role = 'sent_items' \
                 ORDER BY m.received_at DESC, m.id DESC LIMIT ?2",
            )
            .map_err(sqlite)?;
        let rows = statement
            .query_map(
                params![
                    id.to_string(),
                    i64::try_from(LOOKED_THROUGH).unwrap_or(i64::MAX)
                ],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(sqlite)?;
        let mut found = None;
        for row in rows {
            let (from, name): (Option<String>, Option<String>) = row.map_err(sqlite)?;
            let name = DisplayName::new(&name.unwrap_or_default());
            if from.is_some_and(|from| from.eq_ignore_ascii_case(&address))
                && !name.as_str().is_empty()
                && !name.looks_like_address()
            {
                found = Some(name);
                break;
            }
        }
        found
    };
    let Some(name) = found else {
        return Ok(None);
    };
    transaction
        .prepare_cached("UPDATE accounts SET display_name = ?2, is_named = 1 WHERE id = ?1")
        .map_err(sqlite)?
        .execute(params![id.to_string(), name.as_str()])
        .map_err(sqlite)?;
    let account = require(&transaction, path, id)?;
    transaction.commit().map_err(sqlite)?;
    Ok(Some(account))
}

/// Marks the removal of the account `id` as pending (`true`) or takes the mark away (`false`,
/// Undo), and returns the account.
pub(crate) fn set_removal_pending(
    connection: &mut Connection,
    path: &Path,
    id: AccountId,
    pending: bool,
) -> Result<Account, StoreError> {
    durably(connection, path, |connection| {
        let sqlite = |error| StoreError::from_sqlite(path, error);
        let transaction = write_transaction(connection, path)?;
        let changed = transaction
            .prepare_cached("UPDATE accounts SET removal_pending = ?2 WHERE id = ?1")
            .map_err(sqlite)?
            .execute(params![id.to_string(), i64::from(pending)])
            .map_err(sqlite)?;
        if changed == 0 {
            return Err(StoreError::NotFound { id });
        }
        crate::calendars::removal_changed(crate::db::Db::new(&transaction, path), id)?;
        crate::contacts::removal_changed(crate::db::Db::new(&transaction, path), id)?;
        let account = require(&transaction, path, id)?;
        transaction.commit().map_err(sqlite)?;
        Ok(account)
    })
}

/// Which accounts sort their mail into Focused and Other, every account in order.
pub(crate) fn sorts_focused(
    connection: &Connection,
    path: &Path,
) -> Result<Vec<(AccountId, bool)>, StoreError> {
    let db = crate::db::Db::new(connection, path);
    db.all(
        "SELECT id, sorts_focused FROM accounts WHERE removal_pending = 0 ORDER BY position",
        [],
        |row| Ok((row.get::<_, String>(0)?, row.get(1)?)),
    )?
    .into_iter()
    .map(|(id, sorts)| Ok((id.parse().map_err(|_| db.invalid("accounts", "id"))?, sorts)))
    .collect()
}

/// Says whether the account `id` sorts its mail into Focused and Other.
pub(crate) fn set_sorts_focused(
    connection: &mut Connection,
    path: &Path,
    id: AccountId,
    sorts: bool,
) -> Result<(), StoreError> {
    let changed = crate::db::Db::new(connection, path).run(
        "UPDATE accounts SET sorts_focused = ?2 WHERE id = ?1",
        params![id.to_string(), sorts],
    )?;
    if changed == 0 {
        return Err(StoreError::NotFound { id });
    }
    Ok(())
}

/// Puts the accounts in the order of `order`, which must name every account of [`list`] exactly once. Those it leaves out
/// come after them, in the order they had.
pub(crate) fn reorder(
    connection: &mut Connection,
    path: &Path,
    order: &[AccountId],
) -> Result<Vec<Account>, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let transaction = write_transaction(connection, path)?;
    let current: HashSet<AccountId> = list(&transaction, path)?
        .into_iter()
        .map(|account| account.id)
        .collect();
    let wanted: HashSet<AccountId> = order.iter().copied().collect();
    if wanted.len() != order.len() || wanted != current {
        return Err(StoreError::OrderMismatch);
    }
    let mut all = order.to_vec();
    all.extend(
        every_id(&transaction, path)?
            .into_iter()
            .filter(|id| !wanted.contains(id)),
    );
    set_positions(&transaction, path, &all)?;
    let accounts = list(&transaction, path)?;
    transaction.commit().map_err(sqlite)?;
    Ok(accounts)
}

/// Removes the account `id` and returns it as it was, so the caller can remove what lives
/// outside the database for it (the keyring entry, filed under its identity).
pub(crate) fn remove(
    connection: &mut Connection,
    path: &Path,
    id: AccountId,
) -> Result<Account, StoreError> {
    durably(connection, path, |connection| delete(connection, path, id))
}

fn delete(connection: &mut Connection, path: &Path, id: AccountId) -> Result<Account, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let transaction = write_transaction(connection, path)?;
    let removed = require(&transaction, path, id)?;
    parcels::remove_all(Db::new(&transaction, path), &id.to_string())?;
    crate::calendars::before_removal(crate::db::Db::new(&transaction, path), id)?;
    transaction
        .prepare_cached("DELETE FROM accounts WHERE id = ?1")
        .map_err(sqlite)?
        .execute([id.to_string()])
        .map_err(sqlite)?;
    let remaining = every_id(&transaction, path)?;
    set_positions(&transaction, path, &remaining)?;
    transaction.commit().map_err(sqlite)?;
    Ok(removed)
}

/// Deletes at most `chunk` messages of the account `id` when its removal is pending, in one
/// short transaction, and returns how many it deleted. Removing an account deletes its mail with
/// it (`ON DELETE CASCADE`), but a large mailbox would hold the store for seconds in one
/// transaction; deleting the mail of a hidden account in chunks first lets every other request
/// be served in between. An account whose removal is not pending is left alone (0): its mail
/// goes with its row, all at once, so it is never seen half deleted.
pub(crate) fn purge_mail(
    connection: &mut Connection,
    path: &Path,
    id: AccountId,
    chunk: usize,
) -> Result<usize, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let transaction = write_transaction(connection, path)?;
    let pending: Option<i64> = transaction
        .prepare_cached("SELECT removal_pending FROM accounts WHERE id = ?1")
        .map_err(sqlite)?
        .query_row([id.to_string()], |row| row.get(0))
        .optional()
        .map_err(sqlite)?;
    if pending != Some(1) {
        return Ok(0);
    }
    let deleted = transaction
        .prepare_cached(
            "DELETE FROM messages WHERE id IN \
             (SELECT id FROM messages WHERE account_id = ?1 LIMIT ?2)",
        )
        .map_err(sqlite)?
        .execute(params![
            id.to_string(),
            i64::try_from(chunk).unwrap_or(i64::MAX)
        ])
        .map_err(sqlite)?;
    transaction.commit().map_err(sqlite)?;
    Ok(deleted)
}

/// Numbers the accounts of `order` 0, 1, 2… in that order.
fn set_positions(
    connection: &Connection,
    path: &Path,
    order: &[AccountId],
) -> Result<(), StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let mut statement = connection
        .prepare_cached("UPDATE accounts SET position = ?2 WHERE id = ?1 AND position <> ?2")
        .map_err(sqlite)?;
    for (position, id) in (0_i64..).zip(order) {
        statement
            .execute(params![id.to_string(), position])
            .map_err(sqlite)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use my_mail_model::{
        Capabilities, ClientId, DavOrigin, DavServer, DavServers, EmailAddress, FolderRole,
        MailboxLogin, ObjectId, Origin, Permissions, ServerId, TenantId,
    };

    use super::*;
    use crate::providers::tests::some_servers;
    use crate::schema;

    const PATH: &str = "/data/my-mail/mail.db";

    fn database() -> Connection {
        let mut connection = Connection::open_in_memory().unwrap();
        schema::migrate(&mut connection, Path::new(PATH), schema::MIGRATIONS).unwrap();
        connection
    }

    fn new_account(object: u8) -> NewAccount {
        let mut bytes = [0x11; 16];
        bytes[15] = object;
        NewAccount::microsoft(
            IdentityKey {
                tenant_id: "11111111-2222-4333-8444-555555555555".parse().unwrap(),
                object_id: ObjectId::from_bytes(bytes).unwrap(),
            },
            format!("user{object}@example.com").parse().unwrap(),
            DisplayName::new(&format!("User {object}")),
            AppRegistration::MyMail,
        )
    }

    fn path() -> &'static Path {
        Path::new(PATH)
    }

    #[test]
    fn kinds_have_stable_names() {
        assert_eq!(
            kind_column(AccountKind::WorkOrSchool),
            Some("work_or_school")
        );
        assert_eq!(kind_column(AccountKind::Personal), Some("personal"));
        for other in [
            AccountKind::Gmail,
            AccountKind::GoogleWorkspace,
            AccountKind::MailServer,
        ] {
            assert_eq!(kind_column(other), None);
        }
    }

    #[test]
    fn every_field_is_stored_and_read_back() {
        let mut connection = database();
        let mut new = new_account(1);
        let key = *new.identity.microsoft().unwrap();
        new.identity = IdentityKey {
            tenant_id: TenantId::PERSONAL_ACCOUNTS,
            ..key
        }
        .into();
        new.registration = AppRegistration::Organisation {
            client_id: "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee"
                .parse::<ClientId>()
                .unwrap(),
            tenant_id: "99999999-8888-4777-8666-555555555555"
                .parse::<TenantId>()
                .unwrap(),
        };
        let added = add(
            &mut connection,
            path(),
            new.clone(),
            Timestamp::from_unix_millis(-5),
            false,
        )
        .unwrap();
        assert_eq!(added.kind(), AccountKind::Personal);
        assert!(!added.removal_pending);
        assert_eq!(added.identity, new.identity);
        assert_eq!(added.address, new.address);
        assert_eq!(added.display_name, new.display_name);
        assert_eq!(added.registration, new.registration);
        assert_eq!(added.added_at, Timestamp::from_unix_millis(-5));
        assert_eq!(added.position, 0);
        assert_eq!(
            get(&connection, path(), added.id).unwrap(),
            Some(added.clone())
        );
        assert_eq!(list(&connection, path()).unwrap(), [added]);
    }

    /// An account with a password, whose servers have calendars beside them, and all that can be known when it is added.
    fn mailbox_account(login: &str) -> NewAccount {
        let mail = some_servers(login, Origin::Dns);
        let calendars = DavServer::new("https://dav.example.com/", "ann", DavOrigin::Dns).unwrap();
        NewAccount {
            identity: mail.mailbox().into(),
            access: NewAccess::Imap {
                mail: Box::new(mail),
                dav: Box::new(DavServers {
                    calendars: Some(calendars),
                    contacts: None,
                }),
            },
            capabilities: Some(Capabilities {
                push: true,
                // Not for the mail server to say.
                contacts: true,
                ..Capabilities::of(MailAccess::Imap)
            }),
            permissions: Permissions::new("one two"),
            folders: ConfirmedFolders::new([(
                FolderRole::SentItems,
                "Gesendet".parse::<ServerId>().unwrap(),
            )])
            .unwrap(),
            ..new_account(1)
        }
    }

    #[test]
    fn an_account_of_another_provider_is_filed_with_everything_at_once() {
        let mut connection = database();
        let new = mailbox_account("ann");
        let added = add(&mut connection, path(), new.clone(), Timestamp::now(), true).unwrap();
        assert_eq!(added.kind(), AccountKind::MailServer);
        assert_eq!(
            (&added.identity, added.access),
            (&new.identity, MailAccess::Imap)
        );
        assert_eq!(
            list(&connection, path()).unwrap(),
            std::slice::from_ref(&added)
        );
        let NewAccess::Imap { mail, dav } = new.access else {
            unreachable!()
        };
        let db = crate::db::Db::new(&connection, path());
        assert_eq!(providers::servers(db, added.id).unwrap(), Some(*mail));
        assert_eq!(dav_servers::read(db, added.id).unwrap(), *dav);
        let can = providers::capabilities(db, added.id).unwrap();
        assert!(can.push && can.calendar && !can.contacts, "{can:?}");
        assert_eq!(
            providers::permissions(db, added.id).unwrap(),
            new.permissions
        );
        assert_eq!(roles::read(db, added.id).unwrap(), new.folders);
        // It goes with everything too.
        assert_eq!(remove(&mut connection, path(), added.id).unwrap(), added);
        for table in [
            "account_servers",
            "account_dav_servers",
            "account_dav_declined",
            "account_capabilities",
            "account_permissions",
            "confirmed_folders",
        ] {
            let left: i64 = connection
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(left, 0, "{table}");
        }
    }

    #[test]
    fn a_google_account_is_known_by_its_id_whichever_way_it_is_reached() {
        let mut connection = database();
        let google = |subject: &str, access| NewAccount {
            identity: Identity::Google(subject.parse().unwrap()),
            address: "ann@gmail.com".parse().unwrap(),
            access,
            ..new_account(1)
        };
        let imap = NewAccess::Imap {
            mail: Box::new(some_servers("ann", Origin::Table)),
            dav: Box::default(),
        };
        let now = Timestamp::now;
        let first = add(
            &mut connection,
            path(),
            google("1", NewAccess::Gmail),
            now(),
            false,
        )
        .unwrap();
        assert_eq!(
            (first.kind(), first.access),
            (AccountKind::Gmail, MailAccess::Gmail)
        );
        let second = add(
            &mut connection,
            path(),
            google("2", imap.clone()),
            now(),
            false,
        )
        .unwrap();
        assert_eq!(second.identity, Identity::Google("2".parse().unwrap()));
        assert_eq!(second.access, MailAccess::Imap);
        assert_eq!(list(&connection, path()).unwrap(), [first.clone(), second]);
        let error = add(&mut connection, path(), google("1", imap), now(), false).unwrap_err();
        assert!(matches!(error, StoreError::AlreadyAdded { existing } if existing == first.id));
    }

    #[test]
    fn a_mailbox_is_who_its_servers_say_and_is_there_once() {
        let mut connection = database();
        let first = add(
            &mut connection,
            path(),
            mailbox_account("ann"),
            Timestamp::now(),
            false,
        )
        .unwrap();
        let mut again = mailbox_account("ann");
        again.identity = MailboxLogin::new("other.example.com", "somebody")
            .unwrap()
            .into();
        let error = add(&mut connection, path(), again, Timestamp::now(), false).unwrap_err();
        assert!(matches!(error, StoreError::AlreadyAdded { existing } if existing == first.id));
        let other = add(
            &mut connection,
            path(),
            mailbox_account("Ann"),
            Timestamp::now(),
            false,
        )
        .unwrap();
        assert_ne!(other.identity, first.identity);
    }

    #[test]
    fn an_account_that_cannot_be_filed_whole_is_not_filed_at_all() {
        let mut connection = database();
        // Servers are of no use to who is at Microsoft, and the table says so.
        let mut mixed = mailbox_account("ann");
        mixed.identity = new_account(1).identity;
        add(&mut connection, path(), mixed, Timestamp::now(), false).unwrap_err();
        // An organisation's registration with Microsoft is no way to sign in to Google.
        let mut registered = mailbox_account("ann");
        registered.registration = AppRegistration::Organisation {
            client_id: "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee".parse().unwrap(),
            tenant_id: "99999999-8888-4777-8666-555555555555".parse().unwrap(),
        };
        add(&mut connection, path(), registered, Timestamp::now(), false).unwrap_err();
        // And one whose last part fails leaves nothing of the first.
        connection
            .execute_batch("CREATE TEMP TRIGGER stop BEFORE INSERT ON main.confirmed_folders BEGIN SELECT RAISE(ABORT, 'no'); END")
            .unwrap();
        add(
            &mut connection,
            path(),
            mailbox_account("ann"),
            Timestamp::now(),
            false,
        )
        .unwrap_err();
        assert_eq!(list(&connection, path()).unwrap().len(), 0);
        let servers: i64 = connection
            .query_row("SELECT count(*) FROM account_servers", [], |row| row.get(0))
            .unwrap();
        assert_eq!(servers, 0);
    }

    /// Writes a row directly, bypassing the checks of `add`, as a hand-edited file would.
    fn insert_raw(connection: &Connection, column: &str, value: &dyn rusqlite::ToSql) {
        connection
            .execute(
                "INSERT INTO accounts (id, kind, tenant_id, object_id, address, display_name, registration_client_id, \
                 registration_tenant_id, added_at, position, removal_pending, sorts_focused) \
                 VALUES ('00000000-0000-4000-8000-000000000001', \
                 'work_or_school', '11111111-2222-4333-8444-555555555555', \
                 '11111111-2222-4333-8444-555555555556', 'user@example.com', 'User', NULL, NULL, \
                 0, 0, 0, 1)",
                [],
            )
            .unwrap();
        connection
            .execute_batch("PRAGMA ignore_check_constraints = ON")
            .unwrap();
        connection
            .execute(&format!("UPDATE accounts SET {column} = ?1"), [value])
            .unwrap();
    }

    #[test]
    fn values_my_mail_never_writes_are_invalid_rows() {
        let guid_like = "zzzzzzzz-zzzz-zzzz-zzzz-zzzzzzzzzzzz";
        let cases: [(&str, &dyn rusqlite::ToSql); 13] = [
            ("id", &guid_like),
            ("kind", &"robot"),
            // A kind the tenant contradicts.
            ("kind", &"personal"),
            ("removal_pending", &2_i64),
            ("removal_pending", &-1_i64),
            ("tenant_id", &guid_like),
            ("object_id", &guid_like),
            ("object_id", &rusqlite::types::Null),
            ("address", &"not an address"),
            ("position", &-1_i64),
            ("registration_client_id", &guid_like),
            ("registration_tenant_id", &guid_like),
            ("position", &(i64::from(u32::MAX) + 1)),
        ];
        for (column, value) in cases {
            let connection = database();
            insert_raw(&connection, column, value);
            if column.starts_with("registration") {
                // Both registration columns hold a value, one of them invalid.
                let other = if column.ends_with("client_id") {
                    "registration_tenant_id"
                } else {
                    "registration_client_id"
                };
                connection
                    .execute(
                        &format!(
                            "UPDATE accounts SET {other} = '11111111-2222-4333-8444-555555555555'"
                        ),
                        [],
                    )
                    .unwrap();
            }
            let error = list(&connection, path()).unwrap_err();
            assert!(
                matches!(error, StoreError::InvalidRow { table: "accounts", column: c, .. } if c == column),
                "{column}: {error:?}"
            );
            assert!(error.suggests_moving_aside());
        }
    }

    #[test]
    fn an_account_this_version_cannot_read_takes_no_other_with_it() {
        let mut connection = database();
        let added = |connection: &mut Connection, number| {
            add(
                connection,
                path(),
                new_account(number),
                Timestamp::from_unix_millis(0),
                false,
            )
            .unwrap()
        };
        let first = added(&mut connection, 1);
        let unknown = AccountId::random();
        connection
            .execute(
                "INSERT INTO accounts (id, address, display_name, added_at, position, provider, identity, access) \
                 VALUES (?1, 'me@example.com', '', 0, 1, 'mail_server', 'no server', 'imap')",
                [unknown.to_string()],
            )
            .unwrap();
        // One that is added takes no place that is taken.
        let last = added(&mut connection, 2);
        assert_eq!(last.position, 2);
        assert_eq!(
            list(&connection, path()).unwrap(),
            [first.clone(), last.clone()]
        );
        assert_eq!(get(&connection, path(), unknown).unwrap(), None);
        let error = remove(&mut connection, path(), unknown).unwrap_err();
        assert!(matches!(error, StoreError::NotFound { id } if id == unknown));
        assert!(!error.suggests_moving_aside());

        // The order is of those the user sees, and the other keeps a place of its own.
        let places = |connection: &Connection| {
            let mut statement = connection
                .prepare("SELECT id FROM accounts ORDER BY position, id")
                .unwrap();
            let ids = statement.query_map([], |row| row.get::<_, String>(0));
            ids.unwrap().map(Result::unwrap).collect::<Vec<_>>()
        };
        reorder(&mut connection, path(), &[last.id, first.id]).unwrap();
        let expected = [last.id, first.id, unknown].map(|id| id.to_string());
        assert_eq!(places(&connection), expected);
        let error = reorder(&mut connection, path(), &[last.id, first.id, unknown]).unwrap_err();
        assert!(matches!(error, StoreError::OrderMismatch));
        remove(&mut connection, path(), last.id).unwrap();
        assert_eq!(places(&connection), expected[1..]);
        let numbers: Vec<i64> = connection
            .prepare("SELECT position FROM accounts ORDER BY position")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(numbers, [0, 1]);
    }

    #[test]
    fn the_personal_tenant_cannot_be_a_work_account() {
        let connection = database();
        insert_raw(
            &connection,
            "tenant_id",
            &"9188040d-6c67-4c5b-b112-36a304b66dad",
        );
        let error = list(&connection, path()).unwrap_err();
        assert!(
            matches!(error, StoreError::InvalidRow { column: "kind", .. }),
            "{error:?}"
        );
    }

    #[test]
    fn the_schema_refuses_a_kind_the_tenant_contradicts() {
        let connection = database();
        for (kind, tenant) in [
            ("personal", "11111111-2222-4333-8444-555555555555"),
            ("work_or_school", "9188040d-6c67-4c5b-b112-36a304b66dad"),
        ] {
            let error = connection
                .execute(
                    "INSERT INTO accounts (id, kind, tenant_id, object_id, address, display_name, \
                     added_at, position) VALUES ('00000000-0000-4000-8000-000000000001', ?1, ?2, \
                     '11111111-2222-4333-8444-555555555556', 'user@example.com', '', 0, 0)",
                    [kind, tenant],
                )
                .unwrap_err();
            assert!(error.to_string().contains("CHECK"), "{error}");
        }
    }

    #[test]
    fn removal_pending_is_set_cleared_and_kept_with_the_position() {
        let mut connection = database();
        let first = add(
            &mut connection,
            path(),
            new_account(1),
            Timestamp::now(),
            false,
        )
        .unwrap();
        let second = add(
            &mut connection,
            path(),
            new_account(2),
            Timestamp::now(),
            false,
        )
        .unwrap();
        let marked = set_removal_pending(&mut connection, path(), first.id, true).unwrap();
        assert!(marked.removal_pending);
        assert_eq!(marked.position, 0);
        let listed = list(&connection, path()).unwrap();
        assert_eq!(listed.len(), 2, "a pending removal is still listed");
        assert!(listed[0].removal_pending && !listed[1].removal_pending);
        // Setting it twice changes nothing.
        assert_eq!(
            set_removal_pending(&mut connection, path(), first.id, true).unwrap(),
            marked
        );
        let restored = set_removal_pending(&mut connection, path(), first.id, false).unwrap();
        assert_eq!(restored, first);
        assert_eq!(list(&connection, path()).unwrap(), [first, second]);
    }

    /// As two processes would. Nothing is flushed here: a disk with much to do can keep the lock for longer than SQLite waits for it.
    #[test]
    fn two_connections_add_at_the_same_time() {
        let root = tempfile::tempdir().unwrap();
        let connect = || {
            let (connection, data) =
                crate::database::open(root.path(), schema::MIGRATIONS).unwrap();
            connection
                .pragma_update(None, "synchronous", "OFF")
                .unwrap();
            (connection, data)
        };
        let both = [connect(), connect()];
        let start = std::sync::Barrier::new(2);
        let add_all = |connection: &mut Connection| {
            start.wait();
            let mut added = 0;
            for object in 1..=100 {
                let now = Timestamp::from_unix_millis(0);
                match insert(connection, path(), new_account(object), now, false) {
                    Ok(_) => added += 1,
                    Err(StoreError::AlreadyAdded { .. }) => {}
                    Err(other) => panic!("{other:?}"),
                }
            }
            added
        };
        let added: u32 = std::thread::scope(|scope| {
            both.map(|(mut connection, _data)| scope.spawn(move || add_all(&mut connection)))
                .into_iter()
                .map(|one| one.join().unwrap())
                .sum()
        });
        // Both had all hundred: each came in once, with a place of its own.
        assert_eq!(added, 100);
        let (connection, _data) = connect();
        let positions: Vec<u32> = list(&connection, path())
            .unwrap()
            .iter()
            .map(|account| account.position)
            .collect();
        assert_eq!(positions, (0..100).collect::<Vec<_>>());
    }

    #[test]
    fn writes_that_go_with_the_keyring_are_synced_in_full_and_others_are_not() {
        let mut connection = database();
        connection
            .pragma_update(None, "synchronous", "NORMAL")
            .unwrap();
        let synchronous = |connection: &Connection| -> i64 {
            connection
                .pragma_query_value(None, "synchronous", |row| row.get(0))
                .unwrap()
        };
        let seen = || SYNCHRONOUS.with(std::cell::Cell::take);
        // FULL is 2, NORMAL 1.
        let account = add(
            &mut connection,
            path(),
            new_account(1),
            Timestamp::from_unix_millis(0),
            true,
        )
        .unwrap();
        assert_eq!(seen(), Some(2), "add");
        assert_eq!(synchronous(&connection), 1, "back to NORMAL after the add");
        set_removal_pending(&mut connection, path(), account.id, false).unwrap();
        assert_eq!(seen(), Some(2), "confirm");
        set_removal_pending(&mut connection, path(), account.id, true).unwrap();
        assert_eq!(seen(), Some(2), "mark");
        // A failing durable write also goes back to NORMAL.
        let unknown = AccountId::random();
        assert!(set_removal_pending(&mut connection, path(), unknown, true).is_err());
        assert_eq!(seen(), Some(2), "a failing write");
        assert_eq!(synchronous(&connection), 1);
        rename(&mut connection, path(), account.id, &DisplayName::new("x")).unwrap();
        assert_eq!(seen(), None, "a rename is not one of them");
        remove(&mut connection, path(), account.id).unwrap();
        assert_eq!(seen(), Some(2), "finish");
        assert_eq!(synchronous(&connection), 1);
    }

    #[test]
    fn a_durable_write_is_never_a_step_down_and_leaves_things_as_they_were() {
        let mut connection = database();
        // OFF, NORMAL, FULL, EXTRA.
        for (before, during) in [(0, 2), (1, 2), (2, 2), (3, 3)] {
            connection
                .pragma_update(None, "synchronous", before)
                .unwrap();
            durably(&mut connection, path(), |_| Ok(())).unwrap();
            assert_eq!(SYNCHRONOUS.with(std::cell::Cell::take), Some(during));
            let after: i64 = connection
                .pragma_query_value(None, "synchronous", |row| row.get(0))
                .unwrap();
            assert_eq!(after, before);
        }
    }

    #[test]
    fn removal_pending_of_an_unknown_account_is_not_found() {
        let mut connection = database();
        let id = AccountId::random();
        let error = set_removal_pending(&mut connection, path(), id, true).unwrap_err();
        assert!(
            matches!(error, StoreError::NotFound { id: missing } if missing == id),
            "{error:?}"
        );
    }

    #[test]
    fn half_a_registration_is_an_invalid_row() {
        for (column, missing) in [
            ("registration_client_id", "registration_tenant_id"),
            ("registration_tenant_id", "registration_client_id"),
        ] {
            let connection = database();
            insert_raw(&connection, column, &"11111111-2222-4333-8444-555555555555");
            let error = list(&connection, path()).unwrap_err();
            assert!(
                matches!(error, StoreError::InvalidRow { column: c, .. } if c == missing),
                "{error:?}"
            );
        }
    }

    #[test]
    fn an_invalid_existing_id_is_reported_when_adding_its_identity() {
        let mut connection = database();
        insert_raw(&connection, "id", &"zzzzzzzz-zzzz-zzzz-zzzz-zzzzzzzzzzzz");
        let mut new = new_account(1);
        new.identity = IdentityKey {
            tenant_id: "11111111-2222-4333-8444-555555555555".parse().unwrap(),
            object_id: "11111111-2222-4333-8444-555555555556".parse().unwrap(),
        }
        .into();
        let error = add(&mut connection, path(), new, Timestamp::now(), false).unwrap_err();
        assert!(
            matches!(error, StoreError::InvalidRow { column: "id", .. }),
            "{error:?}"
        );
    }

    /// An account whose address is `insert_raw`'s, with these mails in a folder of that role, the newest last.
    fn with_mails(role: &str, mails: &[(&str, &str)]) -> (Connection, AccountId) {
        let mut connection = database();
        let mut new = new_account(1);
        new.display_name = DisplayName::new("");
        let id = add(&mut connection, path(), new, Timestamp::now(), false)
            .unwrap()
            .id;
        connection
            .execute(
                "INSERT INTO folders (account_id, server_id, name, role, unread_count, total_count, is_hidden) \
                 VALUES (?1, 'folder', 'Folder', ?2, 0, 0, 0)",
                params![id.to_string(), role],
            )
            .unwrap();
        for (at, (address, name)) in mails.iter().enumerate() {
            connection
                .execute(
                    "INSERT INTO messages (account_id, folder_id, server_id, from_name, from_address, subject, preview, \
                     correspondent_key, subject_key, received_at, is_read, is_draft, flag, importance, has_attachments, \
                     classification, size) \
                     SELECT ?1, id, ?2, ?3, ?4, '', '', '', '', ?5, 1, 0, 0, 0, 0, 0, 1 FROM folders",
                    params![
                        id.to_string(),
                        at.to_string(),
                        name,
                        address,
                        i64::try_from(at).unwrap()
                    ],
                )
                .unwrap();
        }
        (connection, id)
    }

    fn own(connection: &Connection) -> String {
        list(connection, path()).unwrap()[0]
            .address
            .as_str()
            .to_owned()
    }

    #[test]
    fn an_account_without_a_name_takes_the_one_of_its_newest_sent_mail_once() {
        let address = {
            let (connection, _) = with_mails("sent_items", &[]);
            own(&connection).to_uppercase()
        };
        let mails = [
            (address.as_str(), "Before"),
            (address.as_str(), "Alex Moreau"),
            (address.as_str(), ""),
            (address.as_str(), "alex@example.com"),
            ("shared@example.com", "The Team"),
        ];
        let (mut connection, id) = with_mails("sent_items", &mails);
        let named = name_from_sent(&mut connection, path(), id)
            .unwrap()
            .unwrap();
        assert_eq!(named.display_name.as_str(), "Alex Moreau");
        assert_eq!(list(&connection, path()).unwrap()[0], named);
        // Once: whatever the user does to it stays.
        assert_eq!(name_from_sent(&mut connection, path(), id).unwrap(), None);
        rename(&mut connection, path(), id, &DisplayName::new("")).unwrap();
        assert_eq!(name_from_sent(&mut connection, path(), id).unwrap(), None);
        assert_eq!(
            list(&connection, path()).unwrap()[0].display_name.as_str(),
            ""
        );
    }

    #[test]
    fn a_name_is_taken_from_nothing_else() {
        let address = {
            let (connection, _) = with_mails("sent_items", &[]);
            own(&connection)
        };
        // Anybody can write from this address, and what they wrote lies in the inbox.
        let (mut connection, id) = with_mails("inbox", &[(address.as_str(), "Somebody Else")]);
        assert_eq!(name_from_sent(&mut connection, path(), id).unwrap(), None);
        let (mut connection, id) = with_mails("sent_items", &[]);
        assert_eq!(name_from_sent(&mut connection, path(), id).unwrap(), None);
        assert_eq!(
            name_from_sent(&mut connection, path(), AccountId::random()).unwrap(),
            None
        );
        let (mut connection, id) = with_mails("sent_items", &[(address.as_str(), "Somebody Else")]);
        rename(&mut connection, path(), id, &DisplayName::new("Alex")).unwrap();
        assert_eq!(name_from_sent(&mut connection, path(), id).unwrap(), None);
    }

    #[test]
    fn stored_display_names_are_cleaned_when_read() {
        let connection = database();
        insert_raw(&connection, "display_name", &"  Two\nlines ");
        assert_eq!(
            list(&connection, path()).unwrap()[0].display_name.as_str(),
            "Two lines"
        );
    }

    #[test]
    fn an_added_account_receives_at_its_address_and_the_aliases_it_is_given() {
        let mut connection = database();
        let mut new = new_account(1);
        new.address = "First.Last@Example.COM".parse().unwrap();
        let account = add(&mut connection, path(), new, Timestamp::now(), false).unwrap();
        assert_eq!(
            address_keys(&connection, account.id),
            ["first.last@example.com"]
        );
        let aliases: Vec<EmailAddress> = [
            "Alias@Example.com",
            "first.last@example.com",
            "Other@Example.org",
        ]
        .iter()
        .map(|alias| alias.parse().unwrap())
        .collect();
        assert_eq!(
            set_addresses(&mut connection, path(), account.id, &aliases).unwrap(),
            3
        );
        assert_eq!(
            address_keys(&connection, account.id),
            [
                "alias@example.com",
                "first.last@example.com",
                "other@example.org"
            ]
        );
        // Setting fewer aliases forgets the others; the account's own address always stays.
        assert_eq!(
            set_addresses(&mut connection, path(), account.id, &[]).unwrap(),
            1
        );
        assert_eq!(
            address_keys(&connection, account.id),
            ["first.last@example.com"]
        );
        let unknown = AccountId::random();
        assert!(matches!(
            set_addresses(&mut connection, path(), unknown, &[]).unwrap_err(),
            StoreError::NotFound { id } if id == unknown
        ));
        // Removing the account removes its addresses.
        remove(&mut connection, path(), account.id).unwrap();
        assert_eq!(address_keys(&connection, account.id), Vec::<String>::new());
    }

    #[test]
    fn only_a_hidden_accounts_mail_is_purged_and_in_chunks() {
        use crate::testing::{add_folders, add_messages, remote_folder, remote_message};
        let mut connection = database();
        let account = add(
            &mut connection,
            path(),
            new_account(1),
            Timestamp::now(),
            false,
        )
        .unwrap();
        let folder = add_folders(
            &mut connection,
            account.id,
            vec![remote_folder("inbox", my_mail_model::FolderRole::Inbox)],
        )[0];
        add_messages(
            &mut connection,
            folder,
            (0..25)
                .map(|n| remote_message(&format!("m{n}"), n))
                .collect(),
        );
        let messages = |connection: &Connection| -> i64 {
            connection
                .query_row("SELECT count(*) FROM messages", [], |row| row.get(0))
                .unwrap()
        };
        // Visible: nothing is purged.
        assert_eq!(
            purge_mail(&mut connection, path(), account.id, 10).unwrap(),
            0
        );
        assert_eq!(messages(&connection), 25);
        set_removal_pending(&mut connection, path(), account.id, true).unwrap();
        assert_eq!(
            purge_mail(&mut connection, path(), account.id, 10).unwrap(),
            10
        );
        assert_eq!(messages(&connection), 15);
        assert_eq!(
            purge_mail(&mut connection, path(), account.id, 10).unwrap(),
            10
        );
        assert_eq!(
            purge_mail(&mut connection, path(), account.id, 10).unwrap(),
            5
        );
        assert_eq!(
            purge_mail(&mut connection, path(), account.id, 10).unwrap(),
            0
        );
        assert_eq!(messages(&connection), 0);
        // The folders stay until the account goes.
        let folders: i64 = connection
            .query_row("SELECT count(*) FROM folders", [], |row| row.get(0))
            .unwrap();
        assert_eq!(folders, 1);
        assert_eq!(
            purge_mail(&mut connection, path(), AccountId::random(), 10).unwrap(),
            0
        );
    }

    #[test]
    fn email_addresses_are_stored_as_text() {
        let mut connection = database();
        let mut new = new_account(1);
        new.address = "First.Last@Example.COM".parse::<EmailAddress>().unwrap();
        add(&mut connection, path(), new, Timestamp::now(), false).unwrap();
        let stored: String = connection
            .query_row("SELECT address FROM accounts", [], |row| row.get(0))
            .unwrap();
        assert_eq!(stored, "First.Last@example.com");
    }
}
