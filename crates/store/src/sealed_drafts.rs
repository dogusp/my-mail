//! Drafts that are encrypted for their writer.
//!
//! **While `drafts.protection` is `encrypted`, the text is not in the database in any readable form**: `sealed` has it, `body` is empty, and
//! the table itself refuses a row where that isn't so. Whatever writes a readable text into such a draft by a fault fails, and so does
//! whoever gives it a file that isn't sealed ([`StoreError::DraftIsSealed`]). Without `sealed` no text of it was written down yet.
//!
//! - Beside it stand who it is to, its subject and the names of its files, as of any mail here.
//! - The copy of a file is sealed too: [`DraftFile::sealed_size`] is the size of the copy, [`DraftFile::size`] that of the file.
//! - **Encrypting takes the readable draft away from its server**: what was saved there, every version of it, becomes a draft that was
//!   thrown away, which is deleted there for good (`erase`) and not put into Deleted Items. The same when an encrypted one isn't any more.
//!   What goes to the server of an encrypted draft is encrypted too (`draft_copies.rs`).
//! - The same goes for whatever a draft leaves behind before that ([`leave_behind`]), when it is signed or goes to another account: all of
//!   it is in the draft that goes on, and nobody knows yet whether that will be encrypted. In Deleted Items it would stay readable then.
//! - What was readable here before is written over ([`wipe`]).
//! - **With the text and with each file stands which of our keys opens it** (`sealed_for`): when the account has another key, or the draft
//!   another account, it is closed anew for that one ([`Store::reseal_draft`]) before the old key may go.

use my_mail_model::{DraftId, Timestamp};
use rusqlite::{Connection, params};

use crate::db::Db;
use crate::draft_copies::{self, NewDraftCopy};
use crate::draft_files::Copied;
use crate::keys::OwnKeyId;
use crate::opened_texts;
use crate::parcels::Protection;
use crate::writing::{self, DraftRow, NewDraft, NewDraftFile, lasting};
use crate::{Store, StoreError};

/// The migration. Only adds.
pub(crate) const SCHEMA: &str = "
    ALTER TABLE drafts ADD COLUMN protection TEXT NOT NULL DEFAULT 'none'
        CHECK (protection IN ('none', 'signed', 'encrypted'));
    ALTER TABLE drafts ADD COLUMN sealed BLOB
        CHECK (CASE protection WHEN 'encrypted' THEN body = '' AND (sealed IS NULL OR length(sealed) > 0) ELSE sealed IS NULL END);
    ALTER TABLE drafts ADD COLUMN erase INTEGER NOT NULL DEFAULT 0 CHECK (erase IN (0, 1));
    ALTER TABLE draft_files ADD COLUMN sealed_size INTEGER CHECK (sealed_size > 0);";

/// The migration after that. What was sealed before it says nothing of its key, which is not "none".
pub(crate) const SEALED_FOR: &str = "
    ALTER TABLE drafts ADD COLUMN sealed_for BLOB CHECK (sealed_for IS NULL OR length(sealed_for) = 16 AND sealed IS NOT NULL);
    ALTER TABLE draft_files ADD COLUMN sealed_for BLOB CHECK (sealed_for IS NULL OR length(sealed_for) = 16 AND sealed_size IS NOT NULL);";

/// The migration for [`DraftRow::held_back`].
pub(crate) const HELD_BACK: &str = "
    ALTER TABLE drafts ADD COLUMN held_back INTEGER NOT NULL DEFAULT 0 CHECK (held_back IN (0, 1));";

/// What a sealed copy was made of, and for whom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SealedFrom {
    /// The size of the file.
    pub size: u64,
    /// Which of our keys opens the copy.
    pub key: OwnKeyId,
}

/// The text of a draft.
#[derive(Clone, PartialEq, Eq)]
pub enum DraftText {
    /// As HTML.
    Readable(String),
    /// Encrypted for whoever writes it.
    Sealed(Vec<u8>),
    /// It is to be encrypted, and nothing of it was written down before my-mail ended.
    NotYet,
}

impl DraftText {
    /// For `body` and `sealed`.
    fn columns(&self) -> (&str, Option<&[u8]>) {
        match self {
            Self::Readable(text) => (text, None),
            Self::Sealed(bytes) => ("", Some(bytes)),
            Self::NotYet => ("", None),
        }
    }
}

impl std::fmt::Debug for DraftText {
    /// How long it is.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Readable(text) => write!(f, "Readable({} bytes)", text.len()),
            Self::Sealed(bytes) => write!(f, "Sealed({} bytes)", bytes.len()),
            Self::NotYet => f.write_str("NotYet"),
        }
    }
}

/// Another copy of a file, in the place of the one that is here.
#[derive(Debug)]
pub struct FileCopy {
    /// The file.
    pub file: i64,
    /// The copy.
    pub copy: Copied,
    /// When the copy is sealed. `None`: the copy is the file.
    pub sealed_from: Option<SealedFrom>,
}

/// A draft as it is written from now on.
#[derive(Debug)]
pub struct DraftWriting {
    /// Everything but the text.
    pub fields: String,
    /// The text.
    pub text: DraftText,
    /// Which of our keys opens the text, when it is sealed.
    pub sealed_for: Option<OwnKeyId>,
    /// How it is to go out. It is encrypted exactly when the text is sealed.
    pub protection: Protection,
    /// Copies of its files that take the place of others.
    pub files: Vec<FileCopy>,
    /// The key it has at the server if it is parted from what is there.
    pub key: String,
}

impl DraftWriting {
    /// Whether the text is encrypted.
    const fn is_sealed(&self) -> bool {
        matches!(self.text, DraftText::Sealed(_))
    }
}

/// What came of writing it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DraftWritten {
    /// The draft.
    pub id: DraftId,
    /// What the server may still have of it, readable. It is a draft that was thrown away.
    pub left: Option<DraftId>,
}

/// Writes zeros over what is deleted from now on: all of it, or only within the pages that are written anyway, which costs nothing. What
/// is left of an older version of a row in its page is never cleaned later, whatever is switched on by then.
pub(crate) fn write_over(connection: &Connection, is_on: bool) -> rusqlite::Result<()> {
    let how = if is_on { "ON" } else { "FAST" };
    connection.pragma_update_and_check(None, "secure_delete", how, |_| Ok(()))
}

/// Whether zeros are written over all that is deleted.
pub(crate) fn writes_over(connection: &Connection) -> rusqlite::Result<bool> {
    let how: i64 = connection.pragma_query_value(None, "secure_delete", |row| row.get(0))?;
    Ok(how == 1)
}

/// Empties the log, which has the pages from before. Not while somebody reads from it: then it goes with the next writing or at the end.
/// Whether it is empty.
pub(crate) fn wipe(connection: &Connection) -> bool {
    let emptied = connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
        row.get::<_, i64>(0)
    });
    match emptied {
        Ok(0) => return true,
        Ok(_) => tracing::info!("the log is in use; what was readable in it goes later"),
        Err(error) => {
            tracing::warn!(%error, "the log could not be emptied; what was readable in it goes later");
        }
    }
    false
}

/// Has what the servers have of a draft be thrown away as a draft of its own, and deleted for good there. Of one that `is_secret` no
/// readable copy of a file stays here for that.
pub(crate) fn leave_behind(
    db: Db<'_>,
    row: &DraftRow,
    is_secret: bool,
) -> Result<Option<DraftId>, StoreError> {
    if row.server.is_none() && !row.asked && row.copies.is_empty() {
        return Ok(None);
    }
    let copy = row.server.as_ref();
    let left: Option<i64> = db.first(
        "INSERT INTO drafts (account_id, server_key, fields, body, revision, server_id, asked, changed_at, \
         dropped, seen_at, seen, written, left_for, erase) \
         VALUES (?1, ?2, ?3, '', 1, ?4, ?5, ?6, 1, ?7, ?8, ?9, ?10, 1) RETURNING id",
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
            row.written.concat(),
            row.id.raw(),
        ],
        |row| row.get(0),
    )?;
    for file in &row.files {
        if file.server_id.is_some() || file.asked {
            // Only its content tells whether one that arrives is this one. Of a draft that is encrypted now no readable copy stays for that.
            let kept = !is_secret && file.server_id.is_none();
            db.run(
                "INSERT INTO draft_files (draft_id, name, media_type, size, content_id, server_id, asked, stored, sha256) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    left,
                    file.name.as_str(),
                    file.media_type,
                    i64::try_from(file.size).unwrap_or(i64::MAX),
                    file.content_id,
                    file.server_id.as_ref().map(my_mail_model::ServerId::as_str),
                    file.asked,
                    file.stored.as_ref().filter(|_| kept),
                    file.sha256.filter(|_| kept)
                ],
            )?;
        }
    }
    let left = left.and_then(DraftId::from_raw);
    let left = left.ok_or_else(|| db.invalid(writing::DRAFTS, "id"))?;
    draft_copies::hand_over(db, row.id, left)?;
    Ok(Some(left))
}

/// What was left behind of this draft before keeps no readable copy of a file any more; the names of the copies. Without them one that
/// arrives at the server after all may not be known as ours: then the draft there stays, and the user is told.
fn forget_files_left(db: Db<'_>, id: DraftId) -> Result<Vec<String>, StoreError> {
    let of_them = "draft_id IN (SELECT id FROM drafts WHERE left_for = ?1 AND dropped = 1) AND stored IS NOT NULL";
    let gone = db.all(
        &format!("SELECT stored FROM draft_files WHERE {of_them}"),
        [id.raw()],
        |row| row.get(0),
    )?;
    db.run(
        &format!("UPDATE draft_files SET stored = NULL, sha256 = NULL WHERE {of_them}"),
        [id.raw()],
    )?;
    Ok(gone)
}

/// Puts these copies in the place of those the files have; the names of the old ones.
fn exchange(db: Db<'_>, id: DraftId, files: &mut [FileCopy]) -> Result<Vec<String>, StoreError> {
    let mut gone = Vec::new();
    for one in files {
        let old: Option<Option<String>> = db.first(
            "SELECT stored FROM draft_files WHERE id = ?1 AND draft_id = ?2",
            params![one.file, id.raw()],
            |row| row.get(0),
        )?;
        let Some(old) = old else {
            // It was taken out meanwhile.
            continue;
        };
        let size = one.copy.size();
        let number = |size: u64| i64::try_from(size).unwrap_or(i64::MAX);
        let sha256 = one.copy.sha256();
        db.run(
            "UPDATE draft_files SET stored = ?2, size = ?3, sealed_size = ?4, sha256 = ?5, sealed_for = ?6 WHERE id = ?1",
            params![
                one.file,
                one.copy.keep(),
                number(one.sealed_from.map_or(size, |from| from.size)),
                one.sealed_from.map(|_| number(size)),
                sha256,
                one.sealed_from.map(|from| from.key)
            ],
        )?;
        gone.extend(old);
    }
    writing::unused(db, gone)
}

/// Whether it has a file whose copy is sealed, or one whose copy isn't.
fn has_copy_like(db: Db<'_>, id: DraftId, is_sealed: bool) -> Result<bool, StoreError> {
    db.exists(
        "SELECT 1 FROM draft_files WHERE draft_id = ?1 AND stored IS NOT NULL AND (sealed_size IS NOT NULL) = ?2",
        params![id.raw(), is_sealed],
    )
}

/// Whether a file gets a copy that suits the draft `id`.
pub(crate) fn suits(
    db: Db<'_>,
    id: i64,
    has_copy: bool,
    is_sealed: bool,
) -> Result<(), StoreError> {
    let is_encrypted = db.exists(
        "SELECT 1 FROM drafts WHERE id = ?1 AND protection = 'encrypted'",
        [id],
    )?;
    if has_copy && is_encrypted && !is_sealed {
        return Err(StoreError::DraftIsSealed);
    }
    Ok(())
}

/// The write of [`Store::write_protected`].
fn write(
    db: Db<'_>,
    id: DraftId,
    new: &mut DraftWriting,
) -> Result<Option<(DraftWritten, Vec<String>)>, StoreError> {
    let Some(row) = writing::draft(db, id)? else {
        return Ok(None);
    };
    let mut left = None;
    // What is at the server is readable or encrypted as the draft was. Of one that is signed nothing is there: it is made here when it is
    // sent, and a copy would only be another mail with the same words.
    if new.protection != row.protection {
        let is_secret = new.is_sealed() || row.protection == Protection::Encrypted;
        writing::part_from_server(db, id, &new.key)?;
        left = leave_behind(db, &row, is_secret)?;
    }
    let (body, sealed) = new.text.columns();
    db.run(
        "UPDATE drafts SET fields = ?2, body = ?3, sealed = ?4, protection = ?5, revision = revision + 1, \
         version = version + 1, changed_at = ?6, sealed_for = ?7 WHERE id = ?1",
        params![
            id.raw(),
            new.fields,
            body,
            sealed,
            new.protection.word(),
            Timestamp::now().unix_millis(),
            new.sealed_for.filter(|_| new.is_sealed())
        ],
    )?;
    let mut gone = exchange(db, id, &mut new.files)?;
    if new.is_sealed() {
        gone.extend(writing::unused(db, forget_files_left(db, id)?)?);
    }
    if has_copy_like(db, id, !new.is_sealed())? {
        // Nothing of this is written: whoever sealed it left one out.
        return Err(StoreError::DraftIsSealed);
    }
    Ok(Some((DraftWritten { id, left }, gone)))
}

/// The write of [`Store::reseal_draft`].
fn reseal(
    db: Db<'_>,
    id: DraftId,
    version: i64,
    text: Option<&(Vec<u8>, OwnKeyId)>,
    files: &mut [FileCopy],
) -> Result<Option<Vec<String>>, StoreError> {
    let is_it = db.exists(
        "SELECT 1 FROM drafts WHERE id = ?1 AND version = ?2 AND protection = 'encrypted'",
        params![id.raw(), version],
    )?;
    if !is_it {
        return Ok(None);
    }
    if let Some((sealed, key)) = text {
        db.run(
            "UPDATE drafts SET sealed = ?2, sealed_for = ?3 WHERE id = ?1",
            params![id.raw(), sealed, key],
        )?;
    }
    // The one at the server is for the other key as well.
    db.run(
        "UPDATE drafts SET revision = revision + 1 WHERE id = ?1",
        [id.raw()],
    )?;
    Ok(Some(exchange(db, id, files)?))
}

/// The user knows that it wasn't sent, or sends it.
pub(crate) fn not_held_back(db: Db<'_>, id: DraftId) -> Result<(), StoreError> {
    db.run(
        "UPDATE drafts SET held_back = 0 WHERE id = ?1 AND held_back = 1",
        [id.raw()],
    )
    .map(|_| ())
}

impl Store {
    /// Puts the text and these files of an encrypted draft in the place of the same ones that another of our keys opened, all of them or none.
    /// It stays the same draft: what the user agreed to send is still that. Only the server's copy counts as old. `false` when it was written meanwhile, or isn't encrypted any
    /// more; nothing is changed then.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`], and [`StoreError::DraftIsSealed`] for a file that isn't sealed.
    pub async fn reseal_draft(
        &self,
        id: DraftId,
        version: i64,
        text: Option<(Vec<u8>, OwnKeyId)>,
        mut files: Vec<FileCopy>,
    ) -> Result<bool, StoreError> {
        let on_disk = self.draft_files();
        self.call(move |connection, path| {
            if files.iter().any(|file| file.sealed_from.is_none()) {
                return Err(StoreError::DraftIsSealed);
            }
            let written = lasting(connection, path, |db| {
                reseal(db, id, version, text.as_ref(), &mut files)
            });
            if !matches!(written, Ok(Some(_))) {
                for one in &mut files {
                    one.copy.release();
                }
            }
            Ok(written?.is_some_and(|gone| {
                on_disk.remove(&gone);
                true
            }))
        })
        .await
    }

    /// The draft was to be sent, and my-mail ended before it was known whether it goes encrypted: it is a draft again
    /// ([`DraftRow::held_back`]).
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn draft_was_held_back(&self, id: DraftId) -> Result<(), StoreError> {
        self.durable_step(move |db| {
            db.run("UPDATE drafts SET held_back = 1 WHERE id = ?1", [id.raw()])
                .map(|_| ())
        })
        .await
    }

    /// The user was told so.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn draft_held_back_was_told(&self, id: DraftId) -> Result<(), StoreError> {
        self.durable_step(move |db| not_held_back(db, id)).await
    }

    /// The draft `id` and its text, both of the same revision.
    ///
    /// # Errors
    ///
    /// As [`Store::draft`].
    pub async fn draft_and_text(
        &self,
        id: DraftId,
    ) -> Result<Option<(DraftRow, DraftText)>, StoreError> {
        self.call(move |connection, path| {
            let db = Db::new(connection, path);
            let Some(row) = writing::draft(db, id)? else {
                return Ok(None);
            };
            let text = db.first(
                "SELECT body, sealed, protection FROM drafts WHERE id = ?1",
                [id.raw()],
                |row| {
                    let sealed: Option<Vec<u8>> = row.get(1)?;
                    let is_encrypted = row.get::<_, String>(2)? == Protection::Encrypted.word();
                    Ok(match sealed {
                        Some(sealed) => DraftText::Sealed(sealed),
                        None if is_encrypted => DraftText::NotYet,
                        None => DraftText::Readable(row.get(0)?),
                    })
                },
            )?;
            Ok(text.map(|text| (row, text)))
        })
        .await
    }

    /// Writes a draft as it is now, with how it is protected: all of it or nothing. One that is encrypted is parted from what the server
    /// has of it, and what was readable of it here is written over. `None` when it is gone.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn write_protected(
        &self,
        id: DraftId,
        mut new: DraftWriting,
    ) -> Result<Option<DraftWritten>, StoreError> {
        let files = self.draft_files();
        self.call(move |connection, path| {
            let failed = |error| StoreError::from_sqlite(path, error);
            let is_sealing = new.is_sealed();
            if is_sealing {
                write_over(connection, true).map_err(failed)?;
            }
            let written = lasting(connection, path, |db| write(db, id, &mut new));
            if is_sealing {
                // As it was before: the other writes need not pay for it.
                opened_texts::write_over_as_needed(connection, path)?;
            }
            if !matches!(written, Ok(Some(_))) {
                for one in &mut new.files {
                    one.copy.release();
                }
            }
            let written = written?;
            if is_sealing {
                wipe(connection);
            }
            Ok(written.map(|(written, gone)| {
                files.remove(&gone);
                written
            }))
        })
        .await
    }

    /// Keeps a new draft that is protected, at revision 1. `new.body` is empty. For which key a sealed `text` is, isn't noted here.
    ///
    /// # Errors
    ///
    /// As [`Store::add_draft`].
    pub async fn add_protected_draft(
        &self,
        new: NewDraft,
        text: DraftText,
        protection: Protection,
    ) -> Result<DraftId, StoreError> {
        self.call(move |connection, path| {
            lasting(connection, path, |db| {
                let id = writing::insert_draft(db, &new)?;
                let (body, sealed) = text.columns();
                db.run(
                    "UPDATE drafts SET body = ?2, sealed = ?3, protection = ?4 WHERE id = ?1",
                    params![id.raw(), body, sealed, protection.word()],
                )?;
                Ok(id)
            })
        })
        .await
    }

    /// Keeps an encrypted draft that was opened from a server, as [`Store::add_opened_draft`] does with others: `text` is sealed, and each of the
    /// `files` has its sealed copy. `new.body` is empty. Nothing of it is ever here readable. What is noted of a file in the fields needs its number,
    /// so `fields` is asked for them with the numbers of the `files`, and takes the place of `new.fields`.
    ///
    /// # Errors
    ///
    /// As [`Store::add_draft`], and [`StoreError::DraftIsSealed`] for a file without a copy or with one that isn't sealed.
    pub async fn add_opened_sealed_draft(
        &self,
        new: NewDraft,
        (sealed, key): (Vec<u8>, OwnKeyId),
        mut files: Vec<NewDraftFile>,
        mut copy: NewDraftCopy,
        fields: impl FnOnce(&[i64]) -> String + Send + 'static,
    ) -> Result<DraftId, StoreError> {
        let is_sealed = |file: &NewDraftFile| file.copy.is_some() && file.sealed_for.is_some();
        if !files.iter().all(is_sealed) || copy.is_readable || !new.body.is_empty() {
            return Err(StoreError::DraftIsSealed);
        }
        self.call(move |connection, path| {
            let added = lasting(connection, path, |db| {
                let id = writing::insert_draft(db, &new)?;
                db.run(
                    "UPDATE drafts SET sealed = ?2, sealed_for = ?3, protection = 'encrypted' WHERE id = ?1",
                    params![id.raw(), sealed, key],
                )?;
                copy.files.clear();
                for file in &mut files {
                    let Some(its) = file.copy.as_mut() else {
                        return Err(StoreError::DraftIsSealed);
                    };
                    let size = i64::try_from(its.size()).unwrap_or(i64::MAX);
                    let stored = (Some(its.keep().to_owned()), its.sha256(), Some(size));
                    copy.files
                        .extend(writing::insert_file(db, id, file, None, stored)?);
                }
                db.run(
                    "UPDATE drafts SET fields = ?2 WHERE id = ?1",
                    params![id.raw(), fields(&copy.files)],
                )?;
                copy.revision = 1;
                if let Some(server) = &new.server {
                    draft_copies::was_opened(db, id, new.account, &copy, &server.id)?;
                }
                Ok(id)
            });
            if added.is_err() {
                for copy in files.iter_mut().filter_map(|file| file.copy.as_mut()) {
                    copy.release();
                }
            }
            added
        })
        .await
    }

    /// Gives a file that was fetched for an encrypted draft its copy, which is sealed as `from` says. `false` when the
    /// file is gone or has one.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn fill_sealed_file(
        &self,
        file: i64,
        mut copy: Copied,
        from: SealedFrom,
    ) -> Result<bool, StoreError> {
        self.call(move |connection, path| {
            let number = |size: u64| i64::try_from(size).unwrap_or(i64::MAX);
            let (sealed, sha256) = (copy.size(), copy.sha256());
            let name = copy.keep().to_owned();
            let filled =
                lasting(connection, path, |db| {
                    Ok(db.run(
                    "UPDATE draft_files SET stored = ?2, size = ?3, sealed_size = ?4, sha256 = ?5, \
                     sealed_for = ?6 WHERE id = ?1 AND stored IS NULL",
                    params![file, name, number(from.size), number(sealed), sha256, from.key],
                )? > 0)
                });
            if !matches!(filled, Ok(true)) {
                copy.release();
            }
            filled
        })
        .await
    }
}

#[cfg(test)]
mod tests;
