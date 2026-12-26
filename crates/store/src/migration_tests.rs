//! What a migration must never do: lose a row. A mailbox with something in every table is written by every earlier
//! version and brought up to date, row by row the same; the way there is cut off after every statement and at every
//! write, by death and by a full disk.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::fallible_iterator::FallibleIterator as _;
use rusqlite::{Batch, Connection};

use crate::schema::tests::ROWS;
use crate::schema::{self, MIGRATIONS, SCHEMA_VERSION};
use crate::{StoreError, database};

/// The version before `accounts` took other providers.
const BEFORE: usize = 17;

const PERSONAL: &str = "00000000-0000-4000-8000-000000000002";

/// Every state a message in the Outbox can be written down in (`core/src/writing/record.rs`).
const STATES: [&str; 14] = [
    "held:1700000000000",
    "queued",
    "queued:connection",
    "queued:sign_in",
    "queued:1700000000000",
    "sending:1",
    "sending:3",
    "unknown:1",
    "unknown:2",
    "failed:attachment",
    "failed:sent_elsewhere",
    "failed:too_large",
    "sent",
    "taken_back",
];

/// More than one row of each: a second account that is just being removed and signs in through its organisation's
/// registration, mail in both, steps to undo, snoozes, and a draft for every state of the Outbox. By the migration
/// that brought the tables, with their columns named, as later versions have more.
fn more(version: usize) -> String {
    match version {
        1 => format!(
            "INSERT INTO accounts (id, kind, tenant_id, object_id, address, display_name, \
                registration_client_id, registration_tenant_id, added_at, position, removal_pending) \
                VALUES ('{PERSONAL}', 'personal', \
                '9188040d-6c67-4c5b-b112-36a304b66dad', '00000000-0000-0000-0123-456789abcdef', \
                'Other@example.com', 'Ünï', 'aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee', \
                '99999999-8888-4777-8666-555555555555', -7, 1, 1);"
        ),
        2 => format!(
            "INSERT INTO folders (id, account_id, server_id, name, role, unread_count, total_count, \
                is_hidden) VALUES (20, '{PERSONAL}', 'f', 'Inbox', 'inbox', 3, 300, 0), \
                (21, '{PERSONAL}', 'g', 'Bin', 'deleted_items', 0, 0, 0), \
                (22, '{PERSONAL}', 'h', 'Inside', 'regular', 0, 0, 1);
             UPDATE folders SET parent_server_id = 'g' WHERE id = 22;
             INSERT INTO account_addresses VALUES ('{PERSONAL}', 'alias@example.com');
             WITH RECURSIVE n(i) AS (SELECT 100 UNION ALL SELECT i + 1 FROM n WHERE i < 399)
             INSERT INTO messages (id, account_id, folder_id, server_id, conversation_id, from_name, \
                from_address, subject, subject_key, preview, correspondent_key, received_at, is_read, \
                is_draft, flag, importance, has_attachments, meeting, classification, size) \
                SELECT i, '{PERSONAL}', 20 + i % 3, 'm' || i, 'c' || (i / 4), 'Someone', \
                'someone@example.com', 'Subject ' || i, 'subject ' || i, 'Preview ' || i, 'someone', \
                i * 1000, i % 2, 0, i % 3, 1, 0, NULL, i % 2, i FROM n;
             INSERT INTO recipients SELECT id, 1, 0, 'You', 'you@example.com', 'you@example.com' \
                FROM messages WHERE id >= 100;
             INSERT INTO message_sync VALUES (20, 'done', 'link', 1, 0, 5);"
        ),
        5 => format!(
            "INSERT INTO action_steps (id, kind, messages, subject, others, undoable, failed, told) \
                VALUES (30, 'move', 2, 'Subject 100', '[1]', 1, NULL, 0), \
                (31, 'flag', 1, NULL, '[]', 0, 'refused', 1);
             INSERT INTO step_changes (step_id, message_id, field, account_id, server_id, was, became, \
                failed) SELECT 30 + id % 2, id, id % 7, account_id, server_id, '20', '21', \
                CASE id % 2 WHEN 1 THEN 'refused' END FROM messages WHERE id BETWEEN 100 AND 149;
             INSERT INTO message_shadows (message_id, folder_id, is_read, flag, classification, \
                categories, unsure, asked_at, tries) SELECT id, 20, 0, 0, 1, '[\"a\"]', id % 2, 4, 1 \
                FROM messages WHERE id BETWEEN 100 AND 149;
             INSERT INTO message_changes SELECT id, 4, 30, '21' FROM messages \
                WHERE id BETWEEN 100 AND 149;
             INSERT INTO message_categories (message_id, position, name, name_key) SELECT id, 0, 'Trips', 'trips' FROM messages \
                WHERE id >= 100;
             INSERT INTO message_deletions (account_id, server_id, was_in, shown_in, step_id) \
                VALUES ('{PERSONAL}', 'gone', 21, 21, 31);
             INSERT INTO snoozes (account_id, server_id, until) SELECT account_id, server_id, received_at * 2 FROM messages \
                WHERE id BETWEEN 200 AND 219;
             INSERT INTO snoozed_folders VALUES ('{PERSONAL}', 22);"
        ),
        9 => {
            let mut sql = String::new();
            for (number, state) in (100..).zip(STATES) {
                let account = if number % 2 == 0 {
                    format!("'{PERSONAL}'")
                } else {
                    "(SELECT id FROM accounts ORDER BY id LIMIT 1)".to_owned()
                };
                let _ = write!(
                    sql,
                    "INSERT INTO drafts (id, account_id, server_key, fields, body, revision, \
                        saved_revision, server_id, asked, seen_at, seen, changed_at, dropped) \
                        VALUES ({number}, {account}, 'k{number}', '{{\"subject\":\"S{number}\"}}', \
                        '<p>Text {number}</p>', 3, 2, 'd{number}', {number} % 2, 5, x'00ff', 6, 0);
                     INSERT INTO draft_files (draft_id, name, media_type, size, stored, dropped) \
                        VALUES ({number}, 'a.txt', 'text/plain', 9, 'file{number}', 0), \
                        ({number}, 'b.txt', 'text/plain', 9, NULL, 1);
                     INSERT INTO outbox (draft_id, state, attempts, counted, uploads, queued_at) \
                        VALUES ({number}, '{state}', {number} % 4, 1, 0, {number});"
                );
            }
            sql
        }
        _ => String::new(),
    }
}

fn path() -> &'static Path {
    Path::new("/data/my-mail/mail.db")
}

/// Writes the mailbox as version `version` had it.
fn fill(connection: &mut Connection, version: usize) {
    connection
        .pragma_update(None, "foreign_keys", true)
        .unwrap();
    for step in 1..=version {
        schema::migrate(connection, path(), &MIGRATIONS[..step]).unwrap();
        connection.execute_batch(ROWS[step - 1]).unwrap();
    }
    // `ROWS` counts on one account, so the rest comes when all of it is there.
    for step in 1..=version {
        connection.execute_batch(&more(step)).unwrap();
    }
}

pub(crate) fn filled(version: usize) -> Connection {
    let mut connection = Connection::open_in_memory().unwrap();
    fill(&mut connection, version);
    connection
}

/// The columns of every table, in order.
type Columns = BTreeMap<String, Vec<String>>;
/// Every row of every table: the values as SQL writes them, so that a number and its text differ.
type Rows = BTreeMap<String, Vec<String>>;

fn texts(connection: &Connection, sql: &str) -> Vec<String> {
    connection
        .prepare(sql)
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn columns(connection: &Connection) -> Columns {
    texts(
        connection,
        "SELECT name FROM sqlite_schema WHERE type = 'table'",
    )
    .into_iter()
    .map(|table| {
        let names = texts(
            connection,
            &format!("SELECT name FROM pragma_table_info('{table}')"),
        );
        (table, names)
    })
    .collect()
}

fn rows(connection: &Connection, columns: &Columns) -> Rows {
    columns
        .iter()
        .map(|(table, names)| {
            let values = names
                .iter()
                .map(|name| format!("quote(\"{name}\")"))
                .collect::<Vec<_>>()
                .join(" || '|' || ");
            let sql = format!("SELECT {values} FROM \"{table}\" ORDER BY 1");
            (table.clone(), texts(connection, &sql))
        })
        .collect()
}

fn assert_same(now: &Rows, before: &Rows, when: &str) {
    assert_eq!(now.len(), before.len(), "{when}");
    for (table, rows) in before {
        assert!(now[table] == *rows, "{when}: {table} is not what it was");
    }
}

/// The rows of a database of version `from` as they are after every migration: what was there is as it was, except that a mailbox with one
/// cursor for all of it is read anew, as the places of its messages were not noted before.
fn rows_in_the_end(connection: &Connection, columns: &Columns, from: usize) -> Rows {
    rows_on_the_way(connection, columns, from, MIGRATIONS.len())
}

/// The same after the migrations up to the version `to`: each is written on its own, so it can end between two of them.
fn rows_on_the_way(connection: &Connection, columns: &Columns, from: usize, to: usize) -> Rows {
    let runs = |migration: usize| from <= migration && migration < to;
    let mut all = rows(connection, columns);
    let places = MIGRATIONS
        .iter()
        .position(|sql| sql.contains("ADD COLUMN places"))
        .unwrap();
    if runs(places) && columns.contains_key("mailbox_sync") {
        connection
            .execute_batch(
                "SAVEPOINT looking; UPDATE sync_passes SET last = last + 1; \
                 UPDATE mailbox_sync SET cursor_kind = NULL, cursor = NULL, pass_open = 1, \
                 pass = (SELECT last FROM sync_passes);",
            )
            .unwrap();
        let anew = rows(connection, columns);
        assert_ne!(anew["mailbox_sync"], all["mailbox_sync"]);
        for table in ["mailbox_sync", "sync_passes"] {
            all.insert(table.to_owned(), anew[table].clone());
        }
        connection
            .execute_batch("ROLLBACK TO looking; RELEASE looking;")
            .unwrap();
    }
    let index = MIGRATIONS
        .iter()
        .position(|sql| *sql == crate::search::THREE_LETTERS)
        .unwrap();
    if runs(index) && all.contains_key("search_queue") {
        // The index is as a new one, and every message waits to be indexed again, those that waited already with more news.
        let mut new = Connection::open_in_memory().unwrap();
        schema::migrate(&mut new, path(), MIGRATIONS).unwrap();
        for (table, empty) in rows(&new, columns) {
            if table.starts_with("search_index")
                || table == "search_documents"
                || table == "search_prints"
            {
                all.insert(table, empty);
            }
        }
        let queue = "SELECT m.id || '|' || m.received_at || '|' || (coalesce(q.news, 0) + 1) \
                     FROM messages AS m LEFT JOIN search_queue AS q ON q.message_id = m.id ORDER BY 1";
        all.insert("search_queue".to_owned(), texts(connection, queue));
    }
    let labels = MIGRATIONS
        .iter()
        .position(|sql| *sql == crate::labels::SCHEMA)
        .unwrap();
    if runs(labels) && all.contains_key("categories") {
        // Every category got a number, and SQLite notes the last one even when there was none.
        let count = all["categories"].len();
        if let Some(sequences) = all.get_mut("sqlite_sequence") {
            sequences.push(format!("'labels'|{count}"));
            sequences.sort();
        }
    }
    all
}

fn version(connection: &Connection) -> usize {
    let version: u32 = connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    version as usize
}

/// SQLite finds nothing wrong with the file, and every reference leads somewhere.
fn assert_sound(connection: &Connection, when: &str) {
    assert_eq!(
        texts(connection, "SELECT * FROM pragma_integrity_check"),
        ["ok"],
        "{when}"
    );
    let astray = texts(connection, "SELECT \"table\" FROM pragma_foreign_key_check");
    assert_eq!(astray, [""; 0], "{when}");
    let enforced: i64 = connection
        .pragma_query_value(None, "foreign_keys", |row| row.get(0))
        .unwrap();
    assert_eq!(enforced, 1, "{when}");
}

/// The rest of the schema, without `accounts` and what is new.
fn untouched_schema(connection: &Connection) -> Vec<String> {
    texts(
        connection,
        "SELECT name || ': ' || sql FROM sqlite_schema WHERE sql IS NOT NULL \
         AND name NOT IN ('accounts', 'accounts_by_identity') ORDER BY 1",
    )
}

#[test]
fn from_every_version_every_row_is_what_it_was() {
    assert_eq!(ROWS.len(), MIGRATIONS.len());
    for from in 1..=BEFORE {
        let when = format!("from {from}");
        // The same mailbox twice: once as far as the version before, once all the way at one go.
        let mut before = filled(from);
        schema::migrate(&mut before, path(), &MIGRATIONS[..BEFORE]).unwrap();
        let columns = columns(&before);
        let expected = rows(&before, &columns);
        assert_eq!(expected["accounts"].len(), 2);
        if from >= 2 {
            assert_eq!(expected["messages"].len(), 301);
        }
        if from >= 9 {
            assert_eq!(expected["outbox"].len(), STATES.len() + 1);
        }

        let mut after = filled(from);
        schema::migrate(&mut after, path(), &MIGRATIONS[..=BEFORE]).unwrap();
        assert_eq!(version(&after), BEFORE + 1);
        assert_same(&rows(&after, &columns), &expected, &when);
        assert_sound(&after, &when);
        assert_eq!(
            untouched_schema(&after),
            untouched_schema(&before),
            "{when}"
        );
        // The accounts are who they were, and read as before.
        let accounts = crate::accounts::list(&after, path()).unwrap();
        assert_eq!(accounts.len(), 2);
        assert!(accounts[1].removal_pending);
        assert_eq!(
            texts(
                &after,
                "SELECT DISTINCT provider || access || quote(identity) FROM accounts"
            ),
            ["microsoftgraphNULL"]
        );
    }
}

/// What an index, a trigger or a table is made with, by its name.
fn objects(connection: &Connection) -> BTreeMap<String, String> {
    connection
        .prepare("SELECT name, sql FROM sqlite_schema WHERE sql IS NOT NULL")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// What the migrations after the accounts' change of what was there. Everything else they only add beside it.
const CHANGED_SINCE: [&str; 31] = [
    "account_dav_servers",
    "account_servers",
    "accounts",
    "action_steps",
    "calendars",
    "categories",
    "draft_copies",
    "draft_files",
    "drafts",
    "event_drafts",
    "folder_changes",
    "folder_numberings",
    "folders",
    "handed_out",
    "import_targets",
    "item_changes",
    "message_arrivals",
    "message_categories",
    "message_categories_by_name",
    "message_deletions",
    "message_shadows",
    "messages",
    // Another hidden subject from the server is no other body (migration 40).
    "messages_body_changed",
    "opened_messages",
    "outbox",
    "reminder_marks",
    "search_index",
    "sender_rules",
    "snoozes",
    "step_changes",
    "step_changes_by_account",
];

/// All the way at one go, also through what came after the accounts.
#[test]
fn from_every_version_to_the_last_nothing_is_lost() {
    for from in 1..MIGRATIONS.len() {
        let when = format!("from {from}");
        let mut before = filled(from);
        schema::migrate(&mut before, path(), &MIGRATIONS[..from.max(BEFORE + 1)]).unwrap();
        let columns = columns(&before);
        let expected = rows_in_the_end(&before, &columns, from.max(BEFORE + 1));
        let mut after = filled(from);
        schema::migrate(&mut after, path(), MIGRATIONS).unwrap();
        assert_same(&rows(&after, &columns), &expected, &when);
        assert_sound(&after, &when);
        let now = objects(&after);
        for (name, sql) in objects(&before) {
            if !CHANGED_SINCE.contains(&name.as_str()) {
                assert_eq!(now.get(&name), Some(&sql), "{when}: {name}");
            }
        }
    }
}

/// What sleeps already is found again as well as what is snoozed from now on.
#[test]
fn migration_22_notes_by_what_a_snoozed_mail_is_found_again() {
    let mut connection = filled(21);
    // One that sleeps stands in the lists at the time it comes back, and has the time it was received beside that.
    let asleep = connection
        .execute(
            "UPDATE messages SET arrived_at = 77, received_at = 88, stands_at = 88 WHERE EXISTS (SELECT 1 FROM snoozes AS s \
             WHERE s.account_id = messages.account_id AND s.server_id = messages.server_id)",
            [],
        )
        .unwrap();
    assert_ne!(asleep, 0);
    let before = texts(
        &connection,
        "SELECT server_id || until FROM snoozes ORDER BY 1",
    );
    schema::migrate(&mut connection, path(), &MIGRATIONS[..22]).unwrap();
    let after = texts(
        &connection,
        "SELECT server_id || until FROM snoozes ORDER BY 1",
    );
    assert_eq!(after, before);
    let noted = texts(
        &connection,
        "SELECT s.server_id FROM snoozes AS s JOIN messages AS m USING (account_id, server_id) \
         WHERE s.internet_id IS m.internet_id AND s.size = m.size \
         AND s.received_at = 77",
    );
    assert_ne!(before.len(), 0);
    assert_eq!(noted.len(), before.len());
}

#[test]
fn the_migration_of_the_accounts_writes_no_row() {
    let mut connection = filled(BEFORE);
    let before = connection.total_changes();
    schema::migrate(&mut connection, path(), &MIGRATIONS[..=BEFORE]).unwrap();
    // SQLite counts the rows of its own schema table not at all, and rows deleted by a cascade as well.
    assert_eq!(connection.total_changes(), before);
}

/// Dropping a table deletes its rows first, and with them everything that hangs off them.
#[test]
fn no_migration_drops_a_table_that_others_refer_to() {
    let mut connection = Connection::open_in_memory().unwrap();
    for (step, sql) in MIGRATIONS.iter().enumerate() {
        let referred = texts(
            &connection,
            "SELECT DISTINCT lower(k.\"table\") FROM sqlite_schema AS s, \
             pragma_foreign_key_list(s.name) AS k WHERE s.type = 'table'",
        );
        let words: Vec<String> = sql
            .split_whitespace()
            .map(|word| word.trim_matches([';', '"']).to_lowercase())
            .collect();
        for drop in words
            .windows(5)
            .filter(|w| w[0] == "drop" && w[1] == "table")
        {
            let name = if drop[2] == "if" { &drop[4] } else { &drop[2] };
            assert!(!referred.contains(name), "migration {}: {name}", step + 1);
        }
        schema::migrate(&mut connection, path(), &MIGRATIONS[..=step]).unwrap();
    }
}

#[test]
fn an_account_is_wholly_of_one_provider() {
    let connection = filled(MIGRATIONS.len());
    let add = |id: u8, columns: &str, values: &str| {
        connection.execute_batch(&format!(
            "INSERT INTO accounts (id, address, display_name, added_at, position, {columns}) \
             VALUES ('00000000-0000-4000-8000-0000000001{id:02}', 'x@example.com', '', 0, {id}, {values})"
        ))
    };
    // Every row has ids nobody else has, so that only what is wrong with it can stop it.
    let google = "provider, access, identity";
    let microsoft = "kind, tenant_id, object_id";
    let tenant = "'11111111-2222-4333-8444-555555555555'";
    let object = "'99999999-2222-4333-8444-555555555555'";
    let both = format!("{tenant}, {object}");
    let known = "'11111111-2222-4333-8444-555555555555', '11111111-2222-4333-8444-555555555599'";
    add(10, google, "'google', 'gmail', '1'").unwrap();
    add(11, google, "'mail_server', 'imap', '1'").unwrap();
    add(12, microsoft, &format!("'work_or_school', {known}")).unwrap();
    add(13, google, "'google', 'imap', '3'").unwrap();
    let who = "CHECK constraint failed: accounts_identity";
    for (columns, values, stopped) in [
        // Half of somebody at Microsoft, whichever half is missing.
        ("tenant_id, object_id", both.clone(), who),
        (
            "kind, object_id",
            format!("'work_or_school', {object}"),
            who,
        ),
        (
            "kind, tenant_id",
            format!("'work_or_school', {tenant}"),
            who,
        ),
        ("kind", "'personal'".to_owned(), who),
        // Somebody at Microsoft and somebody elsewhere.
        (
            "kind, tenant_id, object_id, identity",
            format!("'work_or_school', {both}, '2'"),
            who,
        ),
        // Of another provider, and something of Microsoft's.
        (
            "provider, access, identity, kind",
            "'google', 'gmail', '2', 'personal'".to_owned(),
            who,
        ),
        (
            "provider, access, identity, tenant_id",
            format!("'google', 'gmail', '2', {tenant}"),
            who,
        ),
        (
            "provider, access, identity, object_id",
            format!("'google', 'gmail', '2', {object}"),
            who,
        ),
        (
            "provider, access, identity, registration_client_id, registration_tenant_id",
            format!("'google', 'gmail', '2', {both}"),
            who,
        ),
        // Of another provider, and nobody.
        ("provider, access", "'google', 'gmail'".to_owned(), who),
        (
            google,
            "'mail_server', 'imap', ''".to_owned(),
            "length(identity)",
        ),
        // Reached in another provider's way, or in none.
        (
            "kind, tenant_id, object_id, access",
            format!("'work_or_school', {both}, 'imap'"),
            who,
        ),
        (google, "'google', 'graph', '2'".to_owned(), who),
        (google, "'mail_server', 'graph', '2'".to_owned(), who),
        (google, "'mail_server', 'pop', '2'".to_owned(), "access IN"),
        (google, "'other', 'imap', '2'".to_owned(), "provider IN"),
        // What the table asked for before.
        (
            microsoft,
            format!("'personal', {both}"),
            "(kind = 'personal')",
        ),
        (microsoft, format!("'other', {both}"), "kind IN"),
        // Twice.
        (
            google,
            "'google', 'imap', '1'".to_owned(),
            "UNIQUE constraint failed: accounts.provider, accounts.identity",
        ),
        (
            microsoft,
            format!("'work_or_school', {known}"),
            "UNIQUE constraint failed: accounts.tenant_id, accounts.object_id",
        ),
    ] {
        let error = add(20, columns, &values).unwrap_err().to_string();
        assert!(error.contains(stopped), "{columns}, {values}: {error}");
    }
    // One leaves, and takes only its own.
    let count = |table: &str| texts(&connection, &format!("SELECT quote(count(*)) FROM {table}"));
    connection
        .execute("DELETE FROM accounts WHERE provider <> 'microsoft'", [])
        .unwrap();
    assert_eq!(count("messages"), ["301"]);
    connection
        .execute("DELETE FROM accounts WHERE id = ?1", [PERSONAL])
        .unwrap();
    assert_eq!(count("messages"), ["1"]);
}

/// A mailbox of `version` in a directory of its own, closed.
fn directory(root: &Path, version: usize) -> PathBuf {
    let directory = root.join(format!("mailbox-{version}"));
    // The store makes the directory and its log; no table is there yet.
    let (mut connection, _) = database::open(&directory, &[]).unwrap();
    fill(&mut connection, version);
    directory
}

/// What a death leaves: the files as they are now. The index of the log is made anew.
fn copy(from: &Path, to: &Path) {
    let _ = fs::remove_dir_all(to);
    fs::create_dir(to).unwrap();
    for name in ["mail.db", "mail.db-wal", "mail.db-journal"] {
        if from.join(name).exists() {
            fs::copy(from.join(name), to.join(name)).unwrap();
        }
    }
}

#[test]
fn a_death_after_any_statement_leaves_the_version_before() {
    for before in BEFORE..CALENDARS {
        cut_off_after_every_statement(before);
    }
}

/// The large ones by themselves, beside the others.
#[test]
fn a_death_while_the_calendars_come_leaves_the_version_before() {
    cut_off_after_every_statement(CALENDARS);
}

#[test]
fn a_death_while_the_contacts_come_leaves_the_version_before() {
    cut_off_after_every_statement(CONTACTS);
}

#[test]
fn a_death_in_what_came_after_the_contacts_leaves_the_version_before() {
    for before in CONTACTS + 1..MIGRATIONS.len() {
        cut_off_after_every_statement(before);
    }
}

/// The version before the calendars, and the one before the contacts.
const CALENDARS: usize = 29;
const CONTACTS: usize = 30;
/// The version before the drafts of events that were sent: a column, an index and two triggers.
const SENT_DRAFTS: usize = 35;
/// The versions before the migrations of one statement.
const OF_ONE: [usize; 9] = [23, 37, 44, 46, 47, 51, 52, 53, 56];

/// Of the migration that brings `before` to the next version.
fn cut_off_after_every_statement(before: usize) {
    let root = tempfile::tempdir().unwrap();
    let source = directory(root.path(), before);
    let (columns, expected, in_the_end) = {
        let (connection, _) = database::open(&source, &MIGRATIONS[..before]).unwrap();
        let columns = columns(&connection);
        let expected = rows(&connection, &columns);
        let in_the_end = rows_in_the_end(&connection, &columns, before);
        (columns, expected, in_the_end)
    };
    let (work, left) = (root.path().join("work"), root.path().join("left"));
    for journal in ["wal", "delete"] {
        copy(&source, &work);
        let connection = Connection::open(work.join("mail.db")).unwrap();
        // With room for nothing, SQLite writes to the disk what is not decided yet.
        connection
            .execute_batch(&format!(
                "PRAGMA journal_mode = {journal}; PRAGMA foreign_keys = ON; PRAGMA cache_size = 1; \
                 PRAGMA cache_spill = 1; BEGIN IMMEDIATE;"
            ))
            .unwrap();
        let last = format!("PRAGMA user_version = {};", before + 1);
        let sql = format!("{}{last}", MIGRATIONS[before]);
        let mut batch = Batch::new(&connection, &sql);
        let mut statements = 0;
        loop {
            copy(&work, &left);
            let when = format!("{before}, {journal}, after {statements}");
            {
                let (old, _) = database::open(&left, &MIGRATIONS[..before]).unwrap();
                assert_same(&rows(&old, &columns), &expected, &when);
                assert_sound(&old, &when);
            }
            let (new, _) = database::open(&left, MIGRATIONS).unwrap();
            assert_eq!(version(&new), MIGRATIONS.len());
            assert_same(&rows(&new, &columns), &in_the_end, &when);
            assert_sound(&new, &when);
            let Some(mut statement) = batch.next().unwrap() else {
                break;
            };
            let _ = statement.query([]).unwrap().next().unwrap();
            statements += 1;
        }
        // Every statement of it was looked at.
        assert!(
            statements > 2 || OF_ONE.contains(&before),
            "{before}: {statements}"
        );
        // The one of its own and its number.
        assert!(!OF_ONE.contains(&before) || statements == 2, "{statements}");
        assert!(before != BEFORE || statements == 9, "{statements}");
        assert!(before != SENT_DRAFTS || statements == 5, "{statements}");
        // Calendars and contacts, which only add.
        for (at, all) in [(CALENDARS, 55), (CONTACTS, 43)] {
            assert!(before != at || statements == all, "{before}: {statements}");
        }
    }
}

#[test]
fn an_older_my_mail_refuses_the_database_and_leaves_it_alone() {
    let root = tempfile::tempdir().unwrap();
    let source = directory(root.path(), BEFORE);
    drop(database::open(&source, MIGRATIONS).unwrap());
    let before = fs::read(source.join("mail.db")).unwrap();
    for older in 1..MIGRATIONS.len() {
        let error = database::open(&source, &MIGRATIONS[..older]).unwrap_err();
        assert!(
            matches!(error, StoreError::TooNew { found: SCHEMA_VERSION, supported, .. }
                if supported as usize == older),
            "{error:?}"
        );
    }
    assert!(fs::read(source.join("mail.db")).unwrap() == before);
}

/// Set in the child: the directory of the database it opens.
#[cfg(unix)]
const CHILD: &str = "MY_MAIL_STORE_MIGRATION_CHILD";
#[cfg(unix)]
const REFUSED: i32 = 7;
/// What the child says first. Without it the program never ran, and its end says nothing about the store: a shell and the
/// system's loader end with 126 or 127 then.
#[cfg(unix)]
const STARTED: &[u8] = b"the child has started\n";

/// The program of this test. On Linux it is the one that runs, also when a build has put another one in its place meanwhile:
/// the name of that one leads nowhere then.
#[cfg(unix)]
fn this_program() -> std::path::PathBuf {
    if cfg!(target_os = "linux") {
        format!("/proc/{}/exe", std::process::id()).into()
    } else {
        std::env::current_exe().unwrap()
    }
}

/// The child: brings the database up to date, and says by its end whether it could.
#[cfg(unix)]
#[test]
fn migration_child() {
    let Some(directory) = std::env::var_os(CHILD) else {
        return;
    };
    std::io::Write::write_all(&mut std::io::stderr(), STARTED).unwrap();
    // Being killed is the point of it: no core dump each time.
    #[cfg(target_os = "linux")]
    rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable).unwrap();
    // Closing brings what is in the log into the file, which is cut off as well.
    let opened = database::open(Path::new(&directory), MIGRATIONS).map(drop);
    // The process ends here, before the harness writes anything against the limit.
    std::process::exit(match opened {
        Ok(()) => 0,
        Err(StoreError::DiskFull { .. } | StoreError::Sqlite { .. }) => REFUSED,
        Err(_) => 1,
    });
}

/// No file may grow beyond a limit, which is raised little by little. Where the write beyond it kills, that is a death
/// in the middle of every write, the last one written in part; where it only fails, it is a disk that is full there.
#[cfg(unix)]
#[test]
fn a_death_or_a_full_disk_at_any_write_loses_nothing() {
    use std::os::unix::process::ExitStatusExt as _;

    let root = tempfile::tempdir().unwrap();
    let source = directory(root.path(), BEFORE);
    // The file of a mailbox that is used is larger than the log of its migrations. Only then can it be cut off while the log is
    // brought into the file.
    let log = {
        let work = root.path().join("measured");
        copy(&source, &work);
        let _open = database::open(&work, MIGRATIONS).unwrap();
        fs::metadata(work.join("mail.db-wal")).unwrap().len()
    };
    let (columns, expected) = {
        let (connection, _) = database::open(&source, &MIGRATIONS[..BEFORE]).unwrap();
        // Without the large table: no version has it.
        let columns = columns(&connection);
        connection
            .execute_batch(&format!(
                "CREATE TABLE large (it BLOB) STRICT; INSERT INTO large VALUES (zeroblob({}));",
                log + 256 * 1024
            ))
            .unwrap();
        // By the version it is cut off at, from the one before.
        let expected = (BEFORE..=MIGRATIONS.len())
            .map(|to| rows_on_the_way(&connection, &columns, BEFORE, to))
            .collect::<Vec<_>>();
        assert_same(&expected[0], &rows(&connection, &columns), "at the start");
        (columns, expected)
    };
    let work = root.path().join("work");
    // Enough is what the file, or the log before it is brought into the file, comes to when nothing stops it: in the
    // blocks of 512 bytes that `ulimit` counts in, with some to spare.
    copy(&source, &work);
    let blocks = {
        let (connection, _) = database::open(&work, MIGRATIONS).unwrap();
        let log = fs::metadata(work.join("mail.db-wal")).unwrap().len();
        drop(connection);
        log.max(fs::metadata(work.join("mail.db")).unwrap().len()) / 512 + 40
    };
    for (trap, dies) in [("", true), ("trap '' XFSZ; ", false)] {
        // How often it was cut off with the version before in the file, and with the new one.
        let (mut old, mut new, mut whole) = (0, 0, 0);
        // Every half page while the log grows; then the file itself, where only the checkpoint writes; and enough.
        let program = this_program();
        let limits = (0..400).step_by(4).chain((400..blocks).step_by(80));
        for limit in limits.chain([blocks]) {
            copy(&source, &work);
            let output = std::process::Command::new("sh")
                .arg("-c")
                .arg(format!("{trap}ulimit -f {limit}; exec \"$0\" \"$@\""))
                .arg(&program)
                .args([
                    "--exact",
                    "migration_tests::migration_child",
                    "--test-threads=1",
                ])
                .env(CHILD, &work)
                .output()
                .unwrap();
            let status = output.status;
            let when = format!("{limit} of {blocks} blocks, {status}");
            assert!(
                output.stderr.starts_with(STARTED),
                "the child never started ({when}): {}",
                String::from_utf8_lossy(&output.stderr)
            );
            let cut = if dies {
                assert!(status.success() || status.signal().is_some(), "{when}");
                status.signal().is_some()
            } else {
                assert!(matches!(status.code(), Some(0 | REFUSED)), "{when}");
                status.code() == Some(REFUSED)
            };
            let left = {
                let connection = Connection::open(work.join("mail.db")).unwrap();
                version(&connection)
            };
            match (cut, left) {
                (true, left) if left == MIGRATIONS.len() => new += 1,
                (true, _) => old += 1,
                (false, _) => whole += 1,
            }
            if !cut {
                assert_eq!(left, MIGRATIONS.len(), "{when}");
            }
            assert!(left >= BEFORE, "{when}");
            if left < MIGRATIONS.len() {
                let (connection, _) = database::open(&work, &MIGRATIONS[..left]).unwrap();
                assert_same(
                    &rows(&connection, &columns),
                    &expected[left - BEFORE],
                    &when,
                );
                assert_sound(&connection, &when);
            }
            // With room again, it is as if nothing had been.
            let (connection, _) = database::open(&work, MIGRATIONS).unwrap();
            assert_eq!(version(&connection), MIGRATIONS.len(), "{when}");
            let in_the_end = &expected[MIGRATIONS.len() - BEFORE];
            assert_same(&rows(&connection, &columns), in_the_end, &when);
            assert_sound(&connection, &when);
        }
        eprintln!("dies: {dies}; cut before the commit {old}, after it {new}; whole {whole}");
        assert!(old > 0 && whole > 0, "{old} {new} {whole}");
        assert!(new > 0 || !dies, "{old} {new} {whole}");
    }
}

#[test]
fn migration_24_only_adds_an_empty_table() {
    let mut connection = filled(23);
    let columns = columns(&connection);
    let (before, objects_before) = (rows(&connection, &columns), objects(&connection));
    schema::migrate(&mut connection, path(), &MIGRATIONS[..24]).unwrap();
    assert_same(&rows(&connection, &columns), &before, "to 24");
    assert_sound(&connection, "to 24");
    let mut now = objects(&connection);
    assert!(now.remove("entries_to_remove").is_some());
    assert_eq!(now, objects_before);
    let noted = texts(&connection, "SELECT count(*) || '' FROM entries_to_remove");
    assert_eq!(noted, ["0"]);
}

/// What the user was asked before is as far as it can be told: nobody noted what was moved since it could not be deleted.
#[test]
fn migration_29_tries_nothing_again_that_may_have_been_moved() {
    let mut connection = filled(28);
    connection
        .execute(
            "UPDATE step_changes SET seen_in = CASE message_id WHEN 9 THEN 5 END, seen_bin = 5",
            [],
        )
        .unwrap();
    schema::migrate(&mut connection, path(), &MIGRATIONS[..29]).unwrap();
    assert_sound(&connection, "to 29");
    let moved = texts(
        &connection,
        "SELECT id || '' FROM messages WHERE place_stamp > 0",
    );
    assert_eq!(moved, ["9"]);
    let ways = "SELECT way FROM message_deletions WHERE way IS NOT NULL OR was_way IS NOT NULL \
                UNION ALL SELECT way FROM folder_changes WHERE way IS NOT NULL \
                UNION ALL SELECT seen_way FROM step_changes WHERE seen_way IS NOT NULL";
    assert_eq!(texts(&connection, ways), [""; 0]);
}

/// Conversations come from headers that were not kept, so a mail server's folders are read anew; nobody else's are, and no message changes.
#[test]
fn conversations_have_the_folders_of_mail_servers_read_anew() {
    const SERVER: &str = "00000000-0000-4000-8000-000000000111";
    const LINKS: &str = "SELECT folder_id || ' ' || coalesce(cursor, 'none') || ' ' || pass_open \
                         || ' ' || (pass = (SELECT last FROM sync_passes)) FROM message_sync ORDER BY 1";
    let at = MIGRATIONS
        .iter()
        .position(|sql| sql.contains("CREATE TABLE thread_ids"))
        .unwrap();
    for has_server in [false, true] {
        let mut connection = filled(at);
        if has_server {
            connection
                .execute_batch(&format!(
                    "INSERT INTO accounts (id, address, display_name, added_at, position, provider, access, identity) \
                        VALUES ('{SERVER}', 'x@example.com', '', 0, 9, 'mail_server', 'imap', '1');
                     INSERT INTO folders (id, account_id, server_id, name, role, unread_count, total_count, \
                        is_hidden) VALUES (90, '{SERVER}', 'in', 'Inbox', 'inbox', 0, 0, 0);
                     INSERT INTO message_sync VALUES (90, 'done', 'link', 0, 0, 5);"
                ))
                .unwrap();
        }
        let columns = columns(&connection);
        let (mut before, links) = (rows(&connection, &columns), texts(&connection, LINKS));
        schema::migrate(&mut connection, path(), &MIGRATIONS[..=at]).unwrap();
        assert_sound(&connection, "conversations");
        let mut now = rows(&connection, &columns);
        let linked = texts(&connection, LINKS);
        if has_server {
            assert_eq!(
                linked.iter().filter(|link| *link == "90 none 1 1").count(),
                1
            );
            let others = |all: &[String]| -> Vec<String> {
                let others = all.iter().filter(|link| !link.starts_with("90 "));
                // Whether their pass was the last one is another matter.
                others
                    .map(|link| link[..link.len() - 2].to_owned())
                    .collect()
            };
            assert_eq!(others(&linked), others(&links));
            for table in ["message_sync", "sync_passes"] {
                before.remove(table);
                now.remove(table);
            }
        }
        assert_same(&now, &before, "conversations");
    }
}

/// Files that were attached before anybody looked for a Bcc in them name nobody, and others can be added beside them.
#[test]
fn a_database_of_version_50_with_files_of_drafts_opens() {
    const FILES: &str =
        "SELECT count(*) FROM draft_files WHERE hidden IS NULL AND hidden_count IS NULL";
    let root = tempfile::tempdir().unwrap();
    let source = directory(root.path(), 50);
    let count = |connection: &Connection, sql: &str| {
        connection
            .query_row(sql, [], |row| row.get::<_, i64>(0))
            .unwrap()
    };
    let before = {
        let (connection, _) = database::open(&source, &MIGRATIONS[..50]).unwrap();
        count(&connection, "SELECT count(*) FROM draft_files")
    };
    assert!(before > 0, "or this proves nothing");
    let (connection, _) = database::open(&source, MIGRATIONS).unwrap();
    assert_eq!(version(&connection), MIGRATIONS.len());
    assert_eq!(count(&connection, FILES), before);
    connection
        .execute_batch(
            "INSERT INTO draft_files (draft_id, name, media_type, size) SELECT min(id), 'a.txt', 'text/plain', 1 FROM drafts;",
        )
        .unwrap();
    assert_eq!(count(&connection, FILES), before + 1);
    assert_sound(&connection, "50");
}

/// Whatever was noted of a subject before was hidden, and stays so.
#[test]
fn a_database_of_version_52_keeps_its_subjects_hidden() {
    let root = tempfile::tempdir().unwrap();
    let source = directory(root.path(), 52);
    let hidden = |connection: &Connection, more: &str| -> i64 {
        let sql = format!("SELECT count(*) FROM opened_messages WHERE subject IS NOT NULL{more}");
        connection.query_row(&sql, [], |row| row.get(0)).unwrap()
    };
    let before = {
        let (connection, _) = database::open(&source, &MIGRATIONS[..52]).unwrap();
        hidden(&connection, "")
    };
    assert!(before > 0, "or this proves nothing");
    let (connection, _) = database::open(&source, MIGRATIONS).unwrap();
    assert_eq!(version(&connection), MIGRATIONS.len());
    assert_eq!(hidden(&connection, " AND is_hidden = 1"), before);
    assert_sound(&connection, "52");
}
