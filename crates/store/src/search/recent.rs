//! The searches the user made before. They are kept in the database on this computer and nowhere
//! else, and what was searched for never reaches a log.

use my_mail_model::Timestamp;
use rusqlite::params;

use crate::bodies::begin;
use crate::db::Db;
use crate::{Store, StoreError};

/// How many are kept (DESIGN §3.16).
pub const MAX_RECENT: usize = 8;

/// A longer one is not kept: it was pasted, not typed, and nobody picks it from a list.
const MAX_CHARS: usize = 256;

impl Store {
    /// The last searches, the newest first; at most [`MAX_RECENT`].
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn recent_searches(&self) -> Result<Vec<String>, StoreError> {
        self.call(|connection, path| list(Db::new(connection, path)))
            .await
    }

    /// Keeps a search as the newest one, and returns them all. One that is there already moves to the
    /// front, however its letters and spaces were typed.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn remember_search(&self, text: String) -> Result<Vec<String>, StoreError> {
        self.call(move |connection, path| {
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            let transaction = begin(connection, path)?;
            let db = Db::new(&transaction, path);
            if !text.is_empty() && text.chars().count() <= MAX_CHARS {
                let same = text.to_lowercase();
                for known in list(db)? {
                    if known.to_lowercase() == same {
                        db.run("DELETE FROM recent_searches WHERE text = ?1", [known])?;
                    }
                }
                // After all others, also when the clock was set back.
                db.run(
                    "INSERT INTO recent_searches (text, used_at) VALUES (?1, \
                     max(?2, (SELECT coalesce(max(used_at), 0) + 1 FROM recent_searches)))",
                    params![text, Timestamp::now().unix_millis()],
                )?;
                db.run(
                    "DELETE FROM recent_searches WHERE text NOT IN \
                     (SELECT text FROM recent_searches ORDER BY used_at DESC LIMIT ?1)",
                    [i64::try_from(MAX_RECENT).unwrap_or(i64::MAX)],
                )?;
            }
            let all = list(db)?;
            transaction
                .commit()
                .map_err(|error| StoreError::from_sqlite(path, error))?;
            Ok(all)
        })
        .await
    }

    /// Forgets a search, or all of them, and returns what is left.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn forget_searches(&self, only: Option<String>) -> Result<Vec<String>, StoreError> {
        self.call(move |connection, path| {
            let db = Db::new(connection, path);
            match only {
                Some(text) => db.run("DELETE FROM recent_searches WHERE text = ?1", [text])?,
                None => db.run("DELETE FROM recent_searches", [])?,
            };
            list(db)
        })
        .await
    }
}

fn list(db: Db<'_>) -> Result<Vec<String>, StoreError> {
    db.all(
        "SELECT text FROM recent_searches ORDER BY used_at DESC",
        [],
        |row| row.get(0),
    )
}
