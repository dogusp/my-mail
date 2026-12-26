//! Old mail that comes in from files (`imports` and the tables of it): what was chosen, how far it is, and what could not come in.
//! `items.rs` has the messages, `losses.rs` what is missing. What is done with it is the core's.
//!
//! - **A message is `asked` on the disk before a byte of it goes out** ([`Store::ask_import_item`]). Whatever ends my-mail then, it is
//!   looked for and never simply sent again.
//! - **Nothing begins without the account's leave.** While its removal can be undone the imports of an account are *suspended*: they keep
//!   their state, and no message begins, whoever asks. Undo has nothing to put back, so it cannot fail, and neither can my-mail ending
//!   in between. Once the removal is final they are dropped, and only then.
//! - **What is dropped is gone at once, its rows go by and by**: half an import is never seen, and a million rows hold nobody up.

use std::fmt;

use my_mail_model::{AccountId, FolderName, Timestamp};
use rusqlite::{Row, params};

use crate::db::Db;
use crate::{Store, StoreError, exports};

mod items;
mod losses;
#[cfg(test)]
mod tests;
pub(crate) mod things;

pub use items::{
    AskedImport, ImportItem, ImportLook, ImportOutcome, ImportPut, ImportSums, ImportToAsk,
    ItemInAccount, ItemToAdd, ItemToLookFor, RemovedAs, RemovedItem,
};
pub use losses::{ImportLoss, LossAbout, LossToAdd, MAX_LOSSES};
pub use things::{
    ImportShelf, ImportTarget, ImportThing, MadeThing, TargetState, ThingSent, ThingStep,
};

/// The migration of imports and exports.
///
/// The items are kept in the order of their import, so that all of one lie together: they are read, counted and deleted import by
/// import. `file` and `at` say where in the source a message is; `at` is a `u64` with its bits as they are. `tries` counts every time a
/// message was sent, `holds` those of them that ended for a reason of the account's. `doubt` is 2 when an answer never came, so that a copy
/// can be there that nobody knows of, and 1 when the server took it and did not show it.
///
/// Events and contacts (`things.rs`): `import_things` has each with its steps, `import_made` what it became at the server, and
/// `import_calls` says for which import a waiting change is. Its number is no reference: a change that vanished without a word, with its
/// calendar perhaps, leaves its row here, and so somebody notices.
pub(crate) const SCHEMA: &str = "CREATE TABLE imports (
        id            INTEGER PRIMARY KEY AUTOINCREMENT,
        account_id    TEXT    REFERENCES accounts(id) ON DELETE CASCADE,
        kind          TEXT    NOT NULL CHECK (kind IN ('mail', 'calendar', 'contacts')),
        name          TEXT    NOT NULL,
        record        TEXT,
        state         TEXT    NOT NULL CHECK (state IN ('new', 'queued', 'running', 'waiting', 'paused', 'checking',
            'stopping', 'stopped', 'removing', 'removed', 'done', 'dropped')),
        reason        TEXT    CHECK (length(reason) BETWEEN 1 AND 40),
        retry_at      INTEGER,
        target_folder TEXT    CHECK (length(target_folder) BETWEEN 1 AND 1024),
        new_name      TEXT,
        chosen        INTEGER NOT NULL DEFAULT 0 CHECK (chosen >= 0),
        bytes         INTEGER NOT NULL DEFAULT 0 CHECK (bytes >= 0),
        there         INTEGER NOT NULL DEFAULT 0 CHECK (there >= 0),
        already       INTEGER NOT NULL DEFAULT 0 CHECK (already >= 0),
        failed        INTEGER NOT NULL DEFAULT 0 CHECK (failed >= 0),
        unsure        INTEGER NOT NULL DEFAULT 0 CHECK (unsure >= 0),
        removed       INTEGER NOT NULL DEFAULT 0 CHECK (removed >= 0),
        unnamed       INTEGER NOT NULL DEFAULT 0 CHECK (unnamed >= 0),
        changed       INTEGER NOT NULL DEFAULT 0 CHECK (changed >= 0),
        more_losses   INTEGER NOT NULL DEFAULT 0 CHECK (more_losses >= 0),
        has_unwanted  INTEGER NOT NULL DEFAULT 0 CHECK (has_unwanted IN (0, 1)),
        has_items     INTEGER NOT NULL DEFAULT 1 CHECK (has_items IN (0, 1)),
        created_at    INTEGER NOT NULL,
        started_at    INTEGER,
        ended_at      INTEGER,
        CHECK (state IN ('new', 'dropped') OR (account_id IS NOT NULL AND record IS NOT NULL)),
        CHECK (state NOT IN ('stopped', 'removing', 'removed', 'done') OR ended_at IS NOT NULL),
        CHECK (state <> 'waiting' OR reason IS NOT NULL),
        CHECK (reason IS NULL OR state IN ('waiting', 'checking', 'stopping', 'removing')),
        CHECK (retry_at IS NULL OR reason IS NOT NULL)
    ) STRICT;
    CREATE INDEX imports_by_account ON imports (account_id);
    CREATE TABLE import_folders (
        import_id   INTEGER NOT NULL REFERENCES imports(id) ON DELETE CASCADE,
        folder      INTEGER NOT NULL CHECK (folder >= 0),
        parent      INTEGER,
        name        TEXT    NOT NULL,
        role        TEXT    CHECK (length(role) BETWEEN 1 AND 40),
        is_wanted   INTEGER NOT NULL CHECK (is_wanted IN (0, 1)),
        messages    INTEGER NOT NULL CHECK (messages >= 0),
        bytes       INTEGER NOT NULL CHECK (bytes >= 0),
        path        TEXT,
        state       TEXT    NOT NULL CHECK (state IN ('wanted', 'asked', 'there')),
        server_id   TEXT    CHECK (length(server_id) BETWEEN 1 AND 1024),
        server_path TEXT,
        is_ours     INTEGER NOT NULL DEFAULT 0 CHECK (is_ours IN (0, 1)),
        is_compared INTEGER NOT NULL DEFAULT 0 CHECK (is_compared IN (0, 1)),
        -- What this row knows of was in a folder that is gone at the server. Its server_id can be that of another one by now.
        is_gone     INTEGER NOT NULL DEFAULT 0 CHECK (is_gone IN (0, 1)),
        PRIMARY KEY (import_id, folder),
        CHECK ((state = 'there') = (server_id IS NOT NULL)),
        CHECK (server_path IS NULL OR server_id IS NOT NULL)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE import_items (
        import_id  INTEGER NOT NULL REFERENCES imports(id) ON DELETE CASCADE,
        id         INTEGER NOT NULL CHECK (id > 0),
        folder     INTEGER NOT NULL,
        file       INTEGER NOT NULL,
        at         INTEGER NOT NULL,
        date       INTEGER,
        size       INTEGER NOT NULL CHECK (size >= 0),
        state      TEXT    NOT NULL DEFAULT 'waiting' CHECK (state IN ('waiting', 'asked', 'there', 'already', 'failed',
            'unsure', 'removed', 'stays')),
        tries      INTEGER NOT NULL DEFAULT 0 CHECK (tries >= 0),
        holds      INTEGER NOT NULL DEFAULT 0 CHECK (holds BETWEEN 0 AND tries),
        doubt      INTEGER NOT NULL DEFAULT 0 CHECK (doubt BETWEEN 0 AND 2),
        looks      INTEGER NOT NULL DEFAULT 0 CHECK (looks >= 0),
        look_at    INTEGER,
        message_id TEXT    CHECK (length(message_id) BETWEEN 1 AND 998),
        sha256     BLOB    CHECK (length(sha256) = 32),
        put_date   INTEGER,
        put_size   INTEGER CHECK (put_size >= 0),
        put_flagged INTEGER NOT NULL DEFAULT 0 CHECK (put_flagged IN (0, 1)),
        put_answered INTEGER NOT NULL DEFAULT 0 CHECK (put_answered IN (0, 1)),
        put_labels TEXT,
        is_seen    INTEGER NOT NULL DEFAULT 0 CHECK (is_seen IN (0, 1)),
        remote_id  TEXT    CHECK (length(remote_id) BETWEEN 1 AND 1024),
        named      INTEGER NOT NULL DEFAULT 0 CHECK (named IN (0, 1)),
        is_changed INTEGER NOT NULL DEFAULT 0 CHECK (is_changed IN (0, 1)),
        PRIMARY KEY (import_id, id),
        CHECK (named = 0 OR remote_id IS NOT NULL),
        CHECK (is_changed = 0 OR (named = 1 AND state = 'stays')),
        CHECK (state NOT IN ('asked', 'there')
            OR (message_id IS NOT NULL AND sha256 IS NOT NULL AND put_size IS NOT NULL)),
        CHECK (look_at IS NULL OR state = 'asked')
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX import_items_waiting ON import_items (import_id, id) WHERE state = 'waiting';
    CREATE INDEX import_items_asked ON import_items (import_id, look_at) WHERE state = 'asked';
    CREATE INDEX import_items_in ON import_items (import_id, folder, sha256) WHERE state IN ('asked', 'there');
    CREATE INDEX import_items_unsure ON import_items (import_id, folder, sha256) WHERE state = 'unsure';
    CREATE TABLE import_there (
        import_id  INTEGER NOT NULL REFERENCES imports(id) ON DELETE CASCADE,
        folder     INTEGER NOT NULL,
        message_id TEXT    NOT NULL CHECK (length(message_id) BETWEEN 1 AND 998),
        second     INTEGER NOT NULL,
        PRIMARY KEY (import_id, folder, message_id, second)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE import_losses (
        import_id INTEGER NOT NULL REFERENCES imports(id) ON DELETE CASCADE,
        id        INTEGER NOT NULL CHECK (id > 0),
        item      INTEGER,
        folder    INTEGER,
        date      INTEGER,
        what      TEXT    NOT NULL CHECK (length(what) BETWEEN 1 AND 40),
        name      TEXT,
        count     INTEGER CHECK (count >= 0),
        size      INTEGER CHECK (size >= 0),
        is_loss   INTEGER NOT NULL CHECK (is_loss IN (0, 1)),
        thing     INTEGER,
        shelf     INTEGER,
        title     TEXT,
        PRIMARY KEY (import_id, id)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX import_losses_of_item ON import_losses (import_id, item) WHERE item IS NOT NULL;
    CREATE INDEX import_losses_of_thing ON import_losses (import_id, thing) WHERE thing IS NOT NULL;
    CREATE TABLE import_hours (
        account_id TEXT    NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        hour       INTEGER NOT NULL,
        bytes      INTEGER NOT NULL CHECK (bytes >= 0),
        PRIMARY KEY (account_id, hour)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE exports (
        id         INTEGER PRIMARY KEY AUTOINCREMENT,
        account_id TEXT    NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        kind       TEXT    NOT NULL CHECK (kind IN ('mbox', 'eml')),
        place      TEXT    NOT NULL,
        state      TEXT    NOT NULL CHECK (state IN ('new', 'queued', 'running', 'waiting', 'paused', 'stopped', 'done',
            'dropped')),
        reason     TEXT    CHECK (length(reason) BETWEEN 1 AND 40),
        retry_at   INTEGER,
        chosen     INTEGER NOT NULL DEFAULT 0 CHECK (chosen >= 0),
        bytes      INTEGER NOT NULL DEFAULT 0 CHECK (bytes >= 0),
        written    INTEGER NOT NULL DEFAULT 0 CHECK (written >= 0),
        failed     INTEGER NOT NULL DEFAULT 0 CHECK (failed >= 0),
        created_at INTEGER NOT NULL,
        ended_at   INTEGER,
        CHECK (state NOT IN ('stopped', 'done') OR ended_at IS NOT NULL),
        CHECK ((state = 'waiting') = (reason IS NOT NULL)),
        CHECK (retry_at IS NULL OR reason IS NOT NULL)
    ) STRICT;
    CREATE INDEX exports_by_account ON exports (account_id);
    CREATE TABLE export_files (
        export_id  INTEGER NOT NULL REFERENCES exports(id) ON DELETE CASCADE,
        id         INTEGER NOT NULL CHECK (id > 0),
        folder     INTEGER NOT NULL,
        name       TEXT    NOT NULL,
        safe_bytes INTEGER NOT NULL DEFAULT 0 CHECK (safe_bytes >= 0),
        is_whole   INTEGER NOT NULL DEFAULT 0 CHECK (is_whole IN (0, 1)),
        PRIMARY KEY (export_id, id)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE export_items (
        export_id INTEGER NOT NULL REFERENCES exports(id) ON DELETE CASCADE,
        id        INTEGER NOT NULL CHECK (id > 0),
        message   INTEGER NOT NULL,
        folder    INTEGER NOT NULL,
        date      INTEGER NOT NULL,
        size      INTEGER NOT NULL,
        state     TEXT    NOT NULL DEFAULT 'waiting' CHECK (state IN ('waiting', 'written', 'gone', 'failed')),
        file      INTEGER,
        problem   TEXT    CHECK (length(problem) BETWEEN 1 AND 40),
        PRIMARY KEY (export_id, id),
        CHECK ((state = 'written') = (file IS NOT NULL)),
        CHECK ((state = 'failed') = (problem IS NOT NULL))
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX export_items_waiting ON export_items (export_id, folder, date, id) WHERE state = 'waiting';
    CREATE TABLE export_shelves (
        export_id  INTEGER NOT NULL REFERENCES exports(id) ON DELETE CASCADE,
        id         INTEGER NOT NULL CHECK (id > 0),
        calendar   INTEGER,
        name       TEXT    NOT NULL,
        state      TEXT    NOT NULL DEFAULT 'waiting' CHECK (state IN ('waiting', 'ready', 'whole', 'failed')),
        problem    TEXT    CHECK (length(problem) BETWEEN 1 AND 40),
        bytes      INTEGER NOT NULL DEFAULT 0 CHECK (bytes >= 0),
        items      INTEGER NOT NULL DEFAULT 0 CHECK (items >= 0),
        unreadable INTEGER NOT NULL DEFAULT 0 CHECK (unreadable >= 0),
        losses     INTEGER NOT NULL DEFAULT 0 CHECK (losses >= 0),
        PRIMARY KEY (export_id, id),
        CHECK ((state = 'failed') = (problem IS NOT NULL))
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE export_losses (
        export_id INTEGER NOT NULL REFERENCES exports(id) ON DELETE CASCADE,
        id        INTEGER NOT NULL CHECK (id > 0),
        shelf     INTEGER NOT NULL,
        title     TEXT,
        what      TEXT    NOT NULL CHECK (length(what) BETWEEN 1 AND 40),
        name      TEXT,
        count     INTEGER CHECK (count >= 0),
        PRIMARY KEY (export_id, id)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE import_shelves (
        import_id INTEGER NOT NULL REFERENCES imports(id) ON DELETE CASCADE,
        shelf     INTEGER NOT NULL CHECK (shelf >= 0),
        kind      TEXT    NOT NULL CHECK (kind IN ('calendar', 'contacts')),
        name      TEXT    NOT NULL,
        is_wanted INTEGER NOT NULL DEFAULT 0 CHECK (is_wanted IN (0, 1)),
        PRIMARY KEY (import_id, shelf)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE import_targets (
        import_id     INTEGER NOT NULL REFERENCES imports(id) ON DELETE CASCADE,
        kind          TEXT    NOT NULL CHECK (kind IN ('calendar', 'contacts')),
        name          TEXT    NOT NULL,
        state         TEXT    NOT NULL DEFAULT 'wanted' CHECK (state IN ('wanted', 'asked', 'there', 'refused', 'removed')),
        place         TEXT,
        remote_id     TEXT,
        row_id        INTEGER,
        is_only_named INTEGER NOT NULL DEFAULT 0 CHECK (is_only_named IN (0, 1)),
        chosen        INTEGER NOT NULL CHECK (chosen >= 0),
        there         INTEGER NOT NULL DEFAULT 0 CHECK (there >= 0),
        failed        INTEGER NOT NULL DEFAULT 0 CHECK (failed >= 0),
        unsure        INTEGER NOT NULL DEFAULT 0 CHECK (unsure >= 0),
        removed       INTEGER NOT NULL DEFAULT 0 CHECK (removed >= 0),
        unnamed       INTEGER NOT NULL DEFAULT 0 CHECK (unnamed >= 0),
        changed       INTEGER NOT NULL DEFAULT 0 CHECK (changed >= 0),
        PRIMARY KEY (import_id, kind),
        CHECK (state <> 'there' OR remote_id IS NOT NULL)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE import_things (
        import_id INTEGER NOT NULL REFERENCES imports(id) ON DELETE CASCADE,
        id        INTEGER NOT NULL CHECK (id > 0),
        shelf     INTEGER NOT NULL,
        at        INTEGER NOT NULL,
        state     TEXT    NOT NULL DEFAULT 'waiting' CHECK (state IN ('waiting', 'asked', 'there', 'failed', 'unsure', 'removed',
            'changed', 'unnamed')),
        step      INTEGER NOT NULL DEFAULT 0 CHECK (step >= 0),
        steps     INTEGER CHECK (steps > 0),
        PRIMARY KEY (import_id, id)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX import_things_open ON import_things (import_id, id) WHERE state = 'waiting';
    CREATE TABLE import_made (
        import_id INTEGER NOT NULL REFERENCES imports(id) ON DELETE CASCADE,
        thing     INTEGER NOT NULL,
        part      INTEGER NOT NULL CHECK (part >= 0),
        row_id    INTEGER,
        remote_id TEXT,
        kept      TEXT,
        kept_file BLOB    REFERENCES contents(hash),
        state     TEXT    NOT NULL DEFAULT 'there' CHECK (state IN ('there', 'asked', 'removed', 'changed', 'unnamed')),
        version   TEXT,
        PRIMARY KEY (import_id, thing, part),
        CHECK (kept IS NULL OR kept_file IS NULL)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX import_made_there ON import_made (import_id, thing, part) WHERE state = 'there';
    CREATE INDEX import_made_by_file ON import_made (kept_file) WHERE kept_file IS NOT NULL;
    CREATE TRIGGER import_made_gone AFTER DELETE ON import_made WHEN old.kept_file IS NOT NULL
        BEGIN
            INSERT INTO loose_contents (hash) SELECT old.kept_file
                WHERE NOT EXISTS (SELECT 1 FROM loose_contents WHERE hash = old.kept_file);
        END;
    CREATE TRIGGER import_made_changed AFTER UPDATE OF kept_file ON import_made
        WHEN old.kept_file IS NOT NULL AND old.kept_file IS NOT new.kept_file
        BEGIN
            INSERT INTO loose_contents (hash) SELECT old.kept_file
                WHERE NOT EXISTS (SELECT 1 FROM loose_contents WHERE hash = old.kept_file);
        END;
    CREATE TABLE import_calls (
        change_id INTEGER PRIMARY KEY,
        import_id INTEGER NOT NULL REFERENCES imports(id) ON DELETE CASCADE,
        kind      TEXT    NOT NULL CHECK (kind IN ('calendar', 'contacts')),
        does      TEXT    NOT NULL CHECK (does IN ('target', 'make', 'change', 'remove', 'remove_target')),
        thing     INTEGER,
        part      INTEGER,
        is_again  INTEGER NOT NULL DEFAULT 0 CHECK (is_again IN (0, 1)),
        CHECK ((thing IS NULL) = (does IN ('target', 'remove_target'))),
        CHECK ((thing IS NULL) = (part IS NULL))
    ) STRICT;
    CREATE INDEX import_calls_by_import ON import_calls (import_id);";

/// Why the calendar or the group of an import stayed when everything was taken out again.
pub(crate) const IN_USE: &str = "ALTER TABLE import_targets ADD COLUMN is_in_use INTEGER NOT NULL DEFAULT 0 CHECK (is_in_use IN (0, 1));";

/// How many rows one transaction deletes.
const CHUNK: i64 = 5000;

/// For so long what came in can be taken out again. After it only the result is kept.
const KEPT_MILLIS: i64 = 30 * 24 * 60 * 60 * 1000;

/// Of so many imports the result is kept.
const KEPT_RESULTS: i64 = 100;

/// A row's number.
macro_rules! number {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(i64);

        impl $name {
            /// The one that `raw` told.
            #[must_use]
            pub const fn new(raw: i64) -> Self {
                Self(raw)
            }

            /// The number, for a log.
            #[must_use]
            pub const fn raw(self) -> i64 {
                self.0
            }
        }
    };
}
pub(crate) use number;

number! {
    /// An import. Its number is never given again.
    ImportId
}

/// A name or a text out of a file, or the name of a file. A stranger's word: shown plainly, and never in a log.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct FileText(String);

impl FileText {
    /// The text.
    #[must_use]
    pub const fn new(text: String) -> Self {
        Self(text)
    }

    /// The text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for FileText {
    /// Redacted: it can say something private.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "FileText(<{} bytes>)", self.0.len())
    }
}

/// An enum that is stored as a word.
macro_rules! words {
    ($(#[$meta:meta])* $name:ident { $($(#[$doc:meta])* $variant:ident = $word:literal,)+ }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name { $($(#[$doc])* $variant,)+ }

        impl $name {
            pub(crate) const fn word(self) -> &'static str {
                match self { $(Self::$variant => $word,)+ }
            }

            pub(crate) fn from_word(word: &str) -> Option<Self> {
                match word { $($word => Some(Self::$variant),)+ _ => None }
            }
        }
    };
}
pub(crate) use words;

words! {
    /// What an import brings in.
    ImportKind {
        /// Mail.
        Mail = "mail",
        /// A calendar.
        Calendar = "calendar",
        /// Contacts.
        Contacts = "contacts",
    }
}

words! {
    /// How an import stands.
    ImportState {
        /// It is looked at, or the user chooses. Ends with my-mail.
        New = "new",
        /// Another one runs.
        Queued = "queued",
        /// It runs, and only now a message may begin.
        Running = "running",
        /// It goes on by itself, or when somebody did something.
        Waiting = "waiting",
        /// Until the user goes on.
        Paused = "paused",
        /// Every message has an outcome; the server is asked how many there are.
        Checking = "checking",
        /// The user stopped it, and some messages are on their way.
        Stopping = "stopping",
        /// It was stopped. What is in stays.
        Stopped = "stopped",
        /// What came in is taken out again.
        Removing = "removing",
        /// That is done.
        Removed = "removed",
        /// Everything is in or named.
        Done = "done",
    }
}

impl ImportState {
    /// Whether nothing comes in any more.
    #[must_use]
    pub const fn is_ended(self) -> bool {
        matches!(
            self,
            Self::Stopped | Self::Removing | Self::Removed | Self::Done
        )
    }

    /// Whether the import can come to be `next` with [`Store::set_import_state`]. Its end is [`Store::end_import`]'s.
    const fn can_become(self, next: Self) -> bool {
        match self {
            Self::New | Self::Removed => false,
            Self::Queued | Self::Running | Self::Waiting | Self::Paused => matches!(
                next,
                Self::Queued
                    | Self::Running
                    | Self::Waiting
                    | Self::Paused
                    | Self::Checking
                    | Self::Stopping
            ),
            // Back to running when the count says that a message is missing after all.
            Self::Checking => matches!(next, Self::Checking | Self::Running | Self::Stopping),
            Self::Stopping => matches!(next, Self::Stopping),
            Self::Stopped | Self::Done | Self::Removing => matches!(next, Self::Removing),
        }
    }
}

/// A folder of a source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportFolder {
    /// The source's number for it.
    pub folder: u32,
    /// The one it is in.
    pub parent: Option<u32>,
    /// Its name in the source.
    pub name: FolderName,
    /// What it is used for, as a word of the core's.
    pub role: Option<String>,
    /// Whether its messages come in.
    pub is_wanted: bool,
    /// How many messages are in it.
    pub messages: u64,
    /// Their size.
    pub bytes: u64,
    /// The names of the folders at the server, as the core writes them; `None` when it needs none there.
    pub path: Option<FileText>,
    /// How far it is at the server.
    pub state: FolderState,
}

/// How far a folder is at the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderState {
    /// Nothing happened yet.
    Wanted,
    /// The server is asked to make it, or was when my-mail ended: it is looked for by its path.
    Asked,
    /// It is there.
    There {
        /// Its id at the server.
        server_id: String,
        /// Its path there, when the server wants that back.
        server_path: Option<String>,
        /// Whether we made it: no other is ever removed.
        is_ours: bool,
        /// Whether what was in it before is known ([`Store::compare_import_folder`]). One of ours was empty.
        is_compared: bool,
    },
}

/// What is chosen when an import begins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportPlan {
    /// The account.
    pub account: AccountId,
    /// What goes on with the source, as the core writes it: it is read again after a restart.
    pub record: FileText,
    /// The folder at the server everything goes into; `None` for one that is made at the top.
    pub target_folder: Option<String>,
    /// The name of the folder that is made there.
    pub new_name: Option<FileText>,
    /// The folders of the source, all of them.
    pub folders: Vec<ImportFolder>,
    /// The calendars and address books that come in, by the source's numbers; the others don't.
    pub shelves: Vec<u32>,
    /// What the new calendar and the new group of contacts are called.
    pub things_name: Option<FileText>,
    /// What the source as a whole lost: it is told with the import, or not at all.
    pub losses: Vec<LossToAdd>,
}

/// An import, as the page shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    /// Which.
    pub id: ImportId,
    /// Where it goes; `None` while it is chosen.
    pub account: Option<AccountId>,
    /// What it brings.
    pub kind: ImportKind,
    /// What the source is called.
    pub name: FileText,
    /// How it stands.
    pub state: ImportState,
    /// Whether it stands still because its account is being removed, which can be undone. It keeps its state.
    pub is_suspended: bool,
    /// Why it waits, as a word of the core's.
    pub reason: Option<String>,
    /// When it goes on by itself.
    pub retry_at: Option<Timestamp>,
    /// The folder at the server everything goes into, when it was there before.
    pub target_folder: Option<String>,
    /// The name of the folder that is made.
    pub new_name: Option<FileText>,
    /// How many messages were chosen.
    pub chosen: u64,
    /// Their size.
    pub bytes: u64,
    /// The numbers at its end; before it, [`Store::import_sums`] has them.
    pub result: ImportResult,
    /// Whether what came in can still be taken out.
    pub has_items: bool,
    /// When the source was chosen.
    pub created_at: Timestamp,
    /// When the first message could begin.
    pub started_at: Option<Timestamp>,
    /// When it ended, or when what came in was taken out.
    pub ended_at: Option<Timestamp>,
}

/// The numbers of an import at its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ImportResult {
    /// Came in.
    pub there: u64,
    /// Were there before.
    pub already: u64,
    /// Could not come in.
    pub failed: u64,
    /// May be in: nobody can say for certain.
    pub unsure: u64,
    /// Were taken out again.
    pub removed: u64,
    /// Of those that are there: the server's own answer never said which one it is, or the folder was numbered anew since. They were only
    /// found, and another program can have put them there: they stay when the import is taken out. Counted at its end, and
    /// again when it was taken out, with those nobody could tell any more.
    pub unnamed: u64,
    /// Of those that are there: the user has done something with them since, so they stayed when the import was taken out: a flag, an
    /// answer, a category. Known only then. Whatever stays and is neither this nor unnamed, the user has moved.
    pub changed: u64,
}

/// A number that is never negative here; SQLite has no other kind. One that is too large is the largest.
pub(crate) fn signed(number: u64) -> i64 {
    i64::try_from(number).unwrap_or(i64::MAX)
}

pub(crate) fn unsigned(number: i64) -> u64 {
    u64::try_from(number).unwrap_or(0)
}

pub(crate) fn time(millis: Option<i64>) -> Option<Timestamp> {
    millis.map(Timestamp::from_unix_millis)
}

/// Imports that go on or are kept, and whether the account of each is being removed.
const IMPORTS: &str = "SELECT i.id, i.account_id, i.kind, i.name, i.state, coalesce(a.removal_pending, 0), i.reason, i.retry_at, \
     i.target_folder, i.new_name, i.chosen, i.bytes, i.there, i.already, i.failed, i.removed, i.has_items, i.created_at, \
     i.started_at, i.ended_at, i.unsure, i.unnamed, i.changed FROM imports AS i LEFT JOIN accounts AS a ON a.id = i.account_id WHERE i.state <> 'dropped'";

fn read(db: Db<'_>, row: &Row<'_>) -> rusqlite::Result<Result<Import, StoreError>> {
    let invalid = |column| db.invalid("imports", column);
    let account: Option<String> = row.get(1)?;
    let account = account.map(|id| id.parse()).transpose();
    let kind: String = row.get(2)?;
    let state: String = row.get(4)?;
    let number = |column| row.get(column).map(unsigned);
    let result = ImportResult {
        there: number(12)?,
        already: number(13)?,
        failed: number(14)?,
        removed: number(15)?,
        unsure: number(20)?,
        unnamed: number(21)?,
        changed: number(22)?,
    };
    let import = Import {
        id: ImportId::new(row.get(0)?),
        account: None,
        kind: ImportKind::Mail,
        name: FileText(row.get(3)?),
        state: ImportState::New,
        is_suspended: row.get(5)?,
        reason: row.get(6)?,
        retry_at: time(row.get(7)?),
        target_folder: row.get(8)?,
        new_name: row.get::<_, Option<String>>(9)?.map(FileText),
        chosen: number(10)?,
        bytes: number(11)?,
        result,
        has_items: row.get(16)?,
        created_at: Timestamp::from_unix_millis(row.get(17)?),
        started_at: time(row.get(18)?),
        ended_at: time(row.get(19)?),
    };
    Ok((|| {
        Ok(Import {
            account: account.map_err(|_| invalid("account_id"))?,
            kind: ImportKind::from_word(&kind).ok_or_else(|| invalid("kind"))?,
            state: ImportState::from_word(&state).ok_or_else(|| invalid("state"))?,
            ..import
        })
    })())
}

/// Every import that is not dropped, the oldest first.
fn all(db: Db<'_>) -> Result<Vec<Import>, StoreError> {
    db.all(&format!("{IMPORTS} ORDER BY i.id"), [], |row| read(db, row))?
        .into_iter()
        .collect()
}

pub(crate) fn one(db: Db<'_>, id: ImportId) -> Result<Option<Import>, StoreError> {
    db.first(&format!("{IMPORTS} AND i.id = ?1"), [id.0], |row| {
        read(db, row)
    })?
    .transpose()
}

fn new(
    db: Db<'_>,
    kind: ImportKind,
    name: &FileText,
    now: Timestamp,
) -> Result<ImportId, StoreError> {
    db.run(
        "INSERT INTO imports (kind, name, state, created_at) VALUES (?1, ?2, 'new', ?3)",
        params![kind.word(), name.0, now.unix_millis()],
    )?;
    Ok(ImportId::new(db.connection.last_insert_rowid()))
}

/// Deletes some messages of folders that were not chosen; how many. After the import began: before it, the choice can still change.
fn clear_unwanted(db: Db<'_>) -> Result<usize, StoreError> {
    let next = "SELECT id FROM imports WHERE has_unwanted = 1 ORDER BY id LIMIT 1";
    let deleted = db.run(
        &format!(
            "DELETE FROM import_items WHERE (import_id, id) IN (SELECT import_id, id FROM import_items \
             WHERE import_id = ({next}) AND folder IN (SELECT folder FROM import_folders \
             WHERE import_id = ({next}) AND is_wanted = 0) LIMIT ?1)"
        ),
        [CHUNK],
    )?;
    if deleted > 0 {
        return Ok(deleted);
    }
    let deleted = db.run(
        &format!(
            "DELETE FROM import_things WHERE (import_id, id) IN (SELECT import_id, id FROM import_things \
             WHERE import_id = ({next}) AND shelf IN (SELECT shelf FROM import_shelves \
             WHERE import_id = ({next}) AND is_wanted = 0) LIMIT ?1)"
        ),
        [CHUNK],
    )?;
    if deleted > 0 {
        return Ok(deleted);
    }
    // This one is through: on to the next.
    db.run(
        &format!("UPDATE imports SET has_unwanted = 0 WHERE id = ({next})"),
        [],
    )
}

fn begin(db: Db<'_>, id: ImportId, plan: &ImportPlan) -> Result<bool, StoreError> {
    let wanted = || plan.folders.iter().filter(|folder| folder.is_wanted);
    let begun = db.run(
        "UPDATE imports SET state = 'queued', account_id = ?2, record = ?3, target_folder = ?4, new_name = ?5, chosen = ?6, \
         bytes = ?7, has_unwanted = ?8 WHERE id = ?1 AND state = 'new' \
         AND EXISTS (SELECT 1 FROM accounts WHERE id = ?2 AND removal_pending = 0)",
        params![
            id.0,
            plan.account.to_string(),
            plan.record.0,
            plan.target_folder,
            plan.new_name.as_ref().map(|name| &name.0),
            signed(wanted().map(|folder| folder.messages).sum()),
            signed(wanted().fold(0, |sum, folder| folder.bytes.saturating_add(sum))),
            plan.folders.iter().any(|folder| !folder.is_wanted),
        ],
    )?;
    if begun == 0 {
        return Ok(false);
    }
    for folder in &plan.folders {
        insert_folder(db, id, folder.folder, folder)?;
    }
    if things::begin(db, id, &plan.shelves, plan.things_name.as_ref())? {
        db.run("UPDATE imports SET has_unwanted = 1 WHERE id = ?1", [id.0])?;
    }
    losses::add(db, id, &plan.losses, true)?;
    Ok(true)
}

/// Writes a folder down as one that is wanted.
fn insert_folder(
    db: Db<'_>,
    id: ImportId,
    number: u32,
    folder: &ImportFolder,
) -> Result<(), StoreError> {
    db.run(
        "INSERT INTO import_folders (import_id, folder, parent, name, role, is_wanted, messages, bytes, path, state) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'wanted')",
        params![
            id.0,
            number,
            folder.parent,
            folder.name.as_str(),
            folder.role,
            folder.is_wanted,
            signed(folder.messages),
            signed(folder.bytes),
            folder.path.as_ref().map(|path| &path.0),
        ],
    )?;
    Ok(())
}

fn folders(db: Db<'_>, id: ImportId) -> Result<Vec<ImportFolder>, StoreError> {
    db.all(
        "SELECT folder, parent, name, role, is_wanted, messages, bytes, path, state, server_id, is_ours, is_compared, server_path \
         FROM import_folders WHERE import_id = ?1 ORDER BY folder",
        [id.0],
        |row| {
            let state: String = row.get(8)?;
            let state = match (state.as_str(), row.get(9)?) {
                (_, Some(server_id)) => FolderState::There {
                    server_id,
                    server_path: row.get(12)?,
                    is_ours: row.get(10)?,
                    is_compared: row.get(11)?,
                },
                ("asked", None) => FolderState::Asked,
                (_, None) => FolderState::Wanted,
            };
            Ok(ImportFolder {
                folder: row.get(0)?,
                parent: row.get(1)?,
                name: FolderName::new(&row.get::<_, String>(2)?),
                role: row.get(3)?,
                is_wanted: row.get(4)?,
                messages: unsigned(row.get(5)?),
                bytes: unsigned(row.get(6)?),
                path: row.get::<_, Option<String>>(7)?.map(FileText),
                state,
            })
        },
    )
}

fn set_folder(
    db: Db<'_>,
    id: ImportId,
    folder: u32,
    path: Option<&FileText>,
    state: &FolderState,
) -> Result<(), StoreError> {
    let (word, server_id, server_path, is_ours, is_compared) = match state {
        FolderState::Wanted => ("wanted", None, None, false, false),
        FolderState::Asked => ("asked", None, None, false, false),
        FolderState::There {
            server_id,
            server_path,
            is_ours,
            is_compared,
        } => (
            "there",
            Some(server_id),
            server_path.as_ref(),
            *is_ours,
            *is_compared,
        ),
    };
    db.run(
        "UPDATE import_folders SET path = coalesce(?3, path), state = ?4, server_id = ?5, is_ours = ?6, is_compared = ?7, server_path = ?8, is_gone = 0 \
         WHERE import_id = ?1 AND folder = ?2",
        params![
            id.0,
            folder,
            path.map(|path| &path.0),
            word,
            server_id,
            is_ours,
            is_compared,
            server_path,
        ],
    )?;
    Ok(())
}

/// Adds a folder the source does not have, with a number of its own.
fn add_folder(db: Db<'_>, id: ImportId, folder: &ImportFolder) -> Result<u32, StoreError> {
    let number = db.first(
        "SELECT coalesce(max(folder) + 1, 0) FROM import_folders WHERE import_id = ?1",
        [id.0],
        |row| row.get(0),
    )?;
    let number = number.unwrap_or(0);
    insert_folder(db, id, number, folder)?;
    set_folder(db, id, number, None, &folder.state)?;
    Ok(number)
}

/// The folder is gone at the server, and another is to be made for what still has to come in. What went into the one that is gone
/// goes with it to a row of its own: it is not missing in the new one, and nothing in the new one is taken for it. What was on its way is
/// gone too, and is sent again.
fn renew_folder(db: Db<'_>, id: ImportId, folder: u32) -> Result<(), StoreError> {
    let all = folders(db, id)?;
    let Some(old) = all.into_iter().find(|own| own.folder == folder) else {
        return Ok(());
    };
    let FolderState::There { server_id, .. } = old.state.clone() else {
        return Ok(());
    };
    let gone = add_folder(
        db,
        id,
        &ImportFolder {
            messages: 0,
            bytes: 0,
            path: None,
            ..old
        },
    )?;
    db.run(
        "UPDATE import_items SET folder = ?3 WHERE import_id = ?1 AND folder = ?2 \
         AND (state IN ('there', 'already', 'unsure') OR state = 'failed' AND doubt > 0)",
        params![id.0, folder, gone],
    )?;
    db.run(
        "UPDATE import_items SET state = 'waiting', look_at = NULL, doubt = 0 \
         WHERE import_id = ?1 AND folder = ?2 AND state IN ('waiting', 'asked') AND (state = 'asked' OR doubt > 0)",
        params![id.0, folder],
    )?;
    db.run(
        "DELETE FROM import_there WHERE import_id = ?1 AND folder = ?2",
        params![id.0, folder],
    )?;
    set_folder(db, id, folder, None, &FolderState::Wanted)?;
    // A server whose folders are known by their names gives the new one the same id. Whatever was in this one is not in that; another row of
    // the import that is still about this one is renewed by itself.
    db.run(
        "UPDATE import_folders SET is_gone = 1 WHERE import_id = ?1 AND server_id = ?2",
        params![id.0, server_id],
    )?;
    Ok(())
}

/// Why an import waits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportWait {
    /// The core's word for it.
    pub reason: String,
    /// When it goes on by itself.
    pub retry_at: Option<Timestamp>,
}

fn set_state(
    db: Db<'_>,
    id: ImportId,
    state: ImportState,
    wait: Option<&ImportWait>,
    now: Timestamp,
) -> Result<bool, StoreError> {
    let Some(import) = one(db, id)? else {
        return Ok(false);
    };
    if import.is_suspended || !import.state.can_become(state) {
        return Ok(false);
    }
    // Its messages are not known any more: nothing could be taken out, and it would say that all of it was.
    if state == ImportState::Removing && !import.has_items {
        return Ok(false);
    }
    db.run(
        "UPDATE imports SET state = ?2, reason = ?3, retry_at = ?4, \
         started_at = CASE WHEN ?2 = 'running' THEN coalesce(started_at, ?5) ELSE started_at END WHERE id = ?1",
        params![
            id.0,
            state.word(),
            wait.map(|wait| &wait.reason),
            wait.and_then(|wait| wait.retry_at).map(Timestamp::unix_millis),
            now.unix_millis(),
        ],
    )?;
    Ok(true)
}

fn end(
    db: Db<'_>,
    id: ImportId,
    state: ImportState,
    result: ImportResult,
    losses: &[LossToAdd],
    now: Timestamp,
) -> Result<bool, StoreError> {
    let from = match state {
        ImportState::Done => ImportState::Checking,
        ImportState::Stopped => ImportState::Stopping,
        ImportState::Removed => ImportState::Removing,
        _ => return Ok(false),
    };
    // Whatever is still on its way has no outcome, and an import without all of them is not at its end.
    let ended = db.run(
        "UPDATE imports SET state = ?2, reason = NULL, retry_at = NULL, there = ?3, already = ?4, failed = ?5, removed = ?6, \
         ended_at = ?7, unsure = ?9, unnamed = ?10, changed = ?11, has_items = CASE WHEN ?2 = 'removed' THEN 0 ELSE has_items END WHERE id = ?1 AND state = ?8 \
         AND NOT EXISTS (SELECT 1 FROM accounts WHERE id = imports.account_id AND removal_pending = 1) \
         AND NOT EXISTS (SELECT 1 FROM import_items INDEXED BY import_items_asked WHERE import_id = ?1 AND state = 'asked') \
         AND (?2 <> 'done' OR NOT EXISTS (SELECT 1 FROM import_items INDEXED BY import_items_waiting \
             WHERE import_id = ?1 AND state = 'waiting')) \
         AND NOT EXISTS (SELECT 1 FROM import_calls WHERE import_id = ?1) \
         AND (?2 <> 'done' OR NOT EXISTS (SELECT 1 FROM import_things AS t JOIN import_shelves AS s ON s.import_id = t.import_id \
             AND s.shelf = t.shelf AND s.is_wanted = 1 WHERE t.import_id = ?1 AND t.state IN ('waiting', 'asked')))",
        params![
            id.0,
            state.word(),
            signed(result.there),
            signed(result.already),
            signed(result.failed),
            signed(result.removed),
            now.unix_millis(),
            from.word(),
            signed(result.unsure),
            signed(result.unnamed),
            signed(result.changed),
        ],
    )?;
    if ended > 0 {
        things::keep_sums(db, id)?;
        losses::add(db, id, losses, true)?;
    }
    Ok(ended > 0)
}

/// The removal of `account` is final: from here on its imports and exports are nobody's. When it is not, nothing happens.
pub(crate) fn drop_of_account(db: Db<'_>, account: AccountId) -> Result<(), StoreError> {
    for table in ["imports", "exports"] {
        db.run(
            &format!(
                "UPDATE {table} SET state = 'dropped', reason = NULL, retry_at = NULL WHERE account_id = ?1 \
                 AND state <> 'dropped' AND EXISTS (SELECT 1 FROM accounts WHERE id = ?1 AND removal_pending = 1)"
            ),
            [account.to_string()],
        )?;
    }
    Ok(())
}

/// Deletes some rows of what was dropped or is no longer kept, and says how many; at last the imports and exports themselves.
fn clear_some(db: Db<'_>) -> Result<usize, StoreError> {
    let dropped = |table| format!("SELECT id FROM {table} WHERE state = 'dropped'");
    let imports = dropped("imports");
    let without_items = "SELECT id FROM imports WHERE has_items = 0 OR state = 'dropped'";
    let ended = "SELECT id FROM imports WHERE state IN ('stopped', 'removed', 'done', 'dropped')";
    for (table, key, of) in [
        ("import_items", "import_id, id", without_items),
        ("import_things", "import_id, id", without_items),
        ("import_made", "import_id, thing, part", without_items),
        (
            "import_there",
            "import_id, folder, message_id, second",
            ended,
        ),
        ("import_losses", "import_id, id", &imports),
        ("export_items", "export_id, id", &dropped("exports")),
        ("export_losses", "export_id, id", &dropped("exports")),
    ] {
        let owner = key.split(',').next().unwrap_or_default();
        let deleted = db.run(
            &format!(
                "DELETE FROM {table} WHERE ({key}) IN (SELECT {key} FROM {table} WHERE {owner} IN ({of}) LIMIT ?1)"
            ),
            [CHUNK],
        )?;
        if deleted > 0 {
            return Ok(deleted);
        }
    }
    let unwanted = clear_unwanted(db)?;
    if unwanted > 0 {
        return Ok(unwanted);
    }
    for table in ["imports", "exports"] {
        db.run(&format!("DELETE FROM {table} WHERE state = 'dropped'"), [])?;
    }
    Ok(0)
}

/// Marks what is not kept any longer.
fn age(db: Db<'_>, now: Timestamp) -> Result<(), StoreError> {
    // Those that are taken out just now need their rows.
    db.run(
        "UPDATE imports SET has_items = 0 WHERE state IN ('stopped', 'done') AND ended_at < ?1",
        [now.unix_millis().saturating_sub(KEPT_MILLIS)],
    )?;
    for (table, ended) in [
        ("imports", "'stopped', 'removed', 'done'"),
        ("exports", "'stopped', 'done'"),
    ] {
        db.run(
            &format!(
                "UPDATE {table} SET state = 'dropped' WHERE id IN (SELECT id FROM {table} \
                 WHERE state IN ({ended}) ORDER BY ended_at DESC, id DESC LIMIT -1 OFFSET ?1)"
            ),
            [KEPT_RESULTS],
        )?;
    }
    Ok(())
}

/// The account is another mailbox now (`mailbox.rs`): what was to go into the old one ends as stopped, and cannot be taken out
/// from here any more.
pub(crate) fn leave(db: Db<'_>, account: &str, now: Timestamp) -> Result<(), StoreError> {
    let count = |states| {
        format!(
            "(SELECT count(*) FROM import_items WHERE import_id = imports.id AND state IN ({states}))"
        )
    };
    let ids: Vec<i64> = db.all(
        "SELECT id FROM imports WHERE account_id = ?1 AND state NOT IN ('new', 'stopped', 'removed', 'done', 'dropped')",
        [account],
        |row| row.get(0),
    )?;
    for id in ids {
        db.run(
            "UPDATE import_things SET state = CASE WHEN EXISTS (SELECT 1 FROM import_made AS m WHERE m.import_id = ?1 \
               AND m.thing = import_things.id) THEN 'there' ELSE 'unsure' END WHERE import_id = ?1 AND state = 'asked'",
            [id],
        )?;
        db.run("DELETE FROM import_calls WHERE import_id = ?1", [id])?;
        things::keep_sums(db, ImportId::new(id))?;
    }
    // Of those that are `asked` nobody will ever know.
    db.run(
        &format!(
            "UPDATE imports SET state = 'stopped', reason = NULL, retry_at = NULL, has_items = 0, ended_at = ?2, \
             there = {}, already = {}, failed = {}, unsure = {} \
             WHERE account_id = ?1 AND state NOT IN ('new', 'stopped', 'removing', 'removed', 'done', 'dropped')",
            count("'there'"),
            count("'already'"),
            count("'failed'"),
            count("'unsure', 'asked'"),
        ),
        params![account, now.unix_millis()],
    )?;
    db.run(
        "UPDATE imports SET state = CASE state WHEN 'removing' THEN 'stopped' ELSE state END, reason = NULL, retry_at = NULL, \
         has_items = 0 WHERE account_id = ?1 AND state IN ('stopped', 'removing', 'done')",
        [account],
    )?;
    db.run("DELETE FROM import_hours WHERE account_id = ?1", [account])?;
    exports::leave(db, account, now)
}

impl Store {
    /// A source is looked at. The import ends with my-mail until [`Store::begin_import`].
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn new_import(
        &self,
        kind: ImportKind,
        name: FileText,
        now: Timestamp,
    ) -> Result<ImportId, StoreError> {
        self.step(move |db| new(db, kind, &name, now)).await
    }

    /// The user gave up an import that has not begun, or its source is looked through again. `false` when it has begun.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn drop_import(&self, id: ImportId) -> Result<bool, StoreError> {
        let dropped = self
            .step(move |db| {
                db.run(
                    "UPDATE imports SET state = 'dropped' WHERE id = ?1 AND state = 'new'",
                    [id.0],
                )
            })
            .await?;
        self.clear_dropped().await?;
        Ok(dropped > 0)
    }

    /// "Bring in" was pressed: the import is queued, and lasts from here on. It can run once this has answered. `false`, and nothing changed, when it is not a new one
    /// or the account is gone or being removed.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn begin_import(&self, id: ImportId, plan: ImportPlan) -> Result<bool, StoreError> {
        let begun = self.durable_step(move |db| begin(db, id, &plan)).await?;
        self.clear_dropped().await?;
        Ok(begun)
    }

    /// Every import, the oldest first, those that are suspended too ([`Import::is_suspended`]).
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn imports(&self) -> Result<Vec<Import>, StoreError> {
        self.call(|connection, path| all(Db::new(connection, path)))
            .await
    }

    /// What goes on with the source of an import, as [`ImportPlan::record`] had it. It can be large.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn import_record(&self, id: ImportId) -> Result<Option<FileText>, StoreError> {
        self.call(move |connection, path| {
            Db::new(connection, path).first(
                "SELECT record FROM imports WHERE id = ?1 AND state <> 'dropped' AND record IS NOT NULL",
                [id.0],
                |row| row.get(0).map(FileText),
            )
        })
        .await
    }

    /// The files of an import are in another place: its record from here on. `false`, and nothing changed, when it has ended
    /// or has not begun.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn set_import_record(
        &self,
        id: ImportId,
        record: FileText,
    ) -> Result<bool, StoreError> {
        let changed = self
            .durable_step(move |db| {
                db.run(
                    "UPDATE imports SET record = ?2 WHERE id = ?1 AND state IN ('queued', 'running', 'waiting', 'paused')",
                    params![id.0, record.0],
                )
            })
            .await?;
        Ok(changed > 0)
    }

    /// The id at the server of the folder with this path, as the core writes it, if it is there.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn import_folder_at(
        &self,
        id: ImportId,
        path: FileText,
    ) -> Result<Option<String>, StoreError> {
        self.call(move |connection, file| {
            let found = Db::new(connection, file).first(
                "SELECT server_id FROM import_folders WHERE import_id = ?1 AND path = ?2 AND state = 'there'",
                params![id.0, path.as_str()],
                |row| row.get(0),
            )?;
            Ok(found.flatten())
        })
        .await
    }

    /// The folders of an import that has begun.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn import_folders(&self, id: ImportId) -> Result<Vec<ImportFolder>, StoreError> {
        self.call(move |connection, path| folders(Db::new(connection, path), id))
            .await
    }

    /// How far a folder is at the server, on the disk when it is answered, and its path if that is another one now.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn set_import_folder(
        &self,
        id: ImportId,
        folder: u32,
        path: Option<FileText>,
        state: FolderState,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| set_folder(db, id, folder, path.as_ref(), &state))
            .await
    }

    /// The folder that is made for an import is called so, on the disk when it is answered.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn name_import_folder(&self, id: ImportId, name: FileText) -> Result<(), StoreError> {
        self.durable_step(move |db| {
            db.run(
                "UPDATE imports SET new_name = ?2 WHERE id = ?1",
                params![id.0, name.0],
            )?;
            Ok(())
        })
        .await
    }

    /// Adds a folder to an import that the source does not have, such as the one everything goes into, and gives its number.
    /// [`ImportFolder::folder`] is not read.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn add_import_folder(
        &self,
        id: ImportId,
        folder: ImportFolder,
    ) -> Result<u32, StoreError> {
        self.durable_step(move |db| add_folder(db, id, &folder))
            .await
    }

    /// A folder is gone at the server, and the user wants a new one for the rest: it is wanted again, and what had gone into the old
    /// one is kept apart, so that nobody misses it in the new one. Not while something is being sent.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn renew_import_folder(&self, id: ImportId, folder: u32) -> Result<(), StoreError> {
        self.durable_step(move |db| renew_folder(db, id, folder))
            .await
    }

    /// Changes how an import stands, on the disk when it is answered. `wait` says why it stands still. `false`, and nothing
    /// changed, when it cannot come to that from where it is, or while it is suspended: then it has to stay as it was.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`]; a `wait` where none is possible, or none for
    /// [`ImportState::Waiting`], is refused by the database.
    pub async fn set_import_state(
        &self,
        id: ImportId,
        state: ImportState,
        wait: Option<ImportWait>,
        now: Timestamp,
    ) -> Result<bool, StoreError> {
        self.durable_step(move |db| set_state(db, id, state, wait.as_ref(), now))
            .await
    }

    /// An import is at its end: [`Done`](ImportState::Done) after checking, [`Stopped`](ImportState::Stopped) after stopping,
    /// [`Removed`](ImportState::Removed) after removing, with its numbers. `false`, and nothing changed, when it is not that far: a
    /// message is still on its way, or one waits that has to come in. `losses` is what was found missing at the very end.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn end_import(
        &self,
        id: ImportId,
        state: ImportState,
        result: ImportResult,
        losses: Vec<LossToAdd>,
        now: Timestamp,
    ) -> Result<bool, StoreError> {
        let ended = self
            .durable_step(move |db| end(db, id, state, result, &losses, now))
            .await?;
        self.clear_dropped().await?;
        Ok(ended)
    }

    /// At the start, before anything is chosen or runs: ends what an earlier my-mail had not deleted yet, and drops the imports and exports that were being chosen when my-mail ended.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn drop_new_imports(&self) -> Result<(), StoreError> {
        self.step(|db| {
            for table in ["imports", "exports"] {
                db.run(
                    &format!("UPDATE {table} SET state = 'dropped' WHERE state = 'new'"),
                    [],
                )?;
            }
            Ok(())
        })
        .await?;
        self.clear_dropped().await
    }

    /// Once a day: drops what is not kept any longer. After 30 days what came in cannot be taken out any more; after 100 newer
    /// ones the result of an import or export goes.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn tidy_imports(&self, now: Timestamp) -> Result<(), StoreError> {
        self.step(move |db| age(db, now)).await?;
        self.clear_dropped().await
    }

    /// Deletes the rows of what was dropped, in short steps between which others are served. Cut off, it goes on at the next start.
    pub(crate) async fn clear_dropped(&self) -> Result<(), StoreError> {
        while self.step(clear_some).await? > 0 {}
        Ok(())
    }
}
