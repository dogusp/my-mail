//! The tables of contacts, for the migration that brings them.

/// Address books, contacts and groups, and what only this computer keeps about them. What the user wants of them stands in
/// `item_changes`, which calendars brought.
///
/// What the server said is in `contact_texts`, `contact_groups.record` and `contact_group_says`. The columns of `contacts` that say
/// what is shown, `contact_addresses`, `group_members`, `contacts.person` and `contact_index` are worked out from it and from what
/// waits, in the transaction that changes either (`shown.rs`, `persons.rs`).
///
/// - `contacts.member_id` is what groups with an id know a contact by. It is a text of the server's, like `contact_group_says.member`.
/// - `contacts.person`: contacts with the same number are one person; it is the lowest `id` of them. 0 is nobody to be seen: one that is
///   hidden, of an account that is being removed, or of an address book that is gone.
/// - `contacts.missed_since`: a list that has to name everybody doesn't name this one since then, and nothing else said that it is gone. The row
///   stays for [`super::news::MISSED`] when it has what only this computer knows: its star, and from whom the user set it apart.
/// - `contacts.is_favourite` is the server's star, `is_star_here` the one of this computer where the server has none.
/// - `written_at` is when the server wrote what is stored, only where its lists lag behind; `ours_at` when a call of ours brought it,
///   until a list names it. Such a list does not have everything yet, so what it leaves out is not gone.
/// - `to_read`: it is to be asked for by itself. A row without a text and with this is somebody the server named and nobody knows.
/// - `seen_pass` is the reading from the start that last named the row; see `news.rs`.
/// - `contact_groups.others`: how many are in it without being a contact.
/// - `contact_groups`: one with an id of its own belongs to an address book, one that is a name on its people to the whole account.
/// - `item_change_links`: whom a change is about beside its own contact and group. `what`: 0 joins, 1 leaves, 2 is in it.
/// - `contact_deletions`: deleted by us a short while ago. A list that lags behind still has them.
/// - `group_members_sought` (added later by [`SOUGHT`]): somebody was to join or leave a group and wasn't there under the id that was named. They may have another one,
///   which a list says later (`now_id`): then it is asked for again.
/// - `contact_accounts`: what the user said about an account's contacts, where that is not the default.
/// - `messages_by_sender` and `recipients_by_address` are for what there was with somebody lately.
/// - What a change is about cannot be deleted while it is there: only an account takes its changes along.
pub(crate) const SCHEMA: &str = "CREATE TABLE contact_places (
        id         INTEGER PRIMARY KEY AUTOINCREMENT,
        account_id TEXT    NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        remote_id  TEXT    NOT NULL CHECK (length(remote_id) BETWEEN 1 AND 4096),
        record     TEXT    NOT NULL,
        position   INTEGER NOT NULL CHECK (position >= 0),
        cursor     TEXT,
        pass       INTEGER NOT NULL DEFAULT 0,
        pass_open  INTEGER NOT NULL DEFAULT 0 CHECK (pass_open IN (0, 1)),
        unnamed    INTEGER NOT NULL DEFAULT 0 CHECK (unnamed >= 0),
        synced_at  INTEGER,
        gone_since INTEGER,
        UNIQUE (account_id, remote_id)
    ) STRICT;
    CREATE TABLE contacts (
        id           INTEGER PRIMARY KEY AUTOINCREMENT,
        place_id     INTEGER NOT NULL REFERENCES contact_places(id) ON DELETE CASCADE,
        account_id   TEXT    NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        remote_id    TEXT    NOT NULL CHECK (length(remote_id) BETWEEN 1 AND 4096),
        member_id    TEXT    NOT NULL,
        person       INTEGER NOT NULL DEFAULT 0,
        name         TEXT    NOT NULL DEFAULT '',
        job          TEXT    NOT NULL DEFAULT '',
        company      TEXT    NOT NULL DEFAULT '',
        address      TEXT    NOT NULL DEFAULT '',
        by_first     TEXT    NOT NULL DEFAULT '',
        by_last      TEXT    NOT NULL DEFAULT '',
        is_favourite INTEGER NOT NULL DEFAULT 0 CHECK (is_favourite IN (0, 1)),
        is_star_here INTEGER NOT NULL DEFAULT 0 CHECK (is_star_here IN (0, 1)),
        waits        INTEGER NOT NULL DEFAULT 0 CHECK (waits BETWEEN 0 AND 3),
        is_hidden    INTEGER NOT NULL DEFAULT 1 CHECK (is_hidden IN (0, 1)),
        written_at   INTEGER,
        ours_at      INTEGER,
        seen_pass    INTEGER NOT NULL DEFAULT 0,
        stuck_since  INTEGER,
        missed_since INTEGER,
        to_read      INTEGER NOT NULL DEFAULT 0 CHECK (to_read IN (0, 1)),
        words        BLOB,
        UNIQUE (place_id, remote_id)
    ) STRICT;
    CREATE INDEX contacts_by_account ON contacts (account_id, remote_id);
    CREATE INDEX contacts_by_member ON contacts (account_id, member_id);
    CREATE INDEX contacts_by_person ON contacts (person);
    CREATE INDEX contacts_by_first ON contacts (by_first, id, person) WHERE person = id;
    CREATE INDEX contacts_by_last ON contacts (by_last, id, person) WHERE person = id;
    CREATE INDEX contacts_there_by_first ON contacts (account_id, by_first, id, person) WHERE person > 0;
    CREATE INDEX contacts_there_by_last ON contacts (account_id, by_last, id, person) WHERE person > 0;
    CREATE INDEX contacts_starred ON contacts (person) WHERE is_favourite = 1 OR is_star_here = 1;
    CREATE INDEX contacts_to_read ON contacts (id) WHERE to_read = 1;
    CREATE TABLE contact_texts (
        contact_id INTEGER PRIMARY KEY REFERENCES contacts(id) ON DELETE CASCADE,
        record     TEXT    NOT NULL,
        print      BLOB    NOT NULL CHECK (length(print) = 32),
        kept       TEXT,
        kept_file  BLOB    REFERENCES contents(hash),
        CHECK (kept IS NULL OR kept_file IS NULL)
    ) STRICT;
    CREATE INDEX contact_texts_by_file ON contact_texts (kept_file) WHERE kept_file IS NOT NULL;
    CREATE TRIGGER contact_texts_gone AFTER DELETE ON contact_texts WHEN old.kept_file IS NOT NULL
        BEGIN
            INSERT INTO loose_contents (hash) SELECT old.kept_file
                WHERE NOT EXISTS (SELECT 1 FROM loose_contents WHERE hash = old.kept_file);
        END;
    CREATE TRIGGER contact_texts_changed AFTER UPDATE OF kept_file ON contact_texts
        WHEN old.kept_file IS NOT NULL AND old.kept_file IS NOT new.kept_file
        BEGIN
            INSERT INTO loose_contents (hash) SELECT old.kept_file
                WHERE NOT EXISTS (SELECT 1 FROM loose_contents WHERE hash = old.kept_file);
        END;
    CREATE TABLE contact_addresses (
        contact_id  INTEGER NOT NULL REFERENCES contacts(id) ON DELETE CASCADE,
        position    INTEGER NOT NULL CHECK (position >= 0),
        address     TEXT    NOT NULL,
        address_key TEXT    NOT NULL CHECK (address_key <> ''),
        PRIMARY KEY (contact_id, position)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX contact_addresses_by_key ON contact_addresses (address_key, contact_id);
    CREATE TABLE contact_groups (
        id         INTEGER PRIMARY KEY AUTOINCREMENT,
        account_id TEXT    NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        place_id   INTEGER REFERENCES contact_places(id) ON DELETE CASCADE,
        remote_id  TEXT    CHECK (length(remote_id) BETWEEN 1 AND 4096),
        name_key   TEXT    CHECK (name_key <> ''),
        record     TEXT,
        name       TEXT    NOT NULL DEFAULT '',
        others     INTEGER NOT NULL DEFAULT 0 CHECK (others >= 0),
        waits      INTEGER NOT NULL DEFAULT 0 CHECK (waits BETWEEN 0 AND 3),
        is_hidden  INTEGER NOT NULL DEFAULT 1 CHECK (is_hidden IN (0, 1)),
        ours_at    INTEGER,
        seen_pass  INTEGER NOT NULL DEFAULT 0,
        CHECK ((remote_id IS NULL) <> (name_key IS NULL)),
        CHECK ((remote_id IS NULL) = (place_id IS NULL)),
        CHECK (record IS NULL OR remote_id IS NOT NULL)
    ) STRICT;
    CREATE UNIQUE INDEX contact_groups_by_id ON contact_groups (place_id, remote_id) WHERE remote_id IS NOT NULL;
    CREATE UNIQUE INDEX contact_groups_by_name ON contact_groups (account_id, name_key) WHERE name_key IS NOT NULL;
    CREATE TABLE contact_group_says (
        group_id INTEGER NOT NULL REFERENCES contact_groups(id) ON DELETE CASCADE,
        member   TEXT    NOT NULL,
        PRIMARY KEY (group_id, member)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX contact_group_says_by_member ON contact_group_says (member);
    CREATE TABLE group_members (
        group_id   INTEGER NOT NULL REFERENCES contact_groups(id) ON DELETE CASCADE,
        contact_id INTEGER NOT NULL REFERENCES contacts(id) ON DELETE CASCADE,
        PRIMARY KEY (group_id, contact_id)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX group_members_by_contact ON group_members (contact_id);
    CREATE TABLE contacts_apart (
        one   INTEGER NOT NULL REFERENCES contacts(id) ON DELETE CASCADE,
        other INTEGER NOT NULL REFERENCES contacts(id) ON DELETE CASCADE,
        PRIMARY KEY (one, other),
        CHECK (one < other)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX contacts_apart_by_other ON contacts_apart (other);
    CREATE TABLE contact_deletions (
        place_id  INTEGER NOT NULL REFERENCES contact_places(id) ON DELETE CASCADE,
        remote_id TEXT    NOT NULL,
        at        INTEGER NOT NULL,
        PRIMARY KEY (place_id, remote_id)
    ) STRICT, WITHOUT ROWID;
    ALTER TABLE item_changes ADD COLUMN place_id INTEGER REFERENCES contact_places(id);
    ALTER TABLE item_changes ADD COLUMN contact_id INTEGER REFERENCES contacts(id);
    ALTER TABLE item_changes ADD COLUMN group_id INTEGER REFERENCES contact_groups(id);
    CREATE INDEX item_changes_by_place ON item_changes (place_id) WHERE place_id IS NOT NULL;
    CREATE INDEX item_changes_by_contact ON item_changes (contact_id) WHERE contact_id IS NOT NULL;
    CREATE INDEX item_changes_by_group ON item_changes (group_id) WHERE group_id IS NOT NULL;
    CREATE TABLE item_change_links (
        id         INTEGER PRIMARY KEY,
        change_id  INTEGER NOT NULL REFERENCES item_changes(id) ON DELETE CASCADE,
        what       INTEGER NOT NULL CHECK (what BETWEEN 0 AND 2),
        contact_id INTEGER REFERENCES contacts(id),
        group_id   INTEGER REFERENCES contact_groups(id),
        CHECK ((contact_id IS NULL) <> (group_id IS NULL))
    ) STRICT;
    CREATE INDEX item_change_links_by_change ON item_change_links (change_id);
    CREATE INDEX item_change_links_by_contact ON item_change_links (contact_id) WHERE contact_id IS NOT NULL;
    CREATE INDEX item_change_links_by_group ON item_change_links (group_id) WHERE group_id IS NOT NULL;
    CREATE TABLE contact_accounts (
        account_id     TEXT    PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
        is_shown       INTEGER NOT NULL DEFAULT 1 CHECK (is_shown IN (0, 1)),
        is_asked_later INTEGER NOT NULL DEFAULT 0 CHECK (is_asked_later IN (0, 1))
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX messages_by_sender ON messages (lower(from_address), received_at) WHERE from_address IS NOT NULL;
    CREATE INDEX recipients_by_address ON recipients (address_key, message_id);
    CREATE VIRTUAL TABLE contact_index USING fts5 (
        name, addresses, work, notes,
        content = '', contentless_delete = 1, tokenize = 'ascii', prefix = '1 2'
    );
    CREATE TRIGGER contacts_deleted AFTER DELETE ON contacts BEGIN
        DELETE FROM contact_index WHERE rowid = old.id;
    END;";

/// Somebody was to join or leave a group and wasn't there under the id that was named. They may have another one, which a list says later
/// (`now_id`): then it is asked for again.
pub(crate) const SOUGHT: &str = "CREATE TABLE group_members_sought (
        group_id  INTEGER NOT NULL REFERENCES contact_groups(id) ON DELETE CASCADE,
        remote_id TEXT    NOT NULL,
        joins     INTEGER NOT NULL CHECK (joins IN (0, 1)),
        now_id    TEXT,
        at        INTEGER NOT NULL,
        PRIMARY KEY (group_id, remote_id)
    ) STRICT, WITHOUT ROWID;";
