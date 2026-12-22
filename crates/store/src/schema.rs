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
    // 2 (M2): folders, the message list, and where each sync stands. Every row hangs off its
    // account (`ON DELETE CASCADE`), so finishing an account's removal deletes its folders, its
    // messages, their recipients and its sync state in the same transaction.
    //
    // Our ids are `INTEGER PRIMARY KEY AUTOINCREMENT`: compact keys for the indexes, and never
    // reused, so an id the interface still holds can never name another message. Enumerations are
    // small integers (their meaning is in `folders.rs` and `messages.rs`), so the indexes that
    // carry them stay small. `sync_mark` is the full sync pass that last saw the row (see
    // `sync.rs`): a pass that ends deletes what it did not see.
    //
    // `account_addresses` holds the account's own addresses in ASCII lower case (the address
    // and any alias the sync learns), which the "To me" filter looks for among `recipients`.
    // `messages.size` is -1 when the server did not say.
    //
    // The indexes serve the list's queries (`list.rs`), each walked in order so a window never
    // reads more than it shows: by date (carrying the filter columns, so filtering a window reads
    // the index alone), by conversation (a conversation's newest message, its counts), unread
    // messages, by sender, by subject, by size, and flagged messages across folders.
    "CREATE TABLE account_addresses (
        account_id  TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        address_key TEXT NOT NULL CHECK (address_key <> ''),
        PRIMARY KEY (account_id, address_key)
    ) STRICT, WITHOUT ROWID;
    INSERT INTO account_addresses (account_id, address_key) SELECT id, lower(address) FROM accounts;

    CREATE TABLE folders (
        id               INTEGER PRIMARY KEY AUTOINCREMENT,
        account_id       TEXT    NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        server_id        TEXT    NOT NULL CHECK (length(server_id) BETWEEN 1 AND 1024),
        parent_server_id TEXT    CHECK (length(parent_server_id) BETWEEN 1 AND 1024),
        name             TEXT    NOT NULL,
        role             TEXT    NOT NULL CHECK (role IN ('inbox', 'drafts', 'sent_items',
                                     'deleted_items', 'junk_email', 'archive', 'regular')),
        unread_count     INTEGER NOT NULL CHECK (unread_count >= 0),
        total_count      INTEGER NOT NULL CHECK (total_count >= 0),
        is_hidden        INTEGER NOT NULL CHECK (is_hidden IN (0, 1)),
        sync_mark        INTEGER NOT NULL DEFAULT 0,
        UNIQUE (account_id, server_id)
    ) STRICT;
    CREATE UNIQUE INDEX folders_by_role ON folders (account_id, role) WHERE role <> 'regular';

    CREATE TABLE messages (
        id                INTEGER PRIMARY KEY AUTOINCREMENT,
        account_id        TEXT    NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        folder_id         INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
        server_id         TEXT    NOT NULL CHECK (length(server_id) BETWEEN 1 AND 1024),
        conversation_id   TEXT    CHECK (length(conversation_id) BETWEEN 1 AND 1024),
        from_name         TEXT,
        from_address      TEXT,
        sender_name       TEXT,
        sender_address    TEXT,
        subject           TEXT    NOT NULL,
        preview           TEXT    NOT NULL,
        correspondent_key TEXT    NOT NULL,
        subject_key       TEXT    NOT NULL,
        received_at       INTEGER NOT NULL,
        sent_at           INTEGER,
        is_read           INTEGER NOT NULL CHECK (is_read IN (0, 1)),
        is_draft          INTEGER NOT NULL CHECK (is_draft IN (0, 1)),
        flag              INTEGER NOT NULL CHECK (flag IN (0, 1, 2)),
        importance        INTEGER NOT NULL CHECK (importance IN (0, 1, 2)),
        has_attachments   INTEGER NOT NULL CHECK (has_attachments IN (0, 1)),
        meeting           INTEGER CHECK (meeting IN (0, 1, 2)),
        classification    INTEGER NOT NULL CHECK (classification IN (0, 1)),
        size              INTEGER NOT NULL CHECK (size >= -1),
        sync_mark         INTEGER NOT NULL DEFAULT 0,
        UNIQUE (account_id, server_id),
        CHECK ((from_name IS NULL) = (from_address IS NULL)),
        CHECK ((sender_name IS NULL) = (sender_address IS NULL))
    ) STRICT;
    CREATE INDEX messages_by_date ON messages (folder_id, received_at, id, conversation_id,
        is_read, flag, has_attachments, classification);
    CREATE INDEX messages_by_conversation ON messages (folder_id, conversation_id, received_at, id,
        is_read, flag, has_attachments, classification);
    CREATE INDEX messages_unread ON messages (folder_id, received_at, id, conversation_id,
        classification) WHERE is_read = 0;
    CREATE INDEX messages_by_correspondent ON messages (folder_id, correspondent_key,
        received_at DESC, id DESC);
    CREATE INDEX messages_by_subject ON messages (folder_id, subject_key, received_at DESC,
        id DESC);
    CREATE INDEX messages_by_size ON messages (folder_id, size, received_at, id);
    CREATE INDEX messages_flagged ON messages (received_at, id, folder_id, conversation_id,
        is_read, has_attachments, classification) WHERE flag = 1;

    CREATE TABLE recipients (
        message_id  INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
        kind        INTEGER NOT NULL CHECK (kind IN (0, 1)),
        position    INTEGER NOT NULL CHECK (position >= 0),
        name        TEXT    NOT NULL,
        address     TEXT    NOT NULL,
        address_key TEXT    NOT NULL,
        PRIMARY KEY (message_id, kind, position)
    ) STRICT, WITHOUT ROWID;

    CREATE TABLE sync_passes (
        id   INTEGER PRIMARY KEY CHECK (id = 1),
        last INTEGER NOT NULL CHECK (last >= 0)
    ) STRICT;
    INSERT INTO sync_passes (id, last) VALUES (1, 0);

    CREATE TABLE folder_list_sync (
        account_id  TEXT    NOT NULL PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
        cursor_kind TEXT    CHECK (cursor_kind IN ('next', 'done')),
        cursor      TEXT    CHECK (length(cursor) BETWEEN 1 AND 16384),
        pass        INTEGER NOT NULL CHECK (pass >= 0),
        pass_open   INTEGER NOT NULL CHECK (pass_open IN (0, 1)),
        synced_at   INTEGER,
        CHECK ((cursor_kind IS NULL) = (cursor IS NULL))
    ) STRICT, WITHOUT ROWID;

    CREATE TABLE message_sync (
        folder_id   INTEGER NOT NULL PRIMARY KEY REFERENCES folders(id) ON DELETE CASCADE,
        cursor_kind TEXT    CHECK (cursor_kind IN ('next', 'done')),
        cursor      TEXT    CHECK (length(cursor) BETWEEN 1 AND 16384),
        pass        INTEGER NOT NULL CHECK (pass >= 0),
        pass_open   INTEGER NOT NULL CHECK (pass_open IN (0, 1)),
        synced_at   INTEGER,
        CHECK ((cursor_kind IS NULL) = (cursor IS NULL))
    ) STRICT;",
    // 3 (M2): what the user made of the folder pane (`pane.rs`): the folders among the
    // favourites in their order, and what is collapsed. Rows of their own rather than columns of
    // `accounts` and `folders`, which hold what the server and the sign-in say.
    "CREATE TABLE favourite_folders (
        folder_id INTEGER NOT NULL PRIMARY KEY REFERENCES folders(id) ON DELETE CASCADE,
        position  INTEGER NOT NULL UNIQUE
    ) STRICT;
    CREATE TABLE collapsed_accounts (
        account_id TEXT NOT NULL PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE collapsed_folders (
        folder_id INTEGER NOT NULL PRIMARY KEY REFERENCES folders(id) ON DELETE CASCADE
    ) STRICT;",
    // 4 (M2): messages a folder's sync heard of and could not read (`missing.rs`). The page that
    // named them is behind the saved cursor, so without these rows nobody would ask again.
    "CREATE TABLE missing_messages (
        folder_id INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
        server_id TEXT    NOT NULL,
        tries     INTEGER NOT NULL CHECK (tries > 0),
        retry_at  INTEGER NOT NULL,
        PRIMARY KEY (folder_id, server_id)
    ) STRICT, WITHOUT ROWID;",
];

/// The schema version this build creates and understands.
pub const SCHEMA_VERSION: u32 = 4;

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
    fn the_real_migrations_build_every_table() {
        let mut connection = memory();
        assert_eq!(
            migrate(&mut connection, Path::new(PATH), MIGRATIONS).unwrap(),
            SCHEMA_VERSION
        );
        assert_eq!(
            tables(&connection),
            [
                "account_addresses",
                "accounts",
                "collapsed_accounts",
                "collapsed_folders",
                "favourite_folders",
                "folder_list_sync",
                "folders",
                "message_sync",
                "messages",
                "missing_messages",
                "recipients",
                "sqlite_sequence",
                "sync_passes"
            ]
        );
    }

    #[test]
    fn migration_2_keeps_the_accounts_and_files_their_addresses() {
        let mut connection = memory();
        migrate(&mut connection, Path::new(PATH), &MIGRATIONS[..1]).unwrap();
        connection
            .execute(
                "INSERT INTO accounts VALUES ('00000000-0000-4000-8000-000000000001', \
                 'work_or_school', '11111111-2222-4333-8444-555555555555', \
                 '11111111-2222-4333-8444-555555555556', 'First.Last@example.com', 'Name', NULL, \
                 NULL, 7, 0, 1)",
                [],
            )
            .unwrap();
        assert_eq!(
            migrate(&mut connection, Path::new(PATH), &MIGRATIONS[..2]).unwrap(),
            2
        );
        let account: (String, i64, i64) = connection
            .query_row(
                "SELECT address, added_at, removal_pending FROM accounts",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(account, ("First.Last@example.com".to_owned(), 7, 1));
        let key: String = connection
            .query_row("SELECT address_key FROM account_addresses", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(key, "first.last@example.com");
        let pass: i64 = connection
            .query_row("SELECT last FROM sync_passes", [], |row| row.get(0))
            .unwrap();
        assert_eq!(pass, 0);
    }

    /// A database an earlier my-mail left, with something in every table it had, keeps all of it.
    #[test]
    fn every_version_is_brought_up_to_date_with_its_data() {
        const ROWS: [&str; 4] = [
            "INSERT INTO accounts VALUES ('00000000-0000-4000-8000-000000000001', \
                'work_or_school', '11111111-2222-4333-8444-555555555555', \
                '11111111-2222-4333-8444-555555555556', 'me@example.com', 'Name', NULL, NULL, \
                7, 0, 0);",
            "INSERT INTO folders (id, account_id, server_id, name, role, unread_count, total_count, is_hidden, \
                sync_mark) SELECT 5, id, 'f', 'Folder', 'inbox', 1, 1, 0, 0 FROM accounts;
             INSERT INTO messages (id, account_id, folder_id, server_id, subject, subject_key, \
                preview, correspondent_key, received_at, is_read, is_draft, flag, importance, \
                has_attachments, meeting, classification, size, sync_mark) \
                SELECT 9, account_id, id, 'm', 'Subject', 'subject', '', '', 3, 0, 0, 0, 1, 0, \
                0, 0, -1, 0 FROM folders;
             INSERT INTO recipients VALUES (9, 0, 0, 'You', 'you@example.com', 'you@example.com');
             INSERT INTO folder_list_sync SELECT id, 'done', 'link', 1, 0, 8 FROM accounts;
             INSERT INTO message_sync VALUES (5, 'next', 'page', 2, 1, NULL);
             UPDATE sync_passes SET last = 2;",
            "INSERT INTO favourite_folders VALUES (5, 0);
             INSERT INTO collapsed_accounts SELECT id FROM accounts;
             INSERT INTO collapsed_folders VALUES (5);",
            "INSERT INTO missing_messages VALUES (5, 'x', 1, 0);",
        ];
        let rows = |connection: &Connection| -> Vec<(String, i64)> {
            let count = |table: String| {
                let sql = format!("SELECT count(*) FROM {table}");
                let count = connection.query_row(&sql, [], |row| row.get(0)).unwrap();
                (table, count)
            };
            tables(connection).into_iter().map(count).collect()
        };
        assert_eq!(ROWS.len(), MIGRATIONS.len());
        for version in 1..MIGRATIONS.len() {
            let mut connection = memory();
            connection
                .pragma_update(None, "foreign_keys", true)
                .unwrap();
            for (step, data) in ROWS[..version].iter().enumerate() {
                migrate(&mut connection, Path::new(PATH), &MIGRATIONS[..=step]).unwrap();
                connection.execute_batch(data).unwrap();
            }
            let before = rows(&connection);
            assert!(before.iter().all(|(_, count)| *count > 0), "{before:?}");
            migrate(&mut connection, Path::new(PATH), MIGRATIONS).unwrap();
            let after = rows(&connection);
            for table in &before {
                assert!(
                    after.contains(table),
                    "from {version}: {table:?} in {after:?}"
                );
            }
            // What came later takes its rows, and the message is the one it was.
            for data in &ROWS[version..] {
                connection.execute_batch(data).unwrap();
            }
            let subject: String = connection
                .query_row("SELECT subject FROM messages WHERE id = 9", [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(subject, "Subject");
            // And it all still hangs off the account.
            connection.execute("DELETE FROM accounts", []).unwrap();
            let left: Vec<_> = rows(&connection)
                .into_iter()
                .filter(|(table, count)| *count > 0 && !table.starts_with('s'))
                .collect();
            assert_eq!(left, []);
        }
    }

    #[test]
    fn every_new_table_is_strict() {
        let mut connection = memory();
        migrate(&mut connection, Path::new(PATH), MIGRATIONS).unwrap();
        let mut statement = connection
            .prepare("SELECT name, strict FROM pragma_table_list WHERE schema = 'main' AND name NOT LIKE 'sqlite_%'")
            .unwrap();
        let tables: Vec<(String, i64)> = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(tables.len(), 12);
        for (table, strict) in tables {
            assert_eq!(strict, 1, "{table} is not STRICT");
        }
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
