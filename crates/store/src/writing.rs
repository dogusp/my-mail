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
use std::path::Path;

use my_mail_model::{
    AccountId, ClaimedAddress, DisplayName, DraftId, MessageId, SafeFileName, ServerId, Timestamp,
};
use rusqlite::{Connection, Row, TransactionBehavior, params};

use crate::accounts::durably;
use crate::db::Db;
use crate::draft_files::{Copied, CopyError, DraftFiles};
use crate::{Store, StoreError, Touched, messages};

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
    /// Its files, in the order they were added, those that were taken out and may still be on the
    /// server included.
    pub files: Vec<DraftFile>,
    /// Where it is on its way out, when it is to be sent.
    pub outbox: Option<OutboxRow>,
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
            .field("dropped", &self.dropped)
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
    /// The attachment on the server.
    pub server_id: Option<ServerId>,
    /// Whether the server was sent it: without an id it may be there all the same.
    pub asked: bool,
    /// Where it can be fetched from when it is not on this computer.
    pub origin: Option<Origin>,
    /// Whether the user took it out; it stays until the server has none.
    pub dropped: bool,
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
    /// The attachment on the server, when it is there already.
    pub server_id: Option<ServerId>,
    /// Where it can be fetched from.
    pub origin: Option<Origin>,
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

const DRAFTS: &str = "drafts";
const FILES: &str = "draft_files";

/// The most unconfirmed writes that are remembered of a draft.
const MAX_WRITTEN: usize = 8;

/// The message of a draft that is listed in Drafts, with its account: the one with the id `known`, or else
/// the one the draft was last saved as.
fn in_drafts(
    db: Db<'_>,
    id: DraftId,
    known: Option<&ServerId>,
) -> Result<Option<(String, i64)>, StoreError> {
    db.first(
        "SELECT m.account_id, m.id FROM drafts AS d \
         JOIN messages AS m ON m.account_id = d.account_id \
           AND m.server_id = coalesce(?2, d.server_id) \
         JOIN folders AS f ON f.id = m.folder_id AND f.role = 'drafts' WHERE d.id = ?1",
        params![id.raw(), known.map(ServerId::as_str)],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
}

/// Runs `write` in a transaction that is on the disk when it returns.
fn lasting<T>(
    connection: &mut Connection,
    path: &Path,
    write: impl FnOnce(Db<'_>) -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    durably(connection, path, |connection| {
        let failed = |error| StoreError::from_sqlite(path, error);
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(failed)?;
        let written = write(Db::new(&transaction, path))?;
        transaction.commit().map_err(failed)?;
        Ok(written)
    })
}

fn number(value: i64) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// A `drafts` row before its values are checked.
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
}

const DRAFT_COLUMNS: &str = "id, account_id, server_key, fields, revision, saved_revision, \
    server_id, asked, seen_at, seen, changed_at, saved_at, dropped, written";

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
            saved_revision: self.saved_revision,
            server,
            asked: self.asked,
            written: self.written.as_chunks().0.to_vec(),
            changed_at: Timestamp::from_unix_millis(self.changed_at),
            saved_at: self.saved_at.map(Timestamp::from_unix_millis),
            dropped: self.dropped,
            files: files_of(db, self.id)?,
            outbox: db.first(
                "SELECT state, attempts, counted, uploads, queued_at, unanswered FROM outbox \
                 WHERE draft_id = ?1",
                [self.id],
                |row| {
                    Ok(OutboxRow {
                        state: row.get(0)?,
                        attempts: number(row.get(1)?),
                        counted: number(row.get(2)?),
                        uploads_pending: row.get(3)?,
                        queued_at: Timestamp::from_unix_millis(row.get(4)?),
                        unanswered: row.get(5)?,
                    })
                },
            )?,
        })
    }
}

fn files_of(db: Db<'_>, draft: i64) -> Result<Vec<DraftFile>, StoreError> {
    type Ids = [Option<String>; 4];
    let rows: Vec<(DraftFile, Ids)> = db.all(
        "SELECT id, name, media_type, size, content_id, stored, asked, dropped, server_id, \
         origin_message, origin_attachment, origin_account FROM draft_files WHERE draft_id = ?1 ORDER BY id",
        [draft],
        |row| {
            let file = DraftFile {
                id: row.get(0)?,
                name: SafeFileName::new(&row.get::<_, String>(1)?),
                media_type: row.get(2)?,
                size: u64::try_from(row.get::<_, i64>(3)?).unwrap_or_default(),
                content_id: row.get(4)?,
                stored: row.get(5)?,
                asked: row.get(6)?,
                dropped: row.get(7)?,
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

fn draft(db: Db<'_>, id: DraftId) -> Result<Option<DraftRow>, StoreError> {
    db.first(
        &format!("SELECT {DRAFT_COLUMNS} FROM drafts WHERE id = ?1"),
        [id.raw()],
        RawDraft::read,
    )?
    .map(|raw| raw.checked(db))
    .transpose()
}

fn write_outbox(db: Db<'_>, id: DraftId, row: &OutboxRow) -> Result<(), StoreError> {
    db.run(
        "INSERT INTO outbox (draft_id, state, attempts, counted, uploads, queued_at, unanswered) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT (draft_id) DO UPDATE SET \
         state = excluded.state, attempts = excluded.attempts, counted = excluded.counted, \
         uploads = excluded.uploads, queued_at = excluded.queued_at, \
         unanswered = excluded.unanswered",
        params![
            id.raw(),
            row.state,
            row.attempts,
            row.counted,
            row.uploads_pending,
            row.queued_at.unix_millis(),
            row.unanswered
        ],
    )?;
    Ok(())
}

/// The draft is no longer the one on the server. What only the server has of its files is fetched
/// from the old one. (The copy of a file that was taken out goes at the next start.)
fn part_from_server(db: Db<'_>, id: DraftId, key: &str) -> Result<(), StoreError> {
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

/// The drafts of `account` the server does not have as they are here. One that waits in the outbox is
/// not among them, and one that was thrown away only while the server still has its copy.
pub(crate) fn drafts_not_on_server(db: Db<'_>, account: &str) -> Result<Vec<DraftId>, StoreError> {
    let ids: Vec<i64> = db.all(
        "SELECT id FROM drafts AS d WHERE account_id = ?1 \
         AND NOT EXISTS (SELECT 1 FROM outbox AS o WHERE o.draft_id = d.id) \
         AND CASE WHEN dropped = 1 THEN server_id IS NOT NULL \
           ELSE server_id IS NULL OR saved_revision < revision \
             OR EXISTS (SELECT 1 FROM draft_files AS f WHERE f.draft_id = d.id \
               AND (f.dropped = 1 OR f.server_id IS NULL)) END \
         ORDER BY id",
        [account],
        |row| row.get(0),
    )?;
    ids.into_iter()
        .map(|id| DraftId::from_raw(id).ok_or_else(|| db.invalid(DRAFTS, "id")))
        .collect()
}

/// The names of the copies of these files, which are to be removed once the rows are gone.
fn copies(db: Db<'_>, condition: &str, id: i64) -> Result<Vec<String>, StoreError> {
    db.all(
        &format!("SELECT stored FROM draft_files WHERE stored IS NOT NULL AND {condition}"),
        [id],
        |row| row.get(0),
    )
}

impl Store {
    fn draft_files(&self) -> DraftFiles {
        DraftFiles::new(self.data())
    }

    /// Keeps a new draft, at revision 1.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] when there is no such account, and the write errors of
    /// [`Store::add_account`].
    pub async fn add_draft(&self, new: NewDraft) -> Result<DraftId, StoreError> {
        self.call(move |connection, path| {
            lasting(connection, path, |db| {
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
                     revision = revision + 1, changed_at = ?4 WHERE id = ?1 RETURNING revision",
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

    /// The draft `id` and its text, both of the same revision.
    ///
    /// # Errors
    ///
    /// As [`Store::draft`].
    pub async fn whole_draft(&self, id: DraftId) -> Result<Option<(DraftRow, String)>, StoreError> {
        self.call(move |connection, path| {
            let db = Db::new(connection, path);
            let Some(row) = draft(db, id)? else {
                return Ok(None);
            };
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

    /// The draft whose copy on the server is `server_id`.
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
                "SELECT id FROM drafts WHERE account_id = ?1 AND server_id = ?2",
                params![account.to_string(), server_id.as_str()],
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
        self.call(move |connection, path| {
            lasting(connection, path, |db| {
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
            })
        })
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

    /// Notes that the server's copy is `copy`, with `revision` in it when that was written.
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
                Ok(())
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
        self.call(move |connection, path| {
            lasting(connection, path, |db| {
                let to = account.to_string();
                if !db.exists("SELECT 1 FROM accounts WHERE id = ?1", [&to])? {
                    return Err(StoreError::NotFound { id: account });
                }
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
    /// with that, so that what another device made of it is not deleted.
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
                if row.server.is_none() && !row.asked {
                    return Ok(None);
                }
                let copy = row.server.as_ref();
                let left: Option<i64> = db.first(
                    "INSERT INTO drafts (account_id, server_key, fields, body, revision, \
                     server_id, asked, changed_at, dropped, seen_at, seen, written) \
                     VALUES (?1, ?2, ?3, '', 1, ?4, ?5, ?6, 1, ?7, ?8, ?9) RETURNING id",
                    params![
                        row.account.to_string(),
                        row.key,
                        row.fields,
                        copy.map(|copy| copy.id.as_str()),
                        row.asked,
                        Timestamp::now().unix_millis(),
                        copy.and_then(|copy| copy.seen_at)
                            .map(Timestamp::unix_millis),
                        copy.and_then(|copy| copy.seen),
                        row.written.concat()
                    ],
                    |row| row.get(0),
                )?;
                for file in &row.files {
                    if file.server_id.is_some() || file.asked {
                        db.run(
                            "INSERT INTO draft_files (draft_id, name, media_type, size, \
                             content_id, server_id, asked) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                            params![
                                left,
                                file.name.as_str(),
                                file.media_type,
                                i64::try_from(file.size).unwrap_or(i64::MAX),
                                file.content_id,
                                file.server_id.as_ref().map(ServerId::as_str),
                                file.asked
                            ],
                        )?;
                    }
                }
                Ok(left.and_then(DraftId::from_raw))
            })
        })
        .await
    }

    /// Hides a draft the user threw away, or brings it back: its message in Drafts leaves the lists and the
    /// counts, or is there again. Answers what of the lists that touched.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn drop_draft(&self, id: DraftId, dropped: bool) -> Result<Touched, StoreError> {
        self.call(move |connection, path| {
            lasting(connection, path, |db| {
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
            })
        })
        .await
    }

    /// Deletes a draft that was thrown away, with its files. `on_server` is its message there: it is in
    /// Deleted Items now, so its row goes from Drafts without waiting for the server's list to say so;
    /// `None` when it stays in Drafts after all, and is listed again. Answers what of the lists that touched.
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
                    if on_server.is_some() {
                        touched.removed.extend(messages::delete(db, message)?);
                    } else {
                        touched.messages.extend(MessageId::from_raw(message));
                    }
                    touched.account(&account);
                }
                let gone = copies(db, "draft_id = ?1", id.raw())?;
                db.run("DELETE FROM drafts WHERE id = ?1", [id.raw()])?;
                Ok((gone, touched))
            })?;
            files.remove(&gone);
            Ok(touched)
        })
        .await
    }

    /// Deletes a draft with its files and its place in the outbox.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn delete_draft(&self, id: DraftId) -> Result<(), StoreError> {
        let files = self.draft_files();
        self.call(move |connection, path| {
            let gone = lasting(connection, path, |db| {
                let gone = copies(db, "draft_id = ?1", id.raw())?;
                db.run("DELETE FROM drafts WHERE id = ?1", [id.raw()])?;
                Ok(gone)
            })?;
            files.remove(&gone);
            Ok(())
        })
        .await
    }

    /// Deletes a draft another device has a newer version of, if nothing happened to it here since `seen`
    /// was read: it has the same revision and files, the server has all of it, and it neither waits in
    /// the outbox nor was thrown away. `false` when it stays.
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
                    "DELETE FROM drafts WHERE id = ?1 AND revision = ?2 \
                     AND saved_revision = revision AND server_id IS ?3 AND dropped = 0 \
                     AND id NOT IN (SELECT draft_id FROM outbox) \
                     AND id NOT IN (SELECT draft_id FROM draft_files WHERE server_id IS NULL \
                       OR dropped = 1)",
                    params![
                        id.raw(),
                        revision,
                        on_server.as_ref().map(|copy| copy.id.as_str())
                    ],
                )?;
                Ok((deleted > 0).then_some(gone))
            })?;
            if let Some(gone) = &gone {
                files.remove(gone);
            }
            Ok(gone.is_some())
        })
        .await
    }

    /// Tidies up at the start: drafts the server has as they are and that nobody changed since `before`
    /// go, and so do copies of files no draft has.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn tidy_drafts(&self, before: Timestamp) -> Result<(), StoreError> {
        let files = self.draft_files();
        self.call(move |connection, path| {
            let known = lasting(connection, path, |db| {
                db.run(
                    "DELETE FROM drafts WHERE saved_revision = revision AND dropped = 0 \
                     AND changed_at < ?1 AND id NOT IN (SELECT draft_id FROM outbox) \
                     AND id NOT IN (SELECT draft_id FROM draft_files WHERE server_id IS NULL \
                       OR dropped = 1)",
                    [before.unix_millis()],
                )?;
                db.all(
                    "SELECT stored FROM draft_files WHERE stored IS NOT NULL",
                    [],
                    |row| row.get::<_, String>(0),
                )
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

    /// Opens the copy a [`DraftFile::stored`] names. Blocks shortly.
    ///
    /// # Errors
    ///
    /// [`StoreError::Io`] when it is not there.
    pub fn open_draft_file(&self, stored: &str) -> Result<File, StoreError> {
        self.draft_files().open(stored)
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
    /// neither. The new number, or `None` when the draft is gone.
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
            let stored = copy.as_mut().map(|copy| copy.keep().to_owned());
            let added = lasting(connection, path, |db| {
                if !db.exists("SELECT 1 FROM drafts WHERE id = ?1", [id.raw()])? {
                    return Ok(None);
                }
                if let Some(old) = old {
                    db.run(
                        "DELETE FROM draft_files WHERE id = ?1 AND stored IS NULL \
                         AND server_id IS NULL",
                        [old],
                    )?;
                }
                let origin = file.origin.as_ref();
                db.first(
                    "INSERT INTO draft_files (draft_id, name, media_type, size, content_id, \
                     stored, server_id, origin_message, origin_attachment, origin_account) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) RETURNING id",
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
                    ],
                    |row| row.get(0),
                )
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
            let name = copy.keep().to_owned();
            let filled = lasting(connection, path, |db| {
                Ok(db.run(
                    "UPDATE draft_files SET stored = ?2, size = ?3 \
                     WHERE id = ?1 AND stored IS NULL",
                    params![file, name, size],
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
        self.end_draft_file(file, false).await
    }

    /// Deletes a file the server does not have (any more), with its copy.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn delete_draft_file(&self, file: i64) -> Result<(), StoreError> {
        self.end_draft_file(file, true).await
    }

    async fn end_draft_file(&self, file: i64, for_good: bool) -> Result<(), StoreError> {
        let files = self.draft_files();
        self.call(move |connection, path| {
            let gone = lasting(connection, path, |db| {
                let mut gone = copies(db, "id = ?1", file)?;
                let deleted = db.run(
                    "DELETE FROM draft_files WHERE id = ?1 \
                     AND (?2 OR (server_id IS NULL AND asked = 0))",
                    params![file, for_good],
                )?;
                if deleted == 0 {
                    db.run(
                        "UPDATE draft_files SET dropped = 1, \
                         stored = CASE WHEN server_id IS NULL THEN stored END WHERE id = ?1",
                        [file],
                    )?;
                    if !copies(db, "id = ?1", file)?.is_empty() {
                        gone.clear();
                    }
                }
                Ok(gone)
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

    /// Takes a draft out of the outbox: it is a draft again.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn leave_outbox(&self, id: DraftId) -> Result<(), StoreError> {
        self.call(move |connection, path| {
            lasting(connection, path, |db| {
                db.run("DELETE FROM outbox WHERE draft_id = ?1", [id.raw()])?;
                Ok(())
            })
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
        self.call(move |connection, path| {
            Db::new(connection, path).all(
                "SELECT address_key FROM account_addresses WHERE account_id = ?1 \
                 ORDER BY address_key",
                [id.to_string()],
                |row| row.get(0),
            )
        })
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

fn people(db: Db<'_>, limit: u32) -> Result<Vec<KnownPerson>, StoreError> {
    // With one `max()` SQLite takes the other columns from the row that has it: the name is the newest.
    // A name that is empty or looks like an address is no name to learn.
    db.all(
        "WITH shown AS ( \
           SELECT f.id, f.role FROM folders AS f JOIN accounts AS a ON a.id = f.account_id \
           WHERE a.removal_pending = 0 AND f.role NOT IN ('junk_email', 'deleted_items', 'drafts')), \
         said (address_key, address, name, written, at) AS ( \
           SELECT r.address_key, r.address, r.name, 1, m.received_at FROM shown AS s \
             CROSS JOIN messages AS m ON m.folder_id = s.id \
             CROSS JOIN recipients AS r ON r.message_id = m.id \
             WHERE s.role = 'sent_items' AND m.is_draft = 0 \
           UNION ALL \
           SELECT lower(m.from_address), m.from_address, m.from_name, 0, m.received_at \
             FROM shown AS s CROSS JOIN messages AS m ON m.folder_id = s.id \
             WHERE s.role <> 'sent_items' AND m.from_address IS NOT NULL), \
         named AS ( \
           SELECT address_key, name, max(at) FROM said \
             WHERE name <> '' AND name NOT LIKE '%@%' GROUP BY address_key) \
         SELECT coalesce(n.name, ''), s.address, sum(s.written), sum(1 - s.written), max(s.at) \
           FROM said AS s LEFT JOIN named AS n ON n.address_key = s.address_key \
           WHERE s.address_key <> '' \
             AND s.address_key NOT IN (SELECT address_key FROM account_addresses) \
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
