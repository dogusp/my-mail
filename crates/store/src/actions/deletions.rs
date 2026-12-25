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
//! **An answer is about what the user was asked.** Between the question and the yes, "Try again", or the moment it is sent,
//! a message can be taken out and deleted anew, by a telephone and the user in turn, so that everything looks as it did; but that
//! deletion is another one, which can be undone, and nobody was asked about it. So where a message and
//! a folder are has a *stamp* that counts whatever happens to it, and a yes counts only with the stamps of the question; otherwise
//! nothing is deleted, and the user is told that it was moved. One thing is no change: the user's own move, made before
//! the question, reaches the server. Until it was sent the server has the message where it was before, and there it may be
//! deleted too.

use std::collections::{BTreeMap, BTreeSet};

use my_mail_model::{FailureReason, FolderId, FolderName, MessageId, ServerId, Timestamp};
use rusqlite::params;

use super::organise::Way;
use super::pace::Turn;
use super::value::Value;
use super::{Touched, organise, overlay, snooze, steps};
use crate::StoreError;
use crate::db::Db;
use crate::ids::{self, Known, MailFacts};

/// The stamps, and how a folder lay in its bin ([`Way`]) when the user was asked. The triggers see every statement that says where
/// something is, whichever part of the store wrote it.
///
/// A message's shadow says where the server has it. That it comes to where the message is shown is the user's move arriving. That the
/// server is asked where it is after a move was sent, and names another place, is none: it can have been there and come back.
/// A folder's is `folder_changes.server_parent`. A parent that gets its real id is the same parent: no folder has the id it had here
/// any more. While one has it, the folder went from one new folder to another.
///
/// Whether what could not be deleted before was moved since, nobody noted, so it is not tried again. Deletions that wait from before
/// have no way: only their bin is looked at.
pub(crate) const SCHEMA: &str = "
    ALTER TABLE messages ADD COLUMN place_stamp INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE folders ADD COLUMN place_stamp INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE message_deletions ADD COLUMN way TEXT;
    ALTER TABLE message_deletions ADD COLUMN was_way TEXT;
    ALTER TABLE folder_changes ADD COLUMN way TEXT;
    ALTER TABLE step_changes ADD COLUMN seen_way TEXT;
    UPDATE messages SET place_stamp = 1 WHERE id IN (SELECT message_id FROM step_changes WHERE seen_in IS NOT NULL);
    CREATE TRIGGER messages_moved AFTER UPDATE OF folder_id ON messages
        WHEN new.folder_id <> old.folder_id BEGIN
        UPDATE messages SET place_stamp = place_stamp + 1 WHERE id = new.id;
    END;
    CREATE TRIGGER message_shadows_moved AFTER UPDATE OF folder_id ON message_shadows
        WHEN new.folder_id IS NOT old.folder_id AND new.folder_id IS NOT NULL BEGIN
        UPDATE messages SET place_stamp = place_stamp + 1
            WHERE id = new.message_id AND folder_id <> new.folder_id;
    END;
    CREATE TRIGGER message_shadows_answered AFTER UPDATE OF unsure, asked_at ON message_shadows
        WHEN old.unsure = 1 AND new.unsure = 0 AND new.asked_at IS NOT old.asked_at BEGIN
        UPDATE messages SET place_stamp = place_stamp + 1
            WHERE id = new.message_id AND folder_id <> new.folder_id;
    END;
    CREATE TRIGGER folders_moved AFTER UPDATE OF parent_server_id ON folders
        WHEN new.parent_server_id IS NOT old.parent_server_id
            AND (coalesce(old.parent_server_id, '') NOT LIKE 'my-mail:new:%' OR EXISTS (SELECT 1 FROM folders AS p
                WHERE p.account_id = new.account_id AND p.server_id = old.parent_server_id)) BEGIN
        UPDATE folders SET place_stamp = place_stamp + 1 WHERE id = new.id;
    END;
    CREATE TRIGGER folder_changes_moved AFTER UPDATE OF server_parent ON folder_changes
        WHEN new.server_parent IS NOT old.server_parent
            AND (coalesce(old.server_parent, '') NOT LIKE 'my-mail:new:%' OR EXISTS (SELECT 1 FROM folders AS p
                WHERE p.server_id = old.server_parent)) BEGIN
        UPDATE folders SET place_stamp = place_stamp + 1
            WHERE id = new.folder_id AND parent_server_id IS NOT new.server_parent;
    END;
    CREATE TRIGGER folder_changes_answered AFTER UPDATE OF unsure ON folder_changes
        WHEN old.unsure = 1 AND new.unsure = 0 AND new.moved = 1 BEGIN
        UPDATE folders SET place_stamp = place_stamp + 1
            WHERE id = new.folder_id AND parent_server_id IS NOT new.server_parent;
    END;
";

/// Exactly what will be deleted when the user says yes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Deletion {
    /// Each message, and the folder it was shown in.
    messages: Vec<(i64, i64)>,
    /// Their stamps.
    stamps: BTreeMap<i64, i64>,
    /// Where the server had those that the user had moved to that folder and that were not moved there yet.
    had_in: BTreeMap<i64, i64>,
    /// The folders, those inside others first.
    folders: Vec<i64>,
    /// How each of all these folders lay in its bin; those in none are left out.
    ways: BTreeMap<i64, Way>,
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
        let mut stamps = BTreeMap::new();
        for (id, _) in &messages {
            let stamp = db.first(
                "SELECT place_stamp FROM messages WHERE id = ?1",
                [id],
                |row| row.get::<_, i64>(0),
            )?;
            stamps.extend(stamp.map(|stamp| (*id, stamp)));
        }
        let shown_in = messages.iter().map(|(_, folder)| *folder);
        let all: BTreeSet<i64> = shown_in
            .chain(had_in.values().copied())
            .chain(folders.iter().copied())
            .collect();
        let mut ways = BTreeMap::new();
        for folder in all {
            if let Some(way) = organise::way(db, folder)? {
                ways.insert(folder, way);
            }
        }
        Ok(Self {
            messages,
            stamps,
            had_in,
            folders,
            ways,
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

    /// The folders that have left their bin since the question, even if they are back.
    fn left(&self, db: Db<'_>) -> Result<BTreeSet<i64>, StoreError> {
        let mut left = BTreeSet::new();
        for (&folder, way) in &self.ways {
            if organise::way(db, folder)?.as_ref() != Some(way) {
                left.insert(folder);
            }
        }
        Ok(left)
    }

    /// The messages that are still here, but not as the user saw them when they were asked: anything but their own move
    /// happened to where they are since, also when only a page of another folder says so yet, or to a folder they are in.
    pub(crate) fn moved(&self, db: Db<'_>) -> Result<Vec<i64>, StoreError> {
        let left = self.left(db)?;
        let mut moved = Vec::new();
        for (id, shown_in) in &self.messages {
            let now: Option<(i64, i64, bool, Option<i64>)> = db.first(
                &format!(
                    "SELECT folder_id, place_stamp, {}, {} FROM messages AS m WHERE id = ?1",
                    overlay::IS_DOUBTED,
                    overlay::SERVER_FOLDER
                ),
                [id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )?;
            let Some((now_in, stamp, is_doubted, on_server)) = now else {
                continue;
            };
            if now_in != *shown_in
                || self.stamps.get(id) != Some(&stamp)
                || is_doubted
                || left.contains(shown_in)
                || on_server.is_some_and(|folder| left.contains(&folder))
            {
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
            let bin = self
                .ways
                .get(folder)
                .and_then(|way| FolderId::from_raw(way.bin));
            Some((MessageId::from_raw(*id)?, FolderId::from_raw(*folder)?, bin))
        })
    }

    /// The folders that go too, and the Deleted Items or Junk Email each lay in.
    pub fn folders(&self) -> impl Iterator<Item = (FolderId, Option<FolderId>)> {
        self.folders.iter().filter_map(|folder| {
            let bin = self
                .ways
                .get(folder)
                .and_then(|way| FolderId::from_raw(way.bin));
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

/// Whether message `id`, which could not be deleted for good, is in `folder` here and on the server, and nowhere else since it
/// came back: then it came as a new row, whose place nothing has changed.
pub(crate) fn is_as_it_came_back(db: Db<'_>, id: i64, folder: i64) -> Result<bool, StoreError> {
    db.exists(
        &format!(
            "SELECT 1 FROM messages AS m WHERE id = ?1 AND folder_id = ?2 AND place_stamp = 0 AND {} IS folder_id",
            overlay::SERVER_FOLDER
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

/// Whether `server_id` waits to be deleted for good.
pub(crate) fn waits(db: Db<'_>, account: &str, server_id: &str) -> Result<bool, StoreError> {
    db.exists(
        "SELECT 1 FROM message_deletions WHERE account_id = ?1 AND server_id = ?2",
        [account, server_id],
    )
}

/// A page says that `server_id` is not there any more. That is what the user wanted, and its deletion is over, unless the first of its steps was
/// begun ([`super::begun`]): then it can be in the bin, and whoever began it has to look.
pub(crate) fn left(db: Db<'_>, account: &str, server_id: &str) -> Result<(), StoreError> {
    if db.exists(
        "SELECT 1 FROM message_deletions WHERE account_id = ?1 AND server_id = ?2 AND begun IS NOT NULL",
        [account, server_id],
    )? {
        return Ok(());
    }
    end(db, account, server_id, None)
}

/// The deletion of `server_id` is over, and nobody can say what became of the message: its id is no message's any more. The user is told that it
/// was not where they saw it. A time it had waits for it.
pub(crate) fn end_unknown(db: Db<'_>, account: &str, server_id: &str) -> Result<(), StoreError> {
    let why = (FailureReason::MovedElsewhere, None);
    end(db, account, server_id, Some(why))?;
    snooze::offer(db, account, server_id)
}

/// Deletes what `deletion` names, for step `step`: every message but those that were `moved`, and every
/// folder that has not left its bin; the step says so then. Answers how many
/// messages, and whether anything at all.
pub(crate) fn delete(
    db: Db<'_>,
    deletion: &Deletion,
    moved: &[i64],
    step: i64,
    touched: &mut Touched,
) -> Result<(u32, bool), StoreError> {
    db.connection
        .execute_batch(
            "CREATE TEMP TABLE IF NOT EXISTS deleting (id INTEGER PRIMARY KEY, shown_in INTEGER, \
             bin INTEGER, way TEXT) STRICT; DELETE FROM deleting;",
        )
        .map_err(|error| StoreError::from_sqlite(db.path, error))?;
    let left = deletion.left(db)?;
    let is_seen = |folder: &i64| {
        deletion.folders.contains(folder) || deletion.messages.iter().any(|(_, of)| of == folder)
    };
    if left.iter().any(is_seen) {
        steps::fail(db, step, FailureReason::MovedElsewhere, None)?;
    }
    let moved: BTreeSet<&i64> = moved.iter().collect();
    for (id, shown_in) in &deletion.messages {
        if !moved.contains(id) {
            let way = deletion.ways.get(shown_in);
            db.run(
                "INSERT OR IGNORE INTO deleting (id, shown_in, bin, way) VALUES (?1, ?2, ?3, ?4)",
                params![
                    id,
                    shown_in,
                    way.map(|way| way.bin),
                    way.map(|way| &way.steps)
                ],
            )?;
        }
    }
    let accounts = db.all(
        "SELECT DISTINCT account_id FROM messages WHERE id IN (SELECT id FROM deleting)",
        [],
        |row| row.get::<_, String>(0),
    )?;
    db.run(
        "INSERT INTO step_changes (step_id, message_id, field, account_id, server_id, was, became, \
         seen_in, seen_bin, seen_way) \
         SELECT ?1, m.id, ?2, m.account_id, m.server_id, ?3, ?3, d.shown_in, d.bin, d.way \
         FROM deleting AS d JOIN messages AS m ON m.id = d.id WHERE true \
         ON CONFLICT (step_id, message_id, field) DO UPDATE SET became = excluded.became, \
         seen_in = excluded.seen_in, seen_bin = excluded.seen_bin, seen_way = excluded.seen_way",
        params![step, Value::Gone.field().column(), Value::Gone.write()],
    )?;
    // Where the server had it counts too, when the user's own move away from there was never sent.
    // Once it was, a message that is there may have been put back by somebody: nobody can say.
    db.run(
        &format!(
            "INSERT INTO message_deletions (account_id, server_id, was_in, shown_in, bin, way, step_id, \
             internet_id, received_at, size) \
             SELECT m.account_id, m.server_id, CASE WHEN EXISTS (SELECT 1 FROM message_shadows AS u \
             WHERE u.message_id = m.id AND u.unsure = 1) THEN NULL ELSE {} END, d.shown_in, d.bin, d.way, ?1, \
             m.internet_id, coalesce(m.arrived_at, m.received_at), m.size \
             FROM deleting AS d JOIN messages AS m ON m.id = d.id WHERE true \
             ON CONFLICT DO UPDATE SET was_in = excluded.was_in, shown_in = excluded.shown_in, \
             bin = excluded.bin, way = excluded.way, was_bin = NULL, was_way = NULL, begun = NULL, step_id = excluded.step_id, tries = 0, retry_at = NULL, turn = NULL, held_until = NULL",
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
        let way = organise::way(db, folder)?;
        db.run(
            "UPDATE message_deletions SET was_bin = ?3, was_way = ?4 WHERE step_id = ?1 AND was_in = ?2",
            params![
                step,
                folder,
                way.as_ref().map(|way| way.bin),
                way.as_ref().map(|way| &way.steps)
            ],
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
            let way = deletion.ways.get(folder);
            organise::delete_folder_forever(db, *folder, way, step, touched)?;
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
    /// By what it is known again when it is not where it was; `None` when not all of that is known.
    pub facts: Option<MailFacts>,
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
            "SELECT server_id, was_in, was_bin, was_way, shown_in, bin, way FROM message_deletions AS d \
             WHERE account_id = ?1 AND {} AND (retry_at IS NULL OR retry_at <= ?2) \
             AND shown_in NOT IN ({moving}) AND coalesce(was_in, 0) NOT IN ({moving}) \
             ORDER BY step_id, server_id LIMIT ?3",
            turn.of("d", now)
        ),
        params![account, now.unix_millis(), limit],
        |row| {
            type Place = (i64, Option<i64>, Option<String>);
            let was_in: Option<i64> = row.get(1)?;
            let was: Option<Place> = match was_in {
                Some(folder) => Some((folder, row.get(2)?, row.get(3)?)),
                None => None,
            };
            let shown: Place = (row.get(4)?, row.get(5)?, row.get(6)?);
            Ok((row.get::<_, String>(0)?, was, shown))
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
        for (folder, bin, way) in [shown_in].into_iter().chain(was_in) {
            if let Some(bin) = bin
                && !organise::lies_so(db, folder, bin, way.as_deref())?
            {
                // Taken out since the user said yes, even if it is back.
                continue;
            }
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
        let facts = match ids::known_of(db, account, &server_id)? {
            Known::All(facts) => Some(facts),
            Known::Part | Known::Nothing => None,
        };
        work.push(DeletionWork {
            server_id: server_id
                .parse()
                .map_err(|_| db.invalid("message_deletions", "server_id"))?,
            folders,
            facts,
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
