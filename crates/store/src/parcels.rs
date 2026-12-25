//! Parcels: a mail as it goes out through an outgoing server, whole, in a file of its own, with what became of it.
//!
//! A mail in the outbox has none until it is sealed, one mostly, and more when its recipients get different bytes. The rules here are
//! what "never twice, never lost" rests on (ARCHITECTURE §5 "Sending through a mail server"):
//!
//! - **What goes is what was agreed to.** [`Store::seal`] and [`Store::mark_parcel`] compare with the outbox and the draft in their own
//!   transaction, and answer "not agreed any more" as a value.
//! - **The mark says that nobody can know.** It is written right before the end of a message leaves. A parcel without one was not sent, for
//!   certain; one with it may be out until [`Store::settle_parcels`] says what became of it.
//! - **A mail that may be out loses its trace to nobody.** Its parcel has the only name it can be found by, so leaving the outbox and deleting
//!   the draft are refused while there is one ([`StoreError::MayBeOut`]). `draft_id` is emptied and not cascaded, and may only be empty of a
//!   parcel that is done with: whatever deletes a draft and forgets its parcels fails, and changes nothing.
//! - Requests are carried out in the order they were made, also when nobody waits for a mark any more: settling comes after it.
//!
//! Every write is on the disk when it returns. The files are the drafts' ([`crate::draft_files`]).

use std::fmt;

use my_mail_model::{AccountId, DraftId, EmailAddress, InternetId, ServerId, Timestamp};
use rusqlite::{Row, params};

use crate::db::Db;
use crate::draft_files::Copied;
use crate::writing::{Agreed, OutboxRow, agreed_of, as_it_is, lasting, listed, write_outbox};
use crate::{Store, StoreError};

/// The migration. Only adds; what waits in the outbox has no parcel and goes on as it was.
///
/// - `outbox.agreed_protection`: what the user agreed to. Without it a readable mail could not be told from one that is so by a fault.
/// - `drafts.purpose` and `drafts.meeting`: whether it is the user's own draft or an answer to an invitation that my-mail makes, and
///   what that is about (written with invitations; nothing reads them before).
/// - `parcels`: `version`, `account_id`, `files` and `protection` are what it was made of. `written_at` and `utc_offset_minutes` are the Date in it.
///   `recipients` (JSON) has those in Bcc, who stand nowhere in the bytes. `copy_file` are the bytes for Sent when they are others.
///   `sent_folder`, `sent_validity` and `sent_next` say where Sent ended before the attempt. `remote` is what was laid down at the
///   provider for it, and outlives a new sealing: a draft there that nobody knows of any more would stay for ever. `may_be_out`: an earlier attempt was never settled, and a clear no to a later one does not settle it.
/// - `parcel_ids`: whose `Message-ID` one was, for good: an answer from somebody in Bcc comes years later and names an id no copy has.
/// - `account_sending`: what was learned about the outgoing server.
/// - `draft_copies`: the versions of a draft at a server where each is another message.
pub(crate) const SCHEMA: &str = "ALTER TABLE outbox ADD COLUMN agreed_protection TEXT NOT NULL DEFAULT 'none'
        CHECK (agreed_protection IN ('none', 'signed', 'encrypted'));
    ALTER TABLE drafts ADD COLUMN purpose TEXT NOT NULL DEFAULT 'mail' CHECK (purpose IN ('mail', 'meeting'));
    ALTER TABLE drafts ADD COLUMN meeting TEXT CHECK (meeting IS NULL OR purpose = 'meeting');
    ALTER TABLE draft_files ADD COLUMN sha256 BLOB CHECK (length(sha256) = 32);
    CREATE TABLE parcels (
        id                 INTEGER PRIMARY KEY AUTOINCREMENT,
        draft_id           INTEGER REFERENCES outbox(draft_id) ON DELETE SET NULL,
        position           INTEGER NOT NULL CHECK (position >= 0),
        version            INTEGER NOT NULL CHECK (version > 0),
        account_id         TEXT    NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        files              TEXT    NOT NULL,
        protection         TEXT    NOT NULL CHECK (protection IN ('none', 'signed', 'encrypted')),
        internet_id        TEXT    NOT NULL UNIQUE,
        written_at         INTEGER NOT NULL,
        utc_offset_minutes INTEGER NOT NULL CHECK (utc_offset_minutes BETWEEN -1439 AND 1439),
        sender             TEXT    NOT NULL,
        recipients         TEXT    NOT NULL CHECK (json_valid(recipients)),
        file               TEXT    NOT NULL UNIQUE,
        size               INTEGER NOT NULL CHECK (size > 0),
        sha256             BLOB    NOT NULL CHECK (length(sha256) = 32),
        is_8bit            INTEGER NOT NULL CHECK (is_8bit IN (0, 1)),
        is_international   INTEGER NOT NULL CHECK (is_international IN (0, 1)),
        copy_file          TEXT    UNIQUE,
        copy_size          INTEGER CHECK (copy_size > 0),
        copy_sha256        BLOB    CHECK (length(copy_sha256) = 32),
        state              TEXT    NOT NULL DEFAULT 'waiting'
            CHECK (state IN ('waiting', 'unknown', 'sent', 'refused')),
        marked_at          INTEGER,
        may_be_out         INTEGER NOT NULL DEFAULT 0 CHECK (may_be_out IN (0, 1)),
        refused            TEXT,
        sent_folder        TEXT,
        sent_validity      INTEGER,
        sent_next          INTEGER,
        remote             TEXT,
        looks              INTEGER NOT NULL DEFAULT 0 CHECK (looks >= 0),
        next_look_at       INTEGER,
        copy               TEXT    NOT NULL DEFAULT 'none'
            CHECK (copy IN ('none', 'looking', 'putting', 'there', 'missing', 'left')),
        copy_tries         INTEGER NOT NULL DEFAULT 0 CHECK (copy_tries >= 0),
        copy_id            TEXT,
        copy_is_ours       INTEGER NOT NULL DEFAULT 0 CHECK (copy_is_ours IN (0, 1)),
        told               INTEGER NOT NULL DEFAULT 0 CHECK (told IN (0, 1)),
        done_at            INTEGER,
        UNIQUE (draft_id, position),
        CHECK (draft_id IS NOT NULL OR done_at IS NOT NULL),
        CHECK (state NOT IN ('sent', 'unknown') OR marked_at IS NOT NULL),
        CHECK (copy = 'none' OR state = 'sent'),
        CHECK ((copy_file IS NULL) = (copy_size IS NULL) AND (copy_file IS NULL) = (copy_sha256 IS NULL)),
        CHECK (sent_folder IS NOT NULL OR (sent_validity IS NULL AND sent_next IS NULL))
    ) STRICT;
    CREATE INDEX parcels_to_look_for ON parcels (next_look_at) WHERE next_look_at IS NOT NULL;
    CREATE INDEX parcels_of_account ON parcels (account_id);
    CREATE TABLE parcel_ids (
        internet_id TEXT    NOT NULL PRIMARY KEY,
        account_id  TEXT    NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        first_id    TEXT    NOT NULL,
        written_at  INTEGER NOT NULL
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX parcel_ids_of_account ON parcel_ids (account_id);
    CREATE TABLE account_sending (
        account_id          TEXT    NOT NULL PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
        max_size            INTEGER CHECK (max_size > 0),
        takes_8bit          INTEGER NOT NULL CHECK (takes_8bit IN (0, 1)),
        takes_international INTEGER NOT NULL CHECK (takes_international IN (0, 1)),
        asked_at            INTEGER NOT NULL,
        copies_seen         INTEGER NOT NULL DEFAULT 0,
        copies_by_hand      TEXT    CHECK (copies_by_hand IN ('ours', 'server'))
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE draft_copies (
        id          INTEGER PRIMARY KEY,
        draft_id    INTEGER NOT NULL REFERENCES drafts(id) ON DELETE CASCADE,
        account_id  TEXT    NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        server_id   TEXT,
        internet_id TEXT    NOT NULL,
        size        INTEGER NOT NULL CHECK (size > 0),
        revision    INTEGER NOT NULL CHECK (revision > 0),
        is_readable INTEGER NOT NULL CHECK (is_readable IN (0, 1)),
        state       TEXT    NOT NULL CHECK (state IN ('asked', 'there', 'leaving')),
        asked_at    INTEGER NOT NULL,
        CHECK (state = 'asked' OR server_id IS NOT NULL)
    ) STRICT;
    CREATE INDEX draft_copies_of_draft ON draft_copies (draft_id);
    CREATE INDEX draft_copies_by_server_id ON draft_copies (account_id, server_id) WHERE server_id IS NOT NULL;
    CREATE UNIQUE INDEX draft_copies_there ON draft_copies (draft_id, account_id) WHERE state = 'there';";

const PARCELS: &str = "parcels";

/// How long what is done with is kept: whoever looks into a mail of yesterday finds what became of it.
const KEPT_MILLIS: i64 = 24 * 3600 * 1000;

/// Gives an enum its words in the database.
macro_rules! words {
    ($name:ident { $($one:ident => $word:literal),+ $(,)? }) => {
        impl $name {
            pub(crate) const fn word(self) -> &'static str {
                match self { $(Self::$one => $word),+ }
            }

            pub(crate) fn of(word: &str) -> Option<Self> {
                match word { $($word => Some(Self::$one),)+ _ => None }
            }
        }
    };
}

/// How the bytes of a mail are protected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Protection {
    /// Not at all.
    #[default]
    None,
    /// Signed, and readable by everybody.
    Signed,
    /// Encrypted.
    Encrypted,
}

words!(Protection { None => "none", Signed => "signed", Encrypted => "encrypted" });

/// What became of a parcel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParcelState {
    /// It was not sent, or its mark says that an attempt is under way.
    Waiting,
    /// It may be out.
    Unknown,
    /// The server has it.
    Sent,
    /// The server does not want it.
    Refused,
}

words!(ParcelState {
    Waiting => "waiting",
    Unknown => "unknown",
    Sent => "sent",
    Refused => "refused",
});

/// Where the copy in Sent is, which is a step of its own and never leads to another sending.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyState {
    /// There is nothing to do for one.
    None,
    /// The server may keep one itself: it is looked for.
    Looking,
    /// We put one there; written before that, so that one without an answer is looked for.
    Putting,
    /// It is there.
    There,
    /// It could not be put there, which the user is told.
    Missing,
    /// Another one was there, and ours was left beside it, which the user is told.
    Left,
}

impl CopyState {
    /// Whether nobody knows of a copy but the one on this computer, which would be lost with its account.
    pub(crate) const fn is_only_here(self) -> bool {
        match self {
            Self::Looking | Self::Putting | Self::Missing => true,
            Self::None | Self::There | Self::Left => false,
        }
    }
}

words!(CopyState {
    None => "none",
    Looking => "looking",
    Putting => "putting",
    There => "there",
    Missing => "missing",
    Left => "left",
});

/// The bytes of a message that has just been written, to be named by a parcel.
#[derive(Debug)]
pub struct NewBytes {
    /// The file, from [`Store::seal_draft_copy`]. It goes again unless it is named.
    pub file: Copied,
    /// Its hash.
    pub sha256: [u8; 32],
}

/// A sealed mail to be kept.
pub struct NewParcel {
    /// How it is protected; it has to be what was agreed to.
    pub protection: Protection,
    /// Its `Message-ID`, which no other mail has.
    pub internet_id: InternetId,
    /// The Date in it.
    pub written_at: Timestamp,
    /// The minutes that is ahead of UTC.
    pub offset_minutes: i32,
    /// The sender of its envelope.
    pub sender: EmailAddress,
    /// Everybody who gets it, those in Bcc too.
    pub recipients: Vec<EmailAddress>,
    /// The bytes that travel.
    pub bytes: NewBytes,
    /// Whether they are not all ASCII.
    pub is_8bit: bool,
    /// Whether an address in its header is not.
    pub is_international: bool,
    /// The bytes for Sent, when they are others.
    pub for_sent: Option<NewBytes>,
}

impl fmt::Debug for NewParcel {
    /// Without who writes to whom, and without the names it is found by.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewParcel")
            .field("protection", &self.protection)
            .field("size", &self.bytes.file.size())
            .field("recipients", &self.recipients.len())
            .finish_non_exhaustive()
    }
}

/// The bytes of a message, as they are stored.
#[derive(Clone, PartialEq, Eq)]
pub struct ParcelBytes {
    /// The name of the file, for [`Store::open_draft_file`].
    pub file: String,
    /// Its size.
    pub size: u64,
    /// Its hash.
    pub sha256: [u8; 32],
}

impl fmt::Debug for ParcelBytes {
    /// Without the hash: it says whether two people have the same mail.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ParcelBytes({} bytes)", self.size)
    }
}

/// Where a folder for sent mail ended: whatever has a higher number there came later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentEnd {
    /// The folder.
    pub folder: ServerId,
    /// How its messages are numbered, and the next number, when the server says so.
    pub numbers: Option<(u32, u32)>,
}

/// A sealed mail, and what became of it.
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
#[derive(Clone, PartialEq, Eq)]
pub struct ParcelRow {
    /// Its number, never given twice.
    pub id: i64,
    /// What it was made of. It goes only while the outbox agrees to the same.
    pub made_of: Agreed,
    /// See [`NewParcel::internet_id`].
    pub internet_id: InternetId,
    /// See [`NewParcel::written_at`].
    pub written_at: Timestamp,
    /// See [`NewParcel::offset_minutes`].
    pub offset_minutes: i32,
    /// See [`NewParcel::sender`].
    pub sender: EmailAddress,
    /// See [`NewParcel::recipients`].
    pub recipients: Vec<EmailAddress>,
    /// See [`NewParcel::bytes`].
    pub bytes: ParcelBytes,
    /// See [`NewParcel::is_8bit`].
    pub is_8bit: bool,
    /// See [`NewParcel::is_international`].
    pub is_international: bool,
    /// See [`NewParcel::for_sent`].
    pub for_sent: Option<ParcelBytes>,
    /// What became of it.
    pub state: ParcelState,
    /// When the end of it was about to leave. With it and [`ParcelState::Waiting`] an attempt was cut off.
    pub marked_at: Option<Timestamp>,
    /// Whether an earlier attempt was never settled.
    pub may_be_out: bool,
    /// Whom the server refused and in which words, as the core writes it. Never logged.
    pub refused: Option<String>,
    /// Where Sent ended before the attempt.
    pub sent_end: Option<SentEnd>,
    /// What was laid down at the provider for it, as the core writes it, or for what it was sealed as before: that is there still.
    pub remote: Option<String>,
    /// How often it was looked for.
    pub looks: u32,
    /// When that is done next, for the mail or for its copy.
    pub next_look_at: Option<Timestamp>,
    /// The copy in Sent.
    pub copy: SentCopy,
    /// Whether the user was told what they have to know of the copy.
    pub told: bool,
}

impl fmt::Debug for ParcelRow {
    /// Without who writes to whom, and without the names it is found by.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ParcelRow")
            .field("id", &self.id)
            .field("made_of", &self.made_of)
            .field("bytes", &self.bytes)
            .field("recipients", &self.recipients.len())
            .field("state", &self.state)
            .field("marked_at", &self.marked_at)
            .field("may_be_out", &self.may_be_out)
            .field("copy", &self.copy.state)
            .finish_non_exhaustive()
    }
}

impl ParcelRow {
    /// Whether it was not sent, for certain: no attempt of it came as far as the mark.
    #[must_use]
    pub const fn is_certainly_here(&self) -> bool {
        self.marked_at.is_none() && !self.may_be_out
    }
}

/// What lies at a provider for a mail that is not to go any more ([`Store::laid_behind`]).
#[derive(Clone, PartialEq, Eq)]
pub struct LaidBehind {
    /// The parcel's number.
    pub id: i64,
    /// The account at whose provider it lies.
    pub account: AccountId,
    /// See [`ParcelRow::remote`].
    pub remote: String,
}

impl fmt::Debug for LaidBehind {
    /// Without the note: it names the mail.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "LaidBehind({})", self.id)
    }
}

/// The copy in Sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentCopy {
    /// Where it is.
    pub state: CopyState,
    /// How often it was refused.
    pub tries: u32,
    /// Its message.
    pub id: Option<ServerId>,
    /// Whether we put it there: only such a one may ever be removed.
    pub is_ours: bool,
}

/// What became of a parcel after an attempt, or after somebody looked for it.
#[derive(Clone, PartialEq, Eq)]
pub enum ParcelEnd {
    /// The server has it. The copy is where this says.
    Sent(CopyState),
    /// Nobody gets it, for certain, and it goes again. `refused` is what the server said, when it did.
    NotSent {
        /// See [`ParcelRow::refused`].
        refused: Option<String>,
    },
    /// Nobody gets it, for certain, and it does not go again by itself.
    Refused {
        /// See [`ParcelRow::refused`].
        refused: Option<String>,
    },
    /// Nobody knows.
    Unknown,
}

impl fmt::Debug for ParcelEnd {
    /// Without what the server said: it names people.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Sent(_) => "Sent",
            Self::NotSent { .. } => "NotSent",
            Self::Refused { .. } => "Refused",
            Self::Unknown => "Unknown",
        })
    }
}

/// How the parcels of a mail are ended with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ending {
    /// It is a draft again. None may be out.
    Draft,
    /// It is done. None may be in doubt, nor a copy under way.
    Done,
    /// The user threw it away, knowing what may have become of it.
    Discarded,
}

const COLUMNS: &str = "id, version, account_id, files, protection, internet_id, written_at, utc_offset_minutes, sender, \
    recipients, file, size, sha256, is_8bit, is_international, copy_file, copy_size, copy_sha256, state, marked_at, \
    may_be_out, refused, sent_folder, sent_validity, sent_next, remote, looks, next_look_at, copy, copy_tries, copy_id, \
    copy_is_ours, told";

/// A row before its texts are read.
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
struct Raw {
    id: i64,
    version: i64,
    account: String,
    files: String,
    protection: String,
    internet_id: String,
    written_at: Timestamp,
    offset_minutes: i32,
    sender: String,
    recipients: String,
    bytes: ParcelBytes,
    is_8bit: bool,
    is_international: bool,
    for_sent: Option<ParcelBytes>,
    state: String,
    marked_at: Option<Timestamp>,
    may_be_out: bool,
    refused: Option<String>,
    sent_folder: Option<String>,
    sent_numbers: Option<(u32, u32)>,
    remote: Option<String>,
    looks: u32,
    next_look_at: Option<Timestamp>,
    copy: String,
    copy_tries: u32,
    copy_id: Option<String>,
    copy_is_ours: bool,
    told: bool,
}

fn whole(number: i64) -> u64 {
    u64::try_from(number).unwrap_or_default()
}

fn time(millis: Option<i64>) -> Option<Timestamp> {
    millis.map(Timestamp::from_unix_millis)
}

impl Raw {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        let bytes = |file: Option<String>, size: Option<i64>, sha256: Option<[u8; 32]>| {
            let (file, size) = file.zip(size.map(whole))?;
            Some(ParcelBytes {
                file,
                size,
                sha256: sha256?,
            })
        };
        let for_sent = bytes(row.get(15)?, row.get(16)?, row.get(17)?);
        let numbers: (Option<u32>, Option<u32>) = (row.get(23)?, row.get(24)?);
        Ok(Self {
            id: row.get(0)?,
            version: row.get(1)?,
            account: row.get(2)?,
            files: row.get(3)?,
            protection: row.get(4)?,
            internet_id: row.get(5)?,
            written_at: Timestamp::from_unix_millis(row.get(6)?),
            offset_minutes: row.get(7)?,
            sender: row.get(8)?,
            recipients: row.get(9)?,
            bytes: ParcelBytes {
                file: row.get(10)?,
                size: whole(row.get(11)?),
                sha256: row.get(12)?,
            },
            is_8bit: row.get(13)?,
            is_international: row.get(14)?,
            for_sent,
            state: row.get(18)?,
            marked_at: time(row.get(19)?),
            may_be_out: row.get(20)?,
            refused: row.get(21)?,
            sent_folder: row.get(22)?,
            sent_numbers: numbers.0.zip(numbers.1),
            remote: row.get(25)?,
            looks: row.get(26)?,
            next_look_at: time(row.get(27)?),
            copy: row.get(28)?,
            copy_tries: row.get(29)?,
            copy_id: row.get(30)?,
            copy_is_ours: row.get(31)?,
            told: row.get(32)?,
        })
    }

    fn checked(self, db: Db<'_>) -> Result<ParcelRow, StoreError> {
        let invalid = |column| db.invalid(PARCELS, column);
        let server_id = |text: Option<String>, column| {
            let id = text.map(|text| text.parse::<ServerId>()).transpose();
            id.map_err(|_| invalid(column))
        };
        let recipients: Vec<String> =
            serde_json::from_str(&self.recipients).map_err(|_| invalid("recipients"))?;
        let recipients: Result<Vec<EmailAddress>, _> =
            recipients.iter().map(|one| one.parse()).collect();
        let sent_folder = server_id(self.sent_folder, "sent_folder")?;
        Ok(ParcelRow {
            id: self.id,
            made_of: agreed_of(
                db,
                PARCELS,
                self.version,
                &self.account,
                &self.files,
                &self.protection,
            )?,
            internet_id: InternetId::new(&self.internet_id)
                .ok_or_else(|| invalid("internet_id"))?,
            written_at: self.written_at,
            offset_minutes: self.offset_minutes,
            sender: self.sender.parse().map_err(|_| invalid("sender"))?,
            recipients: recipients.map_err(|_| invalid("recipients"))?,
            bytes: self.bytes,
            is_8bit: self.is_8bit,
            is_international: self.is_international,
            for_sent: self.for_sent,
            state: ParcelState::of(&self.state).ok_or_else(|| invalid("state"))?,
            marked_at: self.marked_at,
            may_be_out: self.may_be_out,
            refused: self.refused,
            sent_end: sent_folder.map(|folder| SentEnd {
                folder,
                numbers: self.sent_numbers,
            }),
            remote: self.remote,
            looks: self.looks,
            next_look_at: self.next_look_at,
            copy: SentCopy {
                state: CopyState::of(&self.copy).ok_or_else(|| invalid("copy"))?,
                tries: self.copy_tries,
                id: server_id(self.copy_id, "copy_id")?,
                is_ours: self.copy_is_ours,
            },
            told: self.told,
        })
    }
}

/// The parcels of a mail in the outbox, in the order they go.
pub(crate) fn of_draft(db: Db<'_>, draft: i64) -> Result<Vec<ParcelRow>, StoreError> {
    let sql = format!("SELECT {COLUMNS} FROM parcels WHERE draft_id = ?1 ORDER BY position");
    let rows = db.all(&sql, [draft], Raw::read)?;
    rows.into_iter().map(|raw| raw.checked(db)).collect()
}

/// The parcels that may be out: those with a mark, and those an attempt of which was never settled.
const IN_DOUBT: &str = "(marked_at IS NOT NULL OR may_be_out = 1)";

/// Ends the parcels of the mail `draft`, whose row in the outbox goes next, in the same transaction. The files nobody needs any more.
/// The names of those that never left are nobody's, and go with them.
pub(crate) fn end(db: Db<'_>, draft: DraftId, ending: Ending) -> Result<Vec<String>, StoreError> {
    let in_the_way = match ending {
        Ending::Draft => IN_DOUBT,
        Ending::Done => {
            "(marked_at IS NOT NULL OR may_be_out = 1) \
             AND (state <> 'sent' OR copy IN ('looking', 'putting'))"
        }
        Ending::Discarded => "0",
    };
    let refused = format!("SELECT 1 FROM parcels WHERE draft_id = ?1 AND {in_the_way}");
    if db.exists(&refused, [draft.raw()])? {
        return Err(StoreError::MayBeOut { draft });
    }
    let gone = files_of(db, draft)?;
    set_aside(db, draft, 0, "")?;
    take_away(db, draft)?;
    db.run(
        "UPDATE parcels SET done_at = ?2, next_look_at = NULL WHERE draft_id = ?1",
        params![draft.raw(), Timestamp::now().unix_millis()],
    )?;
    Ok(gone)
}

/// Deletes the parcels of `draft` that did not leave, with their names.
fn take_away(db: Db<'_>, draft: DraftId) -> Result<(), StoreError> {
    db.run(
        &format!(
            "DELETE FROM parcel_ids WHERE internet_id IN \
             (SELECT internet_id FROM parcels WHERE draft_id = ?1 AND NOT {IN_DOUBT})"
        ),
        [draft.raw()],
    )?;
    db.run(
        &format!("DELETE FROM parcels WHERE draft_id = ?1 AND NOT {IN_DOUBT}"),
        [draft.raw()],
    )?;
    Ok(())
}

/// What was laid down at a provider for parcels of `draft` that are given up, those from the place `from` on or of another account than
/// `account`, is still there: they stay without the mail, only for that ([`Store::laid_behind`]).
fn set_aside(db: Db<'_>, draft: DraftId, from: i64, account: &str) -> Result<(), StoreError> {
    let which = "draft_id = ?1 AND remote IS NOT NULL AND state <> 'sent' AND (position >= ?2 OR account_id <> ?3)";
    db.run(
        &format!(
            "DELETE FROM parcel_ids WHERE internet_id IN \
             (SELECT internet_id FROM parcels WHERE {which} AND NOT {IN_DOUBT})"
        ),
        params![draft.raw(), from, account],
    )?;
    db.run(
        &format!(
            "UPDATE parcels SET draft_id = NULL, done_at = ?4, next_look_at = NULL WHERE {which}"
        ),
        params![draft.raw(), from, account, Timestamp::now().unix_millis()],
    )?;
    Ok(())
}

/// What the parcels of a mail have at their provider: their place, the account and the note.
fn laid_down(db: Db<'_>, draft: DraftId) -> Result<Vec<(i64, String, String)>, StoreError> {
    db.all(
        "SELECT position, account_id, remote FROM parcels WHERE draft_id = ?1 AND remote IS NOT NULL",
        [draft.raw()],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )
}

fn files_of(db: Db<'_>, draft: DraftId) -> Result<Vec<String>, StoreError> {
    db.all(
        "SELECT file FROM parcels WHERE draft_id = ?1 UNION ALL \
         SELECT copy_file FROM parcels WHERE draft_id = ?1 AND copy_file IS NOT NULL",
        [draft.raw()],
        |row| row.get(0),
    )
}

/// The files that are still needed, at the start; and what is done with since a day goes.
pub(crate) fn tidy(db: Db<'_>) -> Result<Vec<String>, StoreError> {
    db.run(
        "DELETE FROM parcels WHERE done_at < ?1 AND (remote IS NULL OR state = 'sent')",
        [Timestamp::now().unix_millis() - KEPT_MILLIS],
    )?;
    db.all(
        "SELECT file FROM parcels WHERE done_at IS NULL UNION ALL \
         SELECT copy_file FROM parcels WHERE done_at IS NULL AND copy_file IS NOT NULL",
        [],
        |row| row.get(0),
    )
}

/// The parcels of the account keyed `account` go before the account does, so that its drafts can.
pub(crate) fn remove_all(db: Db<'_>, account: &str) -> Result<(), StoreError> {
    db.run(
        "DELETE FROM parcels WHERE account_id = ?1 OR draft_id IN (SELECT id FROM drafts WHERE account_id = ?1)",
        [account],
    )?;
    Ok(())
}

/// The message `old` of the account keyed `account` is called `new` from now on.
pub(crate) fn renamed(db: Db<'_>, account: &str, old: &str, new: &str) -> Result<(), StoreError> {
    db.run(
        "UPDATE parcels SET copy_id = ?3 WHERE account_id = ?1 AND copy_id = ?2",
        [account, old, new],
    )?;
    db.run(
        "UPDATE draft_copies SET server_id = ?3 WHERE account_id = ?1 AND server_id = ?2",
        [account, old, new],
    )?;
    Ok(())
}

/// The account keyed `account` is another mailbox now. Its sealed mails and their marks stay, and so do the names of those that were
/// sent, as answers still come; where Sent ended, what was laid down and which copy was found was all said of the old one.
pub(crate) fn of_another_mailbox(db: Db<'_>, account: &str) -> Result<(), StoreError> {
    db.run(
        "UPDATE parcels SET sent_folder = NULL, sent_validity = NULL, sent_next = NULL, remote = NULL, copy_id = NULL, \
         copy_is_ours = 0 WHERE account_id = ?1",
        [account],
    )?;
    Ok(())
}

/// Whether the outbox and the draft both still say `agreed`.
fn is_agreed(db: Db<'_>, draft: DraftId, agreed: &Agreed) -> Result<bool, StoreError> {
    let row = db.first(
        "SELECT agreed_version, agreed_account, agreed_files, agreed_protection FROM outbox AS o \
         JOIN drafts AS d ON d.id = o.draft_id WHERE o.draft_id = ?1 AND d.dropped = 0",
        [draft.raw()],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )?;
    let Some((version, account, files, protection)) = row else {
        return Ok(false);
    };
    let (account, files, protection): (String, String, String) = (account, files, protection);
    let said = agreed_of(db, "outbox", version, &account, &files, &protection)?;
    // How it is to be protected only the agreement says.
    let there = as_it_is(db, draft)?.map(|there| Agreed {
        protection: said.protection,
        ..there
    });
    Ok(said == *agreed && there.as_ref() == Some(agreed))
}

impl Store {
    /// Keeps the parcels a mail was sealed as, in the order they go, in the place of any it had. `false`, and nothing is kept, when it is
    /// not what was agreed to any more: `agreed` is what they were made of. The same when one it had may be out, and when there are none.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn seal(
        &self,
        draft: DraftId,
        agreed: Agreed,
        mut parcels: Vec<NewParcel>,
    ) -> Result<bool, StoreError> {
        let files = self.draft_files();
        self.call(move |connection, path| {
            let sealed = lasting(connection, path, |db| {
                let is_as_agreed = parcels.iter().all(|one| one.protection == agreed.protection);
                let is_in_doubt = db.exists(
                    &format!("SELECT 1 FROM parcels WHERE draft_id = ?1 AND {IN_DOUBT}"),
                    [draft.raw()],
                )?;
                if parcels.is_empty()
                    || !is_as_agreed
                    || is_in_doubt
                    || !is_agreed(db, draft, &agreed)?
                {
                    return Ok(None);
                }
                let gone = files_of(db, draft)?;
                let new = i64::try_from(parcels.len()).unwrap_or(i64::MAX);
                set_aside(db, draft, new, &agreed.account.to_string())?;
                let laid_down = laid_down(db, draft)?;
                take_away(db, draft)?;
                let first = parcels.first().map(|one| one.internet_id.clone());
                for (position, parcel) in (0_i64..).zip(&mut parcels) {
                    insert(db, draft, &agreed, position, parcel)?;
                    if let Some(first) = first.as_ref().filter(|_| position > 0) {
                        db.run(
                            "INSERT INTO parcel_ids (internet_id, account_id, first_id, written_at) \
                             VALUES (?1, ?2, ?3, ?4)",
                            params![
                                parcel.internet_id.as_str(),
                                agreed.account.to_string(),
                                first.as_str(),
                                parcel.written_at.unix_millis()
                            ],
                        )?;
                    }
                }
                for (position, account, remote) in laid_down {
                    db.run(
                        "UPDATE parcels SET remote = ?4 WHERE draft_id = ?1 AND position = ?2 AND account_id = ?3",
                        params![draft.raw(), position, account, remote],
                    )?;
                }
                Ok(Some(gone))
            });
            if !matches!(sealed, Ok(Some(_))) {
                for one in &mut parcels {
                    one.bytes.file.release();
                    if let Some(copy) = &mut one.for_sent {
                        copy.file.release();
                    }
                }
            }
            let sealed = sealed?;
            if let Some(gone) = &sealed {
                files.remove(gone);
            }
            Ok(sealed.is_some())
        })
        .await
    }

    /// Notes that nobody can know from now on whether the parcel `id` is out: the end of it leaves next, and only when this said `true`.
    /// `false`: this is not the attempt under way any more (`order` is how the outbox was written for it), or not what was agreed to.
    /// `sent_end` is where Sent ends now, `remote` what was laid down at the provider; without it what is noted stays.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`]. The end does not leave then, either.
    pub async fn mark_parcel(
        &self,
        id: i64,
        order: OutboxRow,
        sent_end: Option<SentEnd>,
        remote: Option<String>,
    ) -> Result<bool, StoreError> {
        self.call(move |connection, path| {
            lasting(connection, path, |db| {
                let draft: Option<i64> = db.first(
                    "SELECT draft_id FROM parcels AS p JOIN outbox AS o USING (draft_id) \
                     WHERE p.id = ?1 AND p.state = 'waiting' AND p.marked_at IS NULL \
                     AND o.state = ?2 AND o.attempts = ?3",
                    params![id, order.state, order.attempts],
                    |row| row.get(0),
                )?;
                let Some(draft) = draft.and_then(DraftId::from_raw) else {
                    return Ok(false);
                };
                let parcels = of_draft(db, draft.raw())?;
                let made_of = parcels.into_iter().find(|one| one.id == id).map(|one| one.made_of);
                if made_of.as_ref() != Some(&order.agreed) || !is_agreed(db, draft, &order.agreed)? {
                    return Ok(false);
                }
                let numbers = sent_end.as_ref().and_then(|end| end.numbers);
                db.run(
                    "UPDATE parcels SET marked_at = ?2, sent_folder = ?3, sent_validity = ?4, sent_next = ?5, \
                     remote = coalesce(?6, remote), \
                     refused = NULL, looks = 0, next_look_at = NULL WHERE id = ?1",
                    params![
                        id,
                        Timestamp::now().unix_millis(),
                        sent_end.as_ref().map(|end| end.folder.as_str()),
                        numbers.map(|(validity, _)| validity),
                        numbers.map(|(_, next)| next),
                        remote
                    ],
                )?;
                Ok(true)
            })
        })
        .await
    }

    /// Writes down what is laid down at the provider for the parcel `id`, before it is and after. `false`, and nothing is to be asked for
    /// there, when this is not a parcel that can go: its mail left the outbox, or its end was marked.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn set_parcel_remote(&self, id: i64, remote: String) -> Result<bool, StoreError> {
        self.write(move |db| {
            db.run(
                "UPDATE parcels SET remote = ?2 \
                 WHERE id = ?1 AND draft_id IS NOT NULL AND state = 'waiting' AND marked_at IS NULL",
                params![id, remote],
            )
        })
        .await
        .map(|changed| changed > 0)
    }

    /// What lies at a provider for mails that did not go and are not to go any more: they were taken back, thrown away or sealed as
    /// fewer. The oldest first.
    ///
    /// # Errors
    ///
    /// The errors of [`Store::accounts`].
    pub async fn laid_behind(&self) -> Result<Vec<LaidBehind>, StoreError> {
        self.call(|connection, path| {
            let db = Db::new(connection, path);
            let rows: Vec<(i64, String, String)> = db.all(
                "SELECT id, account_id, remote FROM parcels \
                 WHERE done_at IS NOT NULL AND remote IS NOT NULL AND state <> 'sent' ORDER BY id",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?;
            rows.into_iter()
                .map(|(id, account, remote)| {
                    let account = account.parse();
                    Ok(LaidBehind {
                        id,
                        account: account.map_err(|_| db.invalid(PARCELS, "account_id"))?,
                        remote,
                    })
                })
                .collect()
        })
        .await
    }

    /// Nothing lies at the provider any more for the parcel `id`, or nothing of ours.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn forget_laid(&self, id: i64) -> Result<(), StoreError> {
        self.write(move |db| {
            db.run(
                "UPDATE parcels SET remote = NULL WHERE id = ?1 AND done_at IS NOT NULL",
                [id],
            )
        })
        .await
        .map(|_| ())
    }

    /// Writes down what became of parcels of a mail, together with where the mail is in the outbox now. "Not sent" takes the mark away,
    /// also one that was written behind it. `false` when the mail is not in the outbox any more.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn settle_parcels(
        &self,
        draft: DraftId,
        order: OutboxRow,
        ends: Vec<(i64, ParcelEnd)>,
    ) -> Result<bool, StoreError> {
        self.with_order(draft, order, move |db| {
            for (id, end) in &ends {
                settle(db, draft, *id, end)?;
            }
            Ok(())
        })
        .await
    }

    /// The user wants a mail to go again although it may be out: those of its parcels that were not sent go as they are, and it stays
    /// noted that an earlier attempt was never settled. `false` when the mail is not in the outbox any more.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn send_parcels_again(
        &self,
        draft: DraftId,
        order: OutboxRow,
    ) -> Result<bool, StoreError> {
        self.with_order(draft, order, move |db| {
            db.run(
                "UPDATE parcels SET may_be_out = (may_be_out = 1 OR marked_at IS NOT NULL), marked_at = NULL, \
                 state = 'waiting', refused = NULL, looks = 0, next_look_at = NULL \
                 WHERE draft_id = ?1 AND state <> 'sent'",
                [draft.raw()],
            )?;
            Ok(())
        })
        .await
    }

    async fn with_order(
        &self,
        draft: DraftId,
        order: OutboxRow,
        write: impl FnOnce(Db<'_>) -> Result<(), StoreError> + Send + 'static,
    ) -> Result<bool, StoreError> {
        self.call(move |connection, path| {
            lasting(connection, path, |db| {
                // One that was taken out meanwhile is not put in again.
                if !db.exists("SELECT 1 FROM outbox WHERE draft_id = ?1", [draft.raw()])? {
                    return Ok(false);
                }
                write(db)?;
                write_outbox(db, draft, &order)?;
                Ok(true)
            })
        })
        .await
    }

    /// Notes when the parcel `id`, or its copy, is looked for next; `None`: by nobody any more. It counts as one look.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn parcel_looked_for(
        &self,
        id: i64,
        next: Option<Timestamp>,
    ) -> Result<(), StoreError> {
        self.write(move |db| {
            db.run(
                "UPDATE parcels SET looks = looks + 1, next_look_at = ?2 WHERE id = ?1",
                params![id, next.map(Timestamp::unix_millis)],
            )
        })
        .await
        .map(|_| ())
    }

    /// Writes down where the copy in Sent of the parcel `id` is, before it is put there and after. `false` when the parcel was not sent:
    /// then it has none.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn set_parcel_copy(
        &self,
        id: i64,
        copy: SentCopy,
        next: Option<Timestamp>,
    ) -> Result<bool, StoreError> {
        self.write(move |db| {
            db.run(
                "UPDATE parcels SET copy = ?2, copy_tries = ?3, copy_id = ?4, copy_is_ours = ?5, next_look_at = ?6 \
                 WHERE id = ?1 AND state = 'sent'",
                params![
                    id,
                    copy.state.word(),
                    copy.tries,
                    copy.id.as_ref().map(ServerId::as_str),
                    copy.is_ours,
                    next.map(Timestamp::unix_millis)
                ],
            )
        })
        .await
        .map(|changed| changed > 0)
    }

    /// The user was told what they have to know of the copy of the parcel `id`.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn parcel_told(&self, id: i64) -> Result<(), StoreError> {
        self.write(move |db| db.run("UPDATE parcels SET told = 1 WHERE id = ?1", [id]))
            .await
            .map(|_| ())
    }

    async fn write(
        &self,
        write: impl FnOnce(Db<'_>) -> Result<usize, StoreError> + Send + 'static,
    ) -> Result<usize, StoreError> {
        self.call(move |connection, path| lasting(connection, path, write))
            .await
    }

    /// The parcel of `account` with this `Message-ID`, also one that is done with since less than a day, and its draft while there is one.
    ///
    /// # Errors
    ///
    /// As [`Store::draft`].
    pub async fn parcel_by_internet_id(
        &self,
        account: AccountId,
        id: InternetId,
    ) -> Result<Option<(Option<DraftId>, ParcelRow)>, StoreError> {
        self.call(move |connection, path| {
            let db = Db::new(connection, path);
            let sql = format!(
                "SELECT {COLUMNS}, draft_id FROM parcels WHERE internet_id = ?1 AND account_id = ?2"
            );
            let row = db.first(&sql, [id.as_str(), &account.to_string()], |row| {
                Ok((Raw::read(row)?, row.get::<_, Option<i64>>(33)?))
            })?;
            row.map(|(raw, draft)| Ok((draft.and_then(DraftId::from_raw), raw.checked(db)?)))
                .transpose()
        })
        .await
    }

    /// The `Message-ID` that the copy in Sent has of the mail `account` sent somebody in Bcc under `id`; `None` when it is no such one.
    ///
    /// # Errors
    ///
    /// As [`Store::draft`].
    pub async fn first_id_of(
        &self,
        account: AccountId,
        id: InternetId,
    ) -> Result<Option<InternetId>, StoreError> {
        self.call(move |connection, path| {
            let db = Db::new(connection, path);
            let first: Option<String> = db.first(
                "SELECT first_id FROM parcel_ids WHERE internet_id = ?1 AND account_id = ?2",
                [id.as_str(), &account.to_string()],
                |row| row.get(0),
            )?;
            first
                .map(|first| {
                    InternetId::new(&first).ok_or_else(|| db.invalid("parcel_ids", "first_id"))
                })
                .transpose()
        })
        .await
    }
}

fn insert(
    db: Db<'_>,
    draft: DraftId,
    agreed: &Agreed,
    position: i64,
    parcel: &mut NewParcel,
) -> Result<(), StoreError> {
    let recipients: Vec<_> = parcel.recipients.iter().map(EmailAddress::as_str).collect();
    let size = |copy: &Copied| i64::try_from(copy.size()).unwrap_or(i64::MAX);
    let (bytes, for_sent) = (&mut parcel.bytes, parcel.for_sent.as_mut());
    let bytes = (
        size(&bytes.file),
        bytes.sha256,
        bytes.file.keep().to_owned(),
    );
    let copy = for_sent.map(|copy| (size(&copy.file), copy.sha256, copy.file.keep().to_owned()));
    db.run(
        "INSERT INTO parcels (draft_id, position, version, account_id, files, protection, internet_id, written_at, \
         utc_offset_minutes, sender, recipients, file, size, sha256, is_8bit, is_international, copy_file, copy_size, \
         copy_sha256) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
        params![
            draft.raw(),
            position,
            agreed.version,
            agreed.account.to_string(),
            listed(&agreed.files),
            agreed.protection.word(),
            parcel.internet_id.as_str(),
            parcel.written_at.unix_millis(),
            parcel.offset_minutes,
            parcel.sender.as_str(),
            serde_json::Value::from(recipients).to_string(),
            bytes.2,
            bytes.0,
            bytes.1,
            parcel.is_8bit,
            parcel.is_international,
            copy.as_ref().map(|copy| &copy.2),
            copy.as_ref().map(|copy| copy.0),
            copy.as_ref().map(|copy| copy.1),
        ],
    )?;
    Ok(())
}

fn settle(db: Db<'_>, draft: DraftId, id: i64, end: &ParcelEnd) -> Result<(), StoreError> {
    let now = Timestamp::now().unix_millis();
    match end {
        // One that was found had its mark taken away when it was sent again.
        ParcelEnd::Sent(copy) => db.run(
            "UPDATE parcels SET state = 'sent', marked_at = coalesce(marked_at, ?3), may_be_out = 0, copy = ?4, looks = 0, \
             next_look_at = NULL WHERE id = ?1 AND draft_id = ?2",
            params![id, draft.raw(), now, copy.word()],
        ),
        ParcelEnd::Unknown => db.run(
            "UPDATE parcels SET state = 'unknown', marked_at = coalesce(marked_at, ?3) WHERE id = ?1 AND draft_id = ?2",
            params![id, draft.raw(), now],
        ),
        ParcelEnd::NotSent { refused } | ParcelEnd::Refused { refused } => {
            let state = if matches!(end, ParcelEnd::Refused { .. }) {
                ParcelState::Refused
            } else {
                ParcelState::Waiting
            };
            db.run(
                "UPDATE parcels SET state = ?3, refused = ?4, marked_at = NULL, next_look_at = NULL \
                 WHERE id = ?1 AND draft_id = ?2",
                params![id, draft.raw(), state.word(), refused],
            )
        }
    }
    .map(|_| ())
}

#[cfg(test)]
mod tests;
