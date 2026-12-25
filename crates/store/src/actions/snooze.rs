//! Snoozed messages: they are in a folder of the mailbox called "Snoozed", so they are out of the
//! Inbox on every device, and the time each comes back is kept here.
//!
//! The time belongs to the message, by the server's id, so it outlives the message's row (a folder
//! read again from the start) and counts only while the message is in the Snoozed folder: taken out of it
//! anywhere, by anyone, it is not snoozed any more.

use std::collections::BTreeMap;

use my_mail_model::{ActionKind, FailureReason, FolderRole, Timestamp};
use rusqlite::params;

use super::value::{Field, Value};
use super::{Touched, kind, organise, overlay, steps};
use crate::StoreError;
use crate::db::Db;

/// How long after its time a snooze is kept for a message that is not stored here (its folder is
/// being read again).
const KEPT_MILLIS: i64 = 30 * 24 * 60 * 60 * 1000;
/// When a message that could not be brought back is tried again. The user is told each time, so it is not soon.
const NEXT_TRY_MILLIS: i64 = 24 * 60 * 60 * 1000;

/// Whether message `m` can be what is known of `was` (`internet_id`, `received_at` and `size`).
const CAN_BE: &str = "CASE WHEN m.internet_id IS NULL OR was.internet_id IS NULL \
     THEN m.size = was.size AND coalesce(m.arrived_at, m.received_at) = was.received_at \
     ELSE m.internet_id = was.internet_id END";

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
pub(crate) fn kept(db: Db<'_>, id: i64) -> Result<Option<Value>, StoreError> {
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
            "INSERT INTO snoozes (account_id, server_id, until, internet_id, received_at, size) \
             SELECT account_id, server_id, ?2, internet_id, coalesce(arrived_at, received_at), size \
             FROM messages WHERE id = ?1 \
             ON CONFLICT DO UPDATE SET until = excluded.until, internet_id = excluded.internet_id, \
             received_at = excluded.received_at, size = excluded.size",
            params![id, until],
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

/// The time message `id` had until the user moved it out of the Snoozed folder. While the server still has it there, that counts again
/// when the move comes to nothing, however many moves followed.
pub(crate) fn ended(db: Db<'_>, id: i64) -> Result<Option<i64>, StoreError> {
    let steps = db.all(
        "SELECT was, became FROM step_changes WHERE message_id = ?1 AND field = ?2 ORDER BY step_id DESC",
        params![id, Field::Snooze.column()],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
    )?;
    for (was, became) in steps {
        if let (
            Value::Snooze {
                until: Some(until), ..
            },
            Value::Snooze { until: None, .. },
        ) = (
            Value::read(db, "step_changes", "was", &was)?,
            Value::read(db, "step_changes", "became", &became)?,
        ) {
            return Ok(Some(until));
        }
    }
    Ok(None)
}

/// The move that step `step` made of message `id` failed for `reason`: it was not snoozed, or not brought back, after all, and has the time it
/// had before. The message is shown where the server has it.
///
/// **Nothing lies in the Snoozed folder without a time that wakes it.** So a time that has passed counts there still, and brings the message back at
/// once; when it was that which failed, it is tried again a day later.
pub(crate) fn was_not_moved(
    db: Db<'_>,
    id: i64,
    step: i64,
    reason: FailureReason,
    now: Timestamp,
) -> Result<(), StoreError> {
    let row: Option<(String, String)> = db.first(
        "UPDATE step_changes SET failed = ?3 WHERE step_id = ?1 AND message_id = ?2 AND field = ?4 RETURNING was, became",
        params![step, id, kind::reason_column(reason), Field::Snooze.column()],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if let Some((was, became)) = row
        && let Value::Snooze { until, stands } = Value::read(db, "step_changes", "was", &was)?
        && let Value::Snooze {
            stands: came_back, ..
        } = Value::read(db, "step_changes", "became", &became)?
    {
        let is_later = until.is_some_and(|until| until > now.unix_millis());
        if is_later || until.is_none() {
            write(db, id, until, stands)?;
        } else if is_in_place(db, id)? {
            // Only `wake` puts a message where its own time is.
            let next = if came_back == until {
                Some(now.unix_millis().saturating_add(NEXT_TRY_MILLIS))
            } else {
                until
            };
            write(db, id, next, next)?;
        } else {
            write(db, id, None, stands)?;
        }
    }
    // An earlier move had ended the snooze, and that one comes to nothing with this.
    if is_without_time(db, id)?
        && let Some(until) = ended(db, id)?
    {
        write(db, id, Some(until), Some(until))?;
    }
    Ok(())
}

/// Whether message `id` is shown in the Snoozed folder.
fn is_in_place(db: Db<'_>, id: i64) -> Result<bool, StoreError> {
    db.exists(
        "SELECT 1 FROM messages AS m JOIN snoozed_folders AS f ON f.folder_id = m.folder_id WHERE m.id = ?1",
        [id],
    )
}

/// Whether message `id` is shown in the Snoozed folder and nothing would bring it back.
pub(crate) fn is_without_time(db: Db<'_>, id: i64) -> Result<bool, StoreError> {
    Ok(is_in_place(db, id)? && time_of(db, id)?.is_none())
}

/// What a move that is tried again was for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MovedTo {
    /// A folder.
    Folder,
    /// The Snoozed folder, with this time.
    Sleep(Value),
    /// The Snoozed folder, until a time that has passed since: it does not snooze.
    Over,
}

/// What step `step` moved message `id` into `folder` for.
pub(crate) fn moved_to(
    db: Db<'_>,
    id: i64,
    folder: i64,
    step: i64,
    now: Timestamp,
) -> Result<MovedTo, StoreError> {
    if !is_place(db, Some(folder))? {
        return Ok(MovedTo::Folder);
    }
    let became: Option<String> = db.first(
        "SELECT became FROM step_changes WHERE step_id = ?1 AND message_id = ?2 AND field = ?3",
        params![step, id, Field::Snooze.column()],
        |row| row.get(0),
    )?;
    let Some(became) = became else {
        return Ok(MovedTo::Folder);
    };
    let value = Value::read(db, "step_changes", "became", &became)?;
    let is_later =
        matches!(value, Value::Snooze { until: Some(until), .. } if until > now.unix_millis());
    Ok(if is_later {
        MovedTo::Sleep(value)
    } else {
        MovedTo::Over
    })
}

/// The messages in the temporary table `deleting` are about to go from here, and the server can still say no. One that it has, or can
/// have, in the Snoozed folder keeps its time until it is gone there too; the others' times end.
pub(crate) fn keep_until_deleted(db: Db<'_>) -> Result<(), StoreError> {
    let asleep = format!(
        "SELECT m.id, m.account_id, m.server_id FROM deleting AS d JOIN messages AS m ON m.id = d.id \
         WHERE EXISTS (SELECT 1 FROM snoozed_folders AS f WHERE f.account_id = m.account_id \
           AND f.folder_id = coalesce({}, f.folder_id)) \
         OR EXISTS (SELECT 1 FROM snoozed_folders AS f JOIN message_shadows AS u ON u.message_id = m.id \
           WHERE f.account_id = m.account_id AND u.unsure = 1)",
        overlay::SERVER_FOLDER
    );
    db.run(
        &format!(
            "DELETE FROM snoozes WHERE (account_id, server_id) IN (SELECT m.account_id, m.server_id \
             FROM deleting AS d JOIN messages AS m ON m.id = d.id) \
             AND (account_id, server_id) NOT IN (SELECT account_id, server_id FROM ({asleep}))"
        ),
        [],
    )?;
    let without_time = db.all(
        &format!(
            "SELECT a.id FROM ({asleep}) AS a WHERE NOT EXISTS (SELECT 1 FROM snoozes AS s \
             WHERE s.account_id = a.account_id AND s.server_id = a.server_id)"
        ),
        [],
        |row| row.get::<_, i64>(0),
    )?;
    for id in without_time {
        if let Some(until) = ended(db, id)? {
            write(db, id, Some(until), Some(until))?;
        }
    }
    Ok(())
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

/// Two rows became message `id`. One had the time, and the user can have moved the other out of the Snoozed folder, which noted no time that it
/// ended: that is made up for here, so that the time counts again when the move comes to nothing.
pub(crate) fn ends_with_the_other(db: Db<'_>, id: i64) -> Result<(), StoreError> {
    let has_time = matches!(kept(db, id)?, Some(Value::Snooze { until: Some(_), .. }));
    if has_time
        && !is_in_place(db, id)?
        && let Some(step) = overlay::step_of(db, id, Field::Place)?
    {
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

/// Whether snoozed messages are in `folder`.
pub(crate) fn is_place(db: Db<'_>, folder: Option<i64>) -> Result<bool, StoreError> {
    db.exists(
        "SELECT 1 FROM snoozed_folders WHERE folder_id = ?1",
        [folder],
    )
}

/// A full pass of `folder` ended, and it is where snoozed messages are. The time of one that the pass did not see goes over to whatever
/// it can be under another id: the server can have numbered the folder anew, and not every message is found again for certain. Of several
/// times the earliest holds, as too early is better than never. One whose time came meanwhile was shown already, and could not be moved
/// under an id that is no more; what it can be comes back at once.
pub(crate) fn hand_over(db: Db<'_>, folder: i64, pass: i64) -> Result<(), StoreError> {
    if !is_place(db, Some(folder))? {
        return Ok(());
    }
    let unseen = db.all(
        &format!(
            "SELECT m.id, coalesce(s.until, m.stands_at) FROM messages AS m \
             LEFT JOIN snoozes AS s ON s.account_id = m.account_id AND s.server_id = m.server_id \
             WHERE {} = ?1 AND m.sync_mark < ?2 AND coalesce(s.until, m.stands_at) IS NOT NULL \
             ORDER BY 2, 1",
            overlay::SERVER_FOLDER
        ),
        [folder, pass],
        |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
    )?;
    let mut times = BTreeMap::new();
    for (id, until) in unseen {
        let can_be = db.all(
            &format!(
                "SELECT m.id FROM messages AS m JOIN (SELECT internet_id, size, \
                   coalesce(arrived_at, received_at) AS received_at FROM messages WHERE id = ?1) AS was \
                 WHERE m.folder_id = ?2 AND m.sync_mark >= ?3 \
                 AND NOT EXISTS (SELECT 1 FROM snoozes AS s \
                   WHERE s.account_id = m.account_id AND s.server_id = m.server_id) AND {CAN_BE}"
            ),
            [id, folder, pass],
            |row| row.get::<_, i64>(0),
        )?;
        // Of two that are the same mail, one can be here and the other still missing: its time waits for it.
        if can_be.iter().all(|other| times.contains_key(other)) {
            db.run(
                "UPDATE snoozes SET (internet_id, received_at, size) = \
                 (SELECT internet_id, coalesce(arrived_at, received_at), size FROM messages WHERE id = ?1) \
                 WHERE (account_id, server_id) = (SELECT account_id, server_id FROM messages WHERE id = ?1)",
                [id],
            )?;
            for other in can_be {
                times
                    .entry(other)
                    .and_modify(|time| *time = until.min(*time));
            }
            continue;
        }
        for other in can_be {
            times
                .entry(other)
                .and_modify(|time: &mut i64| *time = until.min(*time))
                .or_insert(until);
        }
        db.run(
            "DELETE FROM snoozes WHERE (account_id, server_id) = \
             (SELECT account_id, server_id FROM messages WHERE id = ?1)",
            [id],
        )?;
    }
    for (id, until) in times {
        write(db, id, Some(until), Some(until))?;
    }
    Ok(())
}

/// Message `id` came in with an id that was not known. When it is in the Snoozed folder and a time waits there for a message that is not
/// here any more, and this can be that one, the time is its own: the server had numbered the folder anew and failed to give this message
/// until now. Of several times the earliest is taken, and the others go on waiting.
pub(crate) fn claim(db: Db<'_>, id: i64) -> Result<(), StoreError> {
    let waiting: Option<(String, String, i64)> = db.first(
        &format!(
            "SELECT was.account_id, was.server_id, was.until FROM messages AS m \
             JOIN snoozed_folders AS f ON f.account_id = m.account_id AND f.folder_id = m.folder_id \
             JOIN snoozes AS was ON was.account_id = m.account_id \
             WHERE m.id = ?1 AND was.received_at IS NOT NULL AND {CAN_BE} \
             AND NOT EXISTS (SELECT 1 FROM snoozes AS s \
               WHERE s.account_id = m.account_id AND s.server_id = m.server_id) \
             AND NOT EXISTS (SELECT 1 FROM messages AS o \
               WHERE o.account_id = was.account_id AND o.server_id = was.server_id) \
             AND NOT EXISTS (SELECT 1 FROM message_deletions AS d \
               WHERE d.account_id = was.account_id AND d.server_id = was.server_id) \
             ORDER BY was.until, was.server_id LIMIT 1"
        ),
        [id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    if let Some((account, server_id, until)) = waiting {
        db.run(
            "DELETE FROM snoozes WHERE account_id = ?1 AND server_id = ?2",
            [account, server_id],
        )?;
        write(db, id, Some(until), Some(until))?;
    }
    Ok(())
}

/// The time of `server_id`, which is not here any more, goes over to a message that is here already and can be that one.
pub(crate) fn offer(db: Db<'_>, account: &str, server_id: &str) -> Result<(), StoreError> {
    let here: Option<i64> = db.first(
        &format!(
            "SELECT m.id FROM snoozes AS was \
             JOIN snoozed_folders AS f ON f.account_id = was.account_id \
             JOIN messages AS m ON m.folder_id = f.folder_id AND m.account_id = was.account_id \
             WHERE was.account_id = ?1 AND was.server_id = ?2 AND was.received_at IS NOT NULL AND {CAN_BE} \
             AND NOT EXISTS (SELECT 1 FROM snoozes AS s \
               WHERE s.account_id = m.account_id AND s.server_id = m.server_id) \
             ORDER BY m.id LIMIT 1"
        ),
        [account, server_id],
        |row| row.get(0),
    )?;
    here.map_or(Ok(()), |id| claim(db, id))
}

/// When the next message comes back.
pub(crate) fn next(db: Db<'_>) -> Result<Option<Timestamp>, StoreError> {
    let next: Option<Option<i64>> =
        db.first("SELECT min(until) FROM snoozes", [], |row| row.get(0))?;
    Ok(next.flatten().map(Timestamp::from_unix_millis))
}

/// Wakes messages `ids` of `account` before their time, as [`wake`] does when it has come. Without an Inbox nothing is done.
pub(crate) fn wake_all(
    db: Db<'_>,
    account: &str,
    ids: &[i64],
    now: Timestamp,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    let Some(inbox) = organise::with_role(db, account, FolderRole::Inbox)? else {
        return Ok(());
    };
    let Some(&last) = ids.last() else {
        return Ok(());
    };
    let step = steps::begin(db, &ActionKind::Woke)?;
    for &id in ids {
        bring_back(db, id, inbox, now.unix_millis(), step)?;
        touched.message(db, id)?;
    }
    let woken = u32::try_from(ids.len()).unwrap_or(u32::MAX);
    steps::finish(db, step, woken, (woken == 1).then_some(last), &[], false)?;
    Ok(())
}

/// Message `id` goes back into `inbox` in step `step`, unread and standing at `at`.
fn bring_back(db: Db<'_>, id: i64, inbox: i64, at: i64, step: i64) -> Result<(), StoreError> {
    let back = Value::Snooze {
        until: None,
        stands: Some(at),
    };
    overlay::change(db, id, &Value::place(inbox), step)?;
    overlay::change(db, id, &Value::Read(false), step)?;
    set(db, id, &back, step)?;
    Ok(())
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
        bring_back(db, id, inbox, until, step)?;
        woken = woken.saturating_add(1);
        last = Some(id);
        touched.message(db, id)?;
    }
    if let Some(step) = step {
        steps::finish(db, step, woken, last.filter(|_| woken == 1), &[], false)?;
    }
    Ok(touched)
}
