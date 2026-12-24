//! Where each sync stands: the account's folder list (`folder_list_sync`) and each folder's
//! messages (`message_sync`) or those of the whole mailbox (`mailbox_sync`), on the store's thread.
//!
//! A sync runs in **rounds**. A round is one or more pages; each page is applied in one
//! transaction together with the cursor it ends at ([`DeltaCursor`]): `Next` while the server
//! says there is more, `Done` on the last page, whose link starts the next round. A round that is
//! interrupted (my-mail quits, the network goes) resumes from the saved `Next` link.
//!
//! A **full pass** is a round that starts from nothing: the first sync of a folder, or a sync the
//! server asked to start over (Graph answers `410 Gone` when a delta link expired). The server
//! then lists everything that exists, and only that; so a full pass keeps every row it sees (with
//! its id, so the interface's selection and whatever my-mail keeps about a message stay), and
//! when its last page arrives it deletes the rows it did not see. Each pass has a number from one
//! counter (`sync_passes`), every row records the pass that last wrote it (`sync_mark`), and the
//! end of a pass deletes the folder's rows marked with an older pass. The pass number survives a
//! crash with the cursor, so an interrupted full pass also resumes.
//!
//! **What the user changed** and the server does not have yet is safe from both: a page writes the
//! server's side of such a message beside what is shown, and the end of a pass has it asked for
//! instead of deleting it (`actions/overlay.rs`). A pass over a whole mailbox deletes nothing at all (`mailbox_sync.rs`).

use std::path::Path;

use my_mail_model::{DeltaCursor, DeltaLink, Timestamp};
use rusqlite::{Connection, OptionalExtension, params};

use crate::StoreError;

/// Where a sync stands, as the store last saved it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SyncState {
    /// Where the next page comes from; `None` when the next round starts from nothing (a full
    /// pass: never synced, or started over).
    pub cursor: Option<DeltaCursor>,
    /// Whether a full pass is under way: its pages are being applied and its last page will
    /// delete what the server no longer lists.
    pub full_pass: bool,
    /// When a round last finished (a `Done` cursor was saved).
    pub synced_at: Option<Timestamp>,
}

impl SyncState {
    /// Whether the rows describe a whole round: one finished at least once and no full pass is
    /// under way. Counts are then computed from the rows; before, the server's counts are shown.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        !self.full_pass && self.cursor.is_some()
    }
}

/// The kinds of sync whose state is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scope {
    /// An account's folder list, keyed by the account's id (text).
    FolderList,
    /// A folder's messages, keyed by the folder's id (integer).
    Messages,
    /// All messages of an account, keyed by its id (text).
    Mailbox,
}

/// Where the reading of each folder stands, as a table: `folder_id`, `cursor`, `pass`, `pass_open`, `answered`, one row for every folder.
/// It is where its mailbox stands when that is followed as a whole.
///
/// `answered` is the `sync_mark` of a message the server spoke of in an answer and not in a page. For a folder that is as good as the
/// pass. For a mailbox it is not, while a full pass is under way: the pass may begin only after the answer, and a deletion in between is
/// in no history. Unless the pass names the message, it is asked for once more.
pub(crate) const OF_FOLDERS: &str = "(SELECT x.id AS folder_id, \
     CASE WHEN b.account_id IS NULL THEN y.cursor ELSE b.cursor END AS cursor, \
     CASE WHEN b.account_id IS NULL THEN y.pass ELSE b.pass END AS pass, \
     CASE WHEN b.account_id IS NULL THEN y.pass_open ELSE b.pass_open END AS pass_open, \
     CASE WHEN b.account_id IS NULL THEN y.pass ELSE b.pass - b.pass_open END AS answered \
     FROM folders AS x LEFT JOIN mailbox_sync AS b ON b.account_id = x.account_id \
     LEFT JOIN message_sync AS y ON y.folder_id = x.id)";

impl Scope {
    const fn table(self) -> &'static str {
        match self {
            Self::FolderList => "folder_list_sync",
            Self::Messages => "message_sync",
            Self::Mailbox => "mailbox_sync",
        }
    }

    const fn key_column(self) -> &'static str {
        match self {
            Self::FolderList | Self::Mailbox => "account_id",
            Self::Messages => "folder_id",
        }
    }
}

/// The saved state of one sync, with its pass number.
#[derive(Debug, Clone)]
pub(crate) struct Row {
    pub(crate) state: SyncState,
    /// The number of the current full pass, or of the last one.
    pub(crate) pass: i64,
}

/// A sync state's columns as stored: cursor kind, cursor, pass, whether it is open, time.
type RawState = (Option<String>, Option<String>, i64, i64, Option<i64>);

/// Reads the state of the sync of `scope` keyed by `key`; `None` when it never ran.
pub(crate) fn read(
    connection: &Connection,
    path: &Path,
    scope: Scope,
    key: &dyn rusqlite::ToSql,
) -> Result<Option<Row>, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let table = scope.table();
    let raw: Option<RawState> = connection
        .prepare_cached(&format!(
            "SELECT cursor_kind, cursor, pass, pass_open, synced_at FROM {table} WHERE {} = ?1",
            scope.key_column()
        ))
        .map_err(sqlite)?
        .query_row([key], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })
        .optional()
        .map_err(sqlite)?;
    let Some((kind, cursor, pass, open, synced_at)) = raw else {
        return Ok(None);
    };
    let invalid = |column| StoreError::InvalidRow {
        path: path.to_path_buf(),
        table,
        column,
    };
    let cursor = match (kind.as_deref(), cursor) {
        (None, None) => None,
        (Some(kind), Some(link)) => {
            let link: DeltaLink = link.parse().map_err(|_| invalid("cursor"))?;
            match kind {
                "next" => Some(DeltaCursor::Next(link)),
                "done" => Some(DeltaCursor::Done(link)),
                _ => return Err(invalid("cursor_kind")),
            }
        }
        (None, Some(_)) => return Err(invalid("cursor_kind")),
        (Some(_), None) => return Err(invalid("cursor")),
    };
    let full_pass = match open {
        0 => false,
        1 => true,
        _ => return Err(invalid("pass_open")),
    };
    if pass < 0 {
        return Err(invalid("pass"));
    }
    Ok(Some(Row {
        state: SyncState {
            cursor,
            full_pass,
            synced_at: synced_at.map(Timestamp::from_unix_millis),
        },
        pass,
    }))
}

/// Writes the state of the sync of `scope` keyed by `key`.
fn write(
    connection: &Connection,
    path: &Path,
    scope: Scope,
    key: &dyn rusqlite::ToSql,
    row: &Row,
) -> Result<(), StoreError> {
    let (kind, link) = match &row.state.cursor {
        None => (None, None),
        Some(DeltaCursor::Next(link)) => (Some("next"), Some(link.as_str())),
        Some(DeltaCursor::Done(link)) => (Some("done"), Some(link.as_str())),
    };
    connection
        .prepare_cached(&format!(
            "INSERT INTO {table} ({key_column}, cursor_kind, cursor, pass, pass_open, synced_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT ({key_column}) DO UPDATE SET \
             cursor_kind = excluded.cursor_kind, cursor = excluded.cursor, pass = excluded.pass, \
             pass_open = excluded.pass_open, synced_at = excluded.synced_at",
            table = scope.table(),
            key_column = scope.key_column()
        ))
        .and_then(|mut statement| {
            statement.execute(params![
                key,
                kind,
                link,
                row.pass,
                i64::from(row.state.full_pass),
                row.state.synced_at.map(Timestamp::unix_millis)
            ])
        })
        .map_err(|error| StoreError::from_sqlite(path, error))?;
    Ok(())
}

/// A new pass number, higher than every one given before.
fn next_pass(connection: &Connection, path: &Path) -> Result<i64, StoreError> {
    connection
        .prepare_cached("UPDATE sync_passes SET last = last + 1 WHERE id = 1 RETURNING last")
        .map_err(|error| StoreError::from_sqlite(path, error))?
        .query_row([], |row| row.get(0))
        .map_err(|error| StoreError::from_sqlite(path, error))
}

/// Forgets where the sync of `scope` keyed by `key` stood and opens a full pass: the next page
/// starts from nothing, and the end of the pass deletes what it did not see.
pub(crate) fn restart(
    connection: &Connection,
    path: &Path,
    scope: Scope,
    key: &dyn rusqlite::ToSql,
) -> Result<(), StoreError> {
    let synced_at = read(connection, path, scope, key)?.and_then(|row| row.state.synced_at);
    let row = Row {
        state: SyncState {
            cursor: None,
            full_pass: true,
            synced_at,
        },
        pass: next_pass(connection, path)?,
    };
    write(connection, path, scope, key, &row)
}

/// Starts applying a page of the sync of `scope` keyed by `key`, inside the caller's
/// transaction, and returns the state with the pass the page's rows are marked with. A sync that
/// never ran, or that was not resumed from any cursor, opens a full pass here.
pub(crate) fn begin_page(
    connection: &Connection,
    path: &Path,
    scope: Scope,
    key: &dyn rusqlite::ToSql,
) -> Result<Row, StoreError> {
    match read(connection, path, scope, key)? {
        Some(row) if row.state.cursor.is_some() || row.state.full_pass => Ok(row),
        found => Ok(Row {
            state: SyncState {
                cursor: None,
                full_pass: true,
                synced_at: found.and_then(|row| row.state.synced_at),
            },
            pass: next_pass(connection, path)?,
        }),
    }
}

/// Ends applying a page: saves `cursor` and, when it ends a round, the time. Returns whether the
/// page ended a full pass, in which case the caller deletes the rows older than `row.pass` in the
/// same transaction.
pub(crate) fn end_page(
    connection: &Connection,
    path: &Path,
    scope: Scope,
    key: &dyn rusqlite::ToSql,
    mut row: Row,
    cursor: DeltaCursor,
    now: Timestamp,
) -> Result<bool, StoreError> {
    let ends_pass = row.state.full_pass && cursor.is_done();
    if cursor.is_done() {
        row.state.synced_at = Some(now);
        row.state.full_pass = false;
    }
    row.state.cursor = Some(cursor);
    write(connection, path, scope, key, &row)?;
    Ok(ends_pass)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema;

    const PATH: &str = "/data/my-mail/mail.db";

    fn database() -> Connection {
        let mut connection = Connection::open_in_memory().unwrap();
        schema::migrate(&mut connection, Path::new(PATH), schema::MIGRATIONS).unwrap();
        connection
            .execute_batch(
                "INSERT INTO accounts (id, kind, tenant_id, object_id, address, display_name, registration_client_id, \
                 registration_tenant_id, added_at, position, removal_pending, sorts_focused) \
                 VALUES ('00000000-0000-4000-8000-000000000001', \
                 'work_or_school', '11111111-2222-4333-8444-555555555555', \
                 '11111111-2222-4333-8444-555555555556', 'user@example.com', 'User', NULL, NULL, \
                 0, 0, 0, 1); \
                 INSERT INTO folders (id, account_id, server_id, name, role, unread_count, \
                 total_count, is_hidden) VALUES (1, '00000000-0000-4000-8000-000000000001', 'f', \
                 'F', 'regular', 0, 0, 0);",
            )
            .unwrap();
        connection
    }

    fn path() -> &'static Path {
        Path::new(PATH)
    }

    fn link(text: &str) -> DeltaLink {
        text.parse().unwrap()
    }

    #[test]
    fn a_first_sync_is_a_full_pass_that_ends_with_its_last_page() {
        let connection = database();
        assert!(
            read(&connection, path(), Scope::Messages, &1)
                .unwrap()
                .is_none()
        );
        let row = begin_page(&connection, path(), Scope::Messages, &1).unwrap();
        assert!(row.state.full_pass);
        assert_eq!(row.pass, 1);
        let ended = end_page(
            &connection,
            path(),
            Scope::Messages,
            &1,
            row,
            DeltaCursor::Next(link("next-1")),
            Timestamp::from_unix_millis(5),
        )
        .unwrap();
        assert!(!ended);
        let saved = read(&connection, path(), Scope::Messages, &1)
            .unwrap()
            .unwrap();
        assert_eq!(saved.state.cursor, Some(DeltaCursor::Next(link("next-1"))));
        assert!(saved.state.full_pass);
        assert!(!saved.state.is_complete());
        assert_eq!(saved.state.synced_at, None);
        // The second page continues the same pass.
        let row = begin_page(&connection, path(), Scope::Messages, &1).unwrap();
        assert_eq!(row.pass, 1);
        let ended = end_page(
            &connection,
            path(),
            Scope::Messages,
            &1,
            row,
            DeltaCursor::Done(link("delta-1")),
            Timestamp::from_unix_millis(9),
        )
        .unwrap();
        assert!(ended);
        let saved = read(&connection, path(), Scope::Messages, &1)
            .unwrap()
            .unwrap();
        assert_eq!(saved.state.cursor, Some(DeltaCursor::Done(link("delta-1"))));
        assert!(!saved.state.full_pass);
        assert!(saved.state.is_complete());
        assert_eq!(saved.state.synced_at, Some(Timestamp::from_unix_millis(9)));
    }

    #[test]
    fn an_incremental_round_never_ends_a_pass() {
        let connection = database();
        let row = begin_page(&connection, path(), Scope::Messages, &1).unwrap();
        end_page(
            &connection,
            path(),
            Scope::Messages,
            &1,
            row,
            DeltaCursor::Done(link("delta-1")),
            Timestamp::from_unix_millis(1),
        )
        .unwrap();
        for (cursor, at) in [
            (DeltaCursor::Next(link("next-2")), 2),
            (DeltaCursor::Done(link("delta-2")), 3),
        ] {
            let row = begin_page(&connection, path(), Scope::Messages, &1).unwrap();
            assert!(!row.state.full_pass);
            assert_eq!(row.pass, 1);
            let ended = end_page(
                &connection,
                path(),
                Scope::Messages,
                &1,
                row,
                cursor,
                Timestamp::from_unix_millis(at),
            )
            .unwrap();
            assert!(!ended);
        }
        let saved = read(&connection, path(), Scope::Messages, &1)
            .unwrap()
            .unwrap();
        assert_eq!(saved.state.synced_at, Some(Timestamp::from_unix_millis(3)));
        assert!(saved.state.is_complete());
    }

    #[test]
    fn a_restart_opens_a_new_pass_and_keeps_the_last_time() {
        let connection = database();
        let row = begin_page(
            &connection,
            path(),
            Scope::FolderList,
            &"00000000-0000-4000-8000-000000000001",
        )
        .unwrap();
        end_page(
            &connection,
            path(),
            Scope::FolderList,
            &"00000000-0000-4000-8000-000000000001",
            row,
            DeltaCursor::Done(link("delta")),
            Timestamp::from_unix_millis(4),
        )
        .unwrap();
        restart(
            &connection,
            path(),
            Scope::FolderList,
            &"00000000-0000-4000-8000-000000000001",
        )
        .unwrap();
        let saved = read(
            &connection,
            path(),
            Scope::FolderList,
            &"00000000-0000-4000-8000-000000000001",
        )
        .unwrap()
        .unwrap();
        assert_eq!(saved.state.cursor, None);
        assert!(saved.state.full_pass);
        assert_eq!(saved.pass, 2);
        assert_eq!(saved.state.synced_at, Some(Timestamp::from_unix_millis(4)));
        // Pass numbers come from one counter for every sync.
        let other = begin_page(&connection, path(), Scope::Messages, &1).unwrap();
        assert_eq!(other.pass, 3);
        // A restart with nothing saved before starts a pass too.
        restart(&connection, path(), Scope::Messages, &1).unwrap();
        let saved = read(&connection, path(), Scope::Messages, &1)
            .unwrap()
            .unwrap();
        assert_eq!(saved.pass, 4);
        assert_eq!(saved.state.synced_at, None);
    }

    #[test]
    fn hand_edited_states_are_invalid_rows() {
        let cases = [
            "UPDATE message_sync SET cursor_kind = 'later'",
            "UPDATE message_sync SET cursor = 'has space'",
            "UPDATE message_sync SET cursor_kind = NULL",
            "UPDATE message_sync SET cursor = NULL",
            "UPDATE message_sync SET pass_open = 2",
            "UPDATE message_sync SET pass = -1",
        ];
        let columns = [
            "cursor_kind",
            "cursor",
            "cursor_kind",
            "cursor",
            "pass_open",
            "pass",
        ];
        for (sql, column) in cases.into_iter().zip(columns) {
            let connection = database();
            let row = begin_page(&connection, path(), Scope::Messages, &1).unwrap();
            end_page(
                &connection,
                path(),
                Scope::Messages,
                &1,
                row,
                DeltaCursor::Done(link("delta")),
                Timestamp::from_unix_millis(1),
            )
            .unwrap();
            connection
                .execute_batch("PRAGMA ignore_check_constraints = ON")
                .unwrap();
            connection.execute_batch(sql).unwrap();
            let error = read(&connection, path(), Scope::Messages, &1).unwrap_err();
            assert!(
                matches!(error, StoreError::InvalidRow { table: "message_sync", column: c, .. } if c == column),
                "{sql}: {error:?}"
            );
        }
    }
}
