//! What is kept of messages that are signed or encrypted.
//!
//! - **The message as it came**, still closed, beside its body ([`Store::keep_protected_body`]): so it opens offline, and it goes when the body goes.
//! - **What of it is protected** (`messages.protection`): from the list a sign, after the first look at the bytes what they are.
//! - **What opening it told** ([`Store::note_opened`]): the subject inside, which the list and the search have from then on, and
//!   which of one's keys opened it. **Never its text or its files.** That a subject is shown because the sender signed it, and that it was
//!   hidden, are two things: only a hidden one is to be kept from others.
//! - **The key the user chose** where a message doesn't say for which it is ([`Store::choose_key_for`]), so that they are asked once.

use std::sync::Arc;

use my_mail_model::{MessageId, MessageProtection, Subject};
use rusqlite::params;

use crate::bodies::Keeping;
use crate::contents::Hash;
use crate::db::Db;
use crate::{BodyRevision, KeptBody, Store, StoreError};

/// The tables, and `messages_body_changed` once more: what the server says about a subject that is hidden inside means no other
/// body, and doesn't take the real one out of the list.
pub(crate) const SCHEMA: &str = "
    ALTER TABLE messages ADD COLUMN protection INTEGER CHECK (protection BETWEEN 0 AND 3);
    CREATE TABLE message_sources (
        message_id INTEGER NOT NULL PRIMARY KEY REFERENCES message_bodies(message_id) ON DELETE CASCADE,
        content    BLOB    NOT NULL REFERENCES contents(hash)
    ) STRICT;
    CREATE INDEX message_sources_by_content ON message_sources (content);
    CREATE TRIGGER message_sources_gone AFTER DELETE ON message_sources
        BEGIN
            INSERT OR IGNORE INTO loose_contents (hash) VALUES (old.content);
        END;
    CREATE TABLE opened_messages (
        message_id  INTEGER NOT NULL PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
        key_name    BLOB,
        subject     TEXT,
        subject_key TEXT,
        CHECK ((subject IS NULL) = (subject_key IS NULL))
    ) STRICT;
    CREATE INDEX opened_messages_by_key ON opened_messages (key_name) WHERE key_name IS NOT NULL;
    CREATE TABLE chosen_keys (
        message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
        part       TEXT    NOT NULL,
        key_name   BLOB    NOT NULL,
        PRIMARY KEY (message_id, part)
    ) STRICT, WITHOUT ROWID;
    DROP TRIGGER messages_body_changed;
    CREATE TRIGGER messages_body_changed
        AFTER UPDATE OF subject, preview, has_attachments, is_draft ON messages
        WHEN new.is_draft = 1 OR old.is_draft = 1
            OR (new.subject <> old.subject AND NOT EXISTS (SELECT 1 FROM opened_messages o
                WHERE o.message_id = new.id AND o.subject IS NOT NULL))
            OR new.preview <> old.preview OR new.has_attachments <> old.has_attachments
        BEGIN
            UPDATE messages SET body_revision = body_revision + 1 WHERE id = new.id;
        END;
    CREATE TRIGGER messages_hidden_subject AFTER UPDATE OF subject ON messages
        WHEN EXISTS (SELECT 1 FROM opened_messages o WHERE o.message_id = new.id AND o.subject <> new.subject)
        BEGIN
            UPDATE messages SET (subject, subject_key) =
                (SELECT o.subject, o.subject_key FROM opened_messages o WHERE o.message_id = new.id)
                WHERE id = new.id;
        END;";

/// Whether the subject inside was hidden outside. All that were noted before were: a subject that is only signed was not kept.
pub(crate) const SIGNED_SUBJECT: &str = "
    ALTER TABLE opened_messages ADD COLUMN is_hidden INTEGER NOT NULL DEFAULT 1 CHECK (is_hidden IN (0, 1));";

/// What opening a message told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenedNote {
    /// What of it is protected.
    pub protection: MessageProtection,
    /// Its subject as it stands inside, if that is the one to show: it came encrypted, or a good signature covers it. A server may have
    /// changed the one outside, so from now on that is shown nowhere.
    pub subject: Option<Subject>,
    /// Whether that says something else than what the sender wrote outside, and is to be kept from others.
    pub hides_subject: bool,
    /// Which of one's own keys opened it, if it was encrypted and is open: the key's name.
    pub key: Option<Vec<u8>>,
}

pub(crate) const fn to_column(protection: MessageProtection) -> i64 {
    match protection {
        MessageProtection::None => 0,
        MessageProtection::Signed => 1,
        MessageProtection::Encrypted => 2,
        MessageProtection::Partly => 3,
    }
}

pub(crate) const fn from_column(value: i64) -> Option<MessageProtection> {
    match value {
        0 => Some(MessageProtection::None),
        1 => Some(MessageProtection::Signed),
        2 => Some(MessageProtection::Encrypted),
        3 => Some(MessageProtection::Partly),
        _ => None,
    }
}

impl Store {
    /// As [`keep_body`](Store::keep_body), of a message in which something is signed or encrypted: with all of it as it came. Both
    /// are written or neither.
    ///
    /// # Errors
    ///
    /// As [`Store::keep_body`].
    pub async fn keep_protected_body(
        &self,
        id: MessageId,
        revision: BodyRevision,
        body: Arc<KeptBody>,
        source: Arc<Vec<u8>>,
    ) -> Result<Keeping, StoreError> {
        self.keep_with_source(id, revision, body, Some(source))
            .await
    }

    /// The message `id` as it came, still closed. `None` for one in which nothing is protected, or that isn't here.
    ///
    /// # Errors
    ///
    /// As [`Store::body`].
    pub async fn source(&self, id: MessageId) -> Result<Option<Vec<u8>>, StoreError> {
        let hash = self
            .call(move |connection, path| {
                Db::new(connection, path).first(
                    "SELECT content FROM message_sources WHERE message_id = ?1",
                    [id.raw()],
                    |row| row.get::<_, [u8; 32]>(0),
                )
            })
            .await?;
        match hash {
            Some(hash) => self.read_content(Hash(hash)).await,
            None => Ok(None),
        }
    }

    /// Notes what opening the message `id` told. It holds against whatever the lists of the server say later. Whether a list has to
    /// show something else now.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn note_opened(&self, id: MessageId, note: OpenedNote) -> Result<bool, StoreError> {
        self.call(move |connection, path| {
            let transaction = crate::bodies::begin(connection, path)?;
            let db = Db::new(&transaction, path);
            if !db.exists("SELECT 1 FROM messages WHERE id = ?1", [id.raw()])? {
                return Ok(false);
            }
            let subject = note.subject.as_ref();
            let is_hidden = subject.is_some() && note.hides_subject;
            // That a subject is a hidden one is news too, also when it is the one that stood there.
            let is_told = is_hidden
                && !db.exists(
                    "SELECT 1 FROM opened_messages WHERE message_id = ?1 AND subject IS NOT NULL AND is_hidden = 1",
                    [id.raw()],
                )?;
            // A message that stayed closed this time still has what was learnt before, and what was hidden once stays so.
            db.run(
                "INSERT INTO opened_messages (message_id, key_name, subject, subject_key, is_hidden) \
                 VALUES (?1, ?2, ?3, ?4, ?5) \
                 ON CONFLICT (message_id) DO UPDATE SET key_name = coalesce(excluded.key_name, key_name), \
                 subject = coalesce(excluded.subject, subject), subject_key = coalesce(excluded.subject_key, subject_key), \
                 is_hidden = (is_hidden = 1 AND subject IS NOT NULL) OR excluded.is_hidden = 1",
                params![
                    id.raw(),
                    note.key,
                    subject.map(Subject::as_str),
                    subject.map(Subject::sort_key),
                    is_hidden
                ],
            )?;
            let mut changed = db.run(
                "UPDATE messages SET protection = ?2 WHERE id = ?1 AND protection IS NOT ?2",
                params![id.raw(), to_column(note.protection)],
            )?;
            if let Some(subject) = subject {
                changed += db.run(
                    "UPDATE messages SET subject = ?2, subject_key = ?3 WHERE id = ?1 AND subject <> ?2",
                    params![id.raw(), subject.as_str(), subject.sort_key()],
                )?;
            }
            transaction
                .commit()
                .map_err(|error| StoreError::from_sqlite(path, error))?;
            Ok(is_told || changed > 0)
        })
        .await
    }

    /// Remembers that the key named `key` opens the message `id`, or this `part` of it (empty for all of it).
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn choose_key_for(
        &self,
        id: MessageId,
        part: String,
        key: Vec<u8>,
    ) -> Result<(), StoreError> {
        self.call(move |connection, path| {
            Db::new(connection, path).run(
                "INSERT OR REPLACE INTO chosen_keys (message_id, part, key_name) \
                 SELECT id, ?2, ?3 FROM messages WHERE id = ?1",
                params![id.raw(), part, key],
            )?;
            Ok(())
        })
        .await
    }

    /// The keys that were chosen for the message `id`, each with its part.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn chosen_keys(&self, id: MessageId) -> Result<Vec<(String, Vec<u8>)>, StoreError> {
        self.call(move |connection, path| {
            Db::new(connection, path).all(
                "SELECT part, key_name FROM chosen_keys WHERE message_id = ?1 ORDER BY part",
                [id.raw()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
        })
        .await
    }

    /// How many messages the key named `key` opened, at least: one that was never opened may need it too.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn messages_opened_with(&self, key: Vec<u8>) -> Result<u32, StoreError> {
        self.call(move |connection, path| {
            let count: Option<i64> = Db::new(connection, path).first(
                "SELECT count(*) FROM opened_messages WHERE key_name = ?1",
                [key],
                |row| row.get(0),
            )?;
            Ok(count
                .and_then(|count| u32::try_from(count).ok())
                .unwrap_or(0))
        })
        .await
    }
}

/// Puts the source beside the body that was just written.
pub(crate) fn write_source(db: Db<'_>, id: MessageId, source: Hash) -> Result<(), StoreError> {
    db.run(
        "INSERT INTO message_sources (message_id, content) VALUES (?1, ?2)",
        params![id.raw(), source.0],
    )?;
    Ok(())
}
