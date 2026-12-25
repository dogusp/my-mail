//! The texts of encrypted messages that were opened, for searching: "Find encrypted mail by its text" (DESIGN §3.41).
//!
//! - **Off at first, and then nothing of them is here**: [`Store::keep_opened_text`] writes nothing unless the user switched it on. The index
//!   and what a search shows have their words from this table alone, so without it they have none.
//! - **A text goes with its message's body**: with the message, the account, and when the time mail is kept on this computer is over.
//! - **It goes with its key** ([`Store::forget_opened_texts_of`]): what can't be opened any more isn't found by its words either.
//! - **Switched off** ([`Store::forget_opened_texts`]), the texts are gone at once and the words are taken out of the file of the index,
//!   where SQLite only marks them as deleted at first. Until that is done it counts as still on; it goes on after a new start.
//! - While texts are kept, everything that is deleted from the database is written over with zeros.

use std::path::Path;
use std::time::Duration;

use my_mail_model::MessageId;
use rusqlite::{Connection, params};

use crate::database::BUSY_TIMEOUT;
use crate::db::Db;
use crate::sealed_drafts::{wipe, write_over};
use crate::writing::lasting;
use crate::{Store, StoreError};

/// The tables, and that a message is indexed again when its text comes or goes; and beside them whom an attached message names in Bcc
/// ([`crate::HiddenPeople`]). Only adds.
///
/// No row in `opened_text_rule`: off.
///
/// A `CHECK` passes when it comes to `NULL` and fails when it comes to 0, and it is asked of every row that is there already. A file that names
/// nobody has `NULL` in both columns: neither has a number without the other.
pub(crate) const SCHEMA: &str = "
    CREATE TABLE opened_text_rule (
        id    INTEGER NOT NULL PRIMARY KEY CHECK (id = 1),
        state TEXT    NOT NULL CHECK (state IN ('kept', 'leaving'))
    ) STRICT;
    CREATE TABLE opened_texts (
        message_id INTEGER NOT NULL PRIMARY KEY REFERENCES message_bodies(message_id) ON DELETE CASCADE,
        key_name   BLOB,
        text       TEXT    NOT NULL
    ) STRICT;
    CREATE INDEX opened_texts_by_key ON opened_texts (key_name);
    CREATE TRIGGER opened_texts_search_added AFTER INSERT ON opened_texts BEGIN
        INSERT INTO search_queue (message_id, received_at)
            SELECT id, received_at FROM messages WHERE id = new.message_id
            ON CONFLICT (message_id) DO UPDATE SET news = news + 1;
    END;
    CREATE TRIGGER opened_texts_search_gone AFTER DELETE ON opened_texts BEGIN
        INSERT INTO search_queue (message_id, received_at)
            SELECT id, received_at FROM messages WHERE id = old.message_id
            ON CONFLICT (message_id) DO UPDATE SET news = news + 1;
    END;
    ALTER TABLE draft_files ADD COLUMN hidden TEXT CHECK (hidden IN ('asks', 'asks_signed', 'left_in', 'taken_out'));
    ALTER TABLE draft_files ADD COLUMN hidden_count INTEGER
        CHECK (CASE WHEN hidden IS NULL THEN hidden_count IS NULL ELSE hidden_count IS NOT NULL AND hidden_count > 0 END);";

/// How many pages of the index are worked on at a time while words are taken out of it: others are served in between.
const PAGES: u16 = 500;

/// How often the log is tried to be emptied when it is switched off, and how long after each other.
const WIPES: u32 = 20;
const BETWEEN_WIPES: Duration = Duration::from_millis(100);

/// How long one such try waits for whoever reads from the log. Nothing else is written or read meanwhile.
const WIPE_WAIT: Duration = Duration::from_millis(250);

/// Whether the texts of encrypted messages are kept for searching.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OpenedTexts {
    /// They aren't.
    #[default]
    NotKept,
    /// They are, of each message that is opened.
    Kept,
    /// It was switched off, and not every word is out of the index yet.
    Leaving,
}

fn state(db: Db<'_>) -> Result<OpenedTexts, StoreError> {
    let state: Option<String> =
        db.first("SELECT state FROM opened_text_rule", [], |row| row.get(0))?;
    match state.as_deref() {
        None => Ok(OpenedTexts::NotKept),
        Some("kept") => Ok(OpenedTexts::Kept),
        Some("leaving") => Ok(OpenedTexts::Leaving),
        Some(_) => Err(db.invalid("opened_text_rule", "state")),
    }
}

/// Has what is deleted from now on be written over, or not: as the texts that are kept need it.
pub(crate) fn write_over_as_needed(connection: &Connection, path: &Path) -> Result<(), StoreError> {
    let is_needed = state(Db::new(connection, path))? != OpenedTexts::NotKept;
    write_over(connection, is_needed).map_err(|error| StoreError::from_sqlite(path, error))
}

/// Takes the texts `which` out, and their messages out of the index. They are indexed again without them.
fn take_out(
    db: Db<'_>,
    which: &str,
    params: impl rusqlite::Params + Copy,
) -> Result<(), StoreError> {
    let of_them = format!("message_id IN (SELECT message_id FROM opened_texts WHERE {which})");
    db.run(
        &format!("DELETE FROM search_documents WHERE {of_them}"),
        params,
    )?;
    db.run(
        &format!("DELETE FROM search_prints WHERE {of_them}"),
        params,
    )?;
    db.run(&format!("DELETE FROM opened_texts WHERE {which}"), params)?;
    Ok(())
}

/// Empties the log, but doesn't hold everybody up for it. Whether it is empty.
fn wipe_soon(connection: &Connection, path: &Path) -> Result<bool, StoreError> {
    let waits = |time| {
        let set = connection.busy_timeout(time);
        set.map_err(|error| StoreError::from_sqlite(path, error))
    };
    waits(WIPE_WAIT)?;
    let is_empty = wipe(connection);
    waits(BUSY_TIMEOUT)?;
    Ok(is_empty)
}

impl Store {
    /// Whether the texts of encrypted messages are kept for searching.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn opened_texts(&self) -> Result<OpenedTexts, StoreError> {
        self.call(|connection, path| state(Db::new(connection, path)))
            .await
    }

    /// Switches it on: from now on the text of each encrypted message that is opened is kept.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn keep_opened_texts(&self) -> Result<(), StoreError> {
        self.call(|connection, path| {
            // Before the first text is there.
            write_over(connection, true).map_err(|error| StoreError::from_sqlite(path, error))?;
            let kept = lasting(connection, path, |db| {
                db.run(
                    "INSERT OR REPLACE INTO opened_text_rule (id, state) VALUES (1, 'kept')",
                    [],
                )
            });
            if kept.is_err() {
                write_over_as_needed(connection, path)?;
            }
            kept.map(|_| ())
        })
        .await
    }

    /// Keeps the text of the message `id`, which the key named `key` opened. Without a name it goes with any key. Whether it is
    /// kept: not unless the user wants it, and not without the message's body.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn keep_opened_text(
        &self,
        id: MessageId,
        key: Option<Vec<u8>>,
        text: String,
    ) -> Result<bool, StoreError> {
        self.call(move |connection, path| {
            let transaction = crate::bodies::begin(connection, path)?;
            let db = Db::new(&transaction, path);
            let has_body = "SELECT 1 FROM message_bodies WHERE message_id = ?1";
            if state(db)? != OpenedTexts::Kept || !db.exists(has_body, [id.raw()])? {
                return Ok(false);
            }
            let is_there = db.exists(
                "SELECT 1 FROM opened_texts WHERE message_id = ?1 AND key_name IS ?2 AND text = ?3",
                params![id.raw(), key, text],
            )?;
            if !is_there {
                let gone = "DELETE FROM opened_texts WHERE message_id = ?1";
                db.run(gone, [id.raw()])?;
                write(db, id, &Inside { key, text })?;
            }
            transaction
                .commit()
                .map_err(|error| StoreError::from_sqlite(path, error))?;
            Ok(true)
        })
        .await
    }

    /// Switches it off. The texts are gone with the first step; it is over when none of their words is in the database's file any more, and
    /// until then [`opened_texts`](Self::opened_texts) is [`OpenedTexts::Leaving`]. After an error, or when it was cut off, it is
    /// called again.
    ///
    /// # Errors
    ///
    /// [`StoreError::Busy`] when somebody reads from the database's log all the while, so that the words may still be in it; and the write
    /// errors of [`Store::add_account`], such as a full disk.
    pub async fn forget_opened_texts(&self) -> Result<(), StoreError> {
        let is_off = self
            .call(|connection, path| {
                if state(Db::new(connection, path))? == OpenedTexts::NotKept {
                    return Ok(true);
                }
                write_over(connection, true)
                    .map_err(|error| StoreError::from_sqlite(path, error))?;
                lasting(connection, path, |db| {
                    db.run("UPDATE opened_text_rule SET state = 'leaving'", [])?;
                    take_out(db, "true", [])
                })?;
                Ok(false)
            })
            .await?;
        if is_off {
            return Ok(());
        }
        while self
            .call(|connection, path| {
                my_mail_search::tidy(connection, PAGES)
                    .map_err(|error| crate::search::problem(path, error))
            })
            .await?
        {}
        // The log has what the pages were before. A list or a search that reads from it is done in a moment.
        let mut tries = 1;
        while !self.empty_log().await? {
            if tries == WIPES {
                return self
                    .call(|_, path| {
                        Err(StoreError::Busy {
                            path: path.to_path_buf(),
                            source: "the log could not be emptied".into(),
                        })
                    })
                    .await;
            }
            tries += 1;
            tokio::time::sleep(BETWEEN_WIPES).await;
        }
        self.call(|connection, path| {
            lasting(connection, path, |db| {
                // Somebody may have switched it on again meanwhile.
                db.run("DELETE FROM opened_text_rule WHERE state = 'leaving'", [])
            })?;
            write_over_as_needed(connection, path)
        })
        .await
    }

    /// Empties the database's log, which has the pages as they were before the last changes, and so words that were deleted since. Whether it
    /// is empty: not while somebody else reads from it.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn empty_log(&self) -> Result<bool, StoreError> {
        self.call(|connection, path| wipe_soon(connection, path))
            .await
    }

    /// Takes out the texts that the key named `key` opened, and those of which nobody knows for certain which keys did.
    /// [`Store::tidy_index`] takes their words out of the file of the index, and [`Store::empty_log`] out of the log after that.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn forget_opened_texts_of(&self, key: Vec<u8>) -> Result<(), StoreError> {
        self.call(move |connection, path| {
            lasting(connection, path, |db| {
                take_out(db, "key_name IS NULL OR key_name = ?1", [&key])
            })?;
            wipe(connection);
            Ok(())
        })
        .await
    }
}

/// What is kept of a message that was opened.
pub(crate) struct Inside {
    key: Option<Vec<u8>>,
    text: String,
}

pub(crate) fn write(db: Db<'_>, id: MessageId, inside: &Inside) -> Result<(), StoreError> {
    db.run(
        "INSERT INTO opened_texts (message_id, key_name, text) VALUES (?1, ?2, ?3)",
        params![id.raw(), inside.key, inside.text],
    )?;
    Ok(())
}

/// What is kept of the message `id`, if what is stored of it now has these sums: of its body, and of the message as it came.
pub(crate) fn of_the_same(
    db: Db<'_>,
    id: MessageId,
    (body, source): ([u8; 32], Option<[u8; 32]>),
) -> Result<Option<Inside>, StoreError> {
    db.first(
        "SELECT t.key_name, t.text FROM opened_texts AS t JOIN message_bodies AS b ON b.message_id = t.message_id \
         WHERE t.message_id = ?1 AND b.content = ?2 \
         AND (SELECT s.content FROM message_sources AS s WHERE s.message_id = t.message_id) IS ?3",
        params![id.raw(), body, source],
        |row| {
            Ok(Inside {
                key: row.get(0)?,
                text: row.get(1)?,
            })
        },
    )
}

/// The text that is kept of the message `id`.
pub(crate) fn text_of(db: Db<'_>, id: i64) -> Result<Option<String>, StoreError> {
    db.first(
        "SELECT text FROM opened_texts WHERE message_id = ?1",
        [id],
        |row| row.get(0),
    )
}
