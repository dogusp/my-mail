//! Mail being written: drafts with their files, the outbox, and the user's signatures.
//!
//! A draft here is the **first copy** of what the user wrote; the server's comes after it
//! (ARCHITECTURE §5 "Writing and sending"). So whatever is told as written is on the disk: every
//! write that holds the user's text, or on which it depends that nothing is sent twice, syncs the
//! log ([`durably`]), and a file is flushed before the row that names it.
//!
//! What `fields`, `body` and the outbox's `state` say is the core's business; it is handed back as
//! it was given. The rows are numbered by revision: [`Store::write_draft`] makes a new one, and
//! [`Store::draft_saved`] says which one the server has, so a change made while an older one was on its
//! way is never taken for saved.

use std::collections::HashSet;
use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use my_mail_model::{
    AccountId, ClaimedAddress, DisplayName, DraftId, InternetId, MessageId, SafeFileName, ServerId,
    Timestamp,
};
use rusqlite::{Connection, Row, TransactionBehavior, params};

use crate::accounts::durably;
use crate::db::Db;
use crate::draft_copies::{self, DraftCopy, HAS_ALL, NewDraftCopy};
use crate::draft_files::{Copied, CopyError, DraftFiles};
use crate::keys::OwnKeyId;
use crate::parcels::{self, Ending, ParcelRow, Protection};
use crate::sealed_drafts::{leave_behind, not_held_back, suits, write_over, writes_over};
use crate::{Store, StoreError, Touched, draft_rows, meeting_orders, messages};

/// A draft to be kept.
#[derive(Clone, PartialEq, Eq)]
pub struct NewDraft {
    /// The account it is written in.
    pub account: AccountId,
    /// What finds it on the server when its creation gets no answer; no other draft has it.
    pub key: String,
    /// Everything but the text, as the core writes it.
    pub fields: String,
    /// The text, as HTML.
    pub body: String,
    /// The server's copy, when it was opened from there: then it is saved already.
    pub server: Option<ServerCopy>,
}

impl fmt::Debug for NewDraft {
    /// Without what the user wrote.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewDraft")
            .field("account", &self.account)
            .field("body_bytes", &self.body.len())
            .field("server", &self.server)
            .finish_non_exhaustive()
    }
}

/// The server's copy of a draft, and how it was when it was last read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerCopy {
    /// Its id.
    pub id: ServerId,
    /// When the server says it was last changed.
    pub seen_at: Option<Timestamp>,
    /// The hash of what it said, to tell a change from a new date.
    pub seen: Option<[u8; 32]>,
}

/// A draft without its text.
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
#[derive(Clone, PartialEq, Eq)]
pub struct DraftRow {
    /// Its id.
    pub id: DraftId,
    /// The account it is written in.
    pub account: AccountId,
    /// See [`NewDraft::key`].
    pub key: String,
    /// See [`NewDraft::fields`].
    pub fields: String,
    /// The number of its last change here, from 1.
    pub revision: i64,
    /// The number of its text and fields, from 1: unlike `revision` it stays when the same is to be saved again.
    pub version: i64,
    /// The change the server has; 0 for none.
    pub saved_revision: i64,
    /// The server's copy.
    pub server: Option<ServerCopy>,
    /// Whether the server was asked to create it: when there is no copy, there may be one all the
    /// same.
    pub asked: bool,
    /// The hashes of the words the server was asked to write and did not confirm: when its copy has them, it
    /// is ours. The oldest first.
    pub written: Vec<[u8; 32]>,
    /// When it was last changed here.
    pub changed_at: Timestamp,
    /// When it was last saved on the server.
    pub saved_at: Option<Timestamp>,
    /// Whether the user threw it away. It is hidden, and goes for good later.
    pub dropped: bool,
    /// The draft that took its place, when this is only what stayed behind on the server
    /// ([`Store::move_draft`]).
    pub left_for: Option<DraftId>,
    /// A version of it at a server was gone, and not through us: another device sent it, changed it or deleted it, and nobody can say which.
    /// The user has not heard of that yet ([`Store::draft_copies_gone`], [`Store::draft_gone_was_told`]).
    pub was_gone: bool,
    /// Its files, in the order they were added, those that were taken out and may still be on the
    /// server included.
    pub files: Vec<DraftFile>,
    /// Where it is on its way out, when it is to be sent.
    pub outbox: Option<OutboxRow>,
    /// What it was sealed as, in the order they go. Read together with `outbox`.
    pub parcels: Vec<ParcelRow>,
    /// Its versions at a server where each is a message of its own, the oldest first.
    pub copies: Vec<DraftCopy>,
    /// How it is to go out. The text of an encrypted one is encrypted here, too (`sealed_drafts.rs`).
    pub protection: Protection,
    /// Which of our keys opens its text, when that is encrypted. `None` as well for one that was sealed before that was noted.
    pub sealed_for: Option<OwnKeyId>,
    /// Whether it has an encrypted text. Until one was written down it has none ([`crate::DraftText::NotYet`]).
    pub has_sealed_text: bool,
    /// What the server has of it is deleted for good and not put into Deleted Items: all of it is in the draft that took its place, which may
    /// be encrypted now or later.
    pub erase: bool,
    /// The mail about a meeting this is, in the core's words ([`Store::queue_meeting`]); `None` for one that somebody writes.
    pub meeting: Option<String>,
    /// It was to be sent, and my-mail ended before it was known whether it goes encrypted. The user has not heard of that yet
    /// ([`Store::draft_was_held_back`], [`Store::draft_held_back_was_told`]).
    pub held_back: bool,
}

impl fmt::Debug for DraftRow {
    /// Without what the user wrote.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DraftRow")
            .field("id", &self.id)
            .field("account", &self.account)
            .field("revision", &self.revision)
            .field("saved_revision", &self.saved_revision)
            .field("files", &self.files)
            .field("outbox", &self.outbox)
            .field("parcels", &self.parcels)
            .field("copies", &self.copies)
            .field("was_gone", &self.was_gone)
            .field("dropped", &self.dropped)
            .field("held_back", &self.held_back)
            .field("protection", &self.protection)
            .finish_non_exhaustive()
    }
}

/// An attachment of another message, which a draft's file is a copy of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    /// The account whose message it is: the draft may be another's by now.
    pub account: AccountId,
    /// The message.
    pub message: ServerId,
    /// Its attachment.
    pub attachment: ServerId,
}

/// A file or picture of a draft.
#[derive(Clone, PartialEq, Eq)]
pub struct DraftFile {
    /// Its number, never given twice.
    pub id: i64,
    /// Its name.
    pub name: SafeFileName,
    /// Its media type; empty when it is not known.
    pub media_type: String,
    /// Its size in bytes.
    pub size: u64,
    /// The Content-ID of a picture in the text.
    pub content_id: Option<String>,
    /// The copy on this computer ([`Store::open_draft_file`]).
    pub stored: Option<String>,
    /// The sum of the copy's bytes when it was made ([`Copied::sha256`]); `None` for one that is older than these sums.
    pub sha256: Option<[u8; 32]>,
    /// The attachment on the server.
    pub server_id: Option<ServerId>,
    /// Whether the server was sent it: without an id it may be there all the same.
    pub asked: bool,
    /// Where it can be fetched from when it is not on this computer.
    pub origin: Option<Origin>,
    /// Whether the user took it out; it stays until the server has none.
    pub dropped: bool,
    /// The size of the copy when it is encrypted for the writer of the draft (`sealed_drafts.rs`); `None` for one that is the file.
    pub sealed_size: Option<u64>,
    /// Which of our keys opens that copy. `None` as well for one that was sealed before that was noted.
    pub sealed_for: Option<OwnKeyId>,
    /// Whom it names in Bcc, when it is a message that did.
    pub hidden: Option<HiddenPeople>,
}

/// An attached message names people in Bcc, whom nobody it goes to is to know of. Who they are isn't noted: they stand in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HiddenPeople {
    /// How many.
    pub count: u32,
    /// What becomes of them.
    pub fate: HiddenFate,
}

/// What the user said of people in the Bcc of an attached message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HiddenFate {
    /// Nothing yet: the mail doesn't go before that.
    Asks,
    /// The same, and the message is signed: they aren't taken out of it.
    AsksSigned,
    /// They stay in.
    LeftIn,
    /// They are not in the copy any more.
    TakenOut,
}

impl HiddenFate {
    const fn word(self) -> &'static str {
        match self {
            Self::Asks => "asks",
            Self::AsksSigned => "asks_signed",
            Self::LeftIn => "left_in",
            Self::TakenOut => "taken_out",
        }
    }

    fn of_word(word: &str) -> Option<Self> {
        [Self::Asks, Self::AsksSigned, Self::LeftIn, Self::TakenOut]
            .into_iter()
            .find(|fate| fate.word() == word)
    }

    /// Whether the user has yet to say something.
    #[must_use]
    pub const fn is_open(self) -> bool {
        matches!(self, Self::Asks | Self::AsksSigned)
    }
}

impl DraftFile {
    /// Whether it names people in Bcc and the user has yet to say what becomes of them. Until then no server has it, and neither has it the
    /// question: that is here alone.
    #[must_use]
    pub fn asks(&self) -> bool {
        !self.dropped && self.hidden.is_some_and(|hidden| hidden.fate.is_open())
    }
}

impl fmt::Debug for DraftFile {
    /// Without its name.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DraftFile")
            .field("id", &self.id)
            .field("size", &self.size)
            .field("is_stored", &self.stored.is_some())
            .field("server_id", &self.server_id)
            .field("dropped", &self.dropped)
            .finish_non_exhaustive()
    }
}

/// A file to be added to a draft.
#[derive(Debug)]
pub struct NewDraftFile {
    /// Its name.
    pub name: SafeFileName,
    /// Its media type, when it is known.
    pub media_type: String,
    /// Its size in bytes.
    pub size: u64,
    /// The Content-ID of a picture in the text.
    pub content_id: Option<String>,
    /// The copy on this computer.
    pub copy: Option<Copied>,
    /// When that copy is encrypted, as the draft is (`sealed_drafts.rs`): which of our keys opens it.
    pub sealed_for: Option<OwnKeyId>,
    /// The attachment on the server, when it is there already.
    pub server_id: Option<ServerId>,
    /// Where it can be fetched from.
    pub origin: Option<Origin>,
    /// Whom it names in Bcc, when it is a message that does.
    pub hidden: Option<HiddenPeople>,
}

/// A message on its way out, as the core writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxRow {
    /// Where it is.
    pub state: String,
    /// How many attempts were begun.
    pub attempts: u32,
    /// How many of them count towards the limit.
    pub counted: u32,
    /// Whether one of them ended without an answer, so that it may have been sent.
    pub unanswered: bool,
    /// Whether files are still being uploaded.
    pub uploads_pending: bool,
    /// When the user pressed Send.
    pub queued_at: Timestamp,
    /// What the user agreed to last.
    pub agreed: Agreed,
}

/// What the user agreed to send. Nothing else goes: it is written with the state of the message, in one step,
/// and compared with what is stored right before the sending.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agreed {
    /// [`DraftRow::version`].
    pub version: i64,
    /// The account it goes from.
    pub account: AccountId,
    /// The numbers of the files that go along ([`DraftFile::id`]), in their order.
    pub files: Vec<i64>,
    /// How it is protected on its way.
    pub protection: Protection,
}

impl DraftRow {
    /// What is agreed to when this is sent as it is.
    #[must_use]
    pub fn as_it_is(&self) -> Agreed {
        let files = self.files.iter().filter(|file| !file.dropped);
        Agreed {
            version: self.version,
            account: self.account,
            files: files.map(|file| file.id).collect(),
            protection: self.protection,
        }
    }
}

/// One of the user's signatures.
#[derive(Clone, PartialEq, Eq)]
pub struct Signature {
    /// Its number.
    pub id: i64,
    /// Its name.
    pub name: String,
    /// What it says, as HTML.
    pub html: String,
    /// Its place in the list.
    pub position: i64,
}

impl fmt::Debug for Signature {
    /// Without what it says.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Signature")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// The signatures an account starts a mail with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignatureChoice {
    /// The account.
    pub account: AccountId,
    /// For new mail.
    pub for_new: Option<i64>,
    /// For replies and forwards.
    pub for_answers: Option<i64>,
}

/// Somebody the user knows from their mail.
#[derive(Clone, PartialEq, Eq)]
pub struct KnownPerson {
    /// The name in the newest message that has one.
    pub name: DisplayName,
    /// The address.
    pub address: ClaimedAddress,
    /// How many messages went to them.
    pub written: u32,
    /// How many came from them.
    pub received: u32,
    /// When the last one of either was.
    pub last: Timestamp,
}

impl fmt::Debug for KnownPerson {
    /// Without who it is.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KnownPerson")
            .field("written", &self.written)
            .field("received", &self.received)
            .finish_non_exhaustive()
    }
}

pub(crate) const DRAFTS: &str = "drafts";
const FILES: &str = "draft_files";

/// The most unconfirmed writes that are remembered of a draft.
const MAX_WRITTEN: usize = 8;

/// The message of a draft that is listed in Drafts, with its account: the one with the id `known`, or else
/// the one the draft was last saved as, or the row it has while only this computer has it.
fn in_drafts(
    db: Db<'_>,
    id: DraftId,
    known: Option<&ServerId>,
) -> Result<Option<(String, i64)>, StoreError> {
    db.first(
        "SELECT m.account_id, m.id FROM drafts AS d \
         JOIN messages AS m ON m.account_id = d.account_id \
           AND m.server_id = coalesce(?2, d.server_id, 'my-mail:draft:' || d.id) \
         JOIN folders AS f ON f.id = m.folder_id AND f.role = 'drafts' WHERE d.id = ?1",
        params![id.raw(), known.map(ServerId::as_str)],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
}

/// Runs `write` in a transaction that is on the disk when it returns.
pub(crate) fn lasting<T>(
    connection: &mut Connection,
    path: &Path,
    write: impl FnOnce(Db<'_>) -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    let failed = |error| StoreError::from_sqlite(path, error);
    // A mail that is written can be encrypted at any time, and then none of its earlier versions is to be found here.
    let is_over = writes_over(connection).map_err(failed)?;
    if !is_over {
        write_over(connection, true).map_err(failed)?;
    }
    let written = durably(connection, path, |connection| {
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(failed)?;
        let written = write(Db::new(&transaction, path))?;
        transaction.commit().map_err(failed)?;
        Ok(written)
    });
    if !is_over {
        // Should this fail, more is written over than has to be.
        let _ = write_over(connection, false);
    }
    written
}

fn number(value: i64) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// A `drafts` row before its values are checked.
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
struct RawDraft {
    id: i64,
    account: String,
    key: String,
    fields: String,
    revision: i64,
    saved_revision: i64,
    server_id: Option<String>,
    asked: bool,
    seen_at: Option<i64>,
    seen: Option<Vec<u8>>,
    changed_at: i64,
    saved_at: Option<i64>,
    dropped: bool,
    written: Vec<u8>,
    left_for: Option<i64>,
    version: i64,
    was_gone: bool,
    protection: String,
    erase: bool,
    sealed_for: Option<OwnKeyId>,
    has_sealed_text: bool,
    meeting: Option<String>,
    held_back: bool,
}

const DRAFT_COLUMNS: &str = "id, account_id, server_key, fields, revision, saved_revision, \
    server_id, asked, seen_at, seen, changed_at, saved_at, dropped, written, left_for, version, was_gone, protection, erase, sealed_for, \
    sealed IS NOT NULL, meeting, held_back";

impl RawDraft {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            account: row.get(1)?,
            key: row.get(2)?,
            fields: row.get(3)?,
            revision: row.get(4)?,
            saved_revision: row.get(5)?,
            server_id: row.get(6)?,
            asked: row.get(7)?,
            seen_at: row.get(8)?,
            seen: row.get(9)?,
            changed_at: row.get(10)?,
            saved_at: row.get(11)?,
            dropped: row.get(12)?,
            written: row.get(13)?,
            left_for: row.get(14)?,
            version: row.get(15)?,
            was_gone: row.get(16)?,
            protection: row.get(17)?,
            erase: row.get(18)?,
            sealed_for: row.get(19)?,
            has_sealed_text: row.get(20)?,
            meeting: row.get(21)?,
            held_back: row.get(22)?,
        })
    }

    fn checked(self, db: Db<'_>) -> Result<DraftRow, StoreError> {
        let invalid = |column| db.invalid(DRAFTS, column);
        let server = self
            .server_id
            .map(|id| {
                Ok(ServerCopy {
                    id: id.parse().map_err(|_| invalid("server_id"))?,
                    seen_at: self.seen_at.map(Timestamp::from_unix_millis),
                    seen: self.seen.and_then(|seen| seen.try_into().ok()),
                })
            })
            .transpose()?;
        Ok(DraftRow {
            id: DraftId::from_raw(self.id).ok_or_else(|| invalid("id"))?,
            account: self.account.parse().map_err(|_| invalid("account_id"))?,
            key: self.key,
            fields: self.fields,
            revision: self.revision,
            version: self.version,
            saved_revision: self.saved_revision,
            server,
            asked: self.asked,
            written: self.written.as_chunks().0.to_vec(),
            changed_at: Timestamp::from_unix_millis(self.changed_at),
            saved_at: self.saved_at.map(Timestamp::from_unix_millis),
            dropped: self.dropped,
            left_for: self.left_for.and_then(DraftId::from_raw),
            was_gone: self.was_gone,
            files: files_of(db, self.id)?,
            outbox: outbox_of(db, self.id)?,
            parcels: parcels::of_draft(db, self.id)?,
            copies: draft_copies::of_draft(db, self.id)?,
            protection: Protection::of(&self.protection).ok_or_else(|| invalid("protection"))?,
            sealed_for: self.sealed_for,
            has_sealed_text: self.has_sealed_text,
            erase: self.erase,
            meeting: self.meeting,
            held_back: self.held_back,
        })
    }
}

fn outbox_of(db: Db<'_>, draft: i64) -> Result<Option<OutboxRow>, StoreError> {
    let row = db.first(
        "SELECT state, attempts, counted, uploads, queued_at, unanswered, agreed_version, \
         agreed_account, agreed_files, agreed_protection FROM outbox WHERE draft_id = ?1",
        [draft],
        |row| {
            let state = row.get(0)?;
            let (attempts, counted) = (number(row.get(1)?), number(row.get(2)?));
            let (uploads_pending, unanswered) = (row.get(3)?, row.get(5)?);
            let queued_at = Timestamp::from_unix_millis(row.get(4)?);
            let agreed: (i64, String, String, String) =
                (row.get(6)?, row.get(7)?, row.get(8)?, row.get(9)?);
            let rest = move |agreed| OutboxRow {
                state,
                attempts,
                counted,
                unanswered,
                uploads_pending,
                queued_at,
                agreed,
            };
            Ok((rest, agreed))
        },
    )?;
    row.map(|(row, (version, account, files, protection))| {
        let agreed = agreed_of(db, "outbox", version, &account, &files, &protection)?;
        Ok(row(agreed))
    })
    .transpose()
}

/// What was agreed to, by the texts of `table`.
pub(crate) fn agreed_of(
    db: Db<'_>,
    table: &'static str,
    version: i64,
    account: &str,
    files: &str,
    protection: &str,
) -> Result<Agreed, StoreError> {
    let invalid = |column| db.invalid(table, column);
    let files = files.split_terminator(',').map(str::parse);
    Ok(Agreed {
        version,
        account: account.parse().map_err(|_| invalid("agreed_account"))?,
        files: files
            .collect::<Result<_, _>>()
            .map_err(|_| invalid("agreed_files"))?,
        protection: Protection::of(protection).ok_or_else(|| invalid("agreed_protection"))?,
    })
}

/// The numbers of files as they are written down in what was agreed to.
pub(crate) fn listed(files: &[i64]) -> String {
    let files: Vec<_> = files.iter().map(i64::to_string).collect();
    files.join(",")
}

/// [`DraftRow::as_it_is`] of a draft, by its number.
pub(crate) fn as_it_is(db: Db<'_>, id: DraftId) -> Result<Option<Agreed>, StoreError> {
    Ok(draft(db, id)?.map(|row| row.as_it_is()))
}

fn files_of(db: Db<'_>, draft: i64) -> Result<Vec<DraftFile>, StoreError> {
    type Ids = [Option<String>; 4];
    let rows: Vec<(DraftFile, Ids)> = db.all(
        "SELECT id, name, media_type, size, content_id, stored, asked, dropped, server_id, \
         origin_message, origin_attachment, origin_account, sha256, sealed_size, sealed_for, hidden, hidden_count \
         FROM draft_files WHERE draft_id = ?1 ORDER BY id",
        [draft],
        |row| {
            let file = DraftFile {
                id: row.get(0)?,
                name: SafeFileName::new(&row.get::<_, String>(1)?),
                media_type: row.get(2)?,
                size: u64::try_from(row.get::<_, i64>(3)?).unwrap_or_default(),
                content_id: row.get(4)?,
                stored: row.get(5)?,
                sha256: row.get(12)?,
                asked: row.get(6)?,
                dropped: row.get(7)?,
                sealed_size: row
                    .get::<_, Option<i64>>(13)?
                    .and_then(|size| u64::try_from(size).ok()),
                sealed_for: row.get(14)?,
                hidden: hidden_from(row.get(15)?, row.get(16)?),
                server_id: None,
                origin: None,
            };
            Ok((file, [row.get(8)?, row.get(9)?, row.get(10)?, row.get(11)?]))
        },
    )?;
    rows.into_iter()
        .map(|(mut file, [server_id, message, attachment, account])| {
            let id = |text: Option<String>, column| {
                text.map(|text| text.parse::<ServerId>())
                    .transpose()
                    .map_err(|_| db.invalid(FILES, column))
            };
            file.server_id = id(server_id, "server_id")?;
            let account = account
                .map(|account| account.parse::<AccountId>())
                .transpose()
                .map_err(|_| db.invalid(FILES, "origin_account"))?;
            file.origin = id(message, "origin_message")?
                .zip(id(attachment, "origin_attachment")?)
                .zip(account)
                .map(|((message, attachment), account)| Origin {
                    account,
                    message,
                    attachment,
                });
            Ok(file)
        })
        .collect()
}

/// A fate nobody knows, which no version of my-mail wrote, is one that has to be asked about.
fn hidden_from(fate: Option<String>, count: Option<i64>) -> Option<HiddenPeople> {
    Some(HiddenPeople {
        fate: HiddenFate::of_word(&fate?).unwrap_or(HiddenFate::Asks),
        count: count.map_or(1, number),
    })
}

pub(crate) fn draft(db: Db<'_>, id: DraftId) -> Result<Option<DraftRow>, StoreError> {
    db.first(
        &format!("SELECT {DRAFT_COLUMNS} FROM drafts WHERE id = ?1"),
        [id.raw()],
        RawDraft::read,
    )?
    .map(|raw| raw.checked(db))
    .transpose()
}

pub(crate) fn write_outbox(db: Db<'_>, id: DraftId, row: &OutboxRow) -> Result<(), StoreError> {
    db.run(
        "INSERT INTO outbox (draft_id, state, attempts, counted, uploads, queued_at, unanswered, \
         agreed_version, agreed_account, agreed_files, agreed_protection) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) ON CONFLICT (draft_id) DO UPDATE SET \
         state = excluded.state, attempts = excluded.attempts, counted = excluded.counted, \
         uploads = excluded.uploads, queued_at = excluded.queued_at, \
         unanswered = excluded.unanswered, agreed_version = excluded.agreed_version, \
         agreed_account = excluded.agreed_account, agreed_files = excluded.agreed_files, \
         agreed_protection = excluded.agreed_protection",
        params![
            id.raw(),
            row.state,
            row.attempts,
            row.counted,
            row.uploads_pending,
            row.queued_at.unix_millis(),
            row.unanswered,
            row.agreed.version,
            row.agreed.account.to_string(),
            listed(&row.agreed.files),
            row.agreed.protection.word()
        ],
    )?;
    // It goes now, so nothing is left to be said of the last time.
    not_held_back(db, id)
}

/// The message `old` of the account keyed `account` has the id `new` from now on: a draft's copy on the server, the message a file is
/// from, and the message a draft answers.
pub(crate) fn renamed(db: Db<'_>, account: &str, old: &str, new: &str) -> Result<(), StoreError> {
    let draft_of = |server_id: &str| {
        db.first(
            "SELECT id, EXISTS (SELECT 1 FROM outbox WHERE draft_id = id) FROM drafts \
             WHERE account_id = ?1 AND server_id = ?2",
            [account, server_id],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, bool>(1)?)),
        )
    };
    if let Some((ours, is_going)) = draft_of(old)? {
        // Two drafts of one message on the server: one keeps it, and the other is a draft of its own. Not the one on its way out.
        if let Some((theirs, theirs_is_going)) = draft_of(new)? {
            let parted = if is_going && !theirs_is_going {
                theirs
            } else {
                ours
            };
            let id = DraftId::from_raw(parted).ok_or_else(|| db.invalid("drafts", "id"))?;
            part_with_new_key(db, id)?;
        }
        db.run(
            "UPDATE drafts SET server_id = ?3 WHERE account_id = ?1 AND server_id = ?2",
            [account, old, new],
        )?;
    }
    db.run(
        "UPDATE draft_files SET origin_message = ?3 WHERE origin_account = ?1 AND origin_message = ?2",
        [account, old, new],
    )?;
    db.run(
        "UPDATE draft_answers SET server_id = ?3 WHERE account_id = ?1 AND server_id = ?2",
        [account, old, new],
    )?;
    parcels::renamed(db, account, old, new)?;
    // Where the draft itself still says it (core, `writing/record.rs`).
    db.run(
        "UPDATE drafts SET fields = json_set(fields, '$.answers.server_id', ?3) WHERE json_valid(fields) \
         AND json_extract(fields, '$.answers.account') = ?1 \
         AND json_extract(fields, '$.answers.server_id') = ?2",
        [account, old, new],
    )?;
    Ok(())
}

/// As [`part_from_server`], with a key of its own that nobody else has.
pub(crate) fn part_with_new_key(db: Db<'_>, id: DraftId) -> Result<(), StoreError> {
    // The core's keys are 32 random digits too.
    let key = AccountId::random().to_string().replace('-', "");
    draft_copies::forget_there(db, id)?;
    part_from_server(db, id, &key)
}

/// The draft is no longer the one on the server. What only the server has of its files is fetched
/// from the old one. (The copy of a file that was taken out goes at the next start.) What becomes
/// of its versions (`draft_copies.rs`) is the caller's.
pub(crate) fn part_from_server(db: Db<'_>, id: DraftId, key: &str) -> Result<(), StoreError> {
    db.run(
        "UPDATE draft_files SET \
         origin_attachment = coalesce(origin_attachment, server_id), \
         origin_account = coalesce(origin_account, \
           (SELECT account_id FROM drafts WHERE id = draft_id)), \
         origin_message = coalesce(origin_message, \
           (SELECT server_id FROM drafts WHERE id = draft_id)) \
         WHERE draft_id = ?1 AND stored IS NULL AND server_id IS NOT NULL \
         AND (SELECT server_id FROM drafts WHERE id = draft_id) IS NOT NULL",
        [id.raw()],
    )?;
    db.run(
        "DELETE FROM draft_files WHERE draft_id = ?1 AND dropped = 1",
        [id.raw()],
    )?;
    db.run(
        "UPDATE draft_files SET server_id = NULL, asked = 0 WHERE draft_id = ?1",
        [id.raw()],
    )?;
    db.run(
        "UPDATE drafts SET server_key = ?2, server_id = NULL, asked = 0, seen_at = NULL, \
         seen = NULL, written = x'', saved_revision = 0, saved_at = NULL WHERE id = ?1",
        params![id.raw(), key],
    )?;
    Ok(())
}

/// Takes a file out of its draft, or marks it as taken out when the server may have it and this is not
/// `for_good`. The copies nobody needs any more.
fn end_draft_file(db: Db<'_>, file: i64, for_good: bool) -> Result<Vec<String>, StoreError> {
    let gone = copies(db, "id = ?1", file)?;
    let deleted = db.run(
        "DELETE FROM draft_files WHERE id = ?1 \
         AND (?2 OR (server_id IS NULL AND asked = 0))",
        params![file, for_good],
    )?;
    if deleted == 0 {
        db.run(
            "UPDATE draft_files SET dropped = 1, \
             stored = CASE WHEN server_id IS NULL THEN stored END, \
             sha256 = CASE WHEN server_id IS NULL THEN sha256 END WHERE id = ?1",
            [file],
        )?;
        if !copies(db, "id = ?1", file)?.is_empty() {
            return Ok(Vec::new());
        }
    }
    unused(db, gone)
}

/// The drafts of `account` the server does not have as they are here. One that waits in the outbox is
/// not among them, and one that was thrown away only while the server still has its copy.
pub(crate) fn drafts_not_on_server(db: Db<'_>, account: &str) -> Result<Vec<DraftId>, StoreError> {
    let ids: Vec<i64> = db.all(
        &format!(
            "SELECT id FROM drafts AS d WHERE account_id = ?1 \
             AND NOT EXISTS (SELECT 1 FROM outbox AS o WHERE o.draft_id = d.id) \
             AND CASE WHEN dropped = 1 THEN server_id IS NOT NULL OR {} ELSE NOT {HAS_ALL} END ORDER BY id",
            draft_copies::HAS_ANY
        ),
        [account],
        |row| row.get(0),
    )?;
    ids.into_iter()
        .map(|id| DraftId::from_raw(id).ok_or_else(|| db.invalid(DRAFTS, "id")))
        .collect()
}

/// Deletes a draft with the rows of its files. The copies nobody needs any more.
pub(crate) fn delete_with_files(db: Db<'_>, id: DraftId) -> Result<Vec<String>, StoreError> {
    let gone = copies(db, "draft_id = ?1", id.raw())?;
    db.run("DELETE FROM drafts WHERE id = ?1", [id.raw()])?;
    unused(db, gone)
}

/// Those of the copies `gone` that no other file has: one that may still arrive in a draft that was left behind
/// ([`Store::move_draft`]) is known by the same copy.
pub(crate) fn unused(db: Db<'_>, mut gone: Vec<String>) -> Result<Vec<String>, StoreError> {
    let mut used = Vec::new();
    for name in &gone {
        used.push(db.exists("SELECT 1 FROM draft_files WHERE stored = ?1", [name])?);
    }
    let mut used = used.into_iter();
    gone.retain(|_| !used.next().unwrap_or(true));
    Ok(gone)
}

/// The names of the copies of these files, which are to be removed once the rows are gone.
fn copies(db: Db<'_>, condition: &str, id: i64) -> Result<Vec<String>, StoreError> {
    db.all(
        &format!("SELECT stored FROM draft_files WHERE stored IS NOT NULL AND {condition}"),
        [id],
        |row| row.get(0),
    )
}

/// The write of [`Store::add_draft`].
pub(crate) fn insert_draft(db: Db<'_>, new: &NewDraft) -> Result<DraftId, StoreError> {
    let account = new.account.to_string();
    if !db.exists("SELECT 1 FROM accounts WHERE id = ?1", [&account])? {
        return Err(StoreError::NotFound { id: new.account });
    }
    let now = Timestamp::now().unix_millis();
    let server = new.server.as_ref();
    let id: Option<i64> = db.first(
        "INSERT INTO drafts (account_id, server_key, fields, body, revision, \
         saved_revision, server_id, seen_at, seen, changed_at, saved_at) \
         VALUES (?1, ?2, ?3, ?4, 1, ?5, ?6, ?7, ?8, ?9, ?10) RETURNING id",
        params![
            account,
            new.key,
            new.fields,
            new.body,
            server.is_some(),
            server.map(|copy| copy.id.as_str()),
            server
                .and_then(|copy| copy.seen_at)
                .map(Timestamp::unix_millis),
            server.and_then(|copy| copy.seen),
            now,
            server.map(|_| now),
        ],
        |row| row.get(0),
    )?;
    id.and_then(DraftId::from_raw)
        .ok_or_else(|| db.invalid(DRAFTS, "id"))
}

/// Adds a file to a draft: as the number `place`, if one is given, with its copy here and the sum of that.
pub(crate) fn insert_file(
    db: Db<'_>,
    id: DraftId,
    file: &NewDraftFile,
    place: Option<i64>,
    (stored, sha256, sealed_size): (Option<String>, Option<[u8; 32]>, Option<i64>),
) -> Result<Option<i64>, StoreError> {
    let origin = file.origin.as_ref();
    // Nobody can open a copy that isn't there.
    let sealed_for = file.sealed_for.filter(|_| sealed_size.is_some());
    db.first(
        "INSERT INTO draft_files (draft_id, name, media_type, size, content_id, \
         stored, server_id, origin_message, origin_attachment, origin_account, id, sha256, sealed_size, sealed_for, \
         hidden, hidden_count) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16) RETURNING id",
        params![
            id.raw(),
            file.name.as_str(),
            file.media_type,
            i64::try_from(file.size).unwrap_or(i64::MAX),
            file.content_id,
            stored,
            file.server_id.as_ref().map(ServerId::as_str),
            origin.map(|origin| origin.message.as_str()),
            origin.map(|origin| origin.attachment.as_str()),
            origin.map(|origin| origin.account.to_string()),
            place,
            sha256,
            sealed_size,
            sealed_for,
            file.hidden.map(|hidden| hidden.fate.word()),
            file.hidden.map(|hidden| hidden.count),
        ],
        |row| row.get(0),
    )
}

/// The write of [`Store::draft_writing`].
fn note_words(db: Db<'_>, id: DraftId, words: Vec<[u8; 32]>) -> Result<(), StoreError> {
    let before: Option<Vec<u8>> = db.first(
        "SELECT written FROM drafts WHERE id = ?1",
        [id.raw()],
        |row| row.get(0),
    )?;
    let mut written = before.unwrap_or_default().as_chunks().0.to_vec();
    written.retain(|known| !words.contains(known));
    written.extend(words);
    let old = written.len().saturating_sub(MAX_WRITTEN);
    db.run(
        "UPDATE drafts SET written = ?2 WHERE id = ?1",
        params![id.raw(), written[old..].concat()],
    )?;
    Ok(())
}

/// The write of [`Store::drop_draft`].
fn drop_draft(db: Db<'_>, id: DraftId, dropped: bool) -> Result<Touched, StoreError> {
    if !dropped && meeting_orders::is_overtaken(db, id)? {
        return Err(StoreError::Overtaken { draft: id });
    }
    db.run(
        "UPDATE drafts SET dropped = ?2 WHERE id = ?1",
        params![id.raw(), dropped],
    )?;
    let mut touched = Touched::default();
    if let Some((account, message)) = in_drafts(db, id, None)? {
        touched.account(&account);
        if dropped {
            touched.removed.extend(MessageId::from_raw(message));
        } else {
            touched.messages.extend(MessageId::from_raw(message));
        }
    }
    Ok(touched)
}

impl Store {
    pub(crate) fn draft_files(&self) -> DraftFiles {
        DraftFiles::new(self.data())
    }

    /// Keeps a new draft, at revision 1.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] when there is no such account, and the write errors of
    /// [`Store::add_account`].
    pub async fn add_draft(&self, new: NewDraft) -> Result<DraftId, StoreError> {
        self.call(move |connection, path| lasting(connection, path, |db| insert_draft(db, &new)))
            .await
    }

    /// Keeps a draft that was opened from a server where each version is a message of its own, with its `files`, whose content is there:
    /// all of it or nothing, so that a draft without its files never takes the place of the one with them. `copy` is that version; which
    /// files and which revision are in it is filled in here.
    ///
    /// # Errors
    ///
    /// As [`Store::add_draft`].
    pub async fn add_opened_draft(
        &self,
        new: NewDraft,
        files: Vec<NewDraftFile>,
        mut copy: NewDraftCopy,
    ) -> Result<DraftId, StoreError> {
        self.durable_step(move |db| {
            let id = insert_draft(db, &new)?;
            copy.files.clear();
            for file in &files {
                let added = insert_file(db, id, file, None, (None, None, None))?;
                copy.files.extend(added);
            }
            copy.revision = 1;
            if let Some(server) = &new.server {
                draft_copies::was_opened(db, id, new.account, &copy, &server.id)?;
            }
            Ok(id)
        })
        .await
    }

    /// Keeps a copy of a draft that is one too many at the server as a draft the user threw away, all of it or nothing: `new` with the
    /// server's copy, the words that say that nobody else changed it ([`Store::draft_writing`]), and that it is hidden
    /// ([`Store::drop_draft`]). `left_for` is the draft that took its place ([`DraftRow::left_for`]): it has all of this one, which is deleted for good
    /// then ([`DraftRow::erase`]). Were these written one after the other, my-mail could end in between and the copy would be a draft like any other.
    ///
    /// # Errors
    ///
    /// As [`Store::add_draft`].
    pub async fn add_dropped_draft(
        &self,
        new: NewDraft,
        words: Vec<[u8; 32]>,
        left_for: Option<DraftId>,
    ) -> Result<(DraftId, Touched), StoreError> {
        self.call(move |connection, path| {
            lasting(connection, path, |db| {
                let id = insert_draft(db, &new)?;
                // Nobody waits for it when that one is gone by now.
                db.run(
                    "UPDATE drafts SET left_for = (SELECT id FROM drafts WHERE id = ?2), erase = ?3 WHERE id = ?1",
                    params![id.raw(), left_for.map(DraftId::raw), left_for.is_some()],
                )?;
                note_words(db, id, words)?;
                Ok((id, drop_draft(db, id, true)?))
            })
        })
        .await
    }

    /// Writes a draft as it is now, and returns the number of this revision; `None` when it is gone.
    /// Without a `body` the text stays as it is.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn write_draft(
        &self,
        id: DraftId,
        fields: String,
        body: Option<String>,
    ) -> Result<Option<i64>, StoreError> {
        self.call(move |connection, path| {
            lasting(connection, path, |db| {
                db.first(
                    "UPDATE drafts SET fields = ?2, body = coalesce(?3, body), \
                     revision = revision + 1, version = version + 1, changed_at = ?4 WHERE id = ?1 RETURNING revision",
                    params![id.raw(), fields, body, Timestamp::now().unix_millis()],
                    |row| row.get(0),
                )
            })
        })
        .await
    }

    /// Makes the server's copy count as old, so that it is written again before anything else
    /// happens to it. `false` when the draft is gone.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn renew_draft(&self, id: DraftId) -> Result<bool, StoreError> {
        self.call(move |connection, path| {
            lasting(connection, path, |db| {
                Ok(db.run(
                    "UPDATE drafts SET revision = revision + 1 WHERE id = ?1",
                    [id.raw()],
                )? > 0)
            })
        })
        .await
    }

    /// The draft `id` without its text.
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidRow`] when it cannot be read, and the errors of [`Store::accounts`].
    pub async fn draft(&self, id: DraftId) -> Result<Option<DraftRow>, StoreError> {
        self.call(move |connection, path| draft(Db::new(connection, path), id))
            .await
    }

    /// The draft `id` and its text, both of the same revision. Not for one that is encrypted: whoever can meet one asks for
    /// [`Store::draft_and_text`].
    ///
    /// # Errors
    ///
    /// As [`Store::draft`], and [`StoreError::DraftIsSealed`].
    pub async fn whole_draft(&self, id: DraftId) -> Result<Option<(DraftRow, String)>, StoreError> {
        self.call(move |connection, path| {
            let db = Db::new(connection, path);
            let Some(row) = draft(db, id)? else {
                return Ok(None);
            };
            if row.protection == Protection::Encrypted {
                return Err(StoreError::DraftIsSealed);
            }
            let body = db.first("SELECT body FROM drafts WHERE id = ?1", [id.raw()], |row| {
                row.get(0)
            })?;
            Ok(body.map(|body| (row, body)))
        })
        .await
    }

    /// Every draft without its text, the oldest first. One that cannot be read is left out, so that
    /// it does not keep the others from being sent; it stays in the database.
    ///
    /// # Errors
    ///
    /// The errors of [`Store::accounts`].
    pub async fn drafts(&self) -> Result<Vec<DraftRow>, StoreError> {
        self.call(|connection, path| {
            let db = Db::new(connection, path);
            let rows = db.all(
                &format!("SELECT {DRAFT_COLUMNS} FROM drafts ORDER BY id"),
                [],
                RawDraft::read,
            )?;
            let mut drafts = Vec::new();
            for raw in rows {
                match raw.checked(db) {
                    Ok(draft) => drafts.push(draft),
                    Err(error @ StoreError::InvalidRow { .. }) => {
                        tracing::error!(%error, "a draft cannot be read");
                    }
                    Err(error) => return Err(error),
                }
            }
            Ok(drafts)
        })
        .await
    }

    /// The draft whose copy on the server is `server_id`, or was before another version took its place.
    ///
    /// # Errors
    ///
    /// The errors of [`Store::accounts`].
    pub async fn draft_of_message(
        &self,
        account: AccountId,
        server_id: ServerId,
    ) -> Result<Option<DraftId>, StoreError> {
        self.call(move |connection, path| {
            let id: Option<i64> = Db::new(connection, path).first(
                "SELECT id FROM drafts WHERE account_id = ?1 AND server_id = ?2 UNION ALL \
                 SELECT draft_id FROM draft_copies WHERE account_id = ?1 AND server_id = ?2 LIMIT 1",
                params![account.to_string(), server_id.as_str()],
                |row| row.get(0),
            )?;
            Ok(id.and_then(DraftId::from_raw))
        })
        .await
    }

    /// The draft a version of which has this `Message-ID` and size, also when nobody knows yet that it arrived. Another program that
    /// changes a version may leave it its `Message-ID`: with another size it is not ours any more. How long the server says one is that it
    /// did not answer for is not known, so that one is known by its name.
    ///
    /// # Errors
    ///
    /// The errors of [`Store::accounts`].
    pub async fn draft_of_version(
        &self,
        account: AccountId,
        internet_id: InternetId,
        size: u64,
    ) -> Result<Option<DraftId>, StoreError> {
        self.call(move |connection, path| {
            let id: Option<i64> = Db::new(connection, path).first(
                "SELECT c.draft_id FROM draft_copies AS c JOIN drafts AS d ON d.id = c.draft_id \
                 WHERE c.account_id = ?1 AND c.internet_id = ?2 AND (c.size = ?3 OR c.state = 'asked') ORDER BY d.dropped LIMIT 1",
                params![account.to_string(), internet_id.as_str(), i64::try_from(size).unwrap_or(i64::MAX)],
                |row| row.get(0),
            )?;
            Ok(id.and_then(DraftId::from_raw))
        })
        .await
    }

    /// Notes that the server is about to be asked to create this draft.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn draft_asked(&self, id: DraftId) -> Result<(), StoreError> {
        self.call(move |connection, path| {
            lasting(connection, path, |db| {
                db.run("UPDATE drafts SET asked = 1 WHERE id = ?1", [id.raw()])?;
                Ok(())
            })
        })
        .await
    }

    /// Notes that the server is about to be asked to write these words (their hashes) into its copy, or into
    /// a new one: until [`Store::draft_confirmed`], a copy that has them is ours.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn draft_writing(&self, id: DraftId, words: Vec<[u8; 32]>) -> Result<(), StoreError> {
        self.call(move |connection, path| lasting(connection, path, |db| note_words(db, id, words)))
            .await
    }

    /// Notes that it is known what became of the writing of these words. Those of other requests stay: a
    /// late one may still arrive.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn draft_confirmed(
        &self,
        id: DraftId,
        words: Vec<[u8; 32]>,
    ) -> Result<(), StoreError> {
        self.call(move |connection, path| {
            lasting(connection, path, |db| {
                let before: Option<Vec<u8>> = db.first(
                    "SELECT written FROM drafts WHERE id = ?1",
                    [id.raw()],
                    |row| row.get(0),
                )?;
                let mut written = before.unwrap_or_default().as_chunks().0.to_vec();
                written.retain(|known| !words.contains(known));
                db.run(
                    "UPDATE drafts SET written = ?2 WHERE id = ?1",
                    params![id.raw(), written.concat()],
                )?;
                Ok(())
            })
        })
        .await
    }

    /// Notes that the server's copy is `copy`, with `revision` in it when that was written. The row it had in
    /// Drafts as one of this computer only is the row of that message from here on.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn draft_saved(
        &self,
        id: DraftId,
        copy: ServerCopy,
        revision: Option<i64>,
    ) -> Result<(), StoreError> {
        self.call(move |connection, path| {
            lasting(connection, path, |db| {
                db.run(
                    "UPDATE drafts SET server_id = ?2, seen_at = ?3, seen = ?4, \
                     saved_revision = coalesce(?5, saved_revision), \
                     saved_at = CASE WHEN ?5 IS NULL THEN saved_at ELSE ?6 END WHERE id = ?1",
                    params![
                        id.raw(),
                        copy.id.as_str(),
                        copy.seen_at.map(Timestamp::unix_millis),
                        copy.seen,
                        revision,
                        Timestamp::now().unix_millis()
                    ],
                )?;
                draft_rows::taken_over(db, id, &copy.id)
            })
        })
        .await
    }

    /// Parts the draft from its copy on the server, which is gone or somebody else's now: it is saved
    /// as a new one, under `key`, in `account`. What only the old copy has of its files is fetched
    /// from there.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] when there is no such account, and the write errors of
    /// [`Store::add_account`].
    pub async fn part_draft(
        &self,
        id: DraftId,
        account: AccountId,
        key: String,
    ) -> Result<(), StoreError> {
        self.part_draft_from(id, account, key, Vec::new()).await
    }

    /// The same, and of its versions at the server these are somebody else's too, though nobody knew whether they arrived.
    ///
    /// # Errors
    ///
    /// As [`Store::part_draft`].
    pub async fn part_draft_from(
        &self,
        id: DraftId,
        account: AccountId,
        key: String,
        copies: Vec<i64>,
    ) -> Result<(), StoreError> {
        self.call(move |connection, path| {
            lasting(connection, path, |db| {
                let to = account.to_string();
                if !db.exists("SELECT 1 FROM accounts WHERE id = ?1", [&to])? {
                    return Err(StoreError::NotFound { id: account });
                }
                draft_copies::forget(db, id, &copies)?;
                draft_copies::forget_there(db, id)?;
                part_from_server(db, id, &key)?;
                db.run(
                    "UPDATE drafts SET account_id = ?2 WHERE id = ?1",
                    params![id.raw(), to],
                )?;
                Ok(())
            })
        })
        .await
    }

    /// Moves the draft to `account`, where it is saved as a new one under `key`. What the old account's
    /// server has of it stays behind as a draft of its own that was thrown away, for the server to
    /// be told; its number, when there is anything. How it was seen there and which files it had stay
    /// with that, so that what another device made of it is not deleted; and so does which draft went on
    /// ([`DraftRow::left_for`]).
    ///
    /// # Errors
    ///
    /// As [`Store::part_draft`], and [`StoreError::NotFound`] when the draft is gone.
    pub async fn move_draft(
        &self,
        id: DraftId,
        account: AccountId,
        key: String,
    ) -> Result<Option<DraftId>, StoreError> {
        self.call(move |connection, path| {
            lasting(connection, path, |db| {
                let to = account.to_string();
                let Some(row) = draft(db, id)? else {
                    return Err(StoreError::NotFound { id: account });
                };
                if !db.exists("SELECT 1 FROM accounts WHERE id = ?1", [&to])? {
                    return Err(StoreError::NotFound { id: account });
                }
                part_from_server(db, id, &key)?;
                db.run(
                    "UPDATE drafts SET account_id = ?2 WHERE id = ?1",
                    params![id.raw(), to],
                )?;
                leave_behind(db, &row, false)
            })
        })
        .await
    }

    /// Parts a draft that is done with from what the servers have of it: that is a draft of its own from now on, which was thrown away,
    /// under `key` and with `fields`. Its number; `None` when they have nothing.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn leave_draft_copies(
        &self,
        id: DraftId,
        key: String,
        fields: String,
    ) -> Result<Option<DraftId>, StoreError> {
        self.durable_step(move |db| {
            let Some(row) = draft(db, id)?.filter(|row| !row.copies.is_empty()) else {
                return Ok(None);
            };
            db.run(
                "UPDATE drafts SET server_id = NULL, saved_revision = 0, saved_at = NULL WHERE id = ?1",
                [id.raw()],
            )?;
            let left: Option<i64> = db.first(
                "INSERT INTO drafts (account_id, server_key, fields, body, revision, server_id, changed_at, dropped) \
                 VALUES (?1, ?2, ?3, '', 1, ?4, ?5, 1) RETURNING id",
                params![
                    row.account.to_string(),
                    key,
                    fields,
                    row.server.as_ref().map(|copy| copy.id.as_str()),
                    Timestamp::now().unix_millis()
                ],
                |row| row.get(0),
            )?;
            let left = left.and_then(DraftId::from_raw);
            let left = left.ok_or_else(|| db.invalid(DRAFTS, "id"))?;
            draft_copies::hand_over(db, id, left)?;
            Ok(Some(left))
        })
        .await
    }

    /// Hides a draft the user threw away, or brings it back: its message in Drafts leaves the lists and the
    /// counts, or is there again. Answers what of the lists that touched.
    ///
    /// # Errors
    ///
    /// [`StoreError::Overtaken`] when it is a mail to guests that would come back beside another one that says the same, or after the user
    /// left it at that; and the write errors of [`Store::add_account`].
    pub async fn drop_draft(&self, id: DraftId, dropped: bool) -> Result<Touched, StoreError> {
        self.call(move |connection, path| {
            lasting(connection, path, |db| drop_draft(db, id, dropped))
        })
        .await
    }

    /// Deletes a draft that was thrown away, with its files. `on_server` is its message there: it is in
    /// Deleted Items now, so its row goes from Drafts without waiting for the server's list to say so;
    /// `None` when it stays in Drafts after all, and is listed again, or when the server never had it. Answers what of the lists that touched.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn finish_discard(
        &self,
        id: DraftId,
        on_server: Option<ServerId>,
    ) -> Result<Touched, StoreError> {
        let files = self.draft_files();
        self.call(move |connection, path| {
            let (gone, touched) = lasting(connection, path, |db| {
                let mut touched = Touched::default();
                if let Some((account, message)) = in_drafts(db, id, on_server.as_ref())? {
                    let only_here =
                        draft_rows::row_of(db, id)?.is_some_and(|(_, row)| row == message);
                    if on_server.is_some() || only_here {
                        touched.removed.extend(messages::delete(db, message)?);
                    } else {
                        touched.messages.extend(MessageId::from_raw(message));
                    }
                    touched.account(&account);
                }
                let sealed = parcels::end(db, id, Ending::Discarded)?;
                let mut gone = delete_with_files(db, id)?;
                gone.extend(sealed);
                Ok((gone, touched))
            })?;
            files.remove(&gone);
            Ok(touched)
        })
        .await
    }

    /// Deletes a draft with its files and its place in the outbox: it was sent. Its parcels are done with, and kept for a day.
    ///
    /// # Errors
    ///
    /// [`StoreError::MayBeOut`] when one of its parcels is not settled, or its copy in Sent is still under way, and the write errors of
    /// [`Store::add_account`].
    pub async fn delete_draft(&self, id: DraftId) -> Result<(), StoreError> {
        let files = self.draft_files();
        self.call(move |connection, path| {
            let gone = lasting(connection, path, |db| {
                let sealed = parcels::end(db, id, Ending::Done)?;
                meeting_orders::was_given(db, id)?;
                let mut gone = delete_with_files(db, id)?;
                gone.extend(sealed);
                Ok(gone)
            })?;
            files.remove(&gone);
            Ok(())
        })
        .await
    }

    /// Deletes a draft another device has a newer version of, if nothing happened to it here since `seen`
    /// was read: it has the same revision and files, the server has all of it, it neither waits in the outbox nor was thrown away, and
    /// the user knows all there is to know of it ([`DraftRow::was_gone`]). `false` when it stays.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn give_way(&self, seen: &DraftRow) -> Result<bool, StoreError> {
        let files = self.draft_files();
        let (id, revision, on_server) = (seen.id, seen.revision, seen.server.clone());
        let had: Vec<i64> = seen.files.iter().map(|file| file.id).collect();
        self.call(move |connection, path| {
            let gone = lasting(connection, path, |db| {
                let has: Vec<i64> = db.all(
                    "SELECT id FROM draft_files WHERE draft_id = ?1 ORDER BY id",
                    [id.raw()],
                    |row| row.get(0),
                )?;
                if has != had {
                    return Ok(None);
                }
                let gone = copies(db, "draft_id = ?1", id.raw())?;
                let deleted = db.run(
                    &format!(
                        "DELETE FROM drafts AS d WHERE id = ?1 AND revision = ?2 AND {HAS_ALL} \
                         AND server_id IS ?3 AND dropped = 0 AND was_gone = 0 AND id NOT IN (SELECT draft_id FROM outbox)"
                    ),
                    params![
                        id.raw(),
                        revision,
                        on_server.as_ref().map(|copy| copy.id.as_str())
                    ],
                )?;
                if deleted == 0 {
                    return Ok(None);
                }
                unused(db, gone).map(Some)
            })?;
            if let Some(gone) = &gone {
                files.remove(gone);
            }
            Ok(gone.is_some())
        })
        .await
    }

    /// Tidies up at the start: drafts the server has as they are and that nobody changed since `before`
    /// go, but for those of which the user has to hear something ([`DraftRow::was_gone`], [`DraftRow::held_back`]) and for `keep`,
    /// of which something is only here, as their fields say. One that is encrypted stays: only by what is here is it known that a key is
    /// still needed. So do parcels that are done with since a day, and copies of files that nothing names.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn tidy_drafts(
        &self,
        before: Timestamp,
        keep: Vec<DraftId>,
    ) -> Result<(), StoreError> {
        let kept: Vec<_> = keep.into_iter().map(|id| id.raw().to_string()).collect();
        // Numbers alone.
        let kept = kept.join(", ");
        let files = self.draft_files();
        self.call(move |connection, path| {
            let known = lasting(connection, path, |db| {
                db.run(
                    &format!(
                        "DELETE FROM drafts AS d WHERE {HAS_ALL} AND dropped = 0 AND was_gone = 0 AND held_back = 0 AND changed_at < ?1 AND protection <> 'encrypted' \
                         AND id NOT IN (SELECT draft_id FROM outbox) AND id NOT IN ({kept})"
                    ),
                    [before.unix_millis()],
                )?;
                let mut known = db.all(
                    "SELECT stored FROM draft_files WHERE stored IS NOT NULL",
                    [],
                    |row| row.get::<_, String>(0),
                )?;
                known.extend(parcels::tidy(db)?);
                known.extend(crate::calendars::files::needed(db)?);
                Ok(known)
            })?;
            files.sweep(&known.into_iter().collect::<HashSet<_>>())
        })
        .await
    }

    // ----- Files -----

    /// Copies `source` below my-mail's data, to go with a draft, and flushes it to the disk. `go_on` is
    /// asked between two pieces. The copy goes again unless it is given to
    /// [`Store::add_draft_file`] or [`Store::fill_draft_file`].
    ///
    /// Blocks: call it on a blocking thread.
    ///
    /// # Errors
    ///
    /// [`CopyError`].
    pub fn copy_for_draft(
        &self,
        source: &mut dyn Read,
        limit: u64,
        go_on: &dyn Fn() -> bool,
    ) -> Result<Copied, CopyError> {
        self.draft_files().copy(source, limit, go_on)
    }

    /// The same for a file that comes from the network: an empty copy to write to, which
    /// [`Store::seal_draft_copy`] ends. Blocks shortly.
    ///
    /// # Errors
    ///
    /// [`StoreError::DiskFull`], [`StoreError::ReadOnly`] or [`StoreError::Io`].
    pub fn begin_draft_copy(&self) -> Result<(Copied, File), StoreError> {
        self.draft_files().begin()
    }

    /// Flushes a copy that was written whole. Blocks.
    ///
    /// # Errors
    ///
    /// As [`Store::begin_draft_copy`].
    pub fn seal_draft_copy(&self, copy: Copied, file: &File) -> Result<Copied, StoreError> {
        self.draft_files().seal(copy, file)
    }

    /// The same for a file that goes with a draft: its sum is taken from the disk, to be kept with it.
    ///
    /// # Errors
    ///
    /// As [`Store::begin_draft_copy`].
    pub fn seal_draft_file(&self, copy: Copied, file: &File) -> Result<Copied, StoreError> {
        let files = self.draft_files();
        files.sum(files.seal(copy, file)?)
    }

    /// Opens a copy that has no row yet, to see that it is what was written. Blocks shortly.
    ///
    /// # Errors
    ///
    /// [`StoreError::Io`] when it is not there.
    pub fn open_draft_copy(&self, copy: &Copied) -> Result<File, StoreError> {
        self.draft_files().open(copy.name())
    }

    /// Opens the copy a [`DraftFile::stored`] names. Blocks shortly.
    ///
    /// # Errors
    ///
    /// [`StoreError::Io`] when it is not there.
    pub fn open_draft_file(&self, stored: &str) -> Result<File, StoreError> {
        self.draft_files().open(stored)
    }

    /// Where the copy a [`DraftFile::stored`] names is, for reading it while a message is written. Blocks shortly.
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidRow`] when no copy has such a name, [`StoreError::Io`] when it is not there.
    pub fn draft_file_place(&self, stored: &str) -> Result<PathBuf, StoreError> {
        self.draft_files().place_of(stored)
    }

    /// Adds a file to a draft; its number, or `None` when the draft is gone.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn add_draft_file(
        &self,
        id: DraftId,
        file: NewDraftFile,
    ) -> Result<Option<i64>, StoreError> {
        self.put_draft_file(id, file, None).await
    }

    /// Puts `file` in the place of `old`, which has neither a copy nor an attachment: both happen or
    /// neither. It keeps the number of `old`, unless that is gone; `None` when the draft is.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn replace_draft_file(
        &self,
        id: DraftId,
        old: i64,
        file: NewDraftFile,
    ) -> Result<Option<i64>, StoreError> {
        self.put_draft_file(id, file, Some(old)).await
    }

    async fn put_draft_file(
        &self,
        id: DraftId,
        mut file: NewDraftFile,
        old: Option<i64>,
    ) -> Result<Option<i64>, StoreError> {
        self.call(move |connection, path| {
            let mut copy = file.copy.take();
            let sha256 = copy.as_ref().and_then(Copied::sha256);
            let sealed_size = copy
                .as_ref()
                .filter(|_| file.sealed_for.is_some())
                .map(|copy| i64::try_from(copy.size()).unwrap_or(i64::MAX));
            let stored = copy.as_mut().map(|copy| copy.keep().to_owned());
            let added = lasting(connection, path, |db| {
                if !db.exists("SELECT 1 FROM drafts WHERE id = ?1", [id.raw()])? {
                    return Ok(None);
                }
                suits(db, id.raw(), stored.is_some(), file.sealed_for.is_some())?;
                let mut place = None;
                if let Some(old) = old {
                    let deleted = db.run(
                        "DELETE FROM draft_files WHERE id = ?1 AND stored IS NULL \
                         AND server_id IS NULL",
                        [old],
                    )?;
                    // They are shown in the order of their numbers.
                    place = (deleted > 0).then_some(old);
                }
                insert_file(db, id, &file, place, (stored, sha256, sealed_size))
            });
            if !matches!(added, Ok(Some(_)))
                && let Some(copy) = &mut copy
            {
                copy.release();
            }
            added
        })
        .await
    }

    /// Gives a file that was fetched its copy on this computer. `false` when the file is gone or has
    /// one.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn fill_draft_file(&self, file: i64, mut copy: Copied) -> Result<bool, StoreError> {
        self.call(move |connection, path| {
            let size = i64::try_from(copy.size()).unwrap_or(i64::MAX);
            let sha256 = copy.sha256();
            let name = copy.keep().to_owned();
            let filled = lasting(connection, path, |db| {
                let whose = "SELECT draft_id FROM draft_files WHERE id = ?1";
                if let Some(draft) = db.first(whose, [file], |row| row.get(0))? {
                    suits(db, draft, true, false)?;
                }
                Ok(db.run(
                    "UPDATE draft_files SET stored = ?2, size = ?3, sha256 = ?4 \
                     WHERE id = ?1 AND stored IS NULL",
                    params![file, name, size, sha256],
                )? > 0)
            });
            if !matches!(filled, Ok(true)) {
                copy.release();
            }
            filled
        })
        .await
    }

    /// Notes that the server is about to be sent this file.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn draft_file_asked(&self, file: i64) -> Result<(), StoreError> {
        self.call(move |connection, path| {
            lasting(connection, path, |db| {
                db.run("UPDATE draft_files SET asked = 1 WHERE id = ?1", [file])?;
                Ok(())
            })
        })
        .await
    }

    /// Notes which attachment of the server's copy this file is, or that it is none. `of` is that copy
    /// (`None` before it is written down): when the draft was parted from it meanwhile, what was found
    /// there says nothing of the new one, and nothing is noted.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn draft_file_saved(
        &self,
        file: i64,
        server_id: Option<ServerId>,
        of: Option<ServerId>,
    ) -> Result<(), StoreError> {
        self.call(move |connection, path| {
            lasting(connection, path, |db| {
                db.run(
                    "UPDATE draft_files SET server_id = ?2, asked = 0 WHERE id = ?1 \
                     AND (SELECT server_id FROM drafts WHERE id = draft_id) IS ?3",
                    params![
                        file,
                        server_id.as_ref().map(ServerId::as_str),
                        of.as_ref().map(ServerId::as_str)
                    ],
                )?;
                Ok(())
            })
        })
        .await
    }

    /// Takes a file out of its draft. One the server may have stays, marked, until
    /// [`Store::delete_draft_file`]; so does its copy when nobody knows which attachment it became,
    /// since only its content tells then.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn drop_draft_file(&self, file: i64) -> Result<(), StoreError> {
        self.end_draft_files(vec![file], false).await
    }

    /// Deletes a file the server does not have (any more), with its copy.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn delete_draft_file(&self, file: i64) -> Result<(), StoreError> {
        self.end_draft_files(vec![file], true).await
    }

    /// [`Store::write_outbox`] for a message that is to go without `files`, which are taken out as by
    /// [`Store::drop_draft_file`]: all of it is written down, or nothing.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn write_outbox_without(
        &self,
        id: DraftId,
        row: OutboxRow,
        files: Vec<i64>,
    ) -> Result<bool, StoreError> {
        let copies = self.draft_files();
        self.call(move |connection, path| {
            let gone = lasting(connection, path, |db| {
                if !db.exists("SELECT 1 FROM drafts WHERE id = ?1", [id.raw()])? {
                    return Ok(None);
                }
                write_outbox(db, id, &row)?;
                let mut gone = Vec::new();
                for file in files {
                    gone.extend(end_draft_file(db, file, false)?);
                }
                Ok(Some(gone))
            })?;
            if let Some(gone) = &gone {
                copies.remove(gone);
            }
            Ok(gone.is_some())
        })
        .await
    }

    /// Notes that the people in the Bcc of these files stay in: those of them that were asked about.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn leave_hidden_in(&self, files: Vec<i64>) -> Result<(), StoreError> {
        self.call(move |connection, path| {
            lasting(connection, path, |db| {
                for file in files {
                    db.run(
                        "UPDATE draft_files SET hidden = 'left_in' WHERE id = ?1 AND hidden IN ('asks', 'asks_signed')",
                        [file],
                    )?;
                }
                Ok(())
            })
        })
        .await
    }

    /// Takes `old` out of the draft and puts `file` in, which is it without the people in its Bcc: both or neither. It gets a number of its
    /// own, so that nothing that is under way with the old one is taken for it. `None`, and nothing is changed, when `old` is not there
    /// any more or has another copy than `stored`.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn put_without_hidden(
        &self,
        id: DraftId,
        (old, stored): (i64, Option<String>),
        mut file: NewDraftFile,
    ) -> Result<Option<i64>, StoreError> {
        let copies = self.draft_files();
        self.call(move |connection, path| {
            let mut copy = file.copy.take();
            let sha256 = copy.as_ref().and_then(Copied::sha256);
            let sealed_size = copy
                .as_ref()
                .filter(|_| file.sealed_for.is_some())
                .map(|copy| i64::try_from(copy.size()).unwrap_or(i64::MAX));
            let name = copy.as_mut().map(|copy| copy.keep().to_owned());
            let put = lasting(connection, path, |db| {
                let is_there = "SELECT 1 FROM draft_files WHERE id = ?1 AND draft_id = ?2 AND stored IS ?3 AND dropped = 0";
                if !db.exists(is_there, params![old, id.raw(), stored])? {
                    return Ok(None);
                }
                suits(db, id.raw(), name.is_some(), file.sealed_for.is_some())?;
                let gone = end_draft_file(db, old, false)?;
                let added = insert_file(db, id, &file, None, (name, sha256, sealed_size))?;
                Ok(added.map(|added| (added, gone)))
            });
            if !matches!(put, Ok(Some(_)))
                && let Some(copy) = &mut copy
            {
                copy.release();
            }
            Ok(put?.map(|(added, gone)| {
                copies.remove(&gone);
                added
            }))
        })
        .await
    }

    async fn end_draft_files(&self, ended: Vec<i64>, for_good: bool) -> Result<(), StoreError> {
        let files = self.draft_files();
        self.call(move |connection, path| {
            let gone = lasting(connection, path, |db| {
                let mut all_gone = Vec::new();
                for file in ended {
                    all_gone.extend(end_draft_file(db, file, for_good)?);
                }
                Ok(all_gone)
            })?;
            files.remove(&gone);
            Ok(())
        })
        .await
    }

    // ----- The outbox -----

    /// Writes where a draft is on its way out; with this it is in the outbox. It is on the disk when
    /// this returns. `false` when the draft is gone.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn write_outbox(&self, id: DraftId, row: OutboxRow) -> Result<bool, StoreError> {
        self.call(move |connection, path| {
            lasting(connection, path, |db| {
                if !db.exists("SELECT 1 FROM drafts WHERE id = ?1", [id.raw()])? {
                    return Ok(false);
                }
                write_outbox(db, id, &row)?;
                Ok(true)
            })
        })
        .await
    }

    /// Takes a draft out of the outbox: it is a draft again, and what it was sealed as is gone with it, both or neither.
    ///
    /// # Errors
    ///
    /// [`StoreError::MayBeOut`] when one of its parcels was sent or may have been, and the write errors of [`Store::add_account`].
    pub async fn leave_outbox(&self, id: DraftId) -> Result<(), StoreError> {
        let files = self.draft_files();
        self.call(move |connection, path| {
            let gone = lasting(connection, path, |db| {
                let gone = parcels::end(db, id, Ending::Draft)?;
                db.run("DELETE FROM outbox WHERE draft_id = ?1", [id.raw()])?;
                Ok(gone)
            })?;
            files.remove(&gone);
            Ok(())
        })
        .await
    }

    /// Makes a draft of a mail that may be out, under `key`: the user wants what was written, and will send it as another message or not at
    /// all. What was sealed stays noted without it, as of one that was thrown away. `false` when it is not in the outbox.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn part_from_outbox(&self, id: DraftId, key: String) -> Result<bool, StoreError> {
        let files = self.draft_files();
        self.call(move |connection, path| {
            let gone = lasting(connection, path, |db| {
                let is_there = "SELECT 1 FROM outbox WHERE draft_id = ?1";
                if !db.exists(is_there, [id.raw()])? {
                    return Ok(None);
                }
                let gone = parcels::end(db, id, Ending::Discarded)?;
                db.run(
                    "UPDATE parcels SET draft_id = NULL WHERE draft_id = ?1",
                    [id.raw()],
                )?;
                db.run("DELETE FROM outbox WHERE draft_id = ?1", [id.raw()])?;
                part_from_server(db, id, &key)?;
                Ok(Some(gone))
            })?;
            files.remove(gone.as_deref().unwrap_or_default());
            Ok(gone.is_some())
        })
        .await
    }

    // ----- Signatures -----

    /// The user's signatures in their order, and the ones each account starts with.
    ///
    /// # Errors
    ///
    /// The errors of [`Store::accounts`].
    pub async fn signatures(&self) -> Result<(Vec<Signature>, Vec<SignatureChoice>), StoreError> {
        self.call(|connection, path| {
            let db = Db::new(connection, path);
            let signatures = db.all(
                "SELECT id, name, html, position FROM signatures ORDER BY position, id",
                [],
                |row| {
                    Ok(Signature {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        html: row.get(2)?,
                        position: row.get(3)?,
                    })
                },
            )?;
            let rows: Vec<(String, Option<i64>, Option<i64>)> = db.all(
                "SELECT account_id, for_new, for_answers FROM signature_choices",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?;
            let choices = rows
                .into_iter()
                .map(|(account, for_new, for_answers)| {
                    Ok(SignatureChoice {
                        account: account
                            .parse()
                            .map_err(|_| db.invalid("signature_choices", "account_id"))?,
                        for_new,
                        for_answers,
                    })
                })
                .collect::<Result<_, StoreError>>()?;
            Ok((signatures, choices))
        })
        .await
    }

    /// Adds an empty signature at the end and returns it.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn add_signature(&self, name: String) -> Result<Signature, StoreError> {
        self.call(move |connection, path| {
            lasting(connection, path, |db| {
                db.first(
                    "INSERT INTO signatures (name, html, position) SELECT ?1, '', \
                     coalesce(max(position) + 1, 0) FROM signatures \
                     RETURNING id, name, html, position",
                    [name],
                    |row| {
                        Ok(Signature {
                            id: row.get(0)?,
                            name: row.get(1)?,
                            html: row.get(2)?,
                            position: row.get(3)?,
                        })
                    },
                )?
                .ok_or_else(|| db.invalid("signatures", "id"))
            })
        })
        .await
    }

    /// Writes a signature under its number, also one that was removed.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn write_signature(&self, signature: Signature) -> Result<(), StoreError> {
        self.call(move |connection, path| {
            lasting(connection, path, |db| {
                db.run(
                    "INSERT INTO signatures (id, name, html, position) VALUES (?1, ?2, ?3, ?4) \
                     ON CONFLICT (id) DO UPDATE SET name = excluded.name, html = excluded.html, \
                     position = excluded.position",
                    params![
                        signature.id,
                        signature.name,
                        signature.html,
                        signature.position
                    ],
                )?;
                Ok(())
            })
        })
        .await
    }

    /// Removes a signature; the accounts that started with it start with none.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn remove_signature(&self, id: i64) -> Result<(), StoreError> {
        self.call(move |connection, path| {
            lasting(connection, path, |db| {
                db.run("DELETE FROM signatures WHERE id = ?1", [id])?;
                Ok(())
            })
        })
        .await
    }

    /// Sets the signatures an account starts with. One that does not exist counts as none.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] when there is no such account, and the write errors of
    /// [`Store::add_account`].
    pub async fn choose_signatures(&self, choice: SignatureChoice) -> Result<(), StoreError> {
        self.call(move |connection, path| {
            lasting(connection, path, |db| {
                let account = choice.account.to_string();
                if !db.exists("SELECT 1 FROM accounts WHERE id = ?1", [&account])? {
                    return Err(StoreError::NotFound { id: choice.account });
                }
                db.run(
                    "INSERT INTO signature_choices (account_id, for_new, for_answers) VALUES \
                     (?1, (SELECT id FROM signatures WHERE id = ?2), \
                      (SELECT id FROM signatures WHERE id = ?3)) \
                     ON CONFLICT (account_id) DO UPDATE SET for_new = excluded.for_new, \
                     for_answers = excluded.for_answers",
                    params![account, choice.for_new, choice.for_answers],
                )?;
                Ok(())
            })
        })
        .await
    }

    // ----- People -----

    /// The addresses the account receives mail at, in ASCII lower case.
    ///
    /// # Errors
    ///
    /// The errors of [`Store::accounts`].
    pub async fn account_addresses(&self, id: AccountId) -> Result<Vec<String>, StoreError> {
        self.call(move |connection, path| addresses(Db::new(connection, path), id))
            .await
    }

    /// The people in the user's mail, those written to most first, then those who wrote most: at most
    /// `limit`. The user's own addresses, junk and deleted mail do not count.
    ///
    /// # Errors
    ///
    /// The errors of [`Store::accounts`].
    pub async fn known_people(&self, limit: u32) -> Result<Vec<KnownPerson>, StoreError> {
        self.call(move |connection, path| people(Db::new(connection, path), limit))
            .await
    }
}

/// See [`Store::account_addresses`].
pub(crate) fn addresses(db: Db<'_>, account: AccountId) -> Result<Vec<String>, StoreError> {
    db.all(
        "SELECT DISTINCT address_key(address_key) FROM account_addresses WHERE account_id = ?1 ORDER BY 1",
        [account.to_string()],
        |row| row.get(0),
    )
}

fn people(db: Db<'_>, limit: u32) -> Result<Vec<KnownPerson>, StoreError> {
    // With one `max()` SQLite takes the other columns from the row that has it: the name is the newest.
    // A name that is empty or looks like an address is no name to learn.
    db.all(
        "WITH shown AS ( \
           SELECT f.id, f.role FROM folders AS f JOIN accounts AS a ON a.id = f.account_id \
           WHERE a.removal_pending = 0 AND f.role NOT IN ('junk_email', 'deleted_items', 'drafts')), \
         said (address_key, address, name, written, at) AS ( \
           SELECT address_key(r.address_key), r.address, r.name, 1, m.received_at FROM shown AS s \
             CROSS JOIN messages AS m ON m.folder_id = s.id \
             CROSS JOIN recipients AS r ON r.message_id = m.id \
             WHERE s.role = 'sent_items' AND m.is_draft = 0 \
           UNION ALL \
           SELECT address_key(m.from_address), m.from_address, m.from_name, 0, m.received_at \
             FROM shown AS s CROSS JOIN messages AS m ON m.folder_id = s.id \
             WHERE s.role <> 'sent_items' AND m.from_address IS NOT NULL), \
         named AS ( \
           SELECT address_key, name, max(at) FROM said \
             WHERE name <> '' AND name NOT LIKE '%@%' GROUP BY address_key) \
         SELECT coalesce(n.name, ''), s.address, sum(s.written), sum(1 - s.written), max(s.at) \
           FROM said AS s LEFT JOIN named AS n ON n.address_key = s.address_key \
           WHERE s.address_key <> '' \
             AND s.address_key NOT IN (SELECT address_key(address_key) FROM account_addresses) \
           GROUP BY s.address_key ORDER BY 3 DESC, 4 DESC, 5 DESC LIMIT ?1",
        [limit],
        |row| {
            Ok(KnownPerson {
                name: DisplayName::new(&row.get::<_, String>(0)?),
                address: ClaimedAddress::new(&row.get::<_, String>(1)?),
                written: number(row.get(2)?),
                received: number(row.get(3)?),
                last: Timestamp::from_unix_millis(row.get(4)?),
            })
        },
    )
}

#[cfg(test)]
mod tests;
