//! What is kept of each account's automatic replies: how they were when they were read last, for
//! the page without a connection; what the user changed and did not save; and what "Turn off"
//! turned off, so that Undo gives back the same.
//!
//! The caller writes the values (JSON) and reads them back; here they are text.

use std::fmt;

use my_mail_model::{AccountId, Timestamp};
use rusqlite::params;

use crate::accounts::durably;
use crate::db::Db;
use crate::{Store, StoreError};

/// What is kept of an account's automatic replies. `Debug` shows only what there is.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct KeptReplies {
    /// How they were, and when that was read.
    pub known: Option<(String, Timestamp)>,
    /// What was changed and not saved.
    pub unsaved: Option<String>,
    /// What was turned off and can be turned on again.
    pub turned_off: Option<String>,
}

impl fmt::Debug for KeptReplies {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeptReplies")
            .field("read_at", &self.known.as_ref().map(|(_, at)| at))
            .field("unsaved", &self.unsaved.is_some())
            .field("turned_off", &self.turned_off.is_some())
            .finish()
    }
}

impl Store {
    /// What is kept of the automatic replies of every account that has some.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn kept_replies(&self) -> Result<Vec<(AccountId, KeptReplies)>, StoreError> {
        self.call(|connection, path| {
            let db = Db::new(connection, path);
            db.all(
                "SELECT account_id, known, read_at, unsaved, turned_off FROM automatic_replies",
                [],
                |row| {
                    let known: Option<String> = row.get(1)?;
                    let read_at: Option<i64> = row.get(2)?;
                    Ok((
                        row.get::<_, String>(0)?,
                        KeptReplies {
                            known: known.zip(read_at.map(Timestamp::from_unix_millis)),
                            unsaved: row.get(3)?,
                            turned_off: row.get(4)?,
                        },
                    ))
                },
            )?
            .into_iter()
            .map(|(id, kept)| {
                let id = id
                    .parse()
                    .map_err(|_| db.invalid("automatic_replies", "account_id"))?;
                Ok((id, kept))
            })
            .collect()
        })
        .await
    }

    /// Keeps `kept` in place of what was kept for `account`.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] when there is no such account, and the write errors of
    /// [`Store::add_account`].
    pub async fn keep_replies(
        &self,
        account: AccountId,
        kept: KeptReplies,
    ) -> Result<(), StoreError> {
        self.call(move |connection, path| {
            durably(connection, path, |connection| {
                let (known, read_at) = kept.known.unzip();
                let written = Db::new(connection, path).run(
                    "INSERT INTO automatic_replies (account_id, known, read_at, unsaved, turned_off) \
                     SELECT id, ?2, ?3, ?4, ?5 FROM accounts WHERE id = ?1 \
                     ON CONFLICT (account_id) DO UPDATE SET known = excluded.known, \
                     read_at = excluded.read_at, unsaved = excluded.unsaved, \
                     turned_off = excluded.turned_off",
                    params![
                        account.to_string(),
                        known,
                        read_at.map(Timestamp::unix_millis),
                        kept.unsaved,
                        kept.turned_off
                    ],
                )?;
                if written == 0 {
                    return Err(StoreError::NotFound { id: account });
                }
                Ok(())
            })
        })
        .await
    }
}
