//! Messages the user deleted for good: gone from the list at once, and from the server only after it
//! has said, just before, that they are still where the user saw them.
//!
//! **What must never happen** is deleting a message the user wanted. So the question names exact
//! messages ([`Deletion`]), and only those are deleted, however many come in before the answer; one that was
//! moved since the question stays; and one that was taken out of Deleted Items elsewhere (on a
//! telephone, while this computer was offline) comes back here instead of being destroyed there.

use my_mail_model::{FailureReason, FolderName, MessageId, Timestamp};
use rusqlite::params;

use super::value::Value;
use super::{Touched, overlay, steps};
use crate::StoreError;
use crate::db::Db;

/// Exactly what will be deleted when the user says yes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Deletion {
    /// Each message, and the folder it was shown in.
    pub(crate) messages: Vec<(i64, i64)>,
    /// The folders, those inside others first.
    pub(crate) folders: Vec<i64>,
    /// The name of the folder it is about.
    pub(crate) folder: Option<FolderName>,
    pub(crate) whole_folder: bool,
}

impl Deletion {
    /// How many messages it is.
    #[must_use]
    pub fn messages(&self) -> u32 {
        u32::try_from(self.messages.len()).unwrap_or(u32::MAX)
    }

    /// Whether there is nothing to delete.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty() && self.folders.is_empty()
    }

    /// The folder that is emptied or deleted, when it is about one.
    #[must_use]
    pub fn folder(&self) -> Option<&FolderName> {
        self.folder.as_ref()
    }

    /// Whether the folder itself goes too.
    #[must_use]
    pub fn whole_folder(&self) -> bool {
        self.whole_folder
    }
}

/// Whether the user deleted `server_id` for good and the server has it, as it says, in `folder`,
/// which is one of the places the user knew it in.
pub(crate) fn covers(
    db: Db<'_>,
    account: &str,
    server_id: &str,
    folder: i64,
) -> Result<bool, StoreError> {
    db.exists(
        "SELECT 1 FROM message_deletions WHERE account_id = ?1 AND server_id = ?2 \
         AND (was_in = ?3 OR shown_in = ?3)",
        params![account, server_id, folder],
    )
}

/// As [`covers`]; and when the server has the message anywhere else, somebody took it out: it is
/// not deleted any more.
pub(crate) fn covers_or_ends(
    db: Db<'_>,
    account: &str,
    server_id: &str,
    folder: i64,
) -> Result<bool, StoreError> {
    if covers(db, account, server_id, folder)? {
        return Ok(true);
    }
    end(
        db,
        account,
        server_id,
        Some((FailureReason::MovedElsewhere, None)),
    )?;
    Ok(false)
}

/// The deletion of `server_id` is over: it was done, or it failed for `why`.
pub(crate) fn end(
    db: Db<'_>,
    account: &str,
    server_id: &str,
    why: Option<(FailureReason, Option<&str>)>,
) -> Result<(), StoreError> {
    let step: Option<i64> = db.first(
        "DELETE FROM message_deletions WHERE account_id = ?1 AND server_id = ?2 RETURNING step_id",
        [account, server_id],
        |row| row.get(0),
    )?;
    if let (Some(step), Some((reason, details))) = (step, why) {
        steps::fail_deletion(db, step, account, server_id, reason, details)?;
    }
    Ok(())
}

/// Deletes what `deletion` names, for step `step`: every message that is still shown where it was.
/// Answers how many.
pub(crate) fn delete(
    db: Db<'_>,
    deletion: &Deletion,
    step: i64,
    touched: &mut Touched,
) -> Result<u32, StoreError> {
    db.connection
        .execute_batch(
            "CREATE TEMP TABLE IF NOT EXISTS deleting (id INTEGER PRIMARY KEY, shown_in INTEGER) \
             STRICT; DELETE FROM deleting;",
        )
        .map_err(|error| StoreError::from_sqlite(db.path, error))?;
    for (id, shown_in) in &deletion.messages {
        db.run(
            "INSERT OR IGNORE INTO deleting (id, shown_in) VALUES (?1, ?2)",
            [id, shown_in],
        )?;
    }
    // What was moved away since the question is not what the user said yes to.
    db.run(
        "DELETE FROM deleting WHERE NOT EXISTS (SELECT 1 FROM messages AS m \
         WHERE m.id = deleting.id AND m.folder_id = deleting.shown_in)",
        [],
    )?;
    let accounts = db.all(
        "SELECT DISTINCT account_id FROM messages WHERE id IN (SELECT id FROM deleting)",
        [],
        |row| row.get::<_, String>(0),
    )?;
    db.run(
        "INSERT INTO step_changes (step_id, message_id, field, account_id, server_id, was, became) \
         SELECT ?1, m.id, ?2, m.account_id, m.server_id, ?3, ?3 \
         FROM deleting AS d JOIN messages AS m ON m.id = d.id WHERE true \
         ON CONFLICT (step_id, message_id, field) DO UPDATE SET became = excluded.became",
        params![step, Value::Gone.field().column(), Value::Gone.write()],
    )?;
    db.run(
        &format!(
            "INSERT INTO message_deletions (account_id, server_id, was_in, shown_in, step_id) \
             SELECT m.account_id, m.server_id, {}, d.shown_in, ?1 \
             FROM deleting AS d JOIN messages AS m ON m.id = d.id WHERE true \
             ON CONFLICT DO UPDATE SET was_in = excluded.was_in, shown_in = excluded.shown_in, \
             step_id = excluded.step_id, tries = 0, retry_at = NULL",
            overlay::SERVER_FOLDER
        ),
        [step],
    )?;
    db.run(
        "DELETE FROM snoozes WHERE (account_id, server_id) IN (SELECT m.account_id, m.server_id \
         FROM deleting AS d JOIN messages AS m ON m.id = d.id)",
        [],
    )?;
    let gone = db.all(
        "DELETE FROM messages WHERE id IN (SELECT id FROM deleting) RETURNING id",
        [],
        |row| row.get::<_, i64>(0),
    )?;
    let deleted = u32::try_from(gone.len()).unwrap_or(u32::MAX);
    touched
        .removed
        .extend(gone.into_iter().filter_map(MessageId::from_raw));
    for folder in &deletion.folders {
        super::organise::delete_folder_forever(db, *folder, step, touched)?;
    }
    for account in accounts {
        touched.account(&account);
    }
    Ok(deleted)
}

/// A message to be deleted for good on the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeletionWork {
    /// The server's id of it.
    pub server_id: my_mail_model::ServerId,
    /// The folders it may be in for that: where the server had it and where the user saw it. In any other
    /// it was taken out, and is not to be deleted.
    pub folders: Vec<my_mail_model::ServerId>,
}

/// The deletions of `account` that can be sent now, at most `limit`.
pub(crate) fn work(
    db: Db<'_>,
    account: &str,
    now: Timestamp,
    limit: i64,
) -> Result<Vec<DeletionWork>, StoreError> {
    let rows = db.all(
        "SELECT server_id, was_in, shown_in FROM message_deletions \
         WHERE account_id = ?1 AND (retry_at IS NULL OR retry_at <= ?2) \
         ORDER BY step_id, server_id LIMIT ?3",
        params![account, now.unix_millis(), limit],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<i64>>(1)?,
                row.get::<_, i64>(2)?,
            ))
        },
    )?;
    let mut work = Vec::with_capacity(rows.len());
    for (server_id, was_in, shown_in) in rows {
        let mut folders = Vec::new();
        for folder in was_in.into_iter().chain([shown_in]) {
            let id: Option<String> = db.first(
                "SELECT server_id FROM folders WHERE id = ?1",
                [folder],
                |row| row.get(0),
            )?;
            if let Some(id) = id.and_then(|id| id.parse().ok())
                && !folders.contains(&id)
            {
                folders.push(id);
            }
        }
        work.push(DeletionWork {
            server_id: server_id
                .parse()
                .map_err(|_| db.invalid("message_deletions", "server_id"))?,
            folders,
        });
    }
    Ok(work)
}

/// Puts off the deletion of `server_id` after the server failed to say where it is. This does not
/// count against it.
pub(crate) fn put_off_unknown(
    db: Db<'_>,
    account: &str,
    server_id: &str,
    now: Timestamp,
) -> Result<(), StoreError> {
    let at = now
        .unix_millis()
        .saturating_add(super::queue::FIRST_WAIT_MILLIS * 4);
    db.run(
        "UPDATE message_deletions SET retry_at = ?3 WHERE account_id = ?1 AND server_id = ?2",
        params![account, server_id, at],
    )?;
    Ok(())
}

/// Puts off the deletion of `server_id` after the server failed; `false` when it has failed too often.
pub(crate) fn put_off(
    db: Db<'_>,
    account: &str,
    server_id: &str,
    now: Timestamp,
) -> Result<bool, StoreError> {
    let tries: Option<i64> = db.first(
        "UPDATE message_deletions SET tries = tries + 1 \
         WHERE account_id = ?1 AND server_id = ?2 RETURNING tries",
        [account, server_id],
        |row| row.get(0),
    )?;
    let Some(retry_at) = tries.and_then(|tries| super::queue::retry_at(tries, now)) else {
        return Ok(false);
    };
    db.run(
        "UPDATE message_deletions SET retry_at = ?3 WHERE account_id = ?1 AND server_id = ?2",
        params![account, server_id, retry_at.unix_millis()],
    )?;
    Ok(true)
}
