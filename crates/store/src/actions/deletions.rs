//! Messages the user deleted for good: gone from the list at once, and from the server only after it
//! has said, just before, that they are still where the user saw them.
//!
//! **What must never happen** is deleting a message the user wanted. So the question names exact
//! messages ([`Deletion`]), and only those are deleted, however many come in before the answer; one that was
//! moved since the question stays; and one that was taken out of Deleted Items elsewhere (on a
//! telephone, while this computer was offline) comes back here instead of being destroyed there.
//!
//! **A folder can be taken out too**, with everything in it, and then the messages are still in the
//! folder the user saw them in. So whatever lay under Deleted Items or Junk Email (its *bin*) when the
//! user was asked has to lie there still: here when the answer comes and on "Try again", and on the
//! server right before it is deleted.
//!
//! **The user's own move can be on its way still**, and then the server has the message where it was before. That place counts
//! too, but only the one it had when the user was asked: one it got after that is somebody else's doing, and
//! no answer was about it. "Try again" is an answer to the old question, so there it never counts.

use std::collections::{BTreeMap, BTreeSet};

use my_mail_model::{FailureReason, FolderId, FolderName, MessageId, ServerId, Timestamp};
use rusqlite::params;

use super::pace::Turn;
use super::value::Value;
use super::{Touched, organise, overlay, snooze, steps};
use crate::StoreError;
use crate::db::Db;

/// Exactly what will be deleted when the user says yes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Deletion {
    /// Each message, and the folder it was shown in.
    messages: Vec<(i64, i64)>,
    /// Where the server had those that the user had moved to that folder and that were not moved there yet.
    had_in: BTreeMap<i64, i64>,
    /// The folders, those inside others first.
    folders: Vec<i64>,
    /// The bin each of these folders lay under; those under none are left out.
    bins: BTreeMap<i64, i64>,
    /// The name of the folder it is about.
    pub(crate) folder: Option<FolderName>,
    pub(crate) whole_folder: bool,
}

impl Deletion {
    /// `messages` (each with the folder it is shown in) and `folders`, as they lie now.
    pub(crate) fn of(
        db: Db<'_>,
        messages: Vec<(i64, i64)>,
        folders: Vec<i64>,
    ) -> Result<Self, StoreError> {
        let shown_in = messages.iter().map(|(_, folder)| *folder);
        let all: BTreeSet<i64> = shown_in.chain(folders.iter().copied()).collect();
        let mut bins = BTreeMap::new();
        for folder in all {
            if let Some(bin) = organise::bin(db, folder)? {
                bins.insert(folder, bin);
            }
        }
        let mut had_in = BTreeMap::new();
        if !messages.is_empty() {
            let asked: BTreeSet<i64> = messages.iter().map(|(id, _)| *id).collect();
            let elsewhere = db.all(
                "SELECT s.message_id, s.folder_id FROM message_shadows AS s \
                 JOIN messages AS m ON m.id = s.message_id WHERE s.folder_id <> m.folder_id",
                [],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
            )?;
            had_in.extend(elsewhere.into_iter().filter(|(id, _)| asked.contains(id)));
        }
        Ok(Self {
            messages,
            had_in,
            folders,
            bins,
            folder: None,
            whole_folder: false,
        })
    }

    /// About the folder `name`: emptied, or the `whole` of it deleted.
    pub(crate) fn about(mut self, name: FolderName, whole: bool) -> Self {
        self.folder = Some(name);
        self.whole_folder = whole;
        self
    }

    /// Our id of the message, when it is only one.
    pub(crate) fn only(&self) -> Option<i64> {
        match self.messages.as_slice() {
            [(id, _)] => Some(*id),
            _ => None,
        }
    }

    /// The folders that have left their bin since the question.
    fn left(&self, db: Db<'_>) -> Result<BTreeSet<i64>, StoreError> {
        let mut left = BTreeSet::new();
        for (&folder, &bin) in &self.bins {
            if organise::bin(db, folder)? != Some(bin) {
                left.insert(folder);
            }
        }
        Ok(left)
    }

    /// The messages that are still here, but not where the user saw them when they were asked: moved
    /// since, also when only a page of another folder says so yet, elsewhere and then back here, or with a folder that left
    /// its bin.
    pub(crate) fn moved(&self, db: Db<'_>) -> Result<Vec<i64>, StoreError> {
        let left = self.left(db)?;
        let mut moved = Vec::new();
        for (id, shown_in) in &self.messages {
            let now: Option<(i64, bool)> = db.first(
                &format!(
                    "SELECT folder_id, {} OR {} FROM messages AS m WHERE id = ?1",
                    overlay::IS_DOUBTED,
                    is_elsewhere("?2")
                ),
                params![id, self.had_in.get(id)],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            if now.is_some_and(|(now_in, is_doubted)| {
                now_in != *shown_in || is_doubted || left.contains(shown_in)
            }) {
                moved.push(*id);
            }
        }
        Ok(moved)
    }

    /// How many messages it is.
    #[must_use]
    pub fn messages(&self) -> u32 {
        u32::try_from(self.messages.len()).unwrap_or(u32::MAX)
    }

    /// Each message, the folder the user saw it in, and the Deleted Items or Junk Email that lay in.
    pub fn seen(&self) -> impl Iterator<Item = (MessageId, FolderId, Option<FolderId>)> {
        self.messages.iter().filter_map(|(id, folder)| {
            let bin = self.bins.get(folder).copied().and_then(FolderId::from_raw);
            Some((MessageId::from_raw(*id)?, FolderId::from_raw(*folder)?, bin))
        })
    }

    /// The folders that go too, and the Deleted Items or Junk Email each lay in.
    pub fn folders(&self) -> impl Iterator<Item = (FolderId, Option<FolderId>)> {
        self.folders.iter().filter_map(|folder| {
            let bin = self.bins.get(folder).copied().and_then(FolderId::from_raw);
            Some((FolderId::from_raw(*folder)?, bin))
        })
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

/// Whether the server has message `m` in another folder than it is shown in, and not in `had_in` either.
fn is_elsewhere(had_in: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM message_shadows AS e WHERE e.message_id = m.id \
         AND e.folder_id <> m.folder_id AND e.folder_id IS NOT {had_in})"
    )
}

/// Whether message `id` is in `folder` here and, as far as is known, on the server.
pub(crate) fn is_in(db: Db<'_>, id: i64, folder: i64) -> Result<bool, StoreError> {
    db.exists(
        &format!(
            "SELECT 1 FROM messages AS m WHERE id = ?1 AND folder_id = ?2 AND NOT {}",
            is_elsewhere("NULL")
        ),
        [id, folder],
    )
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
    let ended: Option<(i64, bool)> = db.first(
        "DELETE FROM message_deletions WHERE account_id = ?1 AND server_id = ?2 \
         RETURNING step_id, was_in IS NOT NULL",
        [account, server_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    match (ended, why) {
        (Some((step, _)), Some((reason, details))) => {
            steps::fail_deletion(db, step, account, server_id, reason, details)?;
        }
        // While nobody knew where it was, it can have gone from under this id only, by a move whose answer was lost: its time waits for
        // it then, unless it is here already.
        (Some((_, true)), None) => {
            db.run(
                "DELETE FROM snoozes WHERE account_id = ?1 AND server_id = ?2",
                [account, server_id],
            )?;
        }
        (Some((_, false)), None) => snooze::offer(db, account, server_id)?,
        (None, _) => {}
    }
    Ok(())
}

/// The deletion of `server_id` is over, and nobody can say what became of the message: its id is no message's any more. The user is told that it
/// was not where they saw it. A time it had waits for it.
pub(crate) fn end_unknown(db: Db<'_>, account: &str, server_id: &str) -> Result<(), StoreError> {
    let why = (FailureReason::MovedElsewhere, None);
    end(db, account, server_id, Some(why))?;
    snooze::offer(db, account, server_id)
}

/// Deletes what `deletion` names, for step `step`: every message that is still shown where it was, and
/// every folder, but none in a folder that has left its bin; the step says so then. Answers how many
/// messages, and whether anything at all.
pub(crate) fn delete(
    db: Db<'_>,
    deletion: &Deletion,
    step: i64,
    touched: &mut Touched,
) -> Result<(u32, bool), StoreError> {
    db.connection
        .execute_batch(
            "CREATE TEMP TABLE IF NOT EXISTS deleting (id INTEGER PRIMARY KEY, shown_in INTEGER, \
             bin INTEGER, had_in INTEGER) STRICT; DELETE FROM deleting;",
        )
        .map_err(|error| StoreError::from_sqlite(db.path, error))?;
    let left = deletion.left(db)?;
    if !left.is_empty() {
        steps::fail(db, step, FailureReason::MovedElsewhere, None)?;
    }
    for (id, shown_in) in &deletion.messages {
        if !left.contains(shown_in) {
            db.run(
                "INSERT OR IGNORE INTO deleting (id, shown_in, bin, had_in) VALUES (?1, ?2, ?3, ?4)",
                params![
                    id,
                    shown_in,
                    deletion.bins.get(shown_in),
                    deletion.had_in.get(id)
                ],
            )?;
        }
    }
    // What was moved away since the question is not what the user said yes to.
    db.run(
        &format!(
            "DELETE FROM deleting WHERE NOT EXISTS (SELECT 1 FROM messages AS m \
             WHERE m.id = deleting.id AND m.folder_id = deleting.shown_in AND NOT ({}) AND NOT {})",
            overlay::IS_DOUBTED,
            is_elsewhere("deleting.had_in")
        ),
        [],
    )?;
    let accounts = db.all(
        "SELECT DISTINCT account_id FROM messages WHERE id IN (SELECT id FROM deleting)",
        [],
        |row| row.get::<_, String>(0),
    )?;
    db.run(
        "INSERT INTO step_changes (step_id, message_id, field, account_id, server_id, was, became, \
         seen_in, seen_bin) \
         SELECT ?1, m.id, ?2, m.account_id, m.server_id, ?3, ?3, d.shown_in, d.bin \
         FROM deleting AS d JOIN messages AS m ON m.id = d.id WHERE true \
         ON CONFLICT (step_id, message_id, field) DO UPDATE SET became = excluded.became, \
         seen_in = excluded.seen_in, seen_bin = excluded.seen_bin",
        params![step, Value::Gone.field().column(), Value::Gone.write()],
    )?;
    // Where the server had it counts too, when the user's own move away from there was never sent.
    // Once it was, a message that is there may have been put back by somebody: nobody can say.
    db.run(
        &format!(
            "INSERT INTO message_deletions (account_id, server_id, was_in, shown_in, bin, step_id, \
             internet_id, received_at, size) \
             SELECT m.account_id, m.server_id, CASE WHEN EXISTS (SELECT 1 FROM message_shadows AS u \
             WHERE u.message_id = m.id AND u.unsure = 1) THEN NULL ELSE {} END, d.shown_in, d.bin, ?1, \
             m.internet_id, coalesce(m.arrived_at, m.received_at), m.size \
             FROM deleting AS d JOIN messages AS m ON m.id = d.id WHERE true \
             ON CONFLICT DO UPDATE SET was_in = excluded.was_in, shown_in = excluded.shown_in, \
             bin = excluded.bin, was_bin = NULL, step_id = excluded.step_id, tries = 0, retry_at = NULL, turn = NULL, held_until = NULL",
            overlay::SERVER_FOLDER
        ),
        [step],
    )?;
    let were_in = db.all(
        "SELECT DISTINCT was_in FROM message_deletions WHERE step_id = ?1 AND was_in IS NOT NULL",
        [step],
        |row| row.get::<_, i64>(0),
    )?;
    for folder in were_in {
        db.run(
            "UPDATE message_deletions SET was_bin = ?3 WHERE step_id = ?1 AND was_in = ?2",
            params![step, folder, organise::bin(db, folder)?],
        )?;
    }
    snooze::keep_until_deleted(db)?;
    let gone = db.all(
        "DELETE FROM messages WHERE id IN (SELECT id FROM deleting) RETURNING id",
        [],
        |row| row.get::<_, i64>(0),
    )?;
    let deleted = u32::try_from(gone.len()).unwrap_or(u32::MAX);
    touched
        .removed
        .extend(gone.into_iter().filter_map(MessageId::from_raw));
    let mut any = deleted > 0;
    for folder in &deletion.folders {
        if !left.contains(folder) {
            let bin = deletion.bins.get(folder).copied();
            organise::delete_folder_forever(db, *folder, bin, step, touched)?;
            any = true;
        }
    }
    for account in accounts {
        touched.account(&account);
    }
    Ok((deleted, any))
}

/// The messages waiting to be deleted from `folders` are not to be deleted any more, wherever the
/// server has them; the next look at each brings it back.
pub(crate) fn call_off(db: Db<'_>, folders: &[i64]) -> Result<(), StoreError> {
    for folder in folders {
        db.run(
            "UPDATE message_deletions SET was_in = NULL, was_bin = NULL, bin = 0 \
             WHERE was_in = ?1 OR shown_in = ?1",
            [folder],
        )?;
    }
    Ok(())
}

/// A folder a message may be in to be deleted for good.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenIn {
    /// The server's id of it.
    pub folder: ServerId,
    /// The Deleted Items or Junk Email it lay in when the user was asked (or is). It has to lie there
    /// still, at any depth; ask the server right before. `None`: it lay in neither, and may be
    /// anywhere.
    pub bin: Option<ServerId>,
}

/// A message to be deleted for good on the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeletionWork {
    /// The server's id of it.
    pub server_id: ServerId,
    /// The folders it may be in for that: where the server had it and where the user saw it. In any other
    /// it was taken out, and is not to be deleted.
    pub folders: Vec<SeenIn>,
}

/// The deletions of `account` that can be sent now, at most `limit`.
pub(crate) fn work(
    db: Db<'_>,
    account: &str,
    now: Timestamp,
    turn: Turn,
    limit: i64,
) -> Result<Vec<DeletionWork>, StoreError> {
    // A folder the user moved has to be moved on the server first: before that, it lies elsewhere
    // than the user saw it.
    let mut moving = Vec::new();
    for folder in db.all(
        "SELECT shown_in FROM message_deletions WHERE account_id = ?1 AND bin IS NOT NULL \
         UNION SELECT was_in FROM message_deletions WHERE account_id = ?1 AND was_bin IS NOT NULL",
        [account],
        |row| row.get::<_, i64>(0),
    )? {
        if organise::is_moving(db, folder)? {
            moving.push(folder.to_string());
        }
    }
    let moving = moving.join(", ");
    let rows = db.all(
        &format!(
            "SELECT server_id, was_in, was_bin, shown_in, bin FROM message_deletions AS d \
             WHERE account_id = ?1 AND {} AND (retry_at IS NULL OR retry_at <= ?2) \
             AND shown_in NOT IN ({moving}) AND coalesce(was_in, 0) NOT IN ({moving}) \
             ORDER BY step_id, server_id LIMIT ?3",
            turn.of("d", now)
        ),
        params![account, now.unix_millis(), limit],
        |row| {
            let was_in: Option<i64> = row.get(1)?;
            Ok((
                row.get::<_, String>(0)?,
                was_in.zip(Some(row.get::<_, Option<i64>>(2)?)),
                (row.get::<_, i64>(3)?, row.get::<_, Option<i64>>(4)?),
            ))
        },
    )?;
    let on_server = |id: i64| -> Result<Option<ServerId>, StoreError> {
        let id: Option<String> =
            db.first("SELECT server_id FROM folders WHERE id = ?1", [id], |row| {
                row.get(0)
            })?;
        Ok(id.and_then(|id| id.parse().ok()))
    };
    let mut work = Vec::with_capacity(rows.len());
    for (server_id, was_in, shown_in) in rows {
        let mut folders = Vec::new();
        for (folder, bin) in [shown_in].into_iter().chain(was_in) {
            let Some(folder) = on_server(folder)? else {
                continue;
            };
            let bin = match bin {
                Some(bin) => match on_server(bin)? {
                    Some(bin) => Some(bin),
                    // Its bin is no more, so it cannot lie in it.
                    None => continue,
                },
                None => None,
            };
            if folders.iter().all(|one: &SeenIn| one.folder != folder) {
                folders.push(SeenIn { folder, bin });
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
/// count against it. But where the folder was looked through already since it was numbered anew, nothing will ever say more, and it ends.
pub(crate) fn put_off_unknown(
    db: Db<'_>,
    account: &str,
    server_id: &str,
    now: Timestamp,
) -> Result<(), StoreError> {
    if crate::ids::is_of_an_older_numbering(db, account, server_id)? {
        return end_unknown(db, account, server_id);
    }
    let at = now
        .unix_millis()
        .saturating_add(super::queue::FIRST_WAIT_MILLIS * 4);
    db.run(
        "UPDATE message_deletions SET retry_at = ?3, turn = NULL, held_until = NULL WHERE account_id = ?1 AND server_id = ?2",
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
        "UPDATE message_deletions SET retry_at = ?3, turn = NULL, held_until = NULL WHERE account_id = ?1 AND server_id = ?2",
        params![account, server_id, retry_at.unix_millis()],
    )?;
    Ok(true)
}
