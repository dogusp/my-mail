//! The room the texts and files of mail take on this computer: how much, giving it back ("Free up
//! space"), and what is still to be fetched so that newer mail opens without a connection.

use std::sync::Arc;

use my_mail_model::{AccountId, MessageId, ServerId, Timestamp};
use rusqlite::params;

use crate::bodies::{MONTH, TIDY_CHUNK, begin, remove_files, sweep_all, total};
use crate::db::Db;
use crate::{Store, StoreError};

/// Something of a message that is not here yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToFetch {
    /// Its text, with the list of its attachments.
    Body(MessageId),
    /// The files whose content is missing; its text is here.
    Files(MessageId, Vec<ServerId>),
}

impl ToFetch {
    /// The message.
    #[must_use]
    pub const fn message(&self) -> MessageId {
        match self {
            Self::Body(message) | Self::Files(message, _) => *message,
        }
    }
}

/// From when mail is kept for `months` (`None`: from ever), in Unix milliseconds.
fn since(now: i64, months: Option<u32>) -> i64 {
    months.map_or(i64::MIN, |months| {
        now.saturating_sub(i64::from(months).saturating_mul(MONTH))
    })
}

impl Store {
    /// How many bytes of texts and files are kept for each account, in the accounts' order. What two
    /// accounts share counts for both.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn space(&self) -> Result<Vec<(AccountId, u64)>, StoreError> {
        self.call(|connection, path| {
            let db = Db::new(connection, path);
            db.all(
                "SELECT a.id, (SELECT coalesce(sum(c.size), 0) FROM contents c WHERE c.hash IN (
                     SELECT b.content FROM message_bodies b JOIN messages m ON m.id = b.message_id
                         WHERE m.account_id = a.id
                     UNION SELECT s.content FROM message_sources s JOIN messages m ON m.id = s.message_id
                         WHERE m.account_id = a.id
                     UNION SELECT p.content FROM message_attachments p
                         JOIN messages m ON m.id = p.message_id
                         WHERE m.account_id = a.id AND p.content IS NOT NULL))
                 FROM accounts a WHERE a.removal_pending = 0 ORDER BY a.position",
                [],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
            )?
            .into_iter()
            .map(|(id, bytes)| {
                let id = id.parse().map_err(|_| db.invalid("accounts", "id"))?;
                Ok((id, u64::try_from(bytes).unwrap_or(0)))
            })
            .collect()
        })
        .await
    }

    /// Removes every text and file that is kept, not the messages; how many bytes that gave back.
    /// From then on only mail that came later is fetched ahead ([`Store::to_fetch_ahead`]), until
    /// [`Store::fetch_ahead_again`].
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn free_up(&self) -> Result<u64, StoreError> {
        let now = Timestamp::now().unix_millis();
        self.call(move |connection, path| {
            Db::new(connection, path).run(
                "INSERT INTO space_freed (id, freed_at) VALUES (1, ?1) \
                 ON CONFLICT (id) DO UPDATE SET freed_at = excluded.freed_at",
                [now],
            )
        })
        .await?;
        let mut freed = 0_u64;
        loop {
            // In pieces, so that lists are served in between.
            let contents = Arc::clone(self.contents());
            let (dropped, bytes) = self
                .call(move |connection, path| {
                    let transaction = begin(connection, path)?;
                    let db = Db::new(&transaction, path);
                    let before = total(db)?;
                    let dropped = db.run(
                        "DELETE FROM message_bodies WHERE message_id IN \
                         (SELECT message_id FROM message_bodies LIMIT ?1)",
                        [i64::try_from(TIDY_CHUNK).unwrap_or(i64::MAX)],
                    )?;
                    let hashes = sweep_all(db)?;
                    let bytes = before.saturating_sub(total(db)?);
                    transaction
                        .commit()
                        .map_err(|error| StoreError::from_sqlite(path, error))?;
                    remove_files(&contents, &hashes);
                    Ok((dropped, bytes))
                })
                .await?;
            freed = freed.saturating_add(bytes);
            if dropped < TIDY_CHUNK {
                return Ok(freed);
            }
        }
    }

    /// Mail from before "Free up space" is fetched ahead again: a time to keep was chosen.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn fetch_ahead_again(&self) -> Result<(), StoreError> {
        self.call(|connection, path| {
            Db::new(connection, path).run("DELETE FROM space_freed", [])?;
            Ok(())
        })
        .await
    }

    /// Whether "Free up space" still leaves mail of the last `months` (`None`: any mail) to be fetched
    /// only when it is opened ([`Store::free_up`]).
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn freed_within(&self, months: Option<u32>) -> Result<bool, StoreError> {
        let since = since(Timestamp::now().unix_millis(), months);
        self.call(move |connection, path| {
            let db = Db::new(connection, path);
            let freed: Option<i64> =
                db.first("SELECT freed_at FROM space_freed", [], |row| row.get(0))?;
            Ok(freed.is_some_and(|freed| freed > since))
        })
        .await
    }

    /// What is not here yet of the mail of `account` from the last `months` (`None`: all of it), at
    /// most `limit` messages, the newest first and only older ones than `before`, the place of the
    /// last one looked at. Junk and what was deleted are left out: few open them, and junk is not
    /// worth its room.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn to_fetch_ahead(
        &self,
        account: AccountId,
        months: Option<u32>,
        before: Option<(Timestamp, MessageId)>,
        limit: usize,
    ) -> Result<Vec<(Timestamp, ToFetch)>, StoreError> {
        let now = Timestamp::now().unix_millis();
        self.call(move |connection, path| {
            let db = Db::new(connection, path);
            let since = since(now, months);
            let freed: Option<i64> =
                db.first("SELECT freed_at FROM space_freed", [], |row| row.get(0))?;
            let (at, id) = before.map_or((i64::MAX, i64::MAX), |(at, id)| {
                (at.unix_millis(), id.raw())
            });
            let found: Vec<(i64, i64, bool)> = db.all(
                "SELECT m.received_at, m.id, EXISTS (SELECT 1 FROM message_bodies b \
                     WHERE b.message_id = m.id AND b.revision = m.body_revision) AS has_body \
                 FROM messages m WHERE m.folder_id IN (SELECT f.id FROM folders f \
                     WHERE f.account_id = ?1 AND f.role NOT IN ('deleted_items', 'junk_email')) \
                 AND m.received_at >= ?2 AND (m.received_at, m.id) < (?3, ?4) \
                 AND m.server_id NOT LIKE 'my-mail:draft:%' \
                 AND (NOT has_body OR EXISTS (SELECT 1 FROM message_attachments p \
                     WHERE p.message_id = m.id AND p.kind = 0 AND p.content IS NULL)) \
                 ORDER BY m.received_at DESC, m.id DESC LIMIT ?5",
                params![
                    account.to_string(),
                    since.max(freed.unwrap_or(i64::MIN)),
                    at,
                    id,
                    i64::try_from(limit).unwrap_or(i64::MAX)
                ],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?;
            let mut all = Vec::with_capacity(found.len());
            for (received_at, id, has_body) in found {
                let message =
                    MessageId::from_raw(id).ok_or_else(|| db.invalid("messages", "id"))?;
                let what = if has_body {
                    let files: Vec<String> = db.all(
                        "SELECT server_id FROM message_attachments WHERE message_id = ?1 \
                         AND kind = 0 AND content IS NULL ORDER BY position",
                        [id],
                        |row| row.get(0),
                    )?;
                    let files = files
                        .iter()
                        .map(|id| id.parse())
                        .collect::<Result<_, _>>()
                        .map_err(|_| db.invalid("message_attachments", "server_id"))?;
                    ToFetch::Files(message, files)
                } else {
                    ToFetch::Body(message)
                };
                all.push((Timestamp::from_unix_millis(received_at), what));
            }
            Ok(all)
        })
        .await
    }
}
