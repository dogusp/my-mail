//! What goes to the server next, and what comes of it.
//!
//! The engine asks for work ([`next`]), does it, and reports back. Before work is given out, what
//! is about to be sent is marked **unsure** in the same transaction, so whatever happens then (an
//! answer that never comes, a crash, a power cut) the next thing done about that message is to ask how it
//! is. Every change sets a state, so even a request that reached the server after all does nothing
//! twice.
//!
//! **The order.** First what has to be asked, then folders (messages may wait for one), then
//! messages by the age of the step, then what is deleted for good, then categories and senders. What was given out and came to nothing goes
//! behind all of that (`pace.rs`): a change the server never has time for holds up only what needs it. What is only in doubt, and can be a whole
//! mailbox, comes after what the user did.
//! Changes of one message go out in one list, its move last.
//!
//! **Categories** are sent to some servers as a whole list, so a list learnt long ago could undo what was done
//! elsewhere: the message is asked for just before. Where they are labels, only what is put on and taken off is sent.

use my_mail_model::{
    AccountId, CategoryName, Classification, FailureReason, FlagDates, FlagStatus, FolderId,
    MessageId, Places, RemoteMessage, ServerId, Timestamp, Whereabouts,
};
use rusqlite::params;

use super::organise::{CategoryWork, FolderWork, SenderWork};
use super::pace::{self, Turn};
use super::value::{Delta, Field, Value};
use super::{DeletionWork, Touched, begun, deletions, organise, overlay, steps};
use crate::StoreError;
use crate::db::Db;
use crate::ids::{Known, Renamed};
use crate::messages::At;
use crate::{folders, ids, mailbox_sync, messages, sync};

/// How many messages are asked for at a time.
const QUESTIONS: i64 = 20;
/// How many messages are deleted for good at a time.
const DELETIONS: i64 = 20;
/// How many times the server may fail at one thing before it counts as refused.
const TRIES: i64 = 5;

/// How often a change is sent at the engine's own pace when nobody can say what became of it. Such a report can be a server that is too busy,
/// for which the engine pauses the account, so it says less about the change than a failure does; and yet it has to end.
const UNKNOWN: i64 = 10;
/// How many times a message is looked for in vain before what the user did to it is given up.
const LOOKS: i64 = 2 * TRIES;
/// The wait after the first failure; it doubles.
pub(super) const FIRST_WAIT_MILLIS: i64 = 30_000;
/// How fresh a message's categories have to be to be sent back changed.
const FRESH_MILLIS: i64 = 60_000;

/// When to try again after `tries` failures; `None` when it has been enough.
pub(crate) fn retry_at(tries: i64, now: Timestamp) -> Option<Timestamp> {
    if tries >= TRIES {
        return None;
    }
    let wait = FIRST_WAIT_MILLIS << tries.clamp(1, TRIES).saturating_sub(1);
    Some(Timestamp::from_unix_millis(
        now.unix_millis().saturating_add(wait),
    ))
}

/// What the engine is to do now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Work {
    /// Ask the server how these messages are, and [tell the store](crate::Store::learn): what the user did to them waits for that.
    Ask(Vec<ServerId>),
    /// As [`Self::Ask`], but nothing of the user's waits for it. There can be very many: it comes after everything they did, and in no hurry.
    Check(Vec<ServerId>),
    /// Change these messages, and [report](crate::Store::messages_sent).
    Messages(Vec<MessageWork>),
    /// Delete these for good, each only after the server said where it is.
    Deletions(Vec<DeletionWork>),
    /// Create, change or delete a folder.
    Folder(FolderWork),
    /// Change the list of categories.
    Category(CategoryWork),
    /// Say where a sender's mail goes.
    Sender(SenderWork),
}

/// The changes of one message, in the order they are to be sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageWork {
    /// The message.
    pub message: MessageId,
    /// The server's id of it.
    pub server_id: ServerId,
    /// What to set.
    pub sends: Vec<Send>,
}

/// One change of one message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Send {
    /// Read or unread.
    Read(bool),
    /// The flag.
    Flag {
        /// How it is to be.
        status: FlagStatus,
        /// Its days.
        dates: Option<FlagDates>,
        /// Whether it must be taken away first, because the server would keep its old days.
        clear_first: bool,
    },
    /// Focused or Other.
    Focus(Classification),
    /// Categories it is to have, and those it is not to have.
    Categories {
        /// Those it does not have yet.
        add: Vec<CategoryName>,
        /// Those it has, as they are written there.
        remove: Vec<CategoryName>,
        /// All of them after that, for a server that takes nothing but the whole list.
        all: Vec<CategoryName>,
    },
    /// Its folder.
    Move {
        /// Our id of it.
        folder: FolderId,
        /// The server's.
        server_id: ServerId,
        /// Exactly the places it goes back into, in a mailbox that has labels, where the folder doesn't say all of them
        /// ([`Places::of_return`]).
        places: Option<Places>,
    },
}

/// What became of one [`Send`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sent {
    /// The server has it.
    Done,
    /// The server moved the message, which has this id from now on.
    Moved(ServerId),
    /// The server refused it.
    Refused(FailureReason, Option<String>),
    /// The server did not do this one, whatever it said (an OK included); to be tried again later.
    Failing,
    /// No answer, or it was not sent: the message has to be asked for.
    Unknown,
}

/// What became of [`Work::Messages`].
#[derive(Debug, Default)]
pub struct MessagesReport {
    /// One [`Sent`] for each [`Send`] of each message.
    pub outcomes: Vec<(MessageWork, Vec<Sent>)>,
    /// Set when the server was too busy for them or away.
    pub stopped: Option<Stopped>,
}

impl From<Vec<(MessageWork, Vec<Sent>)>> for MessagesReport {
    fn from(outcomes: Vec<(MessageWork, Vec<Sent>)>) -> Self {
        Self {
            outcomes,
            stopped: None,
        }
    }
}

/// The sending was ended by something that is not about any of the changes: a busy server, no connection, a sign-in to renew. What was not
/// done then is no try, and waits for as long as that lasts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stopped {
    /// When the server said to come back, if it did.
    pub until: Option<Timestamp>,
}

/// What the server says about a message that was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// It is there, in this place. Its own id can be another than the one asked for: it has that from now on.
    There(Box<RemoteMessage>, Whereabouts),
    /// It is gone.
    Gone,
}

/// The next work of `account`, if there is any now. What was given out and came to nothing goes behind all others ([`pace`]).
pub(crate) fn next(db: Db<'_>, account: &str, now: Timestamp) -> Result<Option<Work>, StoreError> {
    pace::distrust_the_future(db, now)?;
    let size = pace::size(db, account)?;
    let mut work = work_of(db, account, now, Turn::New, size)?;
    if work.is_none() {
        let turns = pace::turns(db, account)?;
        // What was given out last and came to nothing does not go again before one piece of what is only doubted.
        let latest = pace::latest(db, account)?;
        let (last, before): (Vec<i64>, _) = turns.iter().partition(|turn| Some(**turn) == latest);
        let of_the_user = |turn: &i64| work_of(db, account, now, Turn::Of(*turn), size);
        let new = || checks(db, account, now, Turn::New, size);
        let doubted = |turn: &i64| checks(db, account, now, Turn::Of(*turn), size);
        work = first(&before, of_the_user)?;
        if work.is_none() {
            work = new()?;
        }
        if work.is_none() {
            work = first(&turns, doubted)?;
        }
        if work.is_none() {
            work = first(&last, of_the_user)?;
        }
    }
    if let Some(work) = &work {
        pace::give(db, account, work, size, now)?;
    }
    Ok(work)
}

/// The first work there is in one of `turns`.
fn first(
    turns: &[i64],
    work: impl FnMut(&i64) -> Result<Option<Work>, StoreError>,
) -> Result<Option<Work>, StoreError> {
    turns
        .iter()
        .map(work)
        .find_map(Result::transpose)
        .transpose()
}

/// The messages that are in doubt though the user is not changing them, nor deleting the folder they may be in, which waits for them, among what had its turn then.
fn checks(
    db: Db<'_>,
    account: &str,
    now: Timestamp,
    turn: Turn,
    size: i64,
) -> Result<Option<Work>, StoreError> {
    let by_turn = match turn {
        Turn::New => "message_shadows_unsure",
        Turn::Of(_) => "message_shadows_by_turn",
    };
    let doubted = db.all(
        &format!(
            "SELECT m.server_id FROM message_shadows AS s INDEXED BY {by_turn} \
             CROSS JOIN messages AS m ON m.id = s.message_id \
             WHERE s.unsure = 1 AND {} AND m.account_id = ?1 AND (s.retry_at IS NULL OR s.retry_at <= ?2) \
             AND NOT EXISTS (SELECT 1 FROM message_changes AS c WHERE c.message_id = s.message_id) \
             AND NOT EXISTS (SELECT 1 FROM folder_changes AS x WHERE x.folder_id = s.folder_id AND x.forever = 1) LIMIT ?3",
            turn.of("s", now)
        ),
        params![account, now.unix_millis(), QUESTIONS.min(size)],
        |row| row.get::<_, String>(0),
    )?;
    Ok(Some(server_ids(db, doubted)?)
        .filter(|ids| !ids.is_empty())
        .map(Work::Check))
}

fn server_ids(db: Db<'_>, texts: Vec<String>) -> Result<Vec<ServerId>, StoreError> {
    let read = |id: String| id.parse().map_err(|_| db.invalid("messages", "server_id"));
    texts.into_iter().map(read).collect()
}

/// The next work of `account` among what the user did and had its turn then, at most `size` changes.
fn work_of(
    db: Db<'_>,
    account: &str,
    now: Timestamp,
    turn: Turn,
    size: i64,
) -> Result<Option<Work>, StoreError> {
    let is_turn = turn.of("s", now);
    // What is in doubt can be a whole mailbox, and what the user did is few. A folder is deleted only when it is known what is in it.
    let unsure = match turn {
        Turn::New => {
            "message_changes AS c CROSS JOIN message_shadows AS s ON s.message_id = c.message_id"
        }
        Turn::Of(_) => {
            "message_shadows AS s INDEXED BY message_shadows_by_turn \
             CROSS JOIN message_changes AS c ON c.message_id = s.message_id"
        }
    };
    let questions = db.all(
        &format!("SELECT server_id FROM ( \
         SELECT DISTINCT m.server_id FROM {unsure} CROSS JOIN messages AS m ON m.id = s.message_id \
           WHERE s.unsure = 1 AND {is_turn} AND m.account_id = ?1 AND (s.retry_at IS NULL OR s.retry_at <= ?2) \
         UNION ALL \
         SELECT m.server_id FROM folder_changes AS x \
           CROSS JOIN message_shadows AS s INDEXED BY message_shadows_by_folder ON s.folder_id = x.folder_id \
           CROSS JOIN messages AS m ON m.id = s.message_id \
           WHERE x.forever = 1 AND s.unsure = 1 AND {is_turn} AND m.account_id = ?1 AND (s.retry_at IS NULL OR s.retry_at <= ?2) \
           AND NOT EXISTS (SELECT 1 FROM message_changes AS c WHERE c.message_id = s.message_id) \
         UNION ALL \
         SELECT m.server_id FROM message_changes AS c INDEXED BY message_changes_of_categories \
           CROSS JOIN message_shadows AS s ON s.message_id = c.message_id \
           CROSS JOIN messages AS m ON m.id = c.message_id \
           WHERE c.field = 3 AND s.unsure = 0 AND s.places IS NULL AND {is_turn} AND coalesce(s.asked_at, 0) < ?2 - ?3 \
           AND m.account_id = ?1 AND (s.retry_at IS NULL OR s.retry_at <= ?2)) LIMIT ?4"),
        params![account, now.unix_millis(), FRESH_MILLIS, QUESTIONS.min(size)],
        |row| row.get::<_, String>(0),
    )?;
    if !questions.is_empty() {
        return Ok(Some(Work::Ask(server_ids(db, questions)?)));
    }
    if let Some(work) = organise::folder_work(db, account, now, turn)? {
        return Ok(Some(Work::Folder(work)));
    }
    let messages = messages_to_send(db, account, now, turn, size)?;
    if !messages.is_empty() {
        return Ok(Some(Work::Messages(messages)));
    }
    let deletions = deletions::work(db, account, now, turn, DELETIONS.min(size))?;
    if !deletions.is_empty() {
        return Ok(Some(Work::Deletions(deletions)));
    }
    if let Some(work) = organise::category_work(db, account, now, turn)? {
        return Ok(Some(Work::Category(work)));
    }
    Ok(organise::sender_work(db, account, now, turn)?.map(Work::Sender))
}

/// When something that was put off is due again. `now` is the time [`next`] had nothing at: with a later one, what became due in between would be
/// in neither answer, and wait until something else happens.
pub(crate) fn next_retry(
    db: Db<'_>,
    account: &str,
    now: Timestamp,
) -> Result<Option<Timestamp>, StoreError> {
    // A time that has passed is of something that waits for another change: that one's is what counts.
    let next: Option<Option<i64>> = db.first(
        "SELECT min(at) FROM ( \
         SELECT max(s.retry_at, coalesce(s.held_until, 0)) AS at \
           FROM message_shadows AS s INDEXED BY message_shadows_put_off \
           CROSS JOIN messages AS m ON m.id = s.message_id WHERE m.account_id = ?1 AND s.retry_at IS NOT NULL \
         UNION ALL SELECT max(s.held_until, coalesce(s.retry_at, 0)) \
           FROM message_shadows AS s INDEXED BY message_shadows_held \
           CROSS JOIN messages AS m ON m.id = s.message_id WHERE m.account_id = ?1 AND s.held_until IS NOT NULL \
         UNION ALL SELECT max(coalesce(retry_at, 0), coalesce(held_until, 0)) FROM message_deletions \
           WHERE account_id = ?1 \
         UNION ALL SELECT max(coalesce(c.retry_at, 0), coalesce(c.held_until, 0)) FROM folder_changes AS c \
           JOIN folders AS f ON f.id = c.folder_id WHERE f.account_id = ?1 \
         UNION ALL SELECT max(coalesce(retry_at, 0), coalesce(held_until, 0)) FROM categories \
           WHERE account_id = ?1 AND step_id IS NOT NULL \
         UNION ALL SELECT max(coalesce(retry_at, 0), coalesce(held_until, 0)) FROM sender_rules \
           WHERE account_id = ?1 AND step_id IS NOT NULL) WHERE at > ?2",
        params![account, now.unix_millis()],
        |row| row.get(0),
    )?;
    Ok(next.flatten().map(Timestamp::from_unix_millis))
}

/// The oldest changes that can be sent now, as messages with all of theirs, marked unsure.
fn messages_to_send(
    db: Db<'_>,
    account: &str,
    now: Timestamp,
    turn: Turn,
    size: i64,
) -> Result<Vec<MessageWork>, StoreError> {
    let is_turn = turn.of("s", now);
    let tables = match turn {
        Turn::New => {
            "message_changes AS c INDEXED BY message_changes_by_step \
             JOIN message_shadows AS s ON s.message_id = c.message_id"
        }
        Turn::Of(_) => {
            "message_shadows AS s INDEXED BY message_shadows_by_turn \
             CROSS JOIN message_changes AS c ON c.message_id = s.message_id"
        }
    };
    // A move into a folder the server does not have yet waits for it.
    let rows = db.all(
        &format!("SELECT c.message_id FROM {tables} \
         JOIN messages AS m ON m.id = c.message_id \
         WHERE m.account_id = ?1 AND {is_turn} AND s.unsure = 0 AND (s.retry_at IS NULL OR s.retry_at <= ?2) \
         AND (c.field <> 4 OR NOT EXISTS (SELECT 1 FROM folders AS f WHERE f.id = m.folder_id \
              AND f.server_id LIKE 'my-mail:new:%')) \
         ORDER BY c.step_id LIMIT ?3"),
        params![
            account,
            now.unix_millis(),
            // At most two of its changes are apart in the order of the steps for most messages.
            size.saturating_mul(2)
        ],
        |row| row.get::<_, i64>(0),
    )?;
    let mut work: Vec<MessageWork> = Vec::new();
    for id in rows {
        if i64::try_from(work.len()).is_ok_and(|len| len == size)
            || work.iter().any(|one| one.message.raw() == id)
        {
            continue;
        }
        let (Some(identity), Some(shadow)) = (overlay::identity(db, id)?, overlay::shadow(db, id)?)
        else {
            continue;
        };
        let mut sends = Vec::new();
        for change in overlay::changes(db, id)? {
            sends.extend(send(db, &shadow.state, &change.value)?);
        }
        if sends.is_empty() {
            continue;
        }
        db.run(
            "UPDATE message_shadows SET unsure = 1, retry_at = NULL WHERE message_id = ?1",
            [id],
        )?;
        for send in &sends {
            if let Send::Move { folder, .. } = send {
                overlay::overtaken(db, id, folder.raw(), true)?;
            }
        }
        work.push(MessageWork {
            message: MessageId::from_raw(id).ok_or_else(|| db.invalid("messages", "id"))?,
            server_id: identity
                .server_id
                .parse()
                .map_err(|_| db.invalid("messages", "server_id"))?,
            sends,
        });
    }
    Ok(work)
}

fn send(
    db: Db<'_>,
    server: &super::value::State,
    value: &Value,
) -> Result<Option<Send>, StoreError> {
    let invalid = || db.invalid("message_changes", "value");
    Ok(match value {
        Value::Read(read) => Some(Send::Read(*read)),
        Value::Flag(flag) => Some(Send::Flag {
            status: flag.status().ok_or_else(invalid)?,
            dates: flag.dates(),
            clear_first: flag.due.is_none() && server.flag.due.is_some(),
        }),
        Value::Focus(focus) => Some(Send::Focus(
            Value::classification(*focus).ok_or_else(invalid)?,
        )),
        Value::Categories(delta) => {
            let named = |names: &[String]| {
                names
                    .iter()
                    .filter_map(|name| CategoryName::new(name))
                    .collect()
            };
            let left = delta.against(&server.categories);
            Some(Send::Categories {
                add: named(&left.add),
                remove: named(&left.remove),
                all: named(&delta.applied_to(&server.categories)),
            })
        }
        Value::Place {
            folder: Some(folder),
            places,
        } => {
            let Some(known) = organise::folder(db, *folder)? else {
                return Err(invalid());
            };
            if organise::is_provisional(&known.server_id) {
                return Ok(None);
            }
            Some(Send::Move {
                folder: FolderId::from_raw(*folder).ok_or_else(invalid)?,
                server_id: known.server_id.parse().map_err(|_| invalid())?,
                places: places.and_then(Places::from_bits),
            })
        }
        Value::Place { folder: None, .. } | Value::Snooze { .. } | Value::Gone => None,
    })
}

/// The value a [`Send`] sets on the server.
fn value_of(send: &Send) -> Option<Value> {
    Some(match send {
        Send::Read(read) => Value::Read(*read),
        Send::Flag { status, dates, .. } => Value::Flag(super::value::Flag::new(*status, *dates)),
        Send::Focus(to) => Value::focus(*to),
        Send::Categories { .. } => return None,
        Send::Move { folder, places, .. } => Value::Place {
            folder: Some(folder.raw()),
            places: places.map(Places::bits),
        },
    })
}

/// What became of the changes that were sent.
pub(crate) fn sent(
    db: Db<'_>,
    report: &[(MessageWork, Vec<Sent>)],
    stopped: Option<Stopped>,
    now: Timestamp,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    for (work, outcomes) in report {
        let id = work.message.raw();
        // First its new id: whatever else came of it is about the message under that.
        let mut is_named = false;
        for outcome in outcomes {
            if let Sent::Moved(new) = outcome {
                is_named = moved(db, work, new, touched)? == Renamed::United;
            }
        }
        if stopped.is_none()
            && let Some(identity) = overlay::identity(db, id)?
        {
            pace::answered(db, &identity.account)?;
        }
        let Some(mut shadow) = overlay::shadow(db, id)? else {
            continue;
        };
        let mut unknown = false;
        let mut failing = false;
        let mut refused = Vec::new();
        for (index, send) in work.sends.iter().enumerate() {
            // What has no outcome was not reported on: nobody knows.
            match outcomes.get(index).unwrap_or(&Sent::Unknown) {
                Sent::Done | Sent::Moved(_) => {
                    done(db, id, &mut shadow.state, send, is_named)?;
                    if matches!(send, Send::Move { .. }) {
                        begun::ended(db, id)?;
                    }
                }
                Sent::Refused(reason, details) => {
                    if let Send::Move { folder, .. } = send {
                        overlay::overtaken(db, id, folder.raw(), false)?;
                        begun::ended(db, id)?;
                    }
                    refused.push((send, *reason, details.as_deref()));
                }
                Sent::Failing => failing = true,
                Sent::Unknown => unknown = true,
            }
        }
        overlay::write_shadow(db, id, &shadow.state)?;
        let certain = !unknown && !failing;
        // Every report that leaves something open is counted, whatever it says, so that nothing is sent for ever ([`UNKNOWN`]), unless the
        // server was busy or away: that never ends a change. An OK beside it takes nothing back, as the message is asked for, and that says
        // what was done.
        db.run(
            "UPDATE message_shadows SET unsure = max(?2, begun IS NOT NULL), tries = CASE WHEN ?2 = 0 THEN 0 WHEN ?5 THEN tries \
             WHEN ?3 THEN max(tries, ?4) + 1 ELSE tries + 1 END, \
             turn = CASE WHEN ?5 AND ?2 = 1 THEN turn END, \
             held_until = CASE WHEN ?5 AND ?2 = 1 THEN held_until END WHERE message_id = ?1",
            params![id, !certain, failing, UNKNOWN, stopped.is_some()],
        )?;
        if failing {
            put_off(db, id, now)?;
        }
        if let Some(until) = stopped.and_then(|stopped| stopped.until)
            && !certain
        {
            let latest = now.unix_millis().saturating_add(pace::LONGEST_RETRY_MILLIS);
            db.run(
                "UPDATE message_shadows SET retry_at = max(coalesce(retry_at, 0), ?2) WHERE message_id = ?1",
                params![id, until.unix_millis().min(latest)],
            )?;
        }
        for (send, reason, details) in refused {
            let field = match send {
                Send::Read(_) => Field::Read,
                Send::Flag { .. } => Field::Flag,
                Send::Focus(_) => Field::Focus,
                Send::Categories { .. } => Field::Categories,
                Send::Move { .. } => Field::Place,
            };
            refuse_if_same(db, id, field, send, reason, details, now)?;
            touched.message(db, id)?;
        }
        overlay::settle(db, id)?;
        if overlay::identity(db, id)?.is_none() {
            touched.message(db, id)?;
        }
    }
    Ok(())
}

/// The server says that it did `send` to message `id`. `state` is what it had, and has it from now on.
fn done(
    db: Db<'_>,
    id: i64,
    state: &mut super::value::State,
    send: &Send,
    is_named: bool,
) -> Result<(), StoreError> {
    if let Send::Categories { add, remove, all } = send {
        let texts = |names: &[CategoryName]| {
            names
                .iter()
                .map(|name| name.as_str().to_owned())
                .collect::<Vec<_>>()
        };
        state.categories = if state.labels.is_some() {
            // What another device put on it since it was sent is still there.
            Delta {
                add: texts(add),
                remove: texts(remove),
            }
            .applied_to(&state.categories)
        } else {
            texts(all)
        };
    }
    let Some(value) = value_of(send) else {
        return Ok(());
    };
    let had = state.folder;
    state.set(&value);
    if let Value::Place {
        folder: Some(folder),
        ..
    } = value
    {
        if !is_named {
            overlay::arrived(db, id, folder, had)?;
        }
        // The folder may be in the middle of a full pass that has read past where the message is now.
        mark_seen(db, id, folder)?;
    }
    Ok(())
}

/// The server moved the message of `work`, which has the id `new` now.
fn moved(
    db: Db<'_>,
    work: &MessageWork,
    new: &ServerId,
    touched: &mut Touched,
) -> Result<Renamed, StoreError> {
    let id = work.message.raw();
    let (account, old) = if let Some(now) = overlay::identity(db, id)? {
        let old = now
            .server_id
            .parse()
            .map_err(|_| db.invalid("messages", "server_id"))?;
        (now.account, old)
    } else {
        // Deleted for good since: the deletion waits under the old id, and its step says whose it was.
        let account = db.first(
            "SELECT account_id FROM step_changes WHERE message_id = ?1 LIMIT 1",
            [id],
            |row| row.get(0),
        )?;
        let Some(account) = account else {
            return Ok(Renamed::Done);
        };
        (account, work.server_id.clone())
    };
    ids::rename(db, &account, &old, new, touched)
}

/// Takes back what was refused, unless the user has asked for something else by now: that has not
/// been refused.
fn refuse_if_same(
    db: Db<'_>,
    id: i64,
    field: Field,
    send: &Send,
    reason: FailureReason,
    details: Option<&str>,
    now: Timestamp,
) -> Result<(), StoreError> {
    let Some(change) = overlay::changes(db, id)?
        .into_iter()
        .find(|change| change.value.field() == field)
    else {
        return Ok(());
    };
    let same = match (&change.value, value_of(send)) {
        (value, Some(asked)) => *value == asked,
        (_, None) => true,
    };
    if same {
        steps::refuse(db, id, field, change.step, reason, details, now)?;
    }
    Ok(())
}

/// The end of the full pass under way in `folder` must not take message `id`, which is there now,
/// for one the server no longer has.
fn mark_seen(db: Db<'_>, id: i64, folder: i64) -> Result<(), StoreError> {
    db.run(
        &format!(
            "UPDATE messages SET sync_mark = max(sync_mark, coalesce((SELECT answered FROM {} \
             WHERE folder_id = ?2), 0)) WHERE id = ?1",
            sync::OF_FOLDERS
        ),
        [id, folder],
    )?;
    Ok(())
}

/// Where the server had message `id`, as far as was known.
fn server_folder(db: Db<'_>, id: i64) -> Result<Option<i64>, StoreError> {
    Ok(db
        .first(
            &format!(
                "SELECT {} FROM messages AS m WHERE m.id = ?1",
                overlay::SERVER_FOLDER
            ),
            [id],
            |row| row.get(0),
        )?
        .flatten())
}

fn put_off(db: Db<'_>, id: i64, now: Timestamp) -> Result<(), StoreError> {
    let tries: Option<i64> = db.first(
        "SELECT tries FROM message_shadows WHERE message_id = ?1",
        [id],
        |row| row.get(0),
    )?;
    // The last time it is only asked for, and what is not done then is refused.
    let retry_at = retry_at(tries.unwrap_or(0) - UNKNOWN, now).unwrap_or(now);
    db.run(
        "UPDATE message_shadows SET retry_at = ?2 WHERE message_id = ?1",
        params![id, retry_at.unix_millis()],
    )?;
    Ok(())
}

/// The message `old` was looked for, and `found` is what was found under another id. It was looked for by its `Message-ID`, which is a
/// stranger's word: what was found has to be the same in the rest too.
fn found_as(
    db: Db<'_>,
    account: &str,
    old: &ServerId,
    found: &RemoteMessage,
    touched: &mut Touched,
) -> Result<Renamed, StoreError> {
    match ids::known_of(db, account, old.as_str())? {
        Known::All(facts)
            if facts.received_at == found.received_at && Some(facts.size) == found.size =>
        {
            ids::rename(db, account, old, &found.server_id, touched)
        }
        _ => Ok(Renamed::Another),
    }
}

/// The server's answer about a message that was asked for, or that a deletion looked at.
pub(crate) fn learn(
    db: Db<'_>,
    account: AccountId,
    server_id: &ServerId,
    answer: &Answer,
    now: Timestamp,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    let key = account.to_string();
    pace::answered(db, &key)?;
    // It was found under another id: it was moved, or its folder numbered anew, and nobody heard.
    let (server_id, is_unnamed) = match answer {
        Answer::There(message, _) if message.server_id != *server_id => {
            let new = &message.server_id;
            let renamed = found_as(db, &key, server_id, message, touched)?;
            if renamed == Renamed::Another {
                return not_found(db, account, server_id, now, touched);
            }
            // Under this id no page has named it, unless there was a row with it.
            (new, renamed != Renamed::United)
        }
        Answer::There(..) | Answer::Gone => (server_id, false),
    };
    let existing = overlay::find(db, &key, server_id.as_str())?;
    if let Some(id) = existing {
        touched.message(db, id)?;
    }
    match answer {
        Answer::Gone => {
            deletions::end(db, &key, server_id.as_str(), None)?;
            if let Some(id) = existing {
                touched.removed.extend(messages::delete(db, id)?);
            }
            return Ok(());
        }
        Answer::There(message, place) => {
            if let Some(folder) = folders::at(db, &key, place)? {
                let (answered, reading_all): (Option<i64>, Option<bool>) = db
                    .first(
                        &format!(
                            "SELECT answered, pass_open FROM {} WHERE folder_id = ?1",
                            sync::OF_FOLDERS
                        ),
                        [folder.id.raw()],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )?
                    .unwrap_or_default();
                let reading_all = reading_all == Some(true);
                // A page may have named it in this pass already.
                let named = match existing {
                    Some(id) => db.first(
                        "SELECT sync_mark FROM messages WHERE id = ?1",
                        [id],
                        |row| row.get(0),
                    )?,
                    None => None,
                };
                let mark = named.max(answered).unwrap_or(0);
                let before = match existing {
                    Some(id) => (server_folder(db, id)?, overlay::arriving(db, id)?),
                    None => (None, None),
                };
                let at = At {
                    folder: &folder,
                    places: place.places(),
                };
                let written = messages::upsert(db.connection, db.path, &key, at, message, mark)?;
                if let messages::Written::Added(id) = written {
                    // No page will call it new after this.
                    crate::rules::note_new(db, &folder, id)?;
                    touched.message(db, id.raw())?;
                }
                if let Some(id) = overlay::find(db, &key, server_id.as_str())? {
                    // A full pass takes the message for one it has seen now. When it goes before
                    // the pass comes to it, no page will name it, and none say that it went.
                    // Under a new id the same can happen in the folder it was in.
                    let had = before.0.filter(|_| !reading_all && !is_unnamed);
                    overlay::placed(db, id)?;
                    overlay::answered(db, id, folder.id.raw(), had, before.1)?;
                    if let Some(arrival) = before.1 {
                        steps::did_not_arrive(db, id, &arrival, folder.id.raw(), now)?;
                    }
                }
            } else {
                // In a folder that is not known here (yet): what the user changed is still
                // sent, and then the message goes until that folder is read.
                mailbox_sync::is_nowhere(db, &key, server_id, now)?;
                if let Some(id) = existing {
                    let then = overlay::heard(db, id, &messages::state_of(message, None))?;
                    if let Some(now) = overlay::shown(db, id)? {
                        overlay::show(db, id, &now, &then)?;
                    }
                }
            }
        }
    }
    if let Some(id) = existing {
        tried(db, id, now)?;
        touched.message(db, id)?;
    }
    Ok(())
}

/// The server said how message `id` is. What was sent for it and is not so, although nobody said that it failed, is sent again: at once for
/// the first [`UNKNOWN`] times, then after longer waits, until it is given up after [`TRIES`] of those.
fn tried(db: Db<'_>, id: i64, now: Timestamp) -> Result<(), StoreError> {
    let had_to_wait = db.exists(
        "SELECT 1 FROM message_shadows WHERE message_id = ?1 AND retry_at IS NOT NULL",
        [id],
    )?;
    let before = overlay::changes(db, id)?.len();
    let tries: Option<i64> = db.first(
        "UPDATE message_shadows SET unsure = 0, begun = NULL, asked_at = ?2, retry_at = NULL, looks = 0, held_until = NULL \
         WHERE message_id = ?1 RETURNING tries",
        params![id, now.unix_millis()],
        |row| row.get(0),
    )?;
    overlay::settle(db, id)?;
    let left = overlay::changes(db, id)?;
    if left.is_empty() {
        return Ok(());
    }
    if left.len() < before {
        // Some of it was done after all.
        db.run(
            "UPDATE message_shadows SET tries = 0, turn = NULL, held_until = NULL WHERE message_id = ?1",
            [id],
        )?;
        return Ok(());
    }
    let tries = tries.unwrap_or(0);
    if tries == 0 {
        return Ok(());
    }
    if tries <= UNKNOWN {
        return Ok(());
    }
    if let Some(at) = retry_at(tries - UNKNOWN, now) {
        if !had_to_wait {
            db.run(
                "UPDATE message_shadows SET retry_at = ?2 WHERE message_id = ?1",
                params![id, at.unix_millis()],
            )?;
        }
        return Ok(());
    }
    for change in left {
        steps::refuse(
            db,
            id,
            change.value.field(),
            change.step,
            FailureReason::NoAnswer,
            None,
            now,
        )?;
    }
    Ok(())
}

/// Nobody can say where `server_id` is, or which of several mails it is. Nothing of it is changed, and it is asked for again
/// later. After [`LOOKS`] such answers that comes to an end: what the user did to it is reported as not done. A message that left its
/// folder goes then, and wherever it is, the pages bring it; any other stays as the server last had it. For that one the looks are further
/// and further apart, ten of them over most of a day, as the server contradicts itself.
pub(crate) fn not_found(
    db: Db<'_>,
    account: AccountId,
    server_id: &ServerId,
    now: Timestamp,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    pace::answered(db, &account.to_string())?;
    let Some(id) = overlay::find(db, &account.to_string(), server_id.as_str())? else {
        return Ok(());
    };
    let counted: Option<(i64, bool)> = db.first(
        "UPDATE message_shadows SET looks = looks + 1 WHERE message_id = ?1 \
         RETURNING looks, folder_id IS NULL",
        [id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let Some((looks, has_left)) = counted else {
        return Ok(());
    };
    if looks < LOOKS {
        let doublings = if has_left {
            0
        } else {
            looks.clamp(1, LOOKS) - 1
        };
        return look_again(db, id, doublings, now);
    }
    touched.message(db, id)?;
    if !has_left {
        db.run(
            "UPDATE message_shadows SET unsure = 0, looks = 0, retry_at = NULL WHERE message_id = ?1",
            [id],
        )?;
        overlay::settle(db, id)?;
    }
    for change in overlay::changes(db, id)? {
        let field = change.value.field();
        steps::refuse(
            db,
            id,
            field,
            change.step,
            FailureReason::NoAnswer,
            None,
            now,
        )?;
    }
    if has_left {
        touched.removed.extend(messages::delete(db, id)?);
    }
    Ok(())
}

/// The server failed to answer about `server_id`: it is asked for again later. That is no answer, so it counts for nothing, however long it
/// lasts.
pub(crate) fn ask_later(
    db: Db<'_>,
    account: AccountId,
    server_id: &ServerId,
    now: Timestamp,
) -> Result<(), StoreError> {
    pace::answered(db, &account.to_string())?;
    match overlay::find(db, &account.to_string(), server_id.as_str())? {
        Some(id) => look_again(db, id, 0, now),
        None => Ok(()),
    }
}

/// Message `id` is asked for again after two minutes, doubled `doublings` times.
fn look_again(db: Db<'_>, id: i64, doublings: i64, now: Timestamp) -> Result<(), StoreError> {
    let at = now
        .unix_millis()
        .saturating_add((FIRST_WAIT_MILLIS * 4) << doublings);
    db.run(
        "UPDATE message_shadows SET retry_at = ?2 WHERE message_id = ?1",
        params![id, at],
    )?;
    Ok(())
}

/// What became of a message that was to be deleted for good.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeletionResult {
    /// It is gone.
    Gone,
    /// It is not where the user saw it: it was taken out, and stays. This is how it is now.
    MovedElsewhere(Answer),
    /// The server refused; this is how it is now.
    Refused(FailureReason, Option<String>, Answer),
    /// The server failed; to be tried again later. This is how it is now, if it could say.
    Failing(Option<Answer>),
}

pub(crate) fn deleted(
    db: Db<'_>,
    account: AccountId,
    server_id: &ServerId,
    result: &DeletionResult,
    now: Timestamp,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    let key = account.to_string();
    pace::answered(db, &key)?;
    touched.account(&key);
    let (reason, details, answer) = match result {
        DeletionResult::Gone => return deletions::end(db, &key, server_id.as_str(), None),
        DeletionResult::Failing(answer) => {
            // Without knowing where it is there is nothing to give up to: it would be neither
            // shown nor deleted.
            let Some(answer) = answer else {
                return deletions::put_off_unknown(db, &key, server_id.as_str(), now);
            };
            if deletions::put_off(db, &key, server_id.as_str(), now)? {
                return Ok(());
            }
            (FailureReason::NoAnswer, None, answer)
        }
        DeletionResult::MovedElsewhere(answer) => (FailureReason::MovedElsewhere, None, answer),
        DeletionResult::Refused(reason, details, answer) => (*reason, details.as_deref(), answer),
    };
    // It comes back as a new row, and an answer does not say its `Message-ID`, by which it is found when its folder is numbered anew.
    let internet_id: Option<String> = db
        .first(
            "SELECT internet_id FROM message_deletions WHERE account_id = ?1 AND server_id = ?2",
            [&key, server_id.as_str()],
            |row| row.get(0),
        )?
        .flatten();
    deletions::end(db, &key, server_id.as_str(), Some((reason, details)))?;
    learn(db, account, server_id, answer, now, touched)?;
    if let Some(internet_id) = internet_id {
        db.run(
            "UPDATE messages SET internet_id = ?3 \
             WHERE account_id = ?1 AND server_id = ?2 AND internet_id IS NULL",
            [&key, server_id.as_str(), &internet_id],
        )?;
    }
    Ok(())
}
