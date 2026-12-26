//! The tables of calendars, for the migration that brings them.

/// What was written in a form stays beside what was sent as long as that can be taken back, also over a new start; then it goes by itself.
pub(crate) const SENT_DRAFTS: &str = "ALTER TABLE event_drafts ADD COLUMN sent_step INTEGER;
    CREATE INDEX event_drafts_by_step ON event_drafts (sent_step) WHERE sent_step IS NOT NULL;
    CREATE TRIGGER sent_draft_over AFTER UPDATE OF state ON item_changes WHEN new.state <> 'held'
        BEGIN
            DELETE FROM event_drafts WHERE sent_step = new.step;
        END;
    CREATE TRIGGER sent_draft_gone AFTER DELETE ON item_changes
        BEGIN
            DELETE FROM event_drafts WHERE sent_step = old.step;
        END;";

/// When the user did a change, for those that wait for long. Of those from before nobody noted it, and they count from the update.
pub(crate) const MADE_AT: &str = "ALTER TABLE item_changes ADD COLUMN made_at INTEGER;
    UPDATE item_changes SET made_at = unixepoch() * 1000;";

/// What the user knows of a move that goes on for a day ([`LateTold`](super::LateTold)), and when a change was handed out first: `at` is the last
/// time. Of those from before, nobody knows better than that.
pub(crate) const LATE_TOLD: &str =
    "ALTER TABLE item_changes ADD COLUMN late_told TEXT CHECK (late_told IN ('said', 'known'));
    ALTER TABLE handed_out ADD COLUMN first_at INTEGER;
    UPDATE handed_out SET first_at = at;";

/// Calendars, their events and occurrences, what the user wants of them, and what only this computer keeps about them.
///
/// What the server said is in `event_texts` and `event_left_out`, what the user wants in `item_changes`. The columns of
/// `events` that say what is shown, `occurrences` and `event_index` are worked out from both, in the transaction that changes
/// either (`shown.rs`).
///
/// - `events.key` is the time an occurrence was planned for, `''` for a single event and for a series. As text, keys of one
///   series are in the order of time.
/// - `shown_in` is the calendar an event is on its way to: it is shown there, with everything of it.
/// - `is_ours`: a series the server counts out and that is counted here all the same, as it came by our own call and the
///   server's occurrences are still to come. For an occurrence: what the server said of it is of before that call, and its
///   series speaks for it. It is the number of our call, from `sync_passes`; 0 for none.
/// - `calendar_windows.heard` is the highest number given when its last round ended, and `heard_before` the one of the round before
///   that: it began after every call up to that number, so the window has said what became of them. The last round alone may
///   have begun before.
/// - The triggers say `NOT EXISTS`, as `OR IGNORE` in a trigger gives way to the words of the statement that fired it.
/// - `calendar_windows.rules` names the state of the world's zone rules the days were worked out with.
/// - `event_left_out.for_room`: it is there and was not kept, as the series has too many that differ (`news.rs`).
/// - `events.is_cut_off`: 1 when a series has more occurrences than were counted, 2 when it cannot be counted and only its first day
///   is shown.
/// - `reminder_marks` names an occurrence by its series, also one that speaks for itself; `starts` is when it began as it was
///   marked, and the mark counts only while it begins then.
/// - `accounts.telling` is "Always do this" where the server does not say who tells people; `NULL`: the user is asked.
/// - `counts` is a hash of everything the counting of an event goes by; `''` where nothing has to be counted.
/// - `waits`: 0 nothing, 1 a change is on its way, 2 the user has to decide, 3 one failed.
/// - `starts` and `ends` are moments in milliseconds, or numbers of days when `all_day` is 1; never one for the other.
/// - `seen_pass` is the reading from the start that last named the row; see `news.rs`.
/// - `occurrences` is what was counted, whatever stands over it; `is_shown` says whether the row is on the screen.
///   It has everything a view draws, which `events_drawn` keeps true. Events that stand side by side on the screen come from all
///   over `events` and from all over this table, a page of the file each: `occurrences_drawn` has them side by side, with all
///   that is drawn. `occurrences_in_days`, much smaller, says how many a day has.
/// - `item_changes.makes_id` is the event a change makes: a new one, or the later part of a series that is cut.
/// - `handed_out` is what was ever handed out to be asked of a server: which meeting (`name`), what guests would get (`kind`) and which
///   occurrence. It is written before that, and does not go with the change: only a certain outcome of the same ends it, and a trigger
///   sees to it. **What has a row may have been done**, whatever was answered, given up, lost, replaced or let go since; see `handed.rs`.
/// - `item_changes.plan` counts the calls that took the place of the one before, `item_changes.stage` the stages of this one that are over.
/// - `item_changes.began`: the call as it stands was handed out, so it is not rewritten before it has an outcome. Another call in its
///   place was not; what is known of the change stays.
/// - `item_changes.seen`: what the user saw of the event when they made the change (`saw.rs`); null where nothing can be compared with it.
/// - `item_changes.lost`: the text the user saw when they wished the change can't be read any more, and it was never asked: a print of what was
///   shown with that text, or nothing but zeros where nobody knows. Only when the same is shown again does the change go on; otherwise
///   the user is asked (`changes::settle_lost`).
/// - `item_changes.tries`: how often an answer about this very change led to nothing.
/// - `event_texts.uid` and `meetings_by_mail.uid`: the hash of the name an event has in everybody's calendar (`by_mail.rs`).
/// - `event_texts.kept_file`, `change_kept.file` and `change_own.file`: a large text is a file named by its hash (`large.rs`).
/// - `change_kept` is what the user saw when they wished the change, `change_own` what earlier changes of their own made of it since
///   (`seen.rs`).
/// - What a change is about cannot be deleted while it is there: only an account takes its changes along.
/// - `event_drafts.sent_step`: it was sent with this step, and only waits for Undo ([`SENT_DRAFTS`]).
/// - `event_drafts.is_change`: it was to change an event, also when that is gone. Without it, sending would invite everybody
///   anew.
pub(crate) const SCHEMA: &str = "CREATE TABLE calendars (
        id         INTEGER PRIMARY KEY AUTOINCREMENT,
        account_id TEXT    NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        remote_id  TEXT    NOT NULL CHECK (length(remote_id) BETWEEN 1 AND 4096),
        record     TEXT    NOT NULL,
        position   INTEGER NOT NULL CHECK (position >= 0),
        is_hidden  INTEGER NOT NULL DEFAULT 0 CHECK (is_hidden IN (0, 1)),
        own_colour INTEGER CHECK (own_colour BETWEEN 0 AND 16777215),
        own_shape  INTEGER CHECK (own_shape >= 0),
        is_opened  INTEGER NOT NULL DEFAULT 0 CHECK (is_opened IN (0, 1)),
        gone_since INTEGER,
        UNIQUE (account_id, remote_id)
    ) STRICT;
    CREATE TABLE calendar_windows (
        id          INTEGER PRIMARY KEY AUTOINCREMENT,
        calendar_id INTEGER NOT NULL REFERENCES calendars(id) ON DELETE CASCADE,
        is_main     INTEGER NOT NULL CHECK (is_main IN (0, 1)),
        starts      INTEGER NOT NULL,
        ends        INTEGER NOT NULL,
        zone        TEXT    NOT NULL,
        rules       TEXT    NOT NULL,
        cursor      TEXT,
        pass        INTEGER NOT NULL DEFAULT 0,
        pass_open   INTEGER NOT NULL DEFAULT 0 CHECK (pass_open IN (0, 1)),
        unnamed     INTEGER NOT NULL DEFAULT 0 CHECK (unnamed >= 0),
        synced_at   INTEGER,
        looked_at   INTEGER NOT NULL,
        heard        INTEGER NOT NULL DEFAULT 0,
        heard_before INTEGER NOT NULL DEFAULT 0,
        CHECK (starts < ends)
    ) STRICT;
    CREATE INDEX calendar_windows_by_calendar ON calendar_windows (calendar_id);
    CREATE UNIQUE INDEX calendar_windows_main ON calendar_windows (calendar_id) WHERE is_main = 1;
    CREATE TABLE events (
        id           INTEGER PRIMARY KEY AUTOINCREMENT,
        calendar_id  INTEGER NOT NULL REFERENCES calendars(id) ON DELETE CASCADE,
        remote_id    TEXT    NOT NULL CHECK (length(remote_id) BETWEEN 1 AND 4096),
        key          TEXT    NOT NULL DEFAULT '',
        series       TEXT    CHECK (length(series) BETWEEN 1 AND 4096),
        shown_in     INTEGER REFERENCES calendars(id) ON DELETE SET NULL,
        kind         INTEGER NOT NULL DEFAULT 0 CHECK (kind BETWEEN 0 AND 2),
        title        TEXT    NOT NULL DEFAULT '',
        place        TEXT    NOT NULL DEFAULT '',
        all_day      INTEGER NOT NULL DEFAULT 0 CHECK (all_day IN (0, 1)),
        starts       INTEGER,
        ends         INTEGER,
        show_as      INTEGER NOT NULL DEFAULT 0,
        privacy      INTEGER NOT NULL DEFAULT 0,
        answer       INTEGER,
        reminder     INTEGER,
        signs        INTEGER NOT NULL DEFAULT 0,
        waits        INTEGER NOT NULL DEFAULT 0 CHECK (waits BETWEEN 0 AND 3),
        is_hidden    INTEGER NOT NULL DEFAULT 0 CHECK (is_hidden IN (0, 1)),
        is_ours      INTEGER NOT NULL DEFAULT 0 CHECK (is_ours >= 0),
        told_unknown INTEGER NOT NULL DEFAULT 0 CHECK (told_unknown IN (0, 1)),
        seen_pass    INTEGER NOT NULL DEFAULT 0,
        stuck_since  INTEGER,
        revision     INTEGER NOT NULL DEFAULT 0,
        counts       TEXT    NOT NULL DEFAULT '',
        is_cut_off   INTEGER NOT NULL DEFAULT 0 CHECK (is_cut_off BETWEEN 0 AND 2),
        to_count     INTEGER NOT NULL DEFAULT 0 CHECK (to_count IN (0, 1)),
        to_read      INTEGER NOT NULL DEFAULT 0 CHECK (to_read IN (0, 1)),
        to_index     INTEGER NOT NULL DEFAULT 1 CHECK (to_index >= 0),
        UNIQUE (calendar_id, remote_id, key),
        CHECK ((starts IS NULL) = (ends IS NULL)),
        CHECK ((kind = 2) = (key <> '')),
        CHECK ((kind = 2) = (series IS NOT NULL))
    ) STRICT;
    CREATE UNIQUE INDEX events_by_series ON events (calendar_id, series, key) WHERE series IS NOT NULL;
    CREATE INDEX events_shown_in ON events (shown_in) WHERE shown_in IS NOT NULL;
    CREATE INDEX events_ours ON events (calendar_id) WHERE is_ours > 0;
    CREATE INDEX events_cut_off ON events (id) WHERE is_cut_off > 0;
    CREATE INDEX events_to_count ON events (id) WHERE to_count = 1;
    CREATE INDEX events_to_read ON events (id) WHERE to_read = 1;
    CREATE INDEX events_to_index ON events (id) WHERE to_index > 0;
    CREATE TABLE event_texts (
        event_id       INTEGER PRIMARY KEY REFERENCES events(id) ON DELETE CASCADE,
        record         TEXT    NOT NULL,
        description    TEXT,
        description_of TEXT,
        kept_with      TEXT,
        uid            BLOB    CHECK (length(uid) = 32),
        print          BLOB    NOT NULL CHECK (length(print) = 32),
        kept           TEXT,
        kept_file      BLOB    REFERENCES contents(hash),
        CHECK (kept IS NULL OR kept_file IS NULL)
    ) STRICT;
    CREATE INDEX event_texts_by_uid ON event_texts (uid) WHERE uid IS NOT NULL;
    CREATE INDEX event_texts_by_file ON event_texts (kept_file) WHERE kept_file IS NOT NULL;
    CREATE TRIGGER event_texts_gone AFTER DELETE ON event_texts WHEN old.kept_file IS NOT NULL
        BEGIN
            INSERT INTO loose_contents (hash) SELECT old.kept_file
                WHERE NOT EXISTS (SELECT 1 FROM loose_contents WHERE hash = old.kept_file);
        END;
    CREATE TRIGGER event_texts_changed AFTER UPDATE OF kept_file ON event_texts
        WHEN old.kept_file IS NOT NULL AND old.kept_file IS NOT new.kept_file
        BEGIN
            INSERT INTO loose_contents (hash) SELECT old.kept_file
                WHERE NOT EXISTS (SELECT 1 FROM loose_contents WHERE hash = old.kept_file);
        END;
    CREATE TABLE event_left_out (
        calendar_id INTEGER NOT NULL REFERENCES calendars(id) ON DELETE CASCADE,
        series      TEXT    NOT NULL,
        key         TEXT    NOT NULL,
        seen_pass   INTEGER NOT NULL,
        for_room    INTEGER NOT NULL DEFAULT 0 CHECK (for_room IN (0, 1)),
        PRIMARY KEY (calendar_id, series, key)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX event_left_out_for_room ON event_left_out (calendar_id) WHERE for_room = 1;
    CREATE TABLE occurrences (
        event_id    INTEGER NOT NULL REFERENCES events(id) ON DELETE CASCADE,
        key         TEXT    NOT NULL,
        all_day     INTEGER NOT NULL CHECK (all_day IN (0, 1)),
        starts      INTEGER NOT NULL,
        ends        INTEGER NOT NULL,
        is_long     INTEGER NOT NULL CHECK (is_long IN (0, 1)),
        is_shown    INTEGER NOT NULL CHECK (is_shown IN (0, 1)),
        calendar_id INTEGER NOT NULL,
        title       TEXT    NOT NULL,
        place       TEXT    NOT NULL,
        show_as     INTEGER NOT NULL,
        privacy     INTEGER NOT NULL,
        answer      INTEGER,
        reminder    INTEGER,
        signs       INTEGER NOT NULL,
        waits       INTEGER NOT NULL,
        PRIMARY KEY (event_id, key)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX occurrences_in_days ON occurrences (all_day, starts, ends, calendar_id) WHERE is_long = 0 AND is_shown = 1;
    CREATE INDEX occurrences_drawn ON occurrences (all_day, starts, ends, calendar_id, event_id, key, title, place, show_as, privacy,
        answer, reminder, signs, waits) WHERE is_long = 0 AND is_shown = 1;
    CREATE INDEX occurrences_long ON occurrences (all_day, ends, starts, calendar_id) WHERE is_long = 1 AND is_shown = 1;
    CREATE TRIGGER events_drawn AFTER UPDATE OF calendar_id, shown_in, title, place, show_as, privacy, answer, reminder, signs, waits
        ON events
        WHEN (coalesce(old.shown_in, old.calendar_id), old.title, old.place, old.show_as, old.privacy, old.answer, old.reminder,
              old.signs, old.waits)
            IS NOT (coalesce(new.shown_in, new.calendar_id), new.title, new.place, new.show_as, new.privacy, new.answer, new.reminder,
              new.signs, new.waits)
        BEGIN
            UPDATE occurrences SET calendar_id = coalesce(new.shown_in, new.calendar_id), title = new.title, place = new.place,
                show_as = new.show_as, privacy = new.privacy, answer = new.answer, reminder = new.reminder, signs = new.signs,
                waits = new.waits WHERE event_id = new.id;
        END;
    CREATE TABLE item_changes (
        id                INTEGER PRIMARY KEY AUTOINCREMENT,
        step              INTEGER NOT NULL,
        account_id        TEXT    NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        calendar_id       INTEGER REFERENCES calendars(id),
        other_calendar_id INTEGER REFERENCES calendars(id),
        event_id          INTEGER REFERENCES events(id),
        makes_id          INTEGER REFERENCES events(id),
        kind              TEXT    NOT NULL CHECK (kind IN ('event', 'move', 'calendar', 'contact')),
        call              TEXT    NOT NULL,
        new_key           TEXT    UNIQUE,
        state             TEXT    NOT NULL CHECK (state IN ('held', 'ready', 'asked', 'question', 'failed')),
        due_at            INTEGER,
        began             INTEGER NOT NULL DEFAULT 0 CHECK (began IN (0, 1)),
        tries             INTEGER NOT NULL DEFAULT 0 CHECK (tries >= 0),
        plan              INTEGER NOT NULL DEFAULT 0 CHECK (plan >= 0),
        stage             INTEGER NOT NULL DEFAULT 0 CHECK (stage >= 0),
        retry_at          INTEGER,
        problem           TEXT,
        seen              TEXT,
        lost              BLOB CHECK (octet_length(lost) = 32),
        CHECK (state <> 'asked' OR began = 1),
        CHECK (state <> 'held' OR began = 0)
    ) STRICT;
    CREATE TABLE handed_out (
        id         INTEGER PRIMARY KEY,
        account_id TEXT    NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        name       TEXT    NOT NULL,
        kind       TEXT    NOT NULL CHECK (kind IN ('invited', 'called_off', 'answered', 'own')),
        key        TEXT    NOT NULL,
        change_id  INTEGER NOT NULL,
        plan       INTEGER NOT NULL,
        stage      INTEGER NOT NULL,
        at         INTEGER NOT NULL,
        UNIQUE (change_id, plan, stage, name, kind, key)
    ) STRICT;
    CREATE INDEX handed_out_by_name ON handed_out (account_id, name, kind, key);
    CREATE TRIGGER handed_out_stays BEFORE DELETE ON handed_out
        WHEN EXISTS (SELECT 1 FROM item_changes WHERE id = old.change_id) AND EXISTS (SELECT 1 FROM accounts WHERE id = old.account_id)
        BEGIN
            SELECT raise(ABORT, 'what was handed out is known as long as its change is there');
        END;
    CREATE INDEX item_changes_by_account ON item_changes (account_id);
    CREATE INDEX item_changes_by_step ON item_changes (step);
    CREATE INDEX item_changes_by_calendar ON item_changes (calendar_id) WHERE calendar_id IS NOT NULL;
    CREATE INDEX item_changes_by_other ON item_changes (other_calendar_id) WHERE other_calendar_id IS NOT NULL;
    CREATE INDEX item_changes_by_event ON item_changes (event_id) WHERE event_id IS NOT NULL;
    CREATE INDEX item_changes_by_made ON item_changes (makes_id) WHERE makes_id IS NOT NULL;
    CREATE TABLE change_kept (
        change_id INTEGER PRIMARY KEY REFERENCES item_changes(id) ON DELETE CASCADE,
        text      TEXT,
        file      BLOB REFERENCES contents(hash),
        unseen    TEXT    NOT NULL DEFAULT '[]',
        CHECK ((text IS NULL) <> (file IS NULL))
    ) STRICT;
    CREATE INDEX change_kept_by_file ON change_kept (file) WHERE file IS NOT NULL;
    CREATE TRIGGER change_kept_gone AFTER DELETE ON change_kept WHEN old.file IS NOT NULL
        BEGIN
            INSERT INTO loose_contents (hash) SELECT old.file
                WHERE NOT EXISTS (SELECT 1 FROM loose_contents WHERE hash = old.file);
        END;
    CREATE TRIGGER change_kept_changed AFTER UPDATE OF file ON change_kept
        WHEN old.file IS NOT NULL AND old.file IS NOT new.file
        BEGIN
            INSERT INTO loose_contents (hash) SELECT old.file
                WHERE NOT EXISTS (SELECT 1 FROM loose_contents WHERE hash = old.file);
        END;
    CREATE TABLE change_own (
        change_id INTEGER NOT NULL REFERENCES item_changes(id) ON DELETE CASCADE,
        position  INTEGER NOT NULL,
        fields    TEXT    NOT NULL,
        text      TEXT,
        file      BLOB REFERENCES contents(hash),
        PRIMARY KEY (change_id, position),
        CHECK ((text IS NULL) <> (file IS NULL))
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX change_own_by_file ON change_own (file) WHERE file IS NOT NULL;
    CREATE TRIGGER change_own_gone AFTER DELETE ON change_own WHEN old.file IS NOT NULL
        BEGIN
            INSERT INTO loose_contents (hash) SELECT old.file
                WHERE NOT EXISTS (SELECT 1 FROM loose_contents WHERE hash = old.file);
        END;
    CREATE TABLE meetings_by_mail (
        id         INTEGER PRIMARY KEY,
        account_id TEXT    NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        uid        BLOB    NOT NULL CHECK (length(uid) = 32),
        series     TEXT,
        delegates  TEXT    NOT NULL,
        is_checked INTEGER NOT NULL CHECK (is_checked IN (0, 1)),
        answer     INTEGER CHECK (answer BETWEEN 0 AND 3),
        last_at    INTEGER,
        changed_at INTEGER NOT NULL,
        UNIQUE (account_id, uid)
    ) STRICT;
    CREATE INDEX meetings_by_mail_by_end ON meetings_by_mail (last_at) WHERE last_at IS NOT NULL;
    CREATE TABLE event_drafts (
        id          INTEGER PRIMARY KEY AUTOINCREMENT,
        account_id  TEXT    NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        calendar_id INTEGER REFERENCES calendars(id) ON DELETE SET NULL,
        event_id    INTEGER REFERENCES events(id) ON DELETE SET NULL,
        is_change   INTEGER NOT NULL CHECK (is_change IN (0, 1)),
        fields      TEXT    NOT NULL,
        all_day     INTEGER NOT NULL CHECK (all_day IN (0, 1)),
        starts      INTEGER NOT NULL,
        ends        INTEGER NOT NULL,
        changed_at  INTEGER NOT NULL
    ) STRICT;
    CREATE INDEX event_drafts_by_account ON event_drafts (account_id);
    CREATE INDEX event_drafts_by_calendar ON event_drafts (calendar_id) WHERE calendar_id IS NOT NULL;
    CREATE INDEX event_drafts_by_event ON event_drafts (event_id) WHERE event_id IS NOT NULL;
    CREATE TABLE reminder_marks (
        event_id      INTEGER NOT NULL REFERENCES events(id) ON DELETE CASCADE,
        key           TEXT    NOT NULL,
        all_day       INTEGER NOT NULL CHECK (all_day IN (0, 1)),
        starts        INTEGER NOT NULL,
        snoozed_until INTEGER,
        PRIMARY KEY (event_id, key)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE item_notices (
        id         INTEGER PRIMARY KEY AUTOINCREMENT,
        account_id TEXT    NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        event_id   INTEGER REFERENCES events(id) ON DELETE SET NULL,
        what       TEXT    NOT NULL,
        at         INTEGER NOT NULL
    ) STRICT;
    CREATE INDEX item_notices_by_account ON item_notices (account_id);
    CREATE INDEX item_notices_by_event ON item_notices (event_id) WHERE event_id IS NOT NULL;
    CREATE VIRTUAL TABLE event_index USING fts5 (
        title, place, people, description,
        content = '', contentless_delete = 1, tokenize = 'ascii', prefix = '1 2'
    );
    CREATE TRIGGER events_deleted AFTER DELETE ON events BEGIN
        DELETE FROM event_index WHERE rowid = old.id;
    END;
    ALTER TABLE accounts ADD COLUMN telling TEXT CHECK (telling IN ('by_mail', 'nobody'));";
