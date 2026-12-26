//! Whose turn it is with a server that has no time.
//!
//! An answer about a change ends it, sooner or later. "Busy", or none at all, is no answer and never does, however long it lasts. So a change the
//! server is always too busy for waits for ever, and **it must not make others wait with it**: only what needs it does.
//!
//! Everything that is given out gets the number of that *turn*, and loses it when something came of it. What has none goes first, in the
//! order the user did it; the rest after that, the longest ago first. So what comes to nothing goes behind all others, whatever kind it is, also
//! when the engine never says what became of it (it stopped, or the server answered nothing).
//!
//! The engine pauses for all of the account when the server is busy. So that one change does not slow all others down for ever by that, it waits
//! by itself, longer each time; but only when the server answered something else meanwhile. After an outage nothing waits any longer.
//!
//! Many changes go in one piece, and one of them can be what the server stumbles over, with the others behind it. After a piece nothing was heard of
//! the next ones are smaller, down to a single change, and with every answer they grow again.

use my_mail_model::{AccountId, Timestamp};
use rusqlite::params;

use super::queue::Work;
use super::{overlay, steps};
use crate::StoreError;
use crate::db::Db;

/// Migration 23. `turn`: when it was given out last, while nothing has come of it; `in_vain`: how often that was, though the server
/// answered something else in between; `held_until`: it waits by itself until then, and it is NULL when that turn had an answer; `heard`: the last turn after which it did. `begun_at` is when the user took a step; of those from before
/// nobody noted it, and they count from the update. `folder_numberings` is of the same migration and belongs to `ids.rs`: with what the ids of a
/// folder began, in any numbering and in the one it was looked through with last.
pub(crate) const SCHEMA: &str = "CREATE TABLE sending_pace (
        account_id TEXT    NOT NULL PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
        turn       INTEGER NOT NULL CHECK (turn > 0),
        heard      INTEGER NOT NULL DEFAULT 0 CHECK (heard >= 0),
        size       INTEGER NOT NULL CHECK (size > 0),
        is_open    INTEGER NOT NULL CHECK (is_open IN (0, 1))
    ) STRICT, WITHOUT ROWID;
    ALTER TABLE message_shadows ADD COLUMN turn INTEGER;
    ALTER TABLE message_shadows ADD COLUMN in_vain INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE message_shadows ADD COLUMN held_until INTEGER;
    CREATE INDEX message_shadows_by_turn ON message_shadows (turn) WHERE turn IS NOT NULL;
    CREATE INDEX message_shadows_held ON message_shadows (held_until) WHERE held_until IS NOT NULL;
    ALTER TABLE message_deletions ADD COLUMN turn INTEGER;
    ALTER TABLE message_deletions ADD COLUMN in_vain INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE message_deletions ADD COLUMN held_until INTEGER;
    ALTER TABLE folder_changes ADD COLUMN turn INTEGER;
    ALTER TABLE folder_changes ADD COLUMN in_vain INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE folder_changes ADD COLUMN held_until INTEGER;
    ALTER TABLE categories ADD COLUMN turn INTEGER;
    ALTER TABLE categories ADD COLUMN in_vain INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE categories ADD COLUMN held_until INTEGER;
    ALTER TABLE sender_rules ADD COLUMN turn INTEGER;
    ALTER TABLE sender_rules ADD COLUMN in_vain INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE sender_rules ADD COLUMN held_until INTEGER;
    ALTER TABLE action_steps ADD COLUMN begun_at INTEGER;
    UPDATE action_steps SET begun_at = unixepoch() * 1000;
    CREATE TABLE folder_numberings (
        folder_id INTEGER NOT NULL PRIMARY KEY REFERENCES folders(id) ON DELETE CASCADE,
        every     TEXT    NOT NULL CHECK (every <> ''),
        numbering TEXT    NOT NULL CHECK (substr(numbering, 1, length(every)) = every)
    ) STRICT;";

/// The most changes in one piece.
pub(super) const LARGEST: i64 = 100;
/// How much smaller a piece is after one nothing was heard of, and how much larger after an answer.
const SHRINKS: i64 = 8;
const GROWS: i64 = 4;
/// How long a change waits that comes to nothing while the server answers others, at first and at most. As long as it answers nothing at all, the
/// engine's own pauses hold, and all of it goes out as soon as it is back.
const FIRST_MILLIS: i64 = 30_000;
pub(crate) const LONGEST_MILLIS: i64 = 15 * 60_000;
/// The longest anything is put off: a server's own word is cut to it, and all waits of ours are shorter.
pub(crate) const LONGEST_RETRY_MILLIS: i64 = 24 * 3_600_000;
/// Only what is put off longer than this was noted by a clock set ahead. The hour more is for a clock that was set right by a little after a server
/// had asked for a whole day: that is still kept.
pub(crate) const DOUBTED_RETRY_MILLIS: i64 = LONGEST_RETRY_MILLIS + 3_600_000;

/// Which changes are looked at.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Turn {
    /// Those that were not given out, or of which something came since.
    New,
    /// Those given out then.
    Of(i64),
}

impl Turn {
    /// The condition on the row `alias`: it is its turn, and at `now` it does not wait by itself.
    pub(crate) fn of(self, alias: &str, now: Timestamp) -> String {
        let turn = match self {
            Self::New => "IS NULL".to_owned(),
            Self::Of(turn) => format!("= {turn}"),
        };
        let now = now.unix_millis();
        format!(
            "{alias}.turn {turn} AND ({alias}.held_until IS NULL OR {alias}.held_until <= {now})"
        )
    }
}

/// A time further ahead than anything is ever put off was written while the clock of this computer was set ahead, and would hold a change until that
/// date. The clock is right again, and what waits for such a time is due now. How fresh something is, noted then, says nothing either.
pub(super) fn distrust_the_future(db: Db<'_>, now: Timestamp) -> Result<(), StoreError> {
    for table in [
        "message_shadows",
        "message_deletions",
        "folder_changes",
        "categories",
        "sender_rules",
    ] {
        is_due(db, table, "held_until", LONGEST_MILLIS, now)?;
        is_due(db, table, "retry_at", DOUBTED_RETRY_MILLIS, now)?;
    }
    let now = now.unix_millis();
    db.run(
        "UPDATE message_shadows SET asked_at = NULL WHERE asked_at > ?1 \
         AND message_id IN (SELECT message_id FROM message_changes WHERE field = 3)",
        [now],
    )?;
    Ok(())
}

/// Whatever waits in `column` for a time further ahead than `longest` is due at `now`. The one rule for every queue of changes.
pub(crate) fn is_due(
    db: Db<'_>,
    table: &str,
    column: &str,
    longest: i64,
    now: Timestamp,
) -> Result<(), StoreError> {
    let now = now.unix_millis();
    db.run(
        &format!("UPDATE {table} SET {column} = ?1 WHERE {column} > ?2"),
        [now, now.saturating_add(longest)],
    )?;
    Ok(())
}

/// How many changes the next piece may have.
pub(super) fn size(db: Db<'_>, account: &str) -> Result<i64, StoreError> {
    let last: Option<(i64, bool)> = db.first(
        "SELECT size, is_open FROM sending_pace WHERE account_id = ?1",
        [account],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok(match last {
        Some((size, true)) => (size / SHRINKS).max(1),
        Some((size, false)) => size.saturating_mul(GROWS).min(LARGEST),
        None => LARGEST,
    })
}

/// The turns of which nothing has come yet, the oldest first.
pub(super) fn turns(db: Db<'_>, account: &str) -> Result<Vec<i64>, StoreError> {
    db.all(
        "SELECT s.turn FROM message_shadows AS s INDEXED BY message_shadows_by_turn \
           CROSS JOIN messages AS m ON m.id = s.message_id WHERE s.turn IS NOT NULL AND m.account_id = ?1 \
         UNION SELECT turn FROM message_deletions WHERE account_id = ?1 AND turn IS NOT NULL \
         UNION SELECT c.turn FROM folder_changes AS c JOIN folders AS f ON f.id = c.folder_id \
           WHERE f.account_id = ?1 AND c.turn IS NOT NULL \
         UNION SELECT turn FROM categories WHERE account_id = ?1 AND turn IS NOT NULL \
         UNION SELECT turn FROM sender_rules WHERE account_id = ?1 AND turn IS NOT NULL ORDER BY 1",
        [account],
        |row| row.get(0),
    )
}

/// The turn that was given out last.
pub(super) fn latest(db: Db<'_>, account: &str) -> Result<Option<i64>, StoreError> {
    db.first(
        "SELECT turn FROM sending_pace WHERE account_id = ?1",
        [account],
        |row| row.get(0),
    )
}

/// `work`, of at most `size` changes, is given out: it has its turn, and nothing was heard of it yet.
pub(super) fn give(
    db: Db<'_>,
    account: &str,
    work: &Work,
    size: i64,
    now: Timestamp,
) -> Result<(), StoreError> {
    let heard: Option<i64> = db.first(
        "SELECT heard FROM sending_pace WHERE account_id = ?1",
        [account],
        |row| row.get(0),
    )?;
    let heard = heard.unwrap_or(0);
    let turn: Option<i64> = db.first(
        "INSERT INTO sending_pace (account_id, turn, size, is_open) VALUES (?1, 1, ?2, 1) \
         ON CONFLICT DO UPDATE SET turn = turn + 1, size = excluded.size, is_open = 1 RETURNING turn",
        params![account, size],
        |row| row.get(0),
    )?;
    let turn = turn.unwrap_or(1);
    match work {
        Work::Ask(ids) | Work::Check(ids) => {
            for id in ids {
                if let Some(id) = overlay::find(db, account, id.as_str())? {
                    note(
                        db,
                        "message_shadows",
                        "message_id = ?1",
                        params![id, turn, heard, now.unix_millis()],
                    )?;
                }
            }
        }
        Work::Messages(messages) => {
            for one in messages {
                let id = one.message.raw();
                note(
                    db,
                    "message_shadows",
                    "message_id = ?1",
                    params![id, turn, heard, now.unix_millis()],
                )?;
            }
        }
        Work::Deletions(deletions) => {
            for one in deletions {
                note(
                    db,
                    "message_deletions",
                    "account_id = ?1 AND server_id = ?5",
                    params![
                        account,
                        turn,
                        heard,
                        now.unix_millis(),
                        one.server_id.as_str()
                    ],
                )?;
            }
        }
        Work::Folder(work) => {
            let id = work.folder.raw();
            note(
                db,
                "folder_changes",
                "folder_id = ?1",
                params![id, turn, heard, now.unix_millis()],
            )?;
        }
        Work::Category(work) => note(
            db,
            "categories",
            "account_id = ?1 AND name_key = ?5",
            params![account, turn, heard, now.unix_millis(), work.name.key()],
        )?,
        Work::Sender(work) => note(
            db,
            "sender_rules",
            "account_id = ?1 AND address_key(address_key) = ?5",
            params![
                account,
                turn,
                heard,
                now.unix_millis(),
                work.sender.address.key()
            ],
        )?,
    }
    Ok(())
}

/// Gives the row of `table` that `is_it` names its turn `?2`. When nothing came of the one before although the server answered something else since
/// (`?3` is the last turn with an answer after it), it is this change the server has no time for: it waits, longer each time.
fn note(
    db: Db<'_>,
    table: &str,
    is_it: &str,
    values: &[&dyn rusqlite::ToSql],
) -> Result<(), StoreError> {
    let in_vain = "CASE WHEN turn IS NULL THEN 0 WHEN held_until IS NOT NULL AND turn <= ?3 THEN in_vain + 1 ELSE in_vain END";
    db.run(
        &format!(
            "UPDATE {table} SET turn = ?2, in_vain = {in_vain}, held_until = ?4 + CASE {in_vain} WHEN 0 THEN 0 \
             ELSE min({LONGEST_MILLIS}, {FIRST_MILLIS} << min({in_vain} - 1, 20)) END WHERE {is_it}"
        ),
        values,
    )?;
    Ok(())
}

/// The server answered about what `account` was given.
pub(crate) fn answered(db: Db<'_>, account: &str) -> Result<(), StoreError> {
    db.run(
        "UPDATE sending_pace SET is_open = 0, heard = turn WHERE account_id = ?1 AND (is_open = 1 OR heard < turn)",
        [account],
    )?;
    Ok(())
}

/// The server gave a page of `account`: it is there, and has time for something.
pub(crate) fn heard(db: Db<'_>, account: &str) -> Result<(), StoreError> {
    db.run(
        "UPDATE sending_pace SET heard = turn WHERE account_id = ?1 AND heard < turn",
        [account],
    )?;
    Ok(())
}

/// The server gave the list of categories. That answers a change of one, if it was asked for that; read on its own, it is as a page, and says
/// nothing about a piece the server had no time for: the next one is smaller all the same.
pub(crate) fn heard_categories(db: Db<'_>, account: &str) -> Result<(), StoreError> {
    let was_asked = db.exists(
        "SELECT 1 FROM sending_pace AS p JOIN categories AS c ON c.account_id = p.account_id AND c.turn = p.turn \
         WHERE p.account_id = ?1",
        [account],
    )?;
    if was_asked {
        answered(db, account)
    } else {
        heard(db, account)
    }
}

/// What of one account has waited for long though nothing is known to be wrong. A server that is too busy never ends a change, so this is
/// how one that comes to nothing again and again is noticed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LongWait {
    /// The account.
    pub account: AccountId,
    /// How many things the user did wait for so long, in mail, calendars and contacts.
    pub changes: u32,
    /// When the oldest of them was done.
    pub since: Timestamp,
}

/// What the user did at `before` or earlier and is still on its way, by accounts, the longest wait first. What can still be undone, needs the
/// user or belongs to an import is told elsewhere; and nothing of an account that is being removed is sent.
pub(crate) fn waiting_since(db: Db<'_>, before: Timestamp) -> Result<Vec<LongWait>, StoreError> {
    let rows = db.all(
        &format!(
            "SELECT w.account_id, count(DISTINCT w.what), min(w.at) FROM ( \
                SELECT o.account_id, 'step ' || o.step_id AS what, s.begun_at AS at \
                FROM {} AS o JOIN action_steps AS s ON s.id = o.step_id \
                UNION ALL SELECT i.account_id, 'item ' || i.step, i.made_at FROM item_changes AS i \
                WHERE i.state IN ('ready', 'asked') AND NOT EXISTS (SELECT 1 FROM import_calls AS c WHERE c.change_id = i.id) \
             ) AS w JOIN accounts AS a ON a.id = w.account_id \
             WHERE a.removal_pending = 0 AND w.at <= ?1 GROUP BY w.account_id ORDER BY min(w.at), w.account_id",
            steps::WAITING
        ),
        [before.unix_millis()],
        |row| Ok((row.get::<_, String>(0)?, row.get(1)?, row.get(2)?)),
    )?;
    rows.into_iter()
        .map(|(account, changes, since)| {
            Ok(LongWait {
                account: account.parse().map_err(|_| db.invalid("accounts", "id"))?,
                changes,
                since: Timestamp::from_unix_millis(since),
            })
        })
        .collect()
}
