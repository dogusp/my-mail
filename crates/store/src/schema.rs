//! The database's schema: numbered migrations, and how a file is recognised as my-mail's.
//!
//! The schema version is SQLite's `user_version`: 0 for a new file, `n` after migration `n`.
//! Migrations only ever add: a released migration is never edited, a change is a new migration. None may drop a table
//! that others refer to: foreign keys are on, so its rows would take theirs with them.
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

use crate::{StoreError, address};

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
    // 5 (M4): what the user changes, on its way to the server (`actions/`). A message with changes
    // has its server's side in `message_shadows`, and `messages` holds what is shown: the shadow
    // with the changes over it. `step_changes` is what each step did to each message, for Undo,
    // "Try again" and the count of what failed. `message_deletions` are messages deleted for good:
    // gone from `messages` at once, and never sent before the server says they are still where
    // the user saw them. Folders, categories and senders are kept the same way, wanted beside known.
    //
    // The messages stored before have neither their categories nor the days of their flags, which
    // nothing asked for: every folder is read again from the start (the rows stay meanwhile).
    "ALTER TABLE messages ADD COLUMN flag_start INTEGER;
    ALTER TABLE messages ADD COLUMN flag_due INTEGER;
    ALTER TABLE messages ADD COLUMN stands_at INTEGER;
    ALTER TABLE messages ADD COLUMN arrived_at INTEGER;
    UPDATE sync_passes SET last = last + 1 WHERE EXISTS (SELECT 1 FROM message_sync);
    UPDATE message_sync SET cursor_kind = NULL, cursor = NULL, pass_open = 1,
        pass = (SELECT last FROM sync_passes);

    CREATE TABLE message_categories (
        message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
        position   INTEGER NOT NULL CHECK (position >= 0),
        name       TEXT    NOT NULL,
        name_key   TEXT    NOT NULL,
        PRIMARY KEY (message_id, position)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX message_categories_by_name ON message_categories (name_key, message_id);

    CREATE TABLE action_steps (
        id         INTEGER PRIMARY KEY AUTOINCREMENT,
        kind       TEXT    NOT NULL,
        messages   INTEGER NOT NULL DEFAULT 0 CHECK (messages >= 0),
        subject    TEXT,
        others     TEXT    NOT NULL DEFAULT '[]',
        undoable   INTEGER NOT NULL DEFAULT 0 CHECK (undoable IN (0, 1)),
        failed     TEXT,
        details    TEXT,
        told       INTEGER NOT NULL DEFAULT 0 CHECK (told IN (0, 1))
    ) STRICT;

    CREATE TABLE step_changes (
        step_id    INTEGER NOT NULL REFERENCES action_steps(id) ON DELETE CASCADE,
        message_id INTEGER NOT NULL,
        field      INTEGER NOT NULL CHECK (field BETWEEN 0 AND 6),
        account_id TEXT    NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        server_id  TEXT    NOT NULL,
        was        TEXT    NOT NULL,
        became     TEXT    NOT NULL,
        failed     TEXT,
        details    TEXT,
        PRIMARY KEY (step_id, message_id, field)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX step_changes_by_account ON step_changes (account_id);

    CREATE TABLE message_shadows (
        message_id     INTEGER NOT NULL PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
        folder_id      INTEGER REFERENCES folders(id) ON DELETE SET NULL,
        is_read        INTEGER NOT NULL CHECK (is_read IN (0, 1)),
        flag           INTEGER NOT NULL CHECK (flag IN (0, 1, 2)),
        flag_start     INTEGER,
        flag_due       INTEGER,
        classification INTEGER NOT NULL CHECK (classification IN (0, 1)),
        categories     TEXT    NOT NULL,
        unsure         INTEGER NOT NULL DEFAULT 0 CHECK (unsure IN (0, 1)),
        asked_at       INTEGER,
        tries          INTEGER NOT NULL DEFAULT 0,
        retry_at       INTEGER
    ) STRICT;
    CREATE INDEX message_shadows_by_folder ON message_shadows (folder_id);
    CREATE INDEX message_shadows_unsure ON message_shadows (message_id) WHERE unsure = 1;
    CREATE INDEX message_shadows_put_off ON message_shadows (retry_at) WHERE retry_at IS NOT NULL;

    CREATE TABLE message_changes (
        message_id INTEGER NOT NULL REFERENCES message_shadows(message_id) ON DELETE CASCADE,
        field      INTEGER NOT NULL CHECK (field BETWEEN 0 AND 4),
        step_id    INTEGER NOT NULL,
        value      TEXT    NOT NULL,
        PRIMARY KEY (message_id, field)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX message_changes_by_step ON message_changes (step_id);
    CREATE INDEX message_changes_of_categories ON message_changes (message_id) WHERE field = 3;

    -- Messages the user moved, and the server too, that no page of their new folder has named yet.
    CREATE TABLE message_arrivals (
        message_id INTEGER NOT NULL PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
        folder_id  INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
        rounds     INTEGER NOT NULL DEFAULT 0
    ) STRICT;
    CREATE INDEX message_arrivals_by_folder ON message_arrivals (folder_id);

    CREATE TABLE message_deletions (
        account_id TEXT    NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        server_id  TEXT    NOT NULL,
        was_in     INTEGER,
        shown_in   INTEGER NOT NULL,
        step_id    INTEGER NOT NULL,
        tries      INTEGER NOT NULL DEFAULT 0,
        retry_at   INTEGER,
        PRIMARY KEY (account_id, server_id)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX message_deletions_by_step ON message_deletions (step_id);

    CREATE TABLE read_marks (
        folder_id INTEGER NOT NULL PRIMARY KEY REFERENCES folders(id) ON DELETE CASCADE,
        until     INTEGER NOT NULL,
        step_id   INTEGER NOT NULL
    ) STRICT;

    CREATE TABLE folder_changes (
        folder_id     INTEGER NOT NULL PRIMARY KEY REFERENCES folders(id) ON DELETE CASCADE,
        step_id       INTEGER NOT NULL,
        created       INTEGER NOT NULL DEFAULT 0 CHECK (created IN (0, 1)),
        renamed       INTEGER NOT NULL DEFAULT 0 CHECK (renamed IN (0, 1)),
        moved         INTEGER NOT NULL DEFAULT 0 CHECK (moved IN (0, 1)),
        forever       INTEGER NOT NULL DEFAULT 0 CHECK (forever IN (0, 1)),
        server_name   TEXT    NOT NULL,
        server_parent TEXT,
        server_hidden INTEGER NOT NULL CHECK (server_hidden IN (0, 1)),
        unsure        INTEGER NOT NULL DEFAULT 0 CHECK (unsure IN (0, 1)),
        sent_at       INTEGER,
        tries         INTEGER NOT NULL DEFAULT 0,
        retry_at      INTEGER
    ) STRICT;
    CREATE TABLE snoozed_folders (
        account_id TEXT    NOT NULL PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
        folder_id  INTEGER NOT NULL UNIQUE REFERENCES folders(id) ON DELETE CASCADE
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE snoozes (
        account_id TEXT    NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        server_id  TEXT    NOT NULL,
        until      INTEGER NOT NULL,
        PRIMARY KEY (account_id, server_id)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX snoozes_by_time ON snoozes (until);
    CREATE TABLE recent_folders (
        folder_id INTEGER NOT NULL PRIMARY KEY REFERENCES folders(id) ON DELETE CASCADE,
        used_at   INTEGER NOT NULL
    ) STRICT;

    CREATE TABLE categories (
        account_id    TEXT    NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        name_key      TEXT    NOT NULL,
        name          TEXT    NOT NULL,
        wanted        INTEGER NOT NULL CHECK (wanted IN (0, 1)),
        colour        INTEGER CHECK (colour BETWEEN 0 AND 24),
        server_id     TEXT,
        server_colour INTEGER CHECK (server_colour BETWEEN 0 AND 24),
        step_id       INTEGER,
        unsure        INTEGER NOT NULL DEFAULT 0 CHECK (unsure IN (0, 1)),
        tries         INTEGER NOT NULL DEFAULT 0,
        retry_at      INTEGER,
        PRIMARY KEY (account_id, name_key)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE sender_rules (
        account_id  TEXT    NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        address_key TEXT    NOT NULL,
        address     TEXT    NOT NULL,
        name        TEXT    NOT NULL,
        wanted      INTEGER CHECK (wanted IN (0, 1)),
        known       INTEGER NOT NULL DEFAULT 0 CHECK (known IN (0, 1)),
        original    INTEGER CHECK (original IN (0, 1)),
        step_id     INTEGER,
        tries       INTEGER NOT NULL DEFAULT 0,
        retry_at    INTEGER,
        PRIMARY KEY (account_id, address_key)
    ) STRICT, WITHOUT ROWID;",
    // 6 (M3): what was read of messages (`bodies.rs`). A body and an inline picture are files named
    // by their SHA-256 (`contents.rs`); `contents` is every file there should be, and a file is
    // removed only after its row. Whatever stops using one (also a cascade, when a message, a folder or an
    // account goes) notes it in `loose_contents` by trigger, so nobody has to remember to.
    //
    // `messages.body_revision` counts what the server says about a message that can mean another
    // body: any news of a draft, and another subject, preview or attachment of the rest. A body is current
    // while its `revision`, read before it was asked for, is still the message's.
    //
    // `picture_senders`: whose remote pictures always load. `offline_months`: how long an account's
    // mail is kept offline (0: for good; no row: the default). `meeting_answers`: answers to
    // invitations on their way, kept with the account and not the message, which may be deleted
    // before its answer is out; `asked_at` is set while it is not known whether one arrived.
    "ALTER TABLE messages ADD COLUMN body_revision INTEGER NOT NULL DEFAULT 0;
    CREATE TRIGGER messages_body_changed
        AFTER UPDATE OF subject, preview, has_attachments, is_draft ON messages
        WHEN new.is_draft = 1 OR old.is_draft = 1 OR new.subject <> old.subject
            OR new.preview <> old.preview OR new.has_attachments <> old.has_attachments
        BEGIN
            UPDATE messages SET body_revision = body_revision + 1 WHERE id = new.id;
        END;

    CREATE TABLE contents (
        hash BLOB    NOT NULL PRIMARY KEY CHECK (length(hash) = 32),
        size INTEGER NOT NULL CHECK (size >= 0)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE loose_contents (
        hash BLOB NOT NULL PRIMARY KEY
    ) STRICT, WITHOUT ROWID;

    CREATE TABLE message_bodies (
        message_id INTEGER NOT NULL PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
        revision   INTEGER NOT NULL,
        kind       INTEGER NOT NULL CHECK (kind IN (0, 1)),
        content    BLOB    NOT NULL REFERENCES contents(hash),
        reply_to   TEXT    NOT NULL,
        bcc        TEXT    NOT NULL,
        web_link   TEXT,
        meeting    TEXT,
        used_at    INTEGER NOT NULL
    ) STRICT;
    CREATE INDEX message_bodies_by_content ON message_bodies (content);
    CREATE INDEX message_bodies_by_use ON message_bodies (used_at);

    CREATE TABLE message_attachments (
        message_id INTEGER NOT NULL REFERENCES message_bodies(message_id) ON DELETE CASCADE,
        position   INTEGER NOT NULL CHECK (position >= 0),
        server_id  TEXT    NOT NULL,
        kind       INTEGER NOT NULL CHECK (kind IN (0, 1, 2, 3)),
        name       TEXT    NOT NULL,
        file_name  TEXT    NOT NULL,
        media_type TEXT    NOT NULL,
        size       INTEGER NOT NULL CHECK (size >= 0),
        is_inline  INTEGER NOT NULL CHECK (is_inline IN (0, 1)),
        content_id TEXT,
        content    BLOB    REFERENCES contents(hash),
        PRIMARY KEY (message_id, position)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX message_attachments_by_content ON message_attachments (content)
        WHERE content IS NOT NULL;

    CREATE TRIGGER message_bodies_gone AFTER DELETE ON message_bodies
        BEGIN
            INSERT OR IGNORE INTO loose_contents (hash) VALUES (old.content);
        END;
    CREATE TRIGGER message_attachments_gone AFTER DELETE ON message_attachments
        WHEN old.content IS NOT NULL
        BEGIN
            INSERT OR IGNORE INTO loose_contents (hash) VALUES (old.content);
        END;

    CREATE TABLE picture_senders (
        account_id  TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        address_key TEXT NOT NULL CHECK (address_key <> ''),
        PRIMARY KEY (account_id, address_key)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE offline_months (
        account_id TEXT    NOT NULL PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
        months     INTEGER NOT NULL CHECK (months BETWEEN 0 AND 1200)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE meeting_answers (
        account_id    TEXT    NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        event_id      TEXT    NOT NULL,
        message_id    INTEGER NOT NULL,
        answer        INTEGER NOT NULL CHECK (answer IN (0, 1, 2)),
        before        INTEGER CHECK (before IN (0, 1, 2)),
        propose_start INTEGER,
        propose_end   INTEGER,
        comment       TEXT    NOT NULL,
        due_at        INTEGER NOT NULL,
        asked_at      INTEGER,
        PRIMARY KEY (account_id, event_id),
        CHECK ((propose_start IS NULL) = (propose_end IS NULL))
    ) STRICT, WITHOUT ROWID;",
    // 7 (D1): the coming days of each account's calendar as they were read last (`agenda.rs`). `starts`
    // and `ends` are milliseconds, or days since 1970 for what lasts all day. `agenda_series` is
    // how a series repeats, which the server tells of the series and not of its meetings.
    "CREATE TABLE agendas (
        account_id TEXT    NOT NULL PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
        starts     INTEGER NOT NULL,
        ends       INTEGER NOT NULL,
        read_at    INTEGER NOT NULL
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE agenda_events (
        account_id TEXT    NOT NULL REFERENCES agendas(account_id) ON DELETE CASCADE,
        server_id  TEXT    NOT NULL,
        series_id  TEXT,
        uid        TEXT,
        title      TEXT    NOT NULL,
        all_day    INTEGER NOT NULL CHECK (all_day IN (0, 1)),
        starts     INTEGER NOT NULL,
        ends       INTEGER NOT NULL CHECK (ends >= starts),
        location   TEXT    NOT NULL,
        join_link  TEXT,
        web_link   TEXT,
        preview    TEXT    NOT NULL,
        organiser  TEXT,
        people     TEXT    NOT NULL,
        answer     INTEGER NOT NULL CHECK (answer BETWEEN 0 AND 4),
        cancelled  INTEGER NOT NULL CHECK (cancelled IN (0, 1)),
        busy       INTEGER NOT NULL CHECK (busy IN (0, 1)),
        private    INTEGER NOT NULL CHECK (private IN (0, 1)),
        repeats    INTEGER NOT NULL CHECK (repeats IN (0, 1)),
        PRIMARY KEY (account_id, server_id)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE agenda_series (
        account_id TEXT    NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        server_id  TEXT    NOT NULL,
        pattern    TEXT,
        read_at    INTEGER NOT NULL,
        PRIMARY KEY (account_id, server_id)
    ) STRICT, WITHOUT ROWID;",
    // 8 (M7): no list is sorted by size; which accounts sort their mail into Focused and Other; the
    // name and the day a sender's pictures were allowed; how long mail is kept is a setting, for
    // all accounts. `space_freed`: when "Free up space" was pressed; older mail is not fetched ahead
    // again. `automatic_replies` (`replies.rs`): what an account's were when they were read last,
    // the zone the user chose, what was changed and not saved, and what "Turn off" turned off.
    "DROP INDEX messages_by_size;
    ALTER TABLE accounts ADD COLUMN sorts_focused INTEGER NOT NULL DEFAULT 1
        CHECK (sorts_focused IN (0, 1));
    ALTER TABLE picture_senders ADD COLUMN name TEXT NOT NULL DEFAULT '';
    ALTER TABLE picture_senders ADD COLUMN allowed_at INTEGER NOT NULL DEFAULT 0;
    DROP TABLE offline_months;
    CREATE TABLE space_freed (
        id       INTEGER NOT NULL PRIMARY KEY CHECK (id = 1),
        freed_at INTEGER NOT NULL
    ) STRICT;
    CREATE TABLE automatic_replies (
        account_id TEXT    NOT NULL PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
        known      TEXT,
        read_at    INTEGER,
        unsaved    TEXT,
        turned_off TEXT,
        CHECK ((known IS NULL) = (read_at IS NULL))
    ) STRICT, WITHOUT ROWID;",
    // 9 (M5): writing (`writing.rs`). `drafts` is what is being written, and the first copy of it: the text is
    // here before the server has it. `fields` (JSON) and `body` (HTML) belong to the core.
    // `revision` counts the changes made here and `saved_revision` is the one the server has. `server_key`
    // finds a draft whose creation got no answer; `asked` is set before the server is asked to
    // create it, or to take a file. `seen_at` and `seen` are how the server's copy was when it was
    // last read, to notice a change made on another device. `dropped` marks one thrown away
    // (hidden, for Undo and until the server's copy is gone too). A file's `stored` is its name
    // below `drafts/`; `origin_*` is the attachment of another message it is a copy of.
    //
    // `outbox` has a row for each draft that is to be sent. It is written before the request is
    // made, so that after a crash a message that may have gone out is never taken for one that has not.
    //
    // `signatures` belong to the user and not to an account; only the choices do.
    "CREATE TABLE drafts (
        id             INTEGER PRIMARY KEY AUTOINCREMENT,
        account_id     TEXT    NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        server_key     TEXT    NOT NULL UNIQUE,
        fields         TEXT    NOT NULL,
        body           TEXT    NOT NULL,
        revision       INTEGER NOT NULL CHECK (revision > 0),
        saved_revision INTEGER NOT NULL DEFAULT 0 CHECK (saved_revision BETWEEN 0 AND revision),
        server_id      TEXT,
        asked          INTEGER NOT NULL DEFAULT 0 CHECK (asked IN (0, 1)),
        seen_at        INTEGER,
        seen           BLOB,
        changed_at     INTEGER NOT NULL,
        saved_at       INTEGER,
        dropped        INTEGER NOT NULL DEFAULT 0 CHECK (dropped IN (0, 1))
    ) STRICT;
    CREATE UNIQUE INDEX drafts_by_server_id ON drafts (account_id, server_id)
        WHERE server_id IS NOT NULL;
    CREATE TABLE draft_files (
        id                INTEGER PRIMARY KEY AUTOINCREMENT,
        draft_id          INTEGER NOT NULL REFERENCES drafts(id) ON DELETE CASCADE,
        name              TEXT    NOT NULL,
        media_type        TEXT    NOT NULL,
        size              INTEGER NOT NULL CHECK (size >= 0),
        content_id        TEXT,
        stored            TEXT,
        server_id         TEXT,
        asked             INTEGER NOT NULL DEFAULT 0 CHECK (asked IN (0, 1)),
        origin_account    TEXT,
        origin_message    TEXT,
        origin_attachment TEXT,
        dropped           INTEGER NOT NULL DEFAULT 0 CHECK (dropped IN (0, 1)),
        CHECK ((origin_message IS NULL) = (origin_attachment IS NULL)),
        CHECK ((origin_message IS NULL) = (origin_account IS NULL))
    ) STRICT;
    CREATE INDEX draft_files_of_draft ON draft_files (draft_id);
    CREATE TABLE outbox (
        draft_id  INTEGER NOT NULL PRIMARY KEY REFERENCES drafts(id) ON DELETE CASCADE,
        state     TEXT    NOT NULL,
        attempts  INTEGER NOT NULL CHECK (attempts >= 0),
        counted   INTEGER NOT NULL CHECK (counted >= 0),
        uploads   INTEGER NOT NULL CHECK (uploads IN (0, 1)),
        queued_at INTEGER NOT NULL
    ) STRICT;
    CREATE TABLE signatures (
        id       INTEGER PRIMARY KEY AUTOINCREMENT,
        name     TEXT    NOT NULL CHECK (name <> ''),
        html     TEXT    NOT NULL,
        position INTEGER NOT NULL
    ) STRICT;
    CREATE TABLE signature_choices (
        account_id TEXT    NOT NULL PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
        for_new     INTEGER REFERENCES signatures(id) ON DELETE SET NULL,
        for_answers INTEGER REFERENCES signatures(id) ON DELETE SET NULL
    ) STRICT, WITHOUT ROWID;",
    // 10 (M6): the full-text index (`my-mail-search`, which owns these tables and has their text).
    my_mail_search::SCHEMA,
    // 11 (M6): what keeps the index true to the messages, and the last searches (`search/`).
    crate::search::KEEPING,
    // 12 (M4): what a deletion for good rests on. `bin` is the folder (Deleted Items or Junk Email) the
    // message or folder lay under when the user was asked, and has to lie under still on the server;
    // NULL: under neither, and 0, which is no folder: it is not to be deleted any more. `was_bin` is
    // the same of `was_in`. `seen_in` and `seen_bin` keep both with the step, for "Try again".
    // `made_here`: the server said that our request made the folder, so Undo may take it away.
    // Of deletions from before, nobody noted it: they are called off, and the mail stays.
    "ALTER TABLE message_deletions ADD COLUMN bin INTEGER;
    ALTER TABLE message_deletions ADD COLUMN was_bin INTEGER;
    UPDATE message_deletions SET was_in = NULL, bin = 0;
    ALTER TABLE folder_changes ADD COLUMN bin INTEGER;
    UPDATE folder_changes SET bin = 0 WHERE forever = 1;
    ALTER TABLE step_changes ADD COLUMN seen_in INTEGER;
    ALTER TABLE step_changes ADD COLUMN seen_bin INTEGER;
    ALTER TABLE folders ADD COLUMN made_here INTEGER NOT NULL DEFAULT 0
        CHECK (made_here IN (0, 1));",
    // 13 (M5): what is known of requests that got no answer. `written` has the hashes (32 bytes each) of
    // the words the server was asked to write into a draft and did not confirm: a draft that has
    // them is ours. `unanswered`: an attempt to send ended without an answer, so a message that turns
    // out to be sent may have been sent by us; of one that waits from before, only its state
    // says so.
    "ALTER TABLE drafts ADD COLUMN written BLOB NOT NULL DEFAULT x'';
    ALTER TABLE outbox ADD COLUMN unanswered INTEGER NOT NULL DEFAULT 0
        CHECK (unanswered IN (0, 1));
    UPDATE outbox SET unanswered = 1 WHERE state LIKE 'sending%' OR state LIKE 'unknown%';",
    // 14 (M4): the Flagged favourite is in the order of what is due, and what has no day comes last
    // (`list.rs`, which writes the same expression).
    "DROP INDEX messages_flagged;
    CREATE INDEX messages_flagged ON messages (coalesce(flag_due, 9223372036854775807),
        received_at DESC, id DESC, folder_id, is_read, has_attachments, classification)
        WHERE flag = 1;",
    // 15 (M5): which drafts only this computer has, and changed, so that their rows in Drafts are written
    // again (`draft_rows.rs`).
    crate::draft_rows::KEEPING,
    // 16 (M5): which draft took the place of one that was left behind on the server when it moved. Until the old
    // one was looked at, the new one is not sent. Which one it was is not known of those from before.
    "ALTER TABLE drafts ADD COLUMN left_for INTEGER REFERENCES drafts(id) ON DELETE SET NULL;",
    // 17 (M5): what the user agreed to send: this version, from this account, with these files (their numbers,
    // with commas between). Of what waits from before, that is what is there.
    "ALTER TABLE drafts ADD COLUMN version INTEGER NOT NULL DEFAULT 1 CHECK (version > 0);
    ALTER TABLE outbox ADD COLUMN agreed_version INTEGER NOT NULL DEFAULT 1;
    ALTER TABLE outbox ADD COLUMN agreed_account TEXT NOT NULL DEFAULT '';
    ALTER TABLE outbox ADD COLUMN agreed_files TEXT NOT NULL DEFAULT '';
    UPDATE outbox SET
        agreed_account = (SELECT account_id FROM drafts WHERE id = draft_id),
        agreed_files = coalesce((SELECT group_concat(id, ',') FROM (SELECT id FROM draft_files AS f
            WHERE f.draft_id = outbox.draft_id AND f.dropped = 0 ORDER BY id)), '');",
    // 18: accounts of other providers. The table is changed where it stands: every row of mail hangs off
    // `accounts(id)`, and dropping the table for a new one would delete them all. No row is written here, of this table
    // or another; what is there is Microsoft's, which the default says.
    //
    // `provider` and `identity` are `Identity`'s two texts, but Microsoft's two ids stay in their own columns and
    // `identity` is NULL there, so that nothing is said twice. The checks on those columns stand as they were: they let
    // NULL pass, and `accounts_identity` says who may have it. `access` is how the mail is reached (`MailAccess`).
    "ALTER TABLE accounts ALTER COLUMN kind DROP NOT NULL;
    ALTER TABLE accounts ALTER COLUMN tenant_id DROP NOT NULL;
    ALTER TABLE accounts ALTER COLUMN object_id DROP NOT NULL;
    ALTER TABLE accounts ADD COLUMN provider TEXT NOT NULL DEFAULT 'microsoft'
        CHECK (provider IN ('microsoft', 'google', 'mail_server'));
    ALTER TABLE accounts ADD COLUMN identity TEXT CHECK (length(identity) BETWEEN 1 AND 1024);
    ALTER TABLE accounts ADD COLUMN access TEXT NOT NULL DEFAULT 'graph'
        CHECK (access IN ('graph', 'gmail', 'imap'));
    ALTER TABLE accounts ADD CONSTRAINT accounts_identity CHECK (CASE provider
        WHEN 'microsoft' THEN kind IS NOT NULL AND tenant_id IS NOT NULL AND object_id IS NOT NULL
            AND identity IS NULL AND access = 'graph'
        ELSE kind IS NULL AND tenant_id IS NULL AND object_id IS NULL AND identity IS NOT NULL
            AND registration_client_id IS NULL AND access <> 'graph' END);
    CREATE UNIQUE INDEX accounts_by_identity ON accounts (provider, identity)
        WHERE identity IS NOT NULL;",
    // 19: the servers of an account, what it can do and was permitted, and the folders the user confirmed
    // (`providers.rs`, `dav_servers.rs`, `roles.rs`).
    crate::providers::SCHEMA,
    // 20: ids that change, and what an answer needs of the message it answers (`ids.rs`, `draft_answers.rs`).
    crate::ids::SCHEMA,
    // 21: one cursor for a mailbox that is followed as a whole (`mailbox_sync.rs`).
    crate::mailbox_sync::SCHEMA,
    // 22: by what a snoozed message is found again when it comes under another id (`actions/snooze.rs`); how often a message in doubt was
    // looked for in vain, which is no failure of its changes (`actions/queue.rs`); where the server last had a message that it says it moved
    // (`actions/steps.rs`); and which was the newest row when one got the id it has, so that two rows can be told to be one mail
    // (`ids.rs`).
    "ALTER TABLE snoozes ADD COLUMN internet_id TEXT;
    ALTER TABLE snoozes ADD COLUMN received_at INTEGER;
    ALTER TABLE snoozes ADD COLUMN size INTEGER;
    UPDATE snoozes SET internet_id = m.internet_id, received_at = coalesce(m.arrived_at, m.received_at), size = m.size
        FROM messages AS m WHERE m.account_id = snoozes.account_id AND m.server_id = snoozes.server_id;
    ALTER TABLE message_shadows ADD COLUMN looks INTEGER NOT NULL DEFAULT 0 CHECK (looks >= 0);
    ALTER TABLE message_arrivals ADD COLUMN came_from INTEGER REFERENCES folders (id) ON DELETE SET NULL;
    ALTER TABLE messages ADD COLUMN named_after INTEGER NOT NULL DEFAULT 0;",
    // 23: whose turn it is with a server that has no time, and since when a change waits (`actions/pace.rs`); and the numbering a
    // folder was looked through with (`ids.rs`).
    crate::actions::pace::SCHEMA,
    // 24: the entries the keyring still has to lose (`entries.rs`).
    crate::entries::SCHEMA,
    // 25: what a mail server's adapter noted of a move that takes several steps (`actions/begun.rs`); and whether a message was sent on from
    // where it is awaited (`actions/overlay.rs`). Since which round of the folder list a folder is said to be gone that others may have been taken
    // out of (`folders.rs`); and whether a folder's numberings count upwards (`ids.rs`).
    "ALTER TABLE message_shadows ADD COLUMN begun TEXT CHECK (octet_length(begun) <= 65536);
    ALTER TABLE message_arrivals ADD COLUMN overtaken INTEGER NOT NULL DEFAULT 0 CHECK (overtaken IN (0, 1));
    ALTER TABLE folders ADD COLUMN leaving INTEGER NOT NULL DEFAULT 0 CHECK (leaving BETWEEN 0 AND 2);
    ALTER TABLE folder_numberings ADD COLUMN counts_up INTEGER NOT NULL DEFAULT 1 CHECK (counts_up IN (0, 1));",
    // 26: the places of a message in a mailbox that has labels (`actions/labels.rs`). Nobody noted them so far, so such a mailbox is read
    // anew, and what is here stays meanwhile.
    "ALTER TABLE messages ADD COLUMN places INTEGER CHECK (places BETWEEN 0 AND 63);
    ALTER TABLE message_shadows ADD COLUMN places INTEGER CHECK (places BETWEEN 0 AND 63);
    UPDATE sync_passes SET last = last + 1 WHERE EXISTS (SELECT 1 FROM mailbox_sync);
    UPDATE mailbox_sync SET cursor_kind = NULL, cursor = NULL, pass_open = 1,
        pass = (SELECT last FROM sync_passes);",
    // 27: mail that goes out through a server of its own, sealed, and what became of it; and what a draft is for (`parcels.rs`).
    crate::parcels::SCHEMA,
    // 28: rules for new mail (`rules.rs`).
    crate::rules::SCHEMA,
    // 29: whether what the user said yes to is still as it was when they were asked (`actions/deletions.rs`).
    crate::actions::deletions::SCHEMA,
    // 30: calendars: their events, what waits to be written to them, and what is shown (`calendars/`).
    crate::calendars::SCHEMA,
    // 31: contacts: people and their groups, what waits to be written to them, and what is shown (`contacts/`).
    crate::contacts::SCHEMA,
    // 32: what the pages of an account say: whether my-mail guessed which folder is which, and nobody has looked at it (`roles.rs`); whether a
    // server of calendars or contacts has a password of its own, and whether the user wants none (`dav_servers.rs`).
    "ALTER TABLE account_servers ADD COLUMN folders_guessed INTEGER NOT NULL DEFAULT 0 CHECK (folders_guessed IN (0, 1));
    ALTER TABLE account_dav_servers ADD COLUMN own_sign_in INTEGER NOT NULL DEFAULT 0 CHECK (own_sign_in IN (0, 1));
    CREATE TABLE account_dav_declined (
        account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        service    TEXT NOT NULL CHECK (service IN ('calendars', 'contacts')),
        PRIMARY KEY (account_id, service)
    ) STRICT, WITHOUT ROWID;",
    // 33: conversations where the server does not say them (`threads.rs`).
    crate::threads::SCHEMA,
    // 34: the index has the first three letters of words too, and every message is indexed again.
    crate::search::THREE_LETTERS,
    // 35: the numbers of labels, whether the folder pane shows them, and their messages in order (`labels.rs`).
    crate::labels::SCHEMA,
    // 36: what was written in a form of the calendar outlives a new start as long as it can be taken back (`calendars/keeps.rs`).
    crate::calendars::SENT_DRAFTS,
    // 37: what comes in from files and goes out as files (`imports/`, `exports.rs`).
    crate::imports::SCHEMA,
    // 38: whom a change of a group didn't find (`contacts/sought.rs`).
    crate::contacts::SOUGHT,
    // Where a draft at Gmail stands, the files each version of a draft was made with, and whether one was gone (`draft_copies.rs`).
    crate::draft_copies::MORE,
    // 40: mail that is signed or encrypted: as it came, what of it is protected, and what opening it told (`protected.rs`).
    crate::protected::SCHEMA,
    // 41: drafts that are encrypted for their writer, and how each is to go out (`sealed_drafts.rs`).
    crate::sealed_drafts::SCHEMA,
    // 42: the calendar new events go to (`calendars/managing.rs`).
    crate::calendars::FOR_NEW,
    // 43: when the user works, by their mailboxes, and the last searches among the events (`calendars/working.rs`).
    crate::calendars::WORKING,
    // 44: which of our keys opens an encrypted draft and its files (`sealed_drafts.rs`).
    crate::sealed_drafts::SEALED_FOR,
    // 45: what a mail server's adapter noted of a deletion for good that takes several steps (`actions/begun.rs`).
    crate::actions::begun::OF_DELETIONS,
    // 46: what the user answered to invitations by mail (`meeting_orders.rs`).
    crate::meeting_orders::SCHEMA,
    // 47: a draft that was to be sent when my-mail ended, of which nobody knew whether it goes encrypted (`sealed_drafts.rs`).
    crate::sealed_drafts::HELD_BACK,
    // 48: which of an event's reminders the user is done with (`calendars/keeps.rs`).
    crate::calendars::EACH_REMINDER,
    // 49: the files that go with events (`calendars/files.rs`).
    crate::calendars::FILES,
    // 50: what came by mail and is on its way into a calendar, with the answer that follows (`meeting_orders/takes.rs`).
    crate::meeting_orders::takes::SCHEMA,
    // 51: the texts of encrypted messages that were opened, when the user wants to find them by their words (`opened_texts.rs`); and whom an
    // attached message names in Bcc (`writing.rs`).
    crate::opened_texts::SCHEMA,
    // 52: whether what an import made stayed because something of the user's is in it (`imports/`).
    crate::imports::IN_USE,
    // 53: which of the subjects inside of messages were hidden, and which are only the ones that were signed (`protected.rs`).
    crate::protected::SIGNED_SUBJECT,
    // 54: a cut whose new series was deleted again, so that it is made under another key next time (`calendars/again.rs`).
    crate::calendars::TAKEN_BACK,
    // 55: when the user did a change in a calendar or to a contact (`calendars/schema.rs`).
    crate::calendars::MADE_AT,
    // 56: what the user knows of a move that goes on for a day (`calendars/schema.rs`).
    crate::calendars::LATE_TOLD,
    // 57: whether the user gave the account its name, or it was found once (`accounts.rs`).
    crate::accounts::IS_NAMED,
];

/// The schema version this build creates and understands.
pub const SCHEMA_VERSION: u32 = 57;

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
    address::register(connection).map_err(sqlite)?;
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
pub(crate) mod tests {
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

    /// Every table, in the order of the alphabet.
    const TABLES: [&str; 142] = [
        "account_addresses",
        "account_capabilities",
        "account_dav_declined",
        "account_dav_hosts",
        "account_dav_servers",
        "account_permissions",
        "account_sending",
        "account_servers",
        "accounts",
        "action_steps",
        "agenda_events",
        "agenda_series",
        "agendas",
        "automatic_replies",
        "calendar_windows",
        "calendars",
        "categories",
        "change_kept",
        "change_own",
        "chosen_keys",
        "collapsed_accounts",
        "collapsed_folders",
        "confirmed_folders",
        "contact_accounts",
        "contact_addresses",
        "contact_deletions",
        "contact_group_says",
        "contact_groups",
        "contact_index",
        "contact_index_config",
        "contact_index_data",
        "contact_index_docsize",
        "contact_index_idx",
        "contact_places",
        "contact_texts",
        "contacts",
        "contacts_apart",
        "contents",
        "draft_answers",
        "draft_copies",
        "draft_files",
        "drafts",
        "drafts_to_list",
        "entries_to_remove",
        "event_drafts",
        "event_files",
        "event_index",
        "event_index_config",
        "event_index_data",
        "event_index_docsize",
        "event_index_idx",
        "event_left_out",
        "event_texts",
        "events",
        "export_files",
        "export_items",
        "export_losses",
        "export_shelves",
        "exports",
        "favourite_folders",
        "folder_changes",
        "folder_list_sync",
        "folder_numberings",
        "folders",
        "group_members",
        "group_members_sought",
        "handed_out",
        "import_calls",
        "import_folders",
        "import_hours",
        "import_items",
        "import_losses",
        "import_made",
        "import_shelves",
        "import_targets",
        "import_there",
        "import_things",
        "imports",
        "item_change_links",
        "item_changes",
        "item_notices",
        "labels",
        "loose_contents",
        "mailbox_missing",
        "mailbox_sync",
        "meeting_answers",
        "meeting_replies",
        "meeting_takes",
        "meetings_by_mail",
        "message_arrivals",
        "message_attachments",
        "message_bodies",
        "message_categories",
        "message_changes",
        "message_deletions",
        "message_refs",
        "message_shadows",
        "message_sources",
        "message_sync",
        "messages",
        "missing_messages",
        "notice_mails",
        "occurrences",
        "opened_messages",
        "opened_text_rule",
        "opened_texts",
        "outbox",
        "parcel_ids",
        "parcels",
        "picture_senders",
        "read_marks",
        "recent_event_searches",
        "recent_folders",
        "recent_searches",
        "recipients",
        "reminder_marks",
        "rule_accounts",
        "rule_mail",
        "rule_marks",
        "rule_steps",
        "rules",
        "search_categories",
        "search_documents",
        "search_index",
        "search_index_config",
        "search_index_data",
        "search_index_docsize",
        "search_index_idx",
        "search_prints",
        "search_queue",
        "sender_rules",
        "sending_pace",
        "signature_choices",
        "signatures",
        "snoozed_folders",
        "snoozes",
        "space_freed",
        "sqlite_sequence",
        "step_changes",
        "sync_passes",
        "thread_ids",
        "work_times",
    ];

    #[test]
    fn the_real_migrations_build_every_table() {
        let mut connection = memory();
        assert_eq!(
            migrate(&mut connection, Path::new(PATH), MIGRATIONS).unwrap(),
            SCHEMA_VERSION
        );
        assert_eq!(tables(&connection), TABLES);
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

    /// Something for every table, by the migration that brought it.
    pub(crate) const ROWS: [&str; SCHEMA_VERSION as usize] = [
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
            "INSERT INTO message_categories (message_id, position, name, name_key) VALUES (9, 0, 'Trips', 'trips');
             INSERT INTO action_steps (id, kind) VALUES (3, 'read');
             INSERT INTO step_changes (step_id, message_id, field, account_id, server_id, was, \
                became) SELECT 3, 9, 0, id, 'm', '0', '1' FROM accounts;
             INSERT INTO message_shadows (message_id, folder_id, is_read, flag, classification, \
                categories) VALUES (9, 5, 0, 0, 0, '[]');
             INSERT INTO message_changes VALUES (9, 0, 3, '1');
             INSERT INTO message_arrivals (message_id, folder_id, rounds) VALUES (9, 5, 0);
             INSERT INTO message_deletions (account_id, server_id, was_in, shown_in, step_id) \
                SELECT id, 'gone', 5, 5, 3 FROM accounts;
             INSERT INTO read_marks VALUES (5, 1, 3);
             INSERT INTO folder_changes (folder_id, step_id, server_name, server_hidden) \
                VALUES (5, 3, 'Folder', 0);
             INSERT INTO snoozed_folders SELECT id, 5 FROM accounts;
             INSERT INTO snoozes (account_id, server_id, until) SELECT id, 'm', 9 FROM accounts;
             INSERT INTO recent_folders VALUES (5, 1);
             INSERT INTO categories (account_id, name_key, name, wanted) \
                SELECT id, 'trips', 'Trips', 1 FROM accounts;
             INSERT INTO sender_rules (account_id, address_key, address, name) \
                SELECT id, 'you@example.com', 'you@example.com', 'You' FROM accounts;",
            "INSERT INTO contents VALUES (zeroblob(32), 4);
             INSERT INTO loose_contents VALUES (zeroblob(31));
             INSERT INTO message_bodies VALUES (9, 0, 1, zeroblob(32), '[]', '[]', NULL, NULL, 1);
             INSERT INTO message_attachments VALUES (9, 0, 'a', 0, 'a', 'a', '', 4, 1, 'a', \
                zeroblob(32));
             INSERT INTO picture_senders (account_id, address_key) \
                SELECT id, 'you@example.com' FROM accounts;
             INSERT INTO offline_months SELECT id, 0 FROM accounts;
             INSERT INTO meeting_answers SELECT id, 'e', 9, 0, NULL, NULL, NULL, '', 1, NULL \
                FROM accounts;",
            "INSERT INTO agendas SELECT id, 1, 2, 3 FROM accounts;
             INSERT INTO agenda_events SELECT id, 'e', 's', NULL, 'Title', 0, 1, 2, '', NULL, NULL, \
                '', NULL, '[]', 0, 0, 1, 0, 1 FROM accounts;
             INSERT INTO agenda_series SELECT id, 's', NULL, 3 FROM accounts;",
            "INSERT INTO space_freed VALUES (1, 5);
             INSERT INTO automatic_replies SELECT id, '{}', 3, NULL, NULL FROM accounts;",
            "INSERT INTO drafts (id, account_id, server_key, fields, body, revision, changed_at) \
                SELECT 4, id, 'k', '{}', '', 1, 1 FROM accounts;
             INSERT INTO draft_files (draft_id, name, media_type, size) VALUES (4, 'a', '', 1);
             INSERT INTO outbox (draft_id, state, attempts, counted, uploads, queued_at) \
               VALUES (4, 'queued', 0, 0, 0, 1);
             INSERT INTO signatures VALUES (1, 'Work', '', 0);
             INSERT INTO signature_choices SELECT id, 1, NULL FROM accounts;",
            "INSERT INTO search_documents VALUES (24, 9, 3, 0);
             INSERT INTO search_index (rowid, subject) VALUES (24, 'subject ');
             INSERT INTO search_categories VALUES (9, 'trips ');",
            "INSERT INTO search_queue VALUES (9, 3, 1) ON CONFLICT DO NOTHING;
             INSERT INTO search_prints VALUES (9, zeroblob(32));
             INSERT INTO recent_searches VALUES ('budget', 1);",
            "UPDATE message_deletions SET bin = 5, was_bin = 5;
             UPDATE folder_changes SET bin = 5;
             UPDATE step_changes SET seen_in = 5, seen_bin = 5;
             UPDATE folders SET made_here = 1;",
            "UPDATE drafts SET written = zeroblob(32);
             UPDATE outbox SET unanswered = 1;",
            // Another order of an index: nothing new is kept.
            "",
            "INSERT INTO drafts_to_list (draft_id) VALUES (4) ON CONFLICT DO NOTHING;",
            "UPDATE drafts SET left_for = 4;",
            "UPDATE drafts SET version = 2;",
            // Its columns belong to other providers' accounts (`migration_tests.rs`).
            "",
            "INSERT INTO account_servers (account_id, origin, incoming_host, incoming_port, incoming_encryption, \
                incoming_login, incoming_pinned, outgoing_host, outgoing_port, outgoing_encryption, outgoing_login, outgoing_pinned) \
                SELECT id, 'typed', 'imap.example.com', 993, 'tls', 'me', NULL, \
                'smtp.example.com', 587, 'start_tls', 'me', zeroblob(32) FROM accounts;
             INSERT INTO account_capabilities SELECT id, 'folder', 0, 0, 0, 'none', 0, 1, 'parcel', 'ours', 0, 1, 0, \
                0, 0 FROM accounts;
             INSERT INTO account_dav_servers (account_id, service, address, login, origin, only_public) \
                SELECT id, 'calendars', 'https://dav.example.com/', 'me', 'dns', 1 \
                FROM accounts;
             INSERT INTO account_dav_hosts SELECT account_id, service, 'cal.example.com', 443 FROM account_dav_servers;
             INSERT INTO account_permissions SELECT id, 'openid' FROM accounts;
             INSERT INTO confirmed_folders SELECT id, 'archive', 'folder' FROM accounts;",
            "UPDATE folders SET address = 'Work/' || id;
             UPDATE messages SET internet_id = id || '@example.com';
             UPDATE message_deletions SET internet_id = 'gone@example.com', received_at = 5, size = 6;
             INSERT INTO draft_answers SELECT id, account_id, 1, 'm', 'm@example.com', '<a@example.com>' FROM drafts;",
            "INSERT INTO mailbox_sync SELECT id, 'done', 'history', 1, 0, 5 FROM accounts;
             INSERT INTO mailbox_missing SELECT id, 'gone', 1, 5 FROM accounts;",
            "UPDATE snoozes SET internet_id = 'asleep@example.com', received_at = 5, size = 6;
             UPDATE message_shadows SET looks = 3;
             UPDATE message_arrivals SET came_from = folder_id;
             UPDATE messages SET named_after = 9;",
            "INSERT INTO sending_pace SELECT id, 1, 1, 1, 1 FROM accounts;
             UPDATE message_shadows SET turn = 1;
             UPDATE message_shadows SET held_until = 7;
             UPDATE message_deletions SET turn = 1;
             UPDATE folder_changes SET turn = 1;
             UPDATE categories SET turn = 1;
             UPDATE sender_rules SET turn = 1;
             UPDATE action_steps SET begun_at = 5;
             INSERT INTO folder_numberings (folder_id, every, numbering) SELECT id, 'f.', 'f.2.' FROM folders;",
            "INSERT INTO entries_to_remove VALUES ('mail_server', 'imap.example.com/me');",
            "UPDATE message_shadows SET begun = 'a note';
             UPDATE message_arrivals SET overtaken = 1;
             UPDATE folders SET leaving = 1;
             UPDATE folder_numberings SET counts_up = 0;",
            "UPDATE messages SET places = 3;
             UPDATE message_shadows SET places = 1;",
            "INSERT INTO parcels (draft_id, position, version, account_id, files, protection, internet_id, written_at, \
                utc_offset_minutes, sender, recipients, file, size, sha256, is_8bit, is_international) \
                SELECT 4, 0, 2, id, '', 'none', 'one@example.com', 5, 120, 'me@example.com', '[]', 'file-1-1', 9, \
                zeroblob(32), 0, 0 FROM accounts;
             INSERT INTO parcel_ids SELECT 'two@example.com', id, 'one@example.com', 5 FROM accounts;
             INSERT INTO account_sending SELECT id, NULL, 1, 0, 5, 0, NULL FROM accounts;
             INSERT INTO draft_copies (id, draft_id, account_id, server_id, internet_id, size, revision, is_readable, state, asked_at) \
             SELECT 1, 4, id, 'd', 'three@example.com', 9, 1, 1, 'there', 5 FROM accounts;
             UPDATE drafts SET purpose = 'meeting', meeting = '{}';",
            "INSERT INTO rules (id, account_id, at_server, place, name, rule, is_on) SELECT 1, id, 0, 0, 'Travel', '{}', 1 FROM accounts;
            INSERT INTO rule_accounts (account_id, is_warned) SELECT id, 1 FROM accounts;
            INSERT INTO rule_mail (message_id) VALUES (9);
            INSERT INTO rule_marks SELECT id, zeroblob(16), 5 FROM accounts;
            INSERT INTO rule_steps SELECT id, 1 FROM action_steps LIMIT 1;",
            "UPDATE messages SET place_stamp = 1;
             UPDATE folders SET place_stamp = 1;
             UPDATE message_deletions SET way = '5.1', was_way = '';
             UPDATE folder_changes SET way = '';
             UPDATE step_changes SET seen_way = '';",
            "INSERT INTO calendars (account_id, remote_id, record, position) SELECT id, 'main', '{}', 0 FROM accounts;
             INSERT INTO calendar_windows (calendar_id, is_main, starts, ends, zone, rules, looked_at) \
                SELECT id, 1, 0, 9, 'Etc/UTC', 'rules', 1 FROM calendars;
             INSERT INTO events (calendar_id, remote_id, title) SELECT id, 'event', 'Lunch' FROM calendars;
             INSERT INTO event_texts (event_id, record, print) SELECT id, '{}', zeroblob(32) FROM events;
             INSERT INTO event_left_out SELECT id, 'series', '19700101', 1, 0 FROM calendars;
             INSERT INTO occurrences (event_id, key, all_day, starts, ends, is_long, is_shown, calendar_id, title, place, show_as, \
                privacy, signs, waits) SELECT id, '', 0, 1, 2, 0, 1, calendar_id, title, place, 0, 0, 0, 0 FROM events;
             INSERT INTO item_changes (step, account_id, calendar_id, event_id, kind, call, state) \
                SELECT 1, c.account_id, c.id, e.id, 'event', '{}', 'held' FROM events AS e \
                JOIN calendars AS c ON c.id = e.calendar_id;
             INSERT INTO change_kept (change_id, text) SELECT id, 'kept' FROM item_changes;
             INSERT INTO change_own (change_id, position, fields, text) SELECT id, 0, '[]', 'kept' FROM item_changes;
             INSERT INTO handed_out (account_id, name, kind, key, change_id, plan, stage, at) \
                SELECT account_id, 'id:event', 'invited', '', id, 0, 0, 5 FROM item_changes;
             INSERT INTO meetings_by_mail (account_id, uid, delegates, is_checked, changed_at) \
                SELECT id, zeroblob(32), '[]', 0, 5 FROM accounts;
             INSERT INTO event_drafts (account_id, is_change, fields, all_day, starts, ends, changed_at) \
                SELECT id, 0, '{}', 0, 1, 2, 3 FROM accounts;
             INSERT INTO reminder_marks (event_id, key, all_day, starts, snoozed_until) SELECT id, '', 0, 1, 5 FROM events;
             INSERT INTO item_notices (account_id, what, at) SELECT id, 'mail', 5 FROM accounts;
             INSERT INTO event_index (rowid, title) SELECT id, 'lunch' FROM events;",
            "INSERT INTO contact_places (account_id, remote_id, record, position) SELECT id, 'main', '{}', 0 FROM accounts;
             INSERT INTO contacts (place_id, account_id, remote_id, member_id, name, is_star_here) \
                SELECT id, account_id, 'lena', 'lena', 'Lena', 1 FROM contact_places UNION ALL \
                SELECT id, account_id, 'sam', 'sam', 'Sam', 0 FROM contact_places;
             INSERT INTO contact_texts (contact_id, record, print, kept) SELECT id, '{}', zeroblob(32), 'kept' FROM contacts;
             INSERT INTO contact_addresses SELECT id, 0, 'lena@example.com', 'lena@example.com' FROM contacts;
             INSERT INTO contact_groups (account_id, place_id, remote_id, record, name) \
                SELECT account_id, id, 'board', '{}', 'Board' FROM contact_places;
             INSERT INTO contact_group_says SELECT id, 'lena' FROM contact_groups;
             INSERT INTO group_members SELECT g.id, c.id FROM contact_groups AS g JOIN contacts AS c;
             INSERT INTO contacts_apart SELECT min(id), max(id) FROM contacts GROUP BY account_id;
             INSERT INTO contact_accounts SELECT id, 1, 1 FROM accounts;
             INSERT INTO contact_deletions SELECT id, 'gone', 5 FROM contact_places;
             INSERT INTO item_changes (step, account_id, place_id, group_id, kind, call, state) \
                SELECT 2, account_id, place_id, id, 'contact', '{}', 'held' FROM contact_groups;
             INSERT INTO item_change_links (change_id, what, contact_id) \
                SELECT i.id, 0, c.id FROM item_changes AS i JOIN contacts AS c ON c.account_id = i.account_id \
                WHERE i.kind = 'contact';
             INSERT INTO contact_index (rowid, name) SELECT id, 'lena' FROM contacts;",
            "UPDATE account_servers SET folders_guessed = 1;
             UPDATE account_dav_servers SET own_sign_in = 1;
             INSERT INTO account_dav_declined SELECT id, 'contacts' FROM accounts;",
            "INSERT INTO thread_ids SELECT id, 'm@example.com', 'my-mail:9' FROM accounts;
             INSERT INTO message_refs SELECT id, '<a@example.com>' FROM messages;
             UPDATE messages SET conversation_id = 'my-mail:9';",
            "INSERT INTO search_documents SELECT 25, 9, 3, 0 WHERE NOT EXISTS (SELECT 1 FROM search_documents);
             INSERT INTO search_index (rowid, subject) SELECT docid, 'subject ' FROM search_documents WHERE docid = 25;
             INSERT OR IGNORE INTO search_prints VALUES (9, zeroblob(32));",
            // Its category went while it was hidden, and may come back.
            "INSERT INTO labels (account_id, name_key, shown) \
                VALUES ('00000000-0000-4000-8000-000000000001', 'hidden', 0);",
            "UPDATE event_drafts SET sent_step = 1;",
            "INSERT INTO imports (id, account_id, kind, name, record, state, reason, retry_at, target_folder, new_name, chosen, \
                bytes, created_at, started_at) SELECT 2, id, 'mail', 'old.mbox', '{}', 'waiting', 'offline', 9, 'top', 'Old', 1, 5, \
                7, 8 FROM accounts;
             INSERT INTO import_folders VALUES (2, 1, NULL, 'Inbox', 'sent', 1, 1, 5, '[]', 'there', 'f', 'p', 1, 1, 0);
             INSERT INTO import_items VALUES (2, 1, 1, 0, 0, 5, 5, 'asked', 1, 0, 2, 0, 9, 'm@example.com', zeroblob(32), 5, 5, 1, 1, '[\"Work\"]', 0, NULL, 0, 0);
             INSERT INTO import_there VALUES (2, 1, 'n@example.com', 5);
             INSERT INTO import_losses VALUES (2, 1, 1, 1, 5, 'no_file', 'a.pdf', 1, 5, 1, NULL, NULL, NULL);
             INSERT INTO import_shelves VALUES (2, 1, 'calendar', 'Club', 1);
             INSERT INTO import_targets (import_id, kind, name, state, remote_id, chosen) VALUES (2, 'calendar', 'Old', 'there', 'c', 1);
             INSERT INTO import_things VALUES (2, 1, 1, 0, 'asked', 0, 1);
             INSERT INTO import_made VALUES (2, 1, 0, 5, 'e', '{}', NULL, 'there', '1');
             INSERT INTO import_calls VALUES (99, 2, 'calendar', 'make', 1, 0, 1);
             INSERT INTO import_hours SELECT id, 5, 5 FROM accounts;
             INSERT INTO exports (id, account_id, kind, place, state, created_at) SELECT 3, id, 'mbox', '/tmp', 'queued', 7 \
                FROM accounts;
             INSERT INTO export_files VALUES (3, 1, 5, 'Inbox.mbox', 0, 0);
             INSERT INTO export_items VALUES (3, 1, 1, 5, 5, 5, 'waiting', NULL, NULL);
             INSERT INTO export_shelves VALUES (3, 1, 7, 'Work', 'ready', NULL, 90, 4, 0, 1);
             INSERT INTO export_losses VALUES (3, 1, 1, 'Race', 'file', 'map.pdf', NULL);",
            "INSERT INTO group_members_sought (group_id, remote_id, joins, at) SELECT id, 'mia', 1, 5 FROM contact_groups;",
            "UPDATE draft_copies SET remote = 'at', files = '1';
             UPDATE drafts SET was_gone = 1;",
            "INSERT INTO message_sources SELECT message_id, content FROM message_bodies;
             INSERT INTO opened_messages (message_id, key_name, subject, subject_key) VALUES (9, x'01', 'Inside', 'inside');
             INSERT INTO chosen_keys VALUES (9, '', x'01');
             UPDATE messages SET protection = 2;",
            "UPDATE drafts SET body = '', sealed = x'01', protection = 'encrypted', erase = 1;
             UPDATE draft_files SET sealed_size = 9;",
            "UPDATE calendars SET for_new = 1 WHERE id = (SELECT min(id) FROM calendars);",
            "INSERT INTO work_times SELECT id, 31, 480, 1020, 'Europe/Berlin' FROM accounts;
             INSERT INTO recent_event_searches VALUES ('planning', 1);",
            "UPDATE drafts SET sealed_for = zeroblob(16) WHERE sealed IS NOT NULL;
             UPDATE draft_files SET sealed_for = zeroblob(16) WHERE sealed_size IS NOT NULL;",
            "UPDATE message_deletions SET begun = 'a note';",
            "INSERT INTO meeting_replies (account_id, uid, occurrence, about, answer, stamped_at, draft_id) \
                SELECT id, zeroblob(32), '', '', 0, 5, NULL FROM accounts;
             INSERT INTO notice_mails (notice_id, draft_id, press) SELECT n.id, d.id, d.id FROM item_notices AS n, drafts AS d;",
            "UPDATE drafts SET held_back = 1;",
            "UPDATE reminder_marks SET minutes = 15;",
            "INSERT INTO event_files (stored, draft_id, change_id) \
                SELECT 'file-1', (SELECT min(id) FROM event_drafts), (SELECT min(id) FROM item_changes);",
            "INSERT INTO meeting_takes (change_id, account_id, uid, occurrence, about) \
                SELECT id, account_id, zeroblob(32), '', '' FROM item_changes;",
            "INSERT INTO opened_text_rule VALUES (1, 'kept');
             INSERT INTO opened_texts SELECT message_id, x'01', 'The words inside' FROM message_bodies;
             UPDATE draft_files SET hidden = 'asks', hidden_count = 2;",
            "UPDATE import_targets SET is_in_use = 1;",
            "UPDATE opened_messages SET is_hidden = 0;",
            "UPDATE item_changes SET taken_back = 1;",
            "UPDATE item_changes SET made_at = 5;",
            "UPDATE item_changes SET late_told = 'said';",
            "UPDATE accounts SET is_named = 1;",
    ];

    /// The same of changes in calendars and contacts.
    #[test]
    fn migration_55_lets_old_changes_wait_from_now_on() {
        let mut connection = memory();
        for (step, data) in ROWS[..54].iter().enumerate() {
            migrate(&mut connection, Path::new(PATH), &MIGRATIONS[..=step]).unwrap();
            connection.execute_batch(data).unwrap();
        }
        let before = my_mail_model::Timestamp::now().unix_millis() - 1000;
        migrate(&mut connection, Path::new(PATH), &MIGRATIONS[..55]).unwrap();
        let after = my_mail_model::Timestamp::now().unix_millis();
        let (first, last): (i64, i64) = connection
            .query_row(
                "SELECT min(made_at), max(made_at) FROM item_changes",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert!(before <= first && last <= after);
    }

    /// Nobody noted when the steps from before were taken: they count from the update, not from the beginning of time.
    #[test]
    fn migration_23_lets_old_steps_wait_from_now_on() {
        let mut connection = memory();
        for (step, data) in ROWS[..22].iter().enumerate() {
            migrate(&mut connection, Path::new(PATH), &MIGRATIONS[..=step]).unwrap();
            connection.execute_batch(data).unwrap();
        }
        // SQLite's time is in whole seconds.
        let before = my_mail_model::Timestamp::now().unix_millis() - 1000;
        migrate(&mut connection, Path::new(PATH), &MIGRATIONS[..23]).unwrap();
        let after = my_mail_model::Timestamp::now().unix_millis();
        let (first, last): (i64, i64) = connection
            .query_row(
                "SELECT min(begun_at), max(begun_at) FROM action_steps",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert!(before <= first && last <= after);
    }

    /// What waits in the outbox from before is agreed to as it is, without the files that were taken out.
    #[test]
    fn migration_17_agrees_to_what_waits() {
        let mut connection = memory();
        for (step, data) in ROWS[..16].iter().enumerate() {
            migrate(&mut connection, Path::new(PATH), &MIGRATIONS[..=step]).unwrap();
            connection.execute_batch(data).unwrap();
        }
        connection
            .execute_batch(
                "INSERT INTO draft_files (id, draft_id, name, media_type, size, dropped) \
                 VALUES (7, 4, 'b', '', 1, 0), (8, 4, 'c', '', 1, 1);
                 INSERT INTO drafts (id, account_id, server_key, fields, body, revision, changed_at) \
                   SELECT 5, id, 'l', '{}', '', 1, 1 FROM accounts;
                 INSERT INTO outbox (draft_id, state, attempts, counted, uploads, queued_at) \
                   VALUES (5, 'queued', 0, 0, 0, 1);",
            )
            .unwrap();
        migrate(&mut connection, Path::new(PATH), &MIGRATIONS[..17]).unwrap();
        let agreed: Vec<(i64, i64, String, String)> = connection
            .prepare(
                "SELECT draft_id, agreed_version, agreed_account, agreed_files FROM outbox ORDER BY 1",
            )
            .unwrap()
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let account = "00000000-0000-4000-8000-000000000001".to_owned();
        assert_eq!(
            agreed,
            [
                (4, 1, account.clone(), "1,7".to_owned()),
                (5, 1, account, String::new())
            ]
        );
    }

    /// Nobody noted where the user had seen what waits to be deleted for good: it is called off.
    #[test]
    fn migration_12_calls_off_the_deletions_from_before() {
        let mut connection = memory();
        for (step, data) in ROWS[..11].iter().enumerate() {
            migrate(&mut connection, Path::new(PATH), &MIGRATIONS[..=step]).unwrap();
            connection.execute_batch(data).unwrap();
        }
        connection
            .execute("UPDATE folder_changes SET forever = 1", [])
            .unwrap();
        migrate(&mut connection, Path::new(PATH), &MIGRATIONS[..12]).unwrap();
        let deletion: (Option<i64>, i64, i64) = connection
            .query_row(
                "SELECT d.was_in, d.bin, c.bin FROM message_deletions AS d, folder_changes AS c",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(deletion, (None, 0, 0));
        let ours: i64 = connection
            .query_row("SELECT made_here FROM folders", [], |row| row.get(0))
            .unwrap();
        assert_eq!(ours, 0);
    }

    /// A database an earlier my-mail left, with something in every table it had, keeps all of it.
    #[test]
    fn every_version_is_brought_up_to_date_with_its_data() {
        // What does not hang off an account: the counters, what the keyring still has to lose, the steps of Undo, which can span
        // accounts, the user's signatures and last searches, and the files, which the store sweeps when the rows that use them are gone, and the switch
        // that keeps the words of opened messages.
        const SHARED: [&str; 12] = [
            "entries_to_remove",
            "event_files",
            "recent_event_searches",
            "recent_searches",
            "space_freed",
            "signatures",
            "sqlite_sequence",
            "sync_passes",
            "action_steps",
            "contents",
            "loose_contents",
            "opened_text_rule",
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
            // How long mail is kept is a setting since 8, for every account.
            // The index is empty since 33: every message waits to be indexed again.
            let emptied = |table: &str| {
                table.starts_with("search_")
                    && table != "search_queue"
                    && table != "search_categories"
            };
            let there = |(table, _): &&(String, i64)| table != "offline_months" && !emptied(table);
            for table in before.iter().filter(there) {
                let there = if table.0 == "sqlite_sequence" {
                    // One more counts the labels.
                    after
                        .iter()
                        .any(|(name, count)| *name == table.0 && *count >= table.1)
                } else {
                    after.contains(table)
                };
                assert!(there, "from {version}: {table:?} in {after:?}");
            }
            // What came later takes its rows, and the message is the one it was.
            for data in &ROWS[version..] {
                // The table that is gone by then.
                let now =
                    data.replace("INSERT INTO offline_months SELECT id, 0 FROM accounts;", "");
                connection.execute_batch(&now).unwrap();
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
                .filter(|(table, count)| {
                    // FTS5's own tables (`search_index_data`) are never empty.
                    *count > 0
                        && !SHARED.contains(&table.as_str())
                        && !table.starts_with("search_index_")
                        && !table.starts_with("event_index_")
                        && !table.starts_with("contact_index_")
                })
                .collect();
            assert_eq!(left, []);
        }
    }

    #[test]
    fn every_new_table_is_strict() {
        let mut connection = memory();
        migrate(&mut connection, Path::new(PATH), MIGRATIONS).unwrap();
        let mut statement = connection
            .prepare("SELECT name, strict FROM pragma_table_list WHERE schema = 'main' AND name NOT LIKE 'sqlite_%' \
                 AND name NOT LIKE 'search_index%' AND name NOT LIKE 'event_index%' AND name NOT LIKE 'contact_index%'")
            .unwrap();
        let tables: Vec<(String, i64)> = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(tables.len(), 126);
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
