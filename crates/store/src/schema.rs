//! The database's schema: numbered migrations, and how a file is recognised as my-mail's.
//!
//! The schema version is SQLite's `user_version`: 0 for a new file, `n` after migration `n`.
//! Migrations only ever add: a released migration is never edited, a change is a new migration.
//! Each runs in its own transaction together with the version it sets, so a failure leaves the
//! database at the previous version and a crash never leaves half a migration behind. A database
//! whose version is newer than this build knows is refused without being touched.
//!
//! The first migration also sets SQLite's `application_id` to [`APPLICATION_ID`], which marks the
//! file as my-mail's; a database with another application id, or another program's tables, is
//! never migrated (it is reported as [`StoreError::NotMyMail`]).

use std::path::Path;

use rusqlite::{Connection, TransactionBehavior};
use tracing::info;

use crate::StoreError;

/// my-mail's mark in the database header: "myML" in ASCII.
pub const APPLICATION_ID: i32 = 0x6d79_4d4c;

/// The migrations, in order: the first brings version 0 to 1, the n-th n-1 to n.
pub(crate) const MIGRATIONS: &[&str] = &[
    // 1 (M1): the accounts. No secrets, ever: refresh tokens live in the system keyring under the
    // account's identity (`<object_id>.<tenant_id>`). The folders and messages of M2 reference
    // `accounts(id)` with `ON DELETE CASCADE`, so removing an account removes its mail.
    //
    // `kind` is what `tenant_id` says (personal exactly for Microsoft's directory of personal
    // accounts), so no row can claim the wrong kind. `removal_pending` is 1 from the moment the
    // user removes the account until its removal is final (the undo window, and a crash in it):
    // the account is hidden meanwhile and keeps its position, so Undo puts it back where it was.
    "CREATE TABLE accounts (
        id                     TEXT    NOT NULL PRIMARY KEY CHECK (length(id) = 36),
        kind                   TEXT    NOT NULL CHECK (kind IN ('work_or_school', 'personal')),
        tenant_id              TEXT    NOT NULL CHECK (length(tenant_id) = 36),
        object_id              TEXT    NOT NULL CHECK (length(object_id) = 36),
        address                TEXT    NOT NULL CHECK (address <> ''),
        display_name           TEXT    NOT NULL,
        registration_client_id TEXT    CHECK (length(registration_client_id) = 36),
        registration_tenant_id TEXT    CHECK (length(registration_tenant_id) = 36),
        added_at               INTEGER NOT NULL,
        position               INTEGER NOT NULL CHECK (position >= 0),
        removal_pending        INTEGER NOT NULL DEFAULT 0 CHECK (removal_pending IN (0, 1)),
        UNIQUE (tenant_id, object_id),
        CHECK ((registration_client_id IS NULL) = (registration_tenant_id IS NULL)),
        CHECK ((kind = 'personal') = (tenant_id = '9188040d-6c67-4c5b-b112-36a304b66dad'))
    ) STRICT;",
];

/// The schema version this build creates and understands.
pub const SCHEMA_VERSION: u32 = 1;

const _: () = assert!(MIGRATIONS.len() == SCHEMA_VERSION as usize);

/// What a database file is, by its header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Recognised {
    /// An empty database, which becomes my-mail's.
    New,
    /// my-mail's database at this schema version (1 or later, at most what this build knows).
    MyMail(u32),
}

/// Reads the header of the database and says whose it is, without changing anything.
pub(crate) fn recognise(
    connection: &Connection,
    path: &Path,
    latest: u32,
) -> Result<Recognised, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let application_id: i32 = connection
        .pragma_query_value(None, "application_id", |row| row.get(0))
        .map_err(sqlite)?;
    let version: i32 = connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(sqlite)?;
    match (application_id, version) {
        (0 | APPLICATION_ID, 0) => {
            let objects: i64 = connection
                .query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get(0))
                .map_err(sqlite)?;
            if objects == 0 {
                Ok(Recognised::New)
            } else {
                Err(StoreError::NotMyMail {
                    path: path.to_path_buf(),
                })
            }
        }
        (APPLICATION_ID, version) => match u32::try_from(version) {
            Ok(version) if version <= latest => Ok(Recognised::MyMail(version)),
            Ok(found) => Err(StoreError::TooNew {
                path: path.to_path_buf(),
                found,
                supported: latest,
            }),
            Err(_) => Err(StoreError::NotMyMail {
                path: path.to_path_buf(),
            }),
        },
        _ => Err(StoreError::NotMyMail {
            path: path.to_path_buf(),
        }),
    }
}

/// Brings the database to the last version of `migrations` and returns that version.
///
/// Each step reads the version again inside its own write transaction, so two processes
/// opening the same database at once never run a migration twice.
pub(crate) fn migrate(
    connection: &mut Connection,
    path: &Path,
    migrations: &[&str],
) -> Result<u32, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let latest = u32::try_from(migrations.len()).unwrap_or(u32::MAX);
    loop {
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sqlite)?;
        let current = match recognise(&transaction, path, latest)? {
            Recognised::New => 0,
            Recognised::MyMail(version) => version,
        };
        // `current <= latest`, which `recognise` checked; equal means done.
        let Some(sql) = usize::try_from(current)
            .ok()
            .and_then(|index| migrations.get(index))
        else {
            return Ok(current);
        };
        let next = current + 1;
        info!(from = current, to = next, "migrating the mail database");
        transaction.execute_batch(sql).map_err(sqlite)?;
        if current == 0 {
            transaction
                .pragma_update(None, "application_id", APPLICATION_ID)
                .map_err(sqlite)?;
        }
        transaction
            .pragma_update(None, "user_version", next)
            .map_err(sqlite)?;
        transaction.commit().map_err(sqlite)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory() -> Connection {
        Connection::open_in_memory().unwrap()
    }

    fn version(connection: &Connection) -> i32 {
        connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap()
    }

    fn tables(connection: &Connection) -> Vec<String> {
        let mut statement = connection
            .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name")
            .unwrap();
        statement
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    const PATH: &str = "/data/my-mail/mail.db";

    /// Three steps that each leave a trace, to check that every step runs once and in order.
    const STEPS: &[&str] = &[
        "CREATE TABLE one (value TEXT NOT NULL) STRICT; INSERT INTO one VALUES ('v1');",
        "CREATE TABLE two (value TEXT NOT NULL) STRICT; INSERT INTO one VALUES ('v2');",
        "ALTER TABLE two ADD COLUMN extra INTEGER; INSERT INTO one VALUES ('v3');",
    ];

    fn trace(connection: &Connection) -> Vec<String> {
        let mut statement = connection
            .prepare("SELECT value FROM one ORDER BY rowid")
            .unwrap();
        statement
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    #[test]
    fn a_new_database_gets_every_migration_and_the_mark() {
        let mut connection = memory();
        assert_eq!(
            recognise(&connection, Path::new(PATH), 3).unwrap(),
            Recognised::New
        );
        assert_eq!(migrate(&mut connection, Path::new(PATH), STEPS).unwrap(), 3);
        assert_eq!(version(&connection), 3);
        assert_eq!(trace(&connection), ["v1", "v2", "v3"]);
        let application_id: i32 = connection
            .pragma_query_value(None, "application_id", |row| row.get(0))
            .unwrap();
        assert_eq!(application_id, APPLICATION_ID);
        assert_eq!(
            recognise(&connection, Path::new(PATH), 3).unwrap(),
            Recognised::MyMail(3)
        );
    }

    #[test]
    fn every_older_version_is_brought_up_to_date() {
        for start in 0..=STEPS.len() {
            let mut connection = memory();
            assert_eq!(
                migrate(&mut connection, Path::new(PATH), &STEPS[..start]).unwrap(),
                u32::try_from(start).unwrap()
            );
            assert_eq!(migrate(&mut connection, Path::new(PATH), STEPS).unwrap(), 3);
            assert_eq!(trace(&connection), ["v1", "v2", "v3"], "from {start}");
        }
    }

    #[test]
    fn migrating_an_up_to_date_database_changes_nothing() {
        let mut connection = memory();
        migrate(&mut connection, Path::new(PATH), STEPS).unwrap();
        assert_eq!(migrate(&mut connection, Path::new(PATH), STEPS).unwrap(), 3);
        assert_eq!(trace(&connection), ["v1", "v2", "v3"]);
    }

    #[test]
    fn a_failing_migration_leaves_the_previous_version_whole() {
        let mut connection = memory();
        let broken: &[&str] = &[
            STEPS[0],
            "CREATE TABLE two (value TEXT) STRICT; INSERT INTO one VALUES ('v2'); NOT SQL;",
        ];
        let error = migrate(&mut connection, Path::new(PATH), broken).unwrap_err();
        assert!(matches!(error, StoreError::Sqlite { .. }), "{error:?}");
        assert_eq!(version(&connection), 1);
        assert_eq!(tables(&connection), ["one"]);
        assert_eq!(trace(&connection), ["v1"]);
    }

    #[test]
    fn a_newer_database_is_refused_and_left_alone() {
        let mut connection = memory();
        migrate(&mut connection, Path::new(PATH), STEPS).unwrap();
        let error = migrate(&mut connection, Path::new(PATH), &STEPS[..1]).unwrap_err();
        assert!(
            matches!(&error, StoreError::TooNew { path, found: 3, supported: 1 } if path == Path::new(PATH)),
            "{error:?}"
        );
        assert_eq!(version(&connection), 3);
        assert_eq!(trace(&connection), ["v1", "v2", "v3"]);
    }

    #[test]
    fn other_programs_databases_are_not_mine() {
        let setups = [
            // Another program's tables, no marks.
            "CREATE TABLE contacts (name TEXT);",
            // Another program's application id.
            "PRAGMA application_id = 1234;",
            // Our mark with a version we never write.
            "PRAGMA application_id = 1836666188; PRAGMA user_version = -1;",
            // A version without our mark.
            "PRAGMA user_version = 1;",
            // Our mark at version 0, but with tables.
            "PRAGMA application_id = 1836666188; CREATE TABLE accounts (id TEXT);",
        ];
        assert_eq!(APPLICATION_ID, 1_836_666_188);
        for setup in setups {
            let mut connection = memory();
            connection.execute_batch(setup).unwrap();
            let error = migrate(&mut connection, Path::new(PATH), MIGRATIONS).unwrap_err();
            assert!(
                matches!(error, StoreError::NotMyMail { .. }),
                "{setup}: {error:?}"
            );
        }
    }

    #[test]
    fn our_mark_on_an_empty_database_counts_as_new() {
        let connection = memory();
        connection
            .pragma_update(None, "application_id", APPLICATION_ID)
            .unwrap();
        assert_eq!(
            recognise(&connection, Path::new(PATH), 1).unwrap(),
            Recognised::New
        );
    }

    #[test]
    fn the_real_migrations_build_the_accounts_table() {
        let mut connection = memory();
        assert_eq!(
            migrate(&mut connection, Path::new(PATH), MIGRATIONS).unwrap(),
            SCHEMA_VERSION
        );
        assert_eq!(tables(&connection), ["accounts"]);
    }

    #[test]
    fn the_schema_has_no_place_for_secrets() {
        let mut connection = memory();
        migrate(&mut connection, Path::new(PATH), MIGRATIONS).unwrap();
        let forbidden = [
            "token",
            "secret",
            "password",
            "passwd",
            "credential",
            "cookie",
        ];
        let mut columns_seen = 0;
        for table in tables(&connection) {
            let mut statement = connection
                .prepare("SELECT name FROM pragma_table_info(?1)")
                .unwrap();
            let columns: Vec<String> = statement
                .query_map([&table], |row| row.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            for column in columns {
                columns_seen += 1;
                let lower = column.to_lowercase();
                for word in forbidden {
                    assert!(
                        !lower.contains(word),
                        "{table}.{column} looks like it holds a secret"
                    );
                }
            }
            let lower = table.to_lowercase();
            for word in forbidden {
                assert!(
                    !lower.contains(word),
                    "table {table} looks like it holds secrets"
                );
            }
        }
        assert!(
            columns_seen >= 10,
            "the check saw the columns ({columns_seen})"
        );
    }
}
