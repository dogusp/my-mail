//! The `accounts` table: reading and writing accounts, on the store's thread.
//!
//! The positions of `n` accounts are always `0..n`: adding appends, removing closes the gap,
//! reordering assigns them anew. Every change is one write transaction, taken at its start
//! (`BEGIN IMMEDIATE`), so a check and the write that depends on it see the same accounts even
//! when another process writes too.

use std::collections::HashSet;
use std::path::Path;

use my_mail_model::{
    Account, AccountId, AccountKind, AppRegistration, DisplayName, IdentityKey, NewAccount,
    Timestamp,
};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};

use crate::StoreError;

const TABLE: &str = "accounts";

const SELECT: &str = "SELECT id, kind, tenant_id, object_id, address, display_name, \
     registration_client_id, registration_tenant_id, added_at, position, removal_pending \
     FROM accounts";

/// The order the list is read in. Positions are unique; the rest only makes the order total
/// should a hand-edited file ever repeat one.
const ORDER: &str = " ORDER BY position, added_at, id";

/// An `accounts` row as SQLite returns it, before its values are checked.
struct RawRow {
    id: String,
    kind: String,
    tenant_id: String,
    object_id: String,
    address: String,
    display_name: String,
    registration_client_id: Option<String>,
    registration_tenant_id: Option<String>,
    added_at: i64,
    position: i64,
    removal_pending: i64,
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
        })
    }

    fn into_account(self, path: &Path) -> Result<Account, StoreError> {
        let invalid = |column| StoreError::InvalidRow {
            path: path.to_path_buf(),
            table: TABLE,
            column,
        };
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
        let identity = IdentityKey {
            tenant_id: self.tenant_id.parse().map_err(|_| invalid("tenant_id"))?,
            object_id: self.object_id.parse().map_err(|_| invalid("object_id"))?,
        };
        // The kind follows from the tenant; a row that says otherwise was not written by us.
        if kind_from_column(&self.kind) != Some(identity.kind()) {
            return Err(invalid("kind"));
        }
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
            added_at: Timestamp::from_unix_millis(self.added_at),
            position: u32::try_from(self.position).map_err(|_| invalid("position"))?,
            removal_pending,
        })
    }
}

fn kind_to_column(kind: AccountKind) -> &'static str {
    match kind {
        AccountKind::WorkOrSchool => "work_or_school",
        AccountKind::Personal => "personal",
    }
}

fn kind_from_column(text: &str) -> Option<AccountKind> {
    match text {
        "work_or_school" => Some(AccountKind::WorkOrSchool),
        "personal" => Some(AccountKind::Personal),
        _ => None,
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

/// Runs `write` with `synchronous = FULL` on the connection, then goes back to `NORMAL`.
///
/// The writes that decide whether an account exists or is being removed (adding it, marking or
/// unmarking its removal, deleting it) go together with a keyring write outside the database. In
/// WAL mode with `NORMAL`, a power cut may undo the last commits, which would separate the two: an
/// account confirmed after its refresh token was saved could come back hidden, or a removal could
/// come back after its keyring entry was deleted. `FULL` syncs the log at the commit, so what the
/// caller was told is on the disk before it touches the keyring. A failure to go back to
/// `NORMAL` is ignored: the connection then stays safer than needed, and the next durable write
/// sets it again.
fn durably<T>(
    connection: &mut Connection,
    path: &Path,
    write: impl FnOnce(&mut Connection) -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    connection
        .pragma_update(None, "synchronous", "FULL")
        .map_err(|error| StoreError::from_sqlite(path, error))?;
    #[cfg(test)]
    record_synchronous(connection);
    let result = write(connection);
    let _ = connection.pragma_update(None, "synchronous", "NORMAL");
    result
}

#[cfg(test)]
thread_local! {
    /// The `synchronous` setting the last durable write on this thread ran with.
    static SYNCHRONOUS: std::cell::Cell<Option<i64>> = const { std::cell::Cell::new(None) };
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

/// Every account, in the user's order.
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
    rows.into_iter().map(|row| row.into_account(path)).collect()
}

/// The account with `id`, if there is one.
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
    let existing: Option<String> = transaction
        .prepare_cached("SELECT id FROM accounts WHERE tenant_id = ?1 AND object_id = ?2")
        .map_err(sqlite)?
        .query_row(
            params![
                new.identity.tenant_id.to_string(),
                new.identity.object_id.to_string()
            ],
            |row| row.get(0),
        )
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
        identity: new.identity,
        address: new.address,
        display_name: new.display_name,
        registration: new.registration,
        added_at,
        position,
        removal_pending: pending,
    };
    let (client_id, client_tenant_id) = registration_columns(account.registration);
    transaction
        .prepare_cached(
            "INSERT INTO accounts (id, kind, tenant_id, object_id, address, display_name, \
             registration_client_id, registration_tenant_id, added_at, position, \
             removal_pending) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        )
        .map_err(sqlite)?
        .execute(params![
            account.id.to_string(),
            kind_to_column(account.kind()),
            account.identity.tenant_id.to_string(),
            account.identity.object_id.to_string(),
            account.address.as_str(),
            account.display_name.as_str(),
            client_id,
            client_tenant_id,
            account.added_at.unix_millis(),
            account.position,
            i64::from(account.removal_pending),
        ])
        .map_err(sqlite)?;
    transaction.commit().map_err(sqlite)?;
    Ok(account)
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
        .prepare_cached("UPDATE accounts SET display_name = ?2 WHERE id = ?1")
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
        let account = require(&transaction, path, id)?;
        transaction.commit().map_err(sqlite)?;
        Ok(account)
    })
}

/// Puts the accounts in the order of `order`, which must name every account exactly once.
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
    set_positions(&transaction, path, order)?;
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
    transaction
        .prepare_cached("DELETE FROM accounts WHERE id = ?1")
        .map_err(sqlite)?
        .execute([id.to_string()])
        .map_err(sqlite)?;
    let remaining: Vec<AccountId> = list(&transaction, path)?
        .into_iter()
        .map(|account| account.id)
        .collect();
    set_positions(&transaction, path, &remaining)?;
    transaction.commit().map_err(sqlite)?;
    Ok(removed)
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
    use my_mail_model::{ClientId, EmailAddress, ObjectId, TenantId};

    use super::*;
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
        NewAccount {
            identity: IdentityKey {
                tenant_id: "11111111-2222-4333-8444-555555555555".parse().unwrap(),
                object_id: ObjectId::from_bytes(bytes).unwrap(),
            },
            address: format!("user{object}@example.com").parse().unwrap(),
            display_name: DisplayName::new(&format!("User {object}")),
            registration: AppRegistration::MyMail,
        }
    }

    fn path() -> &'static Path {
        Path::new(PATH)
    }

    #[test]
    fn kinds_have_stable_names() {
        for kind in [AccountKind::WorkOrSchool, AccountKind::Personal] {
            assert_eq!(kind_from_column(kind_to_column(kind)), Some(kind));
        }
        assert_eq!(kind_from_column("Personal"), None);
        assert_eq!(kind_from_column(""), None);
    }

    #[test]
    fn every_field_is_stored_and_read_back() {
        let mut connection = database();
        let mut new = new_account(1);
        new.identity.tenant_id = TenantId::PERSONAL_ACCOUNTS;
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

    /// Writes a row directly, bypassing the checks of `add`, as a hand-edited file would.
    fn insert_raw(connection: &Connection, column: &str, value: &dyn rusqlite::ToSql) {
        connection
            .execute(
                "INSERT INTO accounts VALUES ('00000000-0000-4000-8000-000000000001', \
                 'work_or_school', '11111111-2222-4333-8444-555555555555', \
                 '11111111-2222-4333-8444-555555555556', 'user@example.com', 'User', NULL, NULL, \
                 0, 0, 0)",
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
        let cases: [(&str, &dyn rusqlite::ToSql); 12] = [
            ("id", &guid_like),
            ("kind", &"robot"),
            // A kind the tenant contradicts.
            ("kind", &"personal"),
            ("removal_pending", &2_i64),
            ("removal_pending", &-1_i64),
            ("tenant_id", &guid_like),
            ("object_id", &guid_like),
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
        };
        let error = add(&mut connection, path(), new, Timestamp::now(), false).unwrap_err();
        assert!(
            matches!(error, StoreError::InvalidRow { column: "id", .. }),
            "{error:?}"
        );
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
