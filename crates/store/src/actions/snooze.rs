//! Snoozed messages: they are in a folder of the mailbox called "Snoozed", so they are out of the
//! Inbox on every device, and the time each comes back is kept here.
//!
//! The time belongs to the message, by the server's id, so it outlives the message's row (a folder
//! read again from the start) and counts only while the message is in the Snoozed folder: taken out of it
//! anywhere, by anyone, it is not snoozed any more.

use my_mail_model::{ActionKind, FolderRole, Timestamp};
use rusqlite::params;

use super::value::Value;
use super::{Touched, organise, overlay, steps};
use crate::StoreError;
use crate::db::Db;

/// How long after its time a snooze is kept for a message that is not stored here (its folder is
/// being read again).
const KEPT_MILLIS: i64 = 30 * 24 * 60 * 60 * 1000;

/// When message `id` comes back, if it is snoozed.
pub(crate) fn time_of(db: Db<'_>, id: i64) -> Result<Option<Timestamp>, StoreError> {
    let until: Option<i64> = db.first(
        "SELECT s.until FROM messages AS m \
         JOIN snoozed_folders AS f ON f.account_id = m.account_id AND f.folder_id = m.folder_id \
         JOIN snoozes AS s ON s.account_id = m.account_id AND s.server_id = m.server_id \
         WHERE m.id = ?1",
        [id],
        |row| row.get(0),
    )?;
    Ok(until.map(Timestamp::from_unix_millis))
}

/// The time kept for message `id`, wherever it is, and where it stands.
fn kept(db: Db<'_>, id: i64) -> Result<Option<Value>, StoreError> {
    db.first(
        "SELECT (SELECT s.until FROM snoozes AS s WHERE s.account_id = m.account_id \
         AND s.server_id = m.server_id), m.stands_at FROM messages AS m WHERE m.id = ?1",
        [id],
        |row| {
            Ok(Value::Snooze {
                until: row.get(0)?,
                stands: row.get(1)?,
            })
        },
    )
}

/// Sets when message `id` comes back and where it stands.
pub(crate) fn write(
    db: Db<'_>,
    id: i64,
    until: Option<i64>,
    stands: Option<i64>,
) -> Result<(), StoreError> {
    let Some(identity) = overlay::identity(db, id)? else {
        return Ok(());
    };
    match until {
        Some(until) => db.run(
            "INSERT INTO snoozes (account_id, server_id, until) VALUES (?1, ?2, ?3) \
             ON CONFLICT DO UPDATE SET until = excluded.until",
            params![identity.account, identity.server_id, until],
        )?,
        None => db.run(
            "DELETE FROM snoozes WHERE account_id = ?1 AND server_id = ?2",
            [&identity.account, &identity.server_id],
        )?,
    };
    db.run(
        "UPDATE messages SET stands_at = ?2, \
         received_at = coalesce(?2, arrived_at, received_at), \
         arrived_at = CASE WHEN ?2 IS NULL THEN NULL ELSE coalesce(arrived_at, received_at) END \
         WHERE id = ?1",
        params![id, stands],
    )?;
    Ok(())
}

/// As [`write`], as a part of step `step`. Answers whether it changed anything.
pub(crate) fn set(db: Db<'_>, id: i64, value: &Value, step: i64) -> Result<bool, StoreError> {
    let Value::Snooze { until, stands } = value else {
        return Ok(false);
    };
    let Some(was) = kept(db, id)? else {
        return Ok(false);
    };
    if was == *value {
        return Ok(false);
    }
    overlay::note(db, step, id, &was, value)?;
    write(db, id, *until, *stands)?;
    Ok(true)
}

/// Whether message `id` has `value` still.
pub(crate) fn has(db: Db<'_>, id: i64, value: &Value) -> Result<bool, StoreError> {
    Ok(kept(db, id)?.as_ref() == Some(value))
}

/// Message `id` is moved by the user, out of the Snoozed folder when it was in it: it is not snoozed
/// any more.
pub(crate) fn ends(db: Db<'_>, id: i64, step: i64) -> Result<(), StoreError> {
    if time_of(db, id)?.is_some() {
        let ended = Value::Snooze {
            until: None,
            stands: None,
        };
        set(db, id, &ended, step)?;
    }
    Ok(())
}

/// A message came in that was not stored: when it is one that is snoozed, it stands where it comes
/// back.
pub(crate) fn came_in(
    db: Db<'_>,
    account: &str,
    server_id: &str,
    id: i64,
) -> Result<(), StoreError> {
    let snoozed = db.exists(
        "SELECT 1 FROM snoozes WHERE account_id = ?1 AND server_id = ?2",
        [account, server_id],
    )?;
    if snoozed && let Some(until) = time_of(db, id)? {
        let until = until.unix_millis();
        write(db, id, Some(until), Some(until))?;
    }
    Ok(())
}

/// When the next message comes back.
pub(crate) fn next(db: Db<'_>) -> Result<Option<Timestamp>, StoreError> {
    let next: Option<Option<i64>> =
        db.first("SELECT min(until) FROM snoozes", [], |row| row.get(0))?;
    Ok(next.flatten().map(Timestamp::from_unix_millis))
}

/// Brings back what is due at `now`: to the Inbox, unread, at the top as if it had just come in.
pub(crate) fn wake(db: Db<'_>, now: Timestamp) -> Result<Touched, StoreError> {
    let mut touched = Touched::default();
    let due = db.all(
        "SELECT s.account_id, s.server_id, s.until FROM snoozes AS s \
         JOIN accounts AS a ON a.id = s.account_id \
         WHERE s.until <= ?1 AND a.removal_pending = 0 ORDER BY s.until",
        [now.unix_millis()],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
            ))
        },
    )?;
    let mut step = None;
    let mut woken = 0_u32;
    let mut last = None;
    for (account, server_id, until) in due {
        let forget = |db: Db<'_>| {
            db.run(
                "DELETE FROM snoozes WHERE account_id = ?1 AND server_id = ?2",
                [&account, &server_id],
            )
        };
        let Some(id) = overlay::find(db, &account, &server_id)? else {
            if until.saturating_add(KEPT_MILLIS) < now.unix_millis() {
                forget(db)?;
            }
            continue;
        };
        if time_of(db, id)?.is_none() {
            forget(db)?;
            continue;
        }
        let Some(inbox) = organise::with_role(db, &account, FolderRole::Inbox)? else {
            // Without an Inbox the folder list is not read yet.
            continue;
        };
        let step = if let Some(step) = step {
            step
        } else {
            *step.insert(steps::begin(db, &ActionKind::Woke)?)
        };
        let back = Value::Snooze {
            until: None,
            stands: Some(until),
        };
        overlay::change(db, id, &Value::place(inbox), step)?;
        overlay::change(db, id, &Value::Read(false), step)?;
        set(db, id, &back, step)?;
        woken = woken.saturating_add(1);
        last = Some(id);
        touched.message(db, id)?;
    }
    if let Some(step) = step {
        steps::finish(db, step, woken, last.filter(|_| woken == 1), &[], false)?;
    }
    Ok(touched)
}
