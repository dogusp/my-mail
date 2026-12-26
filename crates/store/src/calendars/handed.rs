//! What was ever handed out to be asked of a server. **Here alone it is decided whether something is asked for as new**: people get a
//! second invitation when that is said of what may have been done.
//!
//! It hangs on what guests would get and not on the change that wants it: which meeting (the name it has in everybody's calendar, and
//! the server's id), what kind of mail, and which occurrence. A change can be given another plan, be let go and be made anew; what was
//! handed out for it stays. A row is written before anything goes out, in the same transaction, and **only a certain end of the same
//! takes it away** ([`settle`]), or that nothing went out ([`not_sent`]).

use std::fmt::Write as _;

use my_mail_model::{CalendarWork, ContactWork, EventWork, NewItemKey, Timestamp};
use rusqlite::params;

use super::changes::ItemCall;
use super::rows::{ChangeRow, EventRow};
use crate::StoreError;
use crate::contacts::rows::{GroupRow, PersonRow};
use crate::db::Db;

/// Mail that guests may have got already: it was handed out, and nobody knows for certain that it did not reach them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ToldGuests {
    /// An invitation, or word of a change.
    pub invited: bool,
    /// That a meeting is called off.
    pub called_off: bool,
}

/// What guests would get, or what else would be there twice.
struct Sent {
    /// Whom it is about: what is new by its key, everything else by each name it has.
    name: String,
    kind: &'static str,
    /// Which occurrence, `''` for all of it.
    key: String,
}

/// An invitation, or word of a change.
const INVITED: &str = "invited";
/// It is called off.
const CALLED_OFF: &str = "called_off";
/// The user's own answer.
const ANSWERED: &str = "answered";
/// Nobody else hears of it.
const OWN: &str = "own";

fn by_key(key: &NewItemKey) -> String {
    format!("key:{}", key.id())
}

/// The names of an event, or of the series it is of, and which occurrence it is.
fn names(db: Db<'_>, event: i64) -> Result<(Vec<String>, String), StoreError> {
    let Some(row) = EventRow::of(db, event)? else {
        return Ok((Vec::new(), String::new()));
    };
    let mut names = vec![format!("id:{}", row.family())];
    let uids: Vec<Vec<u8>> = db.all(
        "SELECT DISTINCT t.uid FROM event_texts AS t JOIN events AS e ON e.id = t.event_id WHERE t.uid IS NOT NULL \
           AND (e.id = ?1 OR (e.calendar_id = ?2 AND e.remote_id = ?3 AND e.key = ''))",
        params![event, row.calendar, row.family()],
        |row| row.get(0),
    )?;
    for uid in uids {
        let mut name = "uid:".to_owned();
        for byte in uid {
            // Writing into a text cannot fail.
            let _ = write!(name, "{byte:02x}");
        }
        names.push(name);
    }
    Ok((names, row.key))
}

/// Nobody hears of contacts, but one that is made twice is there twice.
fn of_contacts(
    db: Db<'_>,
    change: &ChangeRow,
    work: &ContactWork,
) -> Result<Vec<Sent>, StoreError> {
    let name = if let ContactWork::Create { key, .. } | ContactWork::CreateGroup { key, .. } = work
    {
        Some(by_key(key))
    } else if let Some(contact) = change.contact {
        PersonRow::of(db, contact)?.map(|row| format!("contact:{}", row.remote))
    } else if let Some(group) = change.group {
        let row = GroupRow::of(db, group)?;
        row.and_then(|row| row.remote.or(row.name_key))
            .map(|name| format!("group:{name}"))
    } else {
        None
    };
    Ok(name
        .map(|name| Sent {
            name,
            kind: OWN,
            key: String::new(),
        })
        .into_iter()
        .collect())
}

/// Everything that is handed out with a change.
fn sent(db: Db<'_>, change: &ChangeRow) -> Result<Vec<Sent>, StoreError> {
    let all_of = |name, kind| Sent {
        name,
        kind,
        key: String::new(),
    };
    let kinds: &[&'static str] = match &change.call {
        ItemCall::Calendar(call) => {
            return Ok(vec![match &call.work {
                CalendarWork::Create { key, .. } => all_of(by_key(key), OWN),
                CalendarWork::Change { calendar, .. } | CalendarWork::Delete { calendar } => {
                    all_of(format!("calendar:{}", calendar.as_str()), OWN)
                }
            }]);
        }
        ItemCall::Contact(call) => return of_contacts(db, change, &call.work),
        // Which stage it is in only the provider knows: it is made there, and called off here.
        ItemCall::Move(_) => &[INVITED, CALLED_OFF],
        ItemCall::Event(call) => match &call.work {
            EventWork::Cut { .. } | EventWork::End { .. } => &[INVITED, CALLED_OFF],
            EventWork::Create { .. } | EventWork::Change { .. } => &[INVITED],
            EventWork::Answer { .. } | EventWork::Take { .. } => &[ANSWERED],
            EventWork::Delete { .. } => &[CALLED_OFF],
        },
    };
    let mut sent = Vec::new();
    if let Some(key) = change.call.key() {
        sent.push(all_of(by_key(key), INVITED));
    }
    if let Some(event) = change.event {
        let (names, key) = names(db, event)?;
        for name in names {
            sent.extend(kinds.iter().map(|kind| Sent {
                name: name.clone(),
                kind,
                key: key.clone(),
            }));
        }
    }
    Ok(sent)
}

/// When it was handed out before. **`None` is the only way to something being asked for as new**, and is said only when nothing of
/// it ever was: not with this change in any words or plan, nor with another one that wanted the same, whatever became of that. Only
/// the stages before this one of the same plan say nothing, as they are over.
pub(crate) fn before(db: Db<'_>, change: &ChangeRow) -> Result<Option<Timestamp>, StoreError> {
    let mut last: Option<i64> = db
        .first(
            "SELECT max(at) FROM handed_out WHERE change_id = ?1 AND NOT (plan = ?2 AND stage < ?3)",
            params![change.id, change.plan, change.stage],
            |row| row.get(0),
        )?
        .flatten();
    for one in sent(db, change)? {
        let other: Option<i64> = db
            .first(
                "SELECT max(at) FROM handed_out WHERE account_id = ?1 AND name = ?2 AND kind = ?3 AND key = ?4 AND change_id <> ?5",
                params![change.account.to_string(), one.name, one.kind, one.key, change.id],
                |row| row.get(0),
            )?
            .flatten();
        last = last.max(other);
    }
    Ok(last.map(Timestamp::from_unix_millis))
}

/// When a change was handed out first, as it is planned now.
pub(super) fn first(db: Db<'_>, change: &ChangeRow) -> Result<Option<Timestamp>, StoreError> {
    let at: Option<Option<i64>> = db.first(
        "SELECT min(first_at) FROM handed_out WHERE change_id = ?1 AND plan = ?2",
        params![change.id, change.plan],
        |row| row.get(0),
    )?;
    Ok(at.flatten().map(Timestamp::from_unix_millis))
}

/// What mail to guests was handed out with a change, in any plan and stage of it.
pub(super) fn with(db: Db<'_>, change: &ChangeRow) -> Result<ToldGuests, StoreError> {
    let was = |kind: &str| {
        db.exists(
            "SELECT 1 FROM handed_out WHERE change_id = ?1 AND kind = ?2",
            params![change.id, kind],
        )
    };
    Ok(ToldGuests {
        invited: was(INVITED)?,
        called_off: was(CALLED_OFF)?,
    })
}

/// What of the mail this change would bring was handed out already with another one, which was let go or has no certain end. One that is on its
/// way for the first time is neither: the server is about to answer, this one waits for that, and is a change of its own.
pub(super) fn with_others(db: Db<'_>, change: &ChangeRow) -> Result<ToldGuests, StoreError> {
    let mut told = ToldGuests::default();
    for one in sent(db, change)? {
        let was = match one.kind {
            INVITED => &mut told.invited,
            CALLED_OFF => &mut told.called_off,
            _ => continue,
        };
        *was = *was
            || db.exists(
                "SELECT 1 FROM handed_out AS h WHERE account_id = ?1 AND name = ?2 AND kind = ?3 AND key = ?4 AND change_id <> ?5 \
                   AND NOT (h.first_at IS NOT NULL AND h.first_at = h.at AND EXISTS (SELECT 1 FROM item_changes AS c \
                     WHERE c.id = h.change_id AND c.state = 'asked' AND c.plan = h.plan AND c.stage = h.stage))",
                params![change.account.to_string(), one.name, one.kind, one.key, change.id],
            )?;
    }
    Ok(told)
}

/// Writes down that a change is handed out now, as it stands. Before it is.
pub(crate) fn note(db: Db<'_>, change: &ChangeRow, now: Timestamp) -> Result<(), StoreError> {
    let sent = sent(db, change)?;
    if sent.is_empty() {
        // It would go out, and nobody could tell later.
        return Err(db.invalid("item_changes", "event_id"));
    }
    for one in sent {
        db.run(
            "INSERT INTO handed_out (account_id, name, kind, key, change_id, plan, stage, at, first_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8) \
             ON CONFLICT (change_id, plan, stage, name, kind, key) DO UPDATE SET at = excluded.at",
            params![
                change.account.to_string(),
                one.name,
                one.kind,
                one.key,
                change.id,
                change.plan,
                change.stage,
                now.unix_millis()
            ],
        )?;
    }
    Ok(())
}

/// The server could not say what became of an earlier time, and nothing was done by this one: it counts as asked at `last_at`.
pub(crate) fn not_counted(
    db: Db<'_>,
    change: &ChangeRow,
    last_at: Timestamp,
) -> Result<(), StoreError> {
    db.run(
        "UPDATE handed_out SET at = ?4 WHERE change_id = ?1 AND plan = ?2 AND stage = ?3",
        params![change.id, change.plan, change.stage, last_at.unix_millis()],
    )?;
    Ok(())
}

/// The change was refused on this computer, before anything went out, when it was handed out for the first time: it is as if it had not been.
/// **For nothing else**: what a server was asked for stays, whatever it answered.
///
/// The table keeps what belongs to a change that is there, so that nothing is forgotten by mistake. Here the record belongs to no change: it says
/// what never was.
pub(crate) fn not_sent(db: Db<'_>, change: &ChangeRow) -> Result<(), StoreError> {
    db.run(
        "UPDATE handed_out SET change_id = 0 WHERE change_id = ?1 AND plan = ?2 AND stage = ?3",
        params![change.id, change.plan, change.stage],
    )?;
    db.run("DELETE FROM handed_out WHERE change_id = 0", [])?;
    Ok(())
}

/// The change came to its end and is gone, so what it is about is known for certain: nothing that was handed out for the same is open any
/// more. What other changes that are still there handed out stays theirs.
pub(crate) fn settle(db: Db<'_>, change: i64) -> Result<(), StoreError> {
    db.run(
        "DELETE FROM handed_out WHERE id IN (SELECT b.id FROM handed_out AS a JOIN handed_out AS b ON b.account_id = a.account_id \
           AND b.name = a.name AND b.kind = a.kind AND b.key = a.key WHERE a.change_id = ?1 \
           AND NOT EXISTS (SELECT 1 FROM item_changes AS c WHERE c.id = b.change_id))",
        [change],
    )?;
    Ok(())
}
