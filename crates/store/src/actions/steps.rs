//! The steps a user takes: what each did, whether it can be undone, and what of it failed.
//!
//! A step is one thing the user did, to one message or to ten thousand. Its rows in `step_changes`
//! say what became of each message, which is what Undo and "Try again" work from. The history is
//! of this run ([`HISTORY`] steps); a step that is not in it any more is kept only while something of it
//! is on its way or its failure has not been told.

use my_mail_model::{AccountId, ActionKind, FailureReason, FolderName, StepId, Subject, Timestamp};
use rusqlite::params;
use std::collections::BTreeSet;

use super::kind::{self, reason_column, reason_from_column};
use super::organise::Other;
use super::value::{Field, Value};
use super::{overlay, snooze};
use crate::StoreError;
use crate::db::Db;

/// How many steps can be undone (DESIGN, `undoDepth`).
pub const HISTORY: u32 = 20;
/// How many steps whose failure was told are kept for "Try again".
const RETRIES_KEPT: i64 = 20;

/// Whether something of step `?` is on its way: the condition on `s.id`.
const ON_ITS_WAY: &str = "(EXISTS (SELECT 1 FROM message_changes AS c WHERE c.step_id = s.id) \
     OR EXISTS (SELECT 1 FROM message_deletions AS d WHERE d.step_id = s.id) \
     OR EXISTS (SELECT 1 FROM folder_changes AS f WHERE f.step_id = s.id) \
     OR EXISTS (SELECT 1 FROM categories AS k WHERE k.step_id = s.id) \
     OR EXISTS (SELECT 1 FROM sender_rules AS r WHERE r.step_id = s.id))";

/// The newest step that can be undone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryStep {
    /// The step.
    pub step: StepId,
    /// What it was.
    pub kind: ActionKind,
    /// How many messages it changed.
    pub messages: u32,
}

/// What failed of a step, once nothing of it is on its way any more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepFailure {
    /// The step.
    pub step: StepId,
    /// What it was.
    pub kind: ActionKind,
    /// How many of its messages failed; 0 when it was about a folder, a category or a sender.
    pub failed: u32,
    /// How many messages it was about.
    pub messages: u32,
    /// The message's subject, when it was about one.
    pub subject: Option<Subject>,
    /// The account, when what failed is of one; `None` also for a folder. What is a category at one is a label at another
    /// ([`Capabilities::tags`](my_mail_model::Capabilities)).
    pub account: Option<AccountId>,
    /// The folder the messages are back in, when it is one.
    pub back_in: Option<FolderName>,
    /// Why; the most common reason when there are several.
    pub reason: FailureReason,
    /// The technical detail.
    pub details: Option<String>,
}

fn step_id(db: Db<'_>, id: i64) -> Result<StepId, StoreError> {
    StepId::from_raw(id).ok_or_else(|| db.invalid("action_steps", "id"))
}

/// Starts a step.
pub(crate) fn begin(db: Db<'_>, kind: &ActionKind) -> Result<i64, StoreError> {
    let id = db.first(
        "INSERT INTO action_steps (kind, begun_at) VALUES (?1, ?2) RETURNING id",
        params![kind::write(kind), Timestamp::now().unix_millis()],
        |row| row.get(0),
    )?;
    id.ok_or_else(|| db.invalid("action_steps", "id"))
}

/// Ends a step that changed `messages` messages (`only`: the one) and `others`, and puts it in the
/// history when it can be undone.
pub(crate) fn finish(
    db: Db<'_>,
    step: i64,
    messages: u32,
    only: Option<i64>,
    others: &[Other],
    undoable: bool,
) -> Result<(), StoreError> {
    // Plain data with text keys: it always has a JSON form.
    let others = serde_json::to_string(others).unwrap_or_default();
    db.run(
        "UPDATE action_steps SET messages = ?2, \
         subject = coalesce(subject, (SELECT subject FROM messages WHERE id = ?3)), \
         others = ?4, undoable = ?5 WHERE id = ?1",
        params![step, messages, only, others, undoable],
    )?;
    if undoable {
        db.run(
            "UPDATE action_steps SET undoable = 0 WHERE undoable = 1 AND id NOT IN \
             (SELECT id FROM action_steps WHERE undoable = 1 ORDER BY id DESC LIMIT ?1)",
            [HISTORY],
        )?;
    }
    tidy(db)
}

/// Drops the steps nobody needs any more. The moves of a message stay until it is where it was moved to: only they say where it was before
/// ([`did_not_arrive`]).
fn tidy(db: Db<'_>) -> Result<(), StoreError> {
    db.run(
        &format!(
            "DELETE FROM action_steps AS s WHERE s.undoable = 0 AND NOT {ON_ITS_WAY} \
             AND NOT EXISTS (SELECT 1 FROM read_marks AS r WHERE r.step_id = s.id) \
             AND NOT EXISTS (SELECT 1 FROM step_changes AS c WHERE c.step_id = s.id AND c.field = 4 \
                   AND (EXISTS (SELECT 1 FROM message_arrivals AS a WHERE a.message_id = c.message_id) \
                        OR EXISTS (SELECT 1 FROM message_shadows AS h WHERE h.message_id = c.message_id))) \
             AND ((s.failed IS NULL AND NOT EXISTS (SELECT 1 FROM step_changes AS c \
                   WHERE c.step_id = s.id AND c.failed IS NOT NULL)) \
                  OR (s.told = 1 AND s.id <= (SELECT max(id) FROM action_steps) - {RETRIES_KEPT}))"
        ),
        [],
    )?;
    Ok(())
}

/// A new run: the history is of the run before.
pub(crate) fn new_run(db: Db<'_>) -> Result<(), StoreError> {
    db.run(
        "UPDATE action_steps SET undoable = 0 WHERE undoable = 1",
        [],
    )?;
    tidy(db)
}

pub(crate) fn newest(db: Db<'_>) -> Result<Option<HistoryStep>, StoreError> {
    let row = db.first(
        "SELECT id, kind, messages FROM action_steps WHERE undoable = 1 ORDER BY id DESC LIMIT 1",
        [],
        |row| Ok((row.get(0)?, row.get::<_, String>(1)?, row.get(2)?)),
    )?;
    row.map(|(id, kind, messages)| {
        Ok(HistoryStep {
            step: step_id(db, id)?,
            kind: kind::read(db, &kind)?,
            messages,
        })
    })
    .transpose()
}

/// The steps with something on its way to the server, each with the account it is of: one that is about
/// several accounts has a row for each.
pub(super) const WAITING: &str = "(SELECT c.step_id, m.account_id FROM message_changes AS c \
     JOIN messages AS m ON m.id = c.message_id \
     UNION SELECT step_id, account_id FROM message_deletions \
     UNION SELECT f.step_id, o.account_id FROM folder_changes AS f \
     JOIN folders AS o ON o.id = f.folder_id \
     UNION SELECT step_id, account_id FROM categories WHERE step_id IS NOT NULL \
     UNION SELECT step_id, account_id FROM sender_rules WHERE step_id IS NOT NULL)";

/// How many steps have something on its way to the server. Those of an account whose removal waits for
/// its Undo to pass do not count: nothing of it is sent, unless it comes back.
pub(crate) fn waiting(db: Db<'_>) -> Result<u32, StoreError> {
    db.count(
        &format!(
            "SELECT count(DISTINCT w.step_id) FROM {WAITING} AS w \
             JOIN accounts AS a ON a.id = w.account_id WHERE a.removal_pending = 0"
        ),
        [],
    )
}

/// The same of one account, whatever is about to become of it. "Mark all as read" is among them while mail
/// it is about is still to come in: that wish is only here.
pub(crate) fn waiting_of(db: Db<'_>, account: &str) -> Result<u32, StoreError> {
    db.count(
        &format!(
            "SELECT count(DISTINCT step_id) FROM (SELECT step_id, account_id FROM {WAITING} \
             UNION SELECT r.step_id, f.account_id FROM read_marks AS r \
             JOIN folders AS f ON f.id = r.folder_id) WHERE account_id = ?1"
        ),
        [account],
    )
}

/// What a step was and did, as stored.
pub(crate) struct Step {
    pub(crate) id: i64,
    pub(crate) kind: ActionKind,
    pub(crate) others: Vec<Other>,
}

pub(crate) fn load(db: Db<'_>, id: i64) -> Result<Option<Step>, StoreError> {
    let row = db.first(
        "SELECT kind, others FROM action_steps WHERE id = ?1",
        [id],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
    )?;
    row.map(|(kind, others)| {
        Ok(Step {
            id,
            kind: kind::read(db, &kind)?,
            others: serde_json::from_str(&others)
                .map_err(|_| db.invalid("action_steps", "others"))?,
        })
    })
    .transpose()
}

/// Whether step `id` can be undone.
pub(crate) fn is_undoable(db: Db<'_>, id: i64) -> Result<bool, StoreError> {
    db.exists(
        "SELECT 1 FROM action_steps WHERE id = ?1 AND undoable = 1",
        [id],
    )
}

/// What a step did to one field of one message.
pub(crate) struct Done {
    /// Our id of the message now; `None` when it is gone.
    pub(crate) message: Option<i64>,
    pub(crate) was: Value,
    pub(crate) became: Value,
    /// Why it failed, when it did.
    pub(crate) failed: Option<FailureReason>,
    /// For a deletion for good: the folder the user saw it in, the bin that lay in, and how.
    pub(crate) seen: Option<(i64, Option<i64>, Option<String>)>,
}

/// What step `id` did, message by message; only what `failed`, when asked.
pub(crate) fn done(db: Db<'_>, id: i64, failed: bool) -> Result<Vec<Done>, StoreError> {
    let rows = db.all(
        "SELECT message_id, account_id, server_id, was, became, failed, seen_in, seen_bin, seen_way \
         FROM step_changes \
         WHERE step_id = ?1 AND (?2 = 0 OR failed IS NOT NULL) ORDER BY message_id, field",
        params![id, failed],
        |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, Option<String>>(5)?,
                (
                    row.get::<_, Option<i64>>(6)?,
                    row.get::<_, Option<i64>>(7)?,
                    row.get::<_, Option<String>>(8)?,
                ),
            ))
        },
    )?;
    let mut done = Vec::with_capacity(rows.len());
    for (id, account, server_id, was, became, failed, (seen_in, seen_bin, seen_way)) in rows {
        // The row may have come anew since, with another id: the server's id tells.
        let message = if overlay::identity(db, id)?.is_some() {
            Some(id)
        } else {
            overlay::find(db, &account, &server_id)?
        };
        done.push(Done {
            message,
            was: Value::read(db, "step_changes", "was", &was)?,
            became: Value::read(db, "step_changes", "became", &became)?,
            failed: failed.as_deref().map(reason_from_column),
            seen: seen_in.map(|folder| (folder, seen_bin, seen_way)),
        });
    }
    Ok(done)
}

/// Takes back one field of a message, for step `step`, when it still is as it became. Answers whether
/// it changed, and `None` when the folder it was in is gone.
pub(crate) fn take_back(
    db: Db<'_>,
    message: i64,
    was: &Value,
    became: &Value,
    step: i64,
) -> Result<Option<bool>, StoreError> {
    let back = match (was, became) {
        (_, Value::Categories(delta)) => {
            return overlay::change(db, message, &Value::Categories(delta.undone()), step)
                .map(Some);
        }
        (_, Value::Snooze { .. }) => {
            // It can have lost where it stands since, and be in the Snoozed folder again by this very step.
            if !snooze::has(db, message, became)? && !snooze::is_without_time(db, message)? {
                return Ok(Some(false));
            }
            return snooze::set(db, message, was, step).map(Some);
        }
        (_, Value::Gone) => return Ok(Some(false)),
        (was, _) => was.clone(),
    };
    let Some(now) = overlay::shown(db, message)? else {
        return Ok(Some(false));
    };
    if !now.has(became) {
        return Ok(Some(false));
    }
    if let Value::Place {
        folder: Some(folder),
        ..
    } = back
        && !db.exists("SELECT 1 FROM folders WHERE id = ?1", [folder])?
    {
        return Ok(None);
    }
    overlay::change(db, message, &back, step).map(Some)
}

/// The server refused one field of message `id`: it goes back to what the server has, and the step it
/// belongs to keeps why.
pub(crate) fn refuse(
    db: Db<'_>,
    id: i64,
    field: Field,
    step: i64,
    reason: FailureReason,
    details: Option<&str>,
    now: Timestamp,
) -> Result<(), StoreError> {
    let (Some(shadow), Some(now_shown)) = (overlay::shadow(db, id)?, overlay::shown(db, id)?)
    else {
        return Ok(());
    };
    let mut shown = now_shown.clone();
    match field {
        Field::Categories => shown.categories.clone_from(&shadow.state.categories),
        Field::Place => shown.place_as(&shadow.state),
        field => shown.set(&shadow.state.get(field)),
    }
    overlay::drop_change(db, id, field)?;
    overlay::show(db, id, &now_shown, &shown)?;
    db.run(
        "UPDATE step_changes SET failed = ?4, details = ?5 \
         WHERE step_id = ?1 AND message_id = ?2 AND field = ?3",
        params![step, id, field.column(), reason_column(reason), details],
    )?;
    if field == Field::Place {
        snooze::was_not_moved(db, id, step, reason, now)?;
    }
    overlay::settle(db, id)
}

/// The step that asked for the move `arrival` tells of, when message `id` was in `from` before it: the server had it there last, or the user
/// saw it there. Several moves are one at the server when none was sent before the next, so the user saw it where the first of them began.
pub(crate) fn that_moved(
    db: Db<'_>,
    id: i64,
    from: i64,
    arrival: &overlay::Arrival,
) -> Result<Option<i64>, StoreError> {
    if arrival.into == from {
        return Ok(None);
    }
    let moves = db.all(
        "SELECT step_id, was, became FROM step_changes \
         WHERE message_id = ?1 AND field = ?2 AND failed IS NULL ORDER BY step_id DESC",
        params![id, Field::Place.column()],
        |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        },
    )?;
    let folder = |column, text: &str| {
        Ok::<_, StoreError>(match Value::read(db, "step_changes", column, text)? {
            Value::Place { folder, .. } => folder,
            _ => None,
        })
    };
    let mut came_to = Some(arrival.into);
    for (_, was, became) in &moves {
        if folder("became", became)? != came_to {
            break;
        }
        came_to = folder("was", was)?;
        if arrival.came_from == Some(from) || came_to == Some(from) {
            return Ok(moves.first().map(|(step, ..)| *step));
        }
    }
    Ok(None)
}

/// The server said that it moved message `id`, no page of the folder named it, and now it says that the message is `there`: when that is where
/// it was before, the move was not done, and the step says so. Another device can have moved it back as well, which nobody can tell apart; the
/// user finds the message where it was either way, and is told rather than left to wonder. When it was sent on since, it says nothing.
pub(crate) fn did_not_arrive(
    db: Db<'_>,
    id: i64,
    arrival: &overlay::Arrival,
    there: i64,
    now: Timestamp,
) -> Result<(), StoreError> {
    if arrival.overtaken {
        return Ok(());
    }
    if let Some(step) = that_moved(db, id, there, arrival)? {
        db.run(
            "UPDATE step_changes SET failed = ?4 WHERE step_id = ?1 AND message_id = ?2 AND field = ?3",
            params![
                step,
                id,
                Field::Place.column(),
                reason_column(FailureReason::NoAnswer)
            ],
        )?;
        snooze::was_not_moved(db, id, step, FailureReason::NoAnswer, now)?;
        db.run("UPDATE action_steps SET told = 0 WHERE id = ?1", [step])?;
    }
    Ok(())
}

/// The deletion of a message failed.
pub(crate) fn fail_deletion(
    db: Db<'_>,
    step: i64,
    account: &str,
    server_id: &str,
    reason: FailureReason,
    details: Option<&str>,
) -> Result<(), StoreError> {
    db.run(
        "UPDATE step_changes SET failed = ?4, details = ?5 \
         WHERE step_id = ?1 AND account_id = ?2 AND server_id = ?3",
        params![step, account, server_id, reason_column(reason), details],
    )?;
    Ok(())
}

/// What a step did besides messages failed.
pub(crate) fn fail(
    db: Db<'_>,
    step: i64,
    reason: FailureReason,
    details: Option<&str>,
) -> Result<(), StoreError> {
    db.run(
        "UPDATE action_steps SET failed = ?2, details = ?3 WHERE id = ?1",
        params![step, reason_column(reason), details],
    )?;
    Ok(())
}

/// The failures not told yet, of steps with nothing on its way any more; each is given once.
pub(crate) fn failures(db: Db<'_>) -> Result<Vec<StepFailure>, StoreError> {
    let failures = untold(db)?;
    for failure in &failures {
        was_told(db, failure.step)?;
    }
    Ok(failures)
}

/// The user knows that this step failed.
pub(crate) fn was_told(db: Db<'_>, step: StepId) -> Result<(), StoreError> {
    db.run(
        "UPDATE action_steps SET told = 1 WHERE id = ?1",
        [step.raw()],
    )?;
    Ok(())
}

/// The failures not told yet, of steps with nothing on its way any more. They stay so until [`was_told`].
pub(crate) fn untold(db: Db<'_>) -> Result<Vec<StepFailure>, StoreError> {
    let ready = db.all(
        &format!(
            "SELECT s.id, s.kind, s.messages, s.subject, s.failed, s.details \
             FROM action_steps AS s WHERE s.told = 0 AND (s.failed IS NOT NULL OR EXISTS \
             (SELECT 1 FROM step_changes AS c WHERE c.step_id = s.id AND c.failed IS NOT NULL)) \
             AND NOT {ON_ITS_WAY} ORDER BY s.id"
        ),
        [],
        |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, u32>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
            ))
        },
    )?;
    let mut failures = Vec::with_capacity(ready.len());
    for (id, kind, messages, subject, own, own_details) in ready {
        let failed = db.count(
            "SELECT count(DISTINCT message_id) FROM step_changes \
             WHERE step_id = ?1 AND failed IS NOT NULL",
            [id],
        )?;
        let common: Option<(String, Option<String>)> = db.first(
            "SELECT failed, max(details) FROM step_changes WHERE step_id = ?1 \
             AND failed IS NOT NULL GROUP BY failed ORDER BY count(*) DESC, failed LIMIT 1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let (reason, details) = match (own, common) {
            (Some(own), _) => (own, own_details),
            (None, Some(common)) => common,
            (None, None) => continue,
        };
        if let Some(rule) = crate::rules::of_step(db, id)? {
            // Nobody did this a moment ago: it is said where the rule is shown.
            let is_folder_gone = reason_from_column(&reason) == FailureReason::FolderGone;
            crate::rules::step_failed(db, rule, is_folder_gone)?;
            db.run("UPDATE action_steps SET told = 1 WHERE id = ?1", [id])?;
            continue;
        }
        let folders = db.all(
            "SELECT DISTINCT f.name FROM step_changes AS c \
             JOIN messages AS m ON m.id = c.message_id JOIN folders AS f ON f.id = m.folder_id \
             WHERE c.step_id = ?1 AND c.failed IS NOT NULL AND c.field = 4 LIMIT 2",
            [id],
            |row| row.get::<_, String>(0),
        )?;
        failures.push(StepFailure {
            step: step_id(db, id)?,
            kind: kind::read(db, &kind)?,
            failed,
            messages,
            subject: subject.as_deref().map(Subject::new),
            account: account_of(db, id)?,
            back_in: match folders.as_slice() {
                [only] => Some(FolderName::new(only)),
                _ => None,
            },
            reason: reason_from_column(&reason),
            details,
        });
    }
    Ok(failures)
}

/// The account step `id` failed in: that of its messages, or of the category or the sender it was about.
fn account_of(db: Db<'_>, id: i64) -> Result<Option<AccountId>, StoreError> {
    let mut accounts: BTreeSet<String> = db
        .all(
            "SELECT DISTINCT account_id FROM step_changes WHERE step_id = ?1 AND failed IS NOT NULL",
            [id],
            |row| row.get(0),
        )?
        .into_iter()
        .collect();
    if accounts.is_empty() {
        let others = load(db, id)?.map(|step| step.others).unwrap_or_default();
        accounts.extend(others.into_iter().filter_map(|other| match other {
            Other::Category { account, .. } | Other::Sender { account, .. } => Some(account),
            Other::Created { .. } | Other::Folder { .. } => None,
        }));
    }
    match (accounts.pop_first(), accounts.is_empty()) {
        (Some(only), true) => only
            .parse()
            .map(Some)
            .map_err(|_| db.invalid("step_changes", "account_id")),
        _ => Ok(None),
    }
}

/// Why step `id` failed at what it did besides messages, when it did.
pub(crate) fn failed_itself(db: Db<'_>, id: i64) -> Result<Option<FailureReason>, StoreError> {
    let reason: Option<String> = db.first(
        "SELECT failed FROM action_steps WHERE id = ?1 AND failed IS NOT NULL",
        [id],
        |row| row.get(0),
    )?;
    Ok(reason.as_deref().map(reason_from_column))
}

/// Replaces what step `id` did besides messages.
pub(crate) fn set_others(db: Db<'_>, id: i64, others: &[Other]) -> Result<(), StoreError> {
    db.run(
        "UPDATE action_steps SET others = ?2 WHERE id = ?1",
        params![id, serde_json::to_string(others).unwrap_or_default()],
    )?;
    Ok(())
}
