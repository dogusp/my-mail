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

/// What was searched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Searched {
    /// The mail.
    Mail,
    /// The events of the calendars.
    Events,
}

impl Searched {
    const fn table(self) -> &'static str {
        match self {
            Self::Mail => "recent_searches",
            Self::Events => "recent_event_searches",
        }
    }
}

impl Store {
    /// The last searches, the newest first; at most [`MAX_RECENT`].
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn recent_searches(&self, of: Searched) -> Result<Vec<String>, StoreError> {
        self.call(move |connection, path| list(Db::new(connection, path), of))
            .await
    }

    /// Keeps a search as the newest one, and returns them all. One that is there already moves to the
    /// front, however its letters and spaces were typed.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn remember_search(
        &self,
        of: Searched,
        text: String,
    ) -> Result<Vec<String>, StoreError> {
        self.call(move |connection, path| {
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            let transaction = begin(connection, path)?;
            let (db, table) = (Db::new(&transaction, path), of.table());
            if !text.is_empty() && text.chars().count() <= MAX_CHARS {
                let same = text.to_lowercase();
                for known in list(db, of)? {
                    if known.to_lowercase() == same {
                        db.run(&format!("DELETE FROM {table} WHERE text = ?1"), [known])?;
                    }
                }
                // After all others, also when the clock was set back.
                db.run(
                    &format!(
                        "INSERT INTO {table} (text, used_at) VALUES (?1, \
                         max(?2, (SELECT coalesce(max(used_at), 0) + 1 FROM {table})))"
                    ),
                    params![text, Timestamp::now().unix_millis()],
                )?;
                db.run(
                    &format!(
                        "DELETE FROM {table} WHERE text NOT IN \
                         (SELECT text FROM {table} ORDER BY used_at DESC LIMIT ?1)"
                    ),
                    [i64::try_from(MAX_RECENT).unwrap_or(i64::MAX)],
                )?;
            }
            let all = list(db, of)?;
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
    pub async fn forget_searches(
        &self,
        of: Searched,
        only: Option<String>,
    ) -> Result<Vec<String>, StoreError> {
        self.call(move |connection, path| {
            let (db, table) = (Db::new(connection, path), of.table());
            match only {
                Some(text) => db.run(&format!("DELETE FROM {table} WHERE text = ?1"), [text])?,
                None => db.run(&format!("DELETE FROM {table}"), [])?,
            };
            list(db, of)
        })
        .await
    }
}

fn list(db: Db<'_>, of: Searched) -> Result<Vec<String>, StoreError> {
    db.all(
        &format!("SELECT text FROM {} ORDER BY used_at DESC", of.table()),
        [],
        |row| row.get(0),
    )
}
