//! Opening the database: the file, the connection's settings, and the schema.

use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use rusqlite::config::DbConfig;
use rusqlite::{Connection, Error, ErrorCode, MAIN_DB, OpenFlags};
use tracing::{debug, warn};

use crate::files::{self, DataDirectory};
use crate::{StoreError, schema};

/// How long a statement waits for another process's lock before it fails with
/// [`StoreError::Busy`]. Writes are short; five seconds only passes when something is wrong.
pub(crate) const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// How many prepared statements the connection keeps.
const STATEMENT_CACHE: usize = 256;

/// Opens (creating if needed) the database in `directory` and brings its schema to the version
/// of `migrations`.
///
/// Settings, every connection:
/// - WAL journal: readers never wait for the writer, and a write is one append to the log;
/// - `synchronous = NORMAL`: in WAL mode this never corrupts the database; a power cut may lose
///   the last transactions. That is right only for what the server can be asked for again (the pages of
///   a sync and its answers) and for small choices of how things are shown. What nobody else could say
///   again runs with `FULL` (`accounts::durably`), and is on the disk when it returns: what the
///   user did and what is about to be sent (`Store::durable_step`, `answers.rs`, `replies.rs`), what is
///   being written (`writing.rs`), and the account writes that go with a keyring write;
/// - foreign keys enforced (SQLite leaves them off by default);
/// - a busy timeout ([`BUSY_TIMEOUT`]);
/// - SQLite's defensive mode and an untrusted schema: the database cannot be damaged through SQL
///   and functions in the schema cannot run with side effects.
pub(crate) fn open(
    directory: &Path,
    migrations: &[&str],
) -> Result<(Connection, DataDirectory), StoreError> {
    let data = files::prepare(directory)?;
    let path = data.given_database();
    // Never the path: it names the user's home folder.
    debug!("opening the mail database");
    let sqlite = |error| StoreError::from_sqlite(&path, error);

    // No URI parsing (a path is a path), no SQLite mutexes (the connection has one thread), and
    // no symbolic link for the database (`files::prepare` refused one; this keeps SQLite from
    // following one put there since; it refuses one anywhere in the path, so it is given the resolved
    // one).
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let mut connection = connect(&data, flags)?;
    if connection.is_readonly(MAIN_DB).map_err(sqlite)? {
        return Err(StoreError::ReadOnly {
            source: "SQLite could open the database only for reading".into(),
            path,
        });
    }
    connection.busy_timeout(BUSY_TIMEOUT).map_err(sqlite)?;
    // The message list prepares one statement per kind of view (scope, filter, sort, grouping);
    // the cache keeps them all, so moving between lists never compiles a query again.
    connection.set_prepared_statement_cache_capacity(STATEMENT_CACHE);
    connection
        .set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)
        .map_err(sqlite)?;
    connection
        .set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)
        .map_err(sqlite)?;
    connection
        .pragma_update(None, "foreign_keys", true)
        .map_err(sqlite)?;

    // Whose file is it? Asked before anything is written, so a file that is not ours, or is
    // newer than this build, is left exactly as it was. The header is read in one read
    // transaction, so another process creating the database at the same moment is seen either
    // before or after its first migration, never half-way (its mark without its version).
    let latest = u32::try_from(migrations.len()).unwrap_or(u32::MAX);
    {
        let snapshot = connection.transaction().map_err(sqlite)?;
        schema::recognise(&snapshot, &path, latest)?;
        snapshot.rollback().map_err(sqlite)?;
    }

    let mode = switch_to_wal(&connection).map_err(sqlite)?;
    if !is_wal(&mode) {
        // Some file systems (a few network ones) cannot share the WAL index. The rollback journal
        // SQLite keeps instead is just as safe, only slower; refusing to start would help nobody.
        warn!(mode = %mode, "the mail database cannot use a write-ahead log here");
    }
    connection
        .pragma_update(None, "synchronous", "NORMAL")
        .map_err(sqlite)?;

    let version = schema::migrate(&mut connection, &path, migrations)?;
    debug!(version, "the mail database is open");
    Ok((connection, data))
}

/// Opens the database in `data`. rusqlite adds the path it was given to SQLite's words: that is the resolved
/// one, which no error names, so the words are left out and the code says what it was.
fn connect(data: &DataDirectory, flags: OpenFlags) -> Result<Connection, StoreError> {
    Connection::open_with_flags(data.database(), flags).map_err(|error| {
        let error = match error {
            Error::SqliteFailure(code, _) => Error::SqliteFailure(code, None),
            other => other,
        };
        StoreError::from_sqlite(&data.given_database(), error)
    })
}

/// Opens the database in `data`, which [`open`] has made ready, a second time and only for reading:
/// searches run beside everything else on it.
pub(crate) fn open_to_read(data: &DataDirectory) -> Result<Connection, StoreError> {
    let path = data.given_database();
    let sqlite = |error| StoreError::from_sqlite(&path, error);
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let connection = connect(data, flags)?;
    connection.busy_timeout(BUSY_TIMEOUT).map_err(sqlite)?;
    connection
        .set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)
        .map_err(sqlite)?;
    connection
        .set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)
        .map_err(sqlite)?;
    Ok(connection)
}

/// How long to wait before asking again for the lock the switch to WAL needs.
const WAL_RETRY_INTERVAL: Duration = Duration::from_millis(10);

/// Puts the database in WAL mode (a lasting property of the file) and returns the mode SQLite
/// reports.
///
/// Switching a new database to WAL needs an exclusive lock, and SQLite answers "busy" at once
/// rather than calling the busy handler while another connection reads it, which happens when
/// two processes create the database at the same moment. So the switch is retried here, for as
/// long as the busy timeout allows. A database already in WAL mode needs no lock.
fn switch_to_wal(connection: &Connection) -> rusqlite::Result<String> {
    let started = Instant::now();
    loop {
        match connection.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0)) {
            Err(error)
                if error.sqlite_error_code() == Some(ErrorCode::DatabaseBusy)
                    && started.elapsed() < BUSY_TIMEOUT =>
            {
                thread::sleep(WAL_RETRY_INTERVAL);
            }
            result => return result,
        }
    }
}

/// Whether SQLite answered a request for WAL mode with WAL mode.
fn is_wal(mode: &str) -> bool {
    mode.eq_ignore_ascii_case("wal")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_wal_is_wal() {
        assert!(is_wal("wal"));
        assert!(is_wal("WAL"));
        assert!(!is_wal("delete"));
        assert!(!is_wal("memory"));
        assert!(!is_wal(""));
    }

    #[test]
    fn a_new_database_has_every_setting() {
        let directory = tempfile::tempdir().unwrap();
        let (connection, data) = open(directory.path(), schema::MIGRATIONS).unwrap();
        assert_eq!(data.given_database(), directory.path().join("mail.db"));
        let text = |pragma: &str| -> String {
            connection
                .pragma_query_value(None, pragma, |row| row.get::<_, rusqlite::types::Value>(0))
                .map(|value| format!("{value:?}"))
                .unwrap()
        };
        assert_eq!(text("journal_mode"), "Text(\"wal\")");
        // NORMAL is 1.
        assert_eq!(text("synchronous"), "Integer(1)");
        assert_eq!(text("foreign_keys"), "Integer(1)");
        assert_eq!(text("busy_timeout"), "Integer(5000)");
        assert_eq!(text("trusted_schema"), "Integer(0)");
        assert_eq!(
            text("user_version"),
            format!("Integer({})", schema::SCHEMA_VERSION)
        );
        assert!(
            connection
                .db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE)
                .unwrap()
        );
        // Defensive mode refuses what could corrupt the file: the schema stays as it was.
        let count = || -> i64 {
            connection
                .query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get(0))
                .unwrap()
        };
        let before = count();
        assert!(before > 0);
        let refused = connection
            .execute_batch("PRAGMA writable_schema = ON; DELETE FROM sqlite_schema;")
            .unwrap_err();
        assert!(
            refused.to_string().contains("may not be modified"),
            "{refused}"
        );
        assert_eq!(count(), before);
    }

    #[test]
    fn an_open_that_fails_does_not_say_where_a_link_leads() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("private-disk")).unwrap();
        let given = root.path().join("given");
        std::os::unix::fs::symlink("private-disk", &given).unwrap();
        let data = DataDirectory::resolve(&given).unwrap();
        // There is no database, and a reader makes none.
        let error = open_to_read(&data).unwrap_err();
        assert_eq!(error.path(), Some(given.join("mail.db").as_path()));
        assert!(matches!(error, StoreError::Sqlite { .. }), "{error:?}");
        assert!(!format!("{error:?}").contains("private-disk"), "{error:?}");
    }

    #[test]
    fn a_wal_database_from_before_stays_wal_and_settings_reapply() {
        let directory = tempfile::tempdir().unwrap();
        drop(open(directory.path(), schema::MIGRATIONS).unwrap());
        let (connection, _) = open(directory.path(), schema::MIGRATIONS).unwrap();
        let foreign_keys: i64 = connection
            .pragma_query_value(None, "foreign_keys", |row| row.get(0))
            .unwrap();
        assert_eq!(foreign_keys, 1);
    }
}
