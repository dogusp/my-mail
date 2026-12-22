//! What goes to the server next, and what comes of it.
//!
//! The engine asks for work ([`next`]), does it, and reports back. Before work is given out, what
//! is about to be sent is marked **unsure** in the same transaction, so whatever happens then (an
//! answer that never comes, a crash, a power cut) the next thing done about that message is to ask how it
//! is. Every change sets a state, so even a request that reached the server after all does nothing
//! twice.
//!
//! **The order.** First what has to be asked, then folders (messages may wait for one), then
//! messages by the age of the step, then what is deleted for good, then categories and senders.
//! Changes of one message go out in one list, its move last.
//!
//! **Categories** are sent as a whole list, so a list learnt long ago could undo what was done
//! elsewhere: the message is asked for just before.

use my_mail_model::{
    AccountId, CategoryName, Classification, FailureReason, FlagDates, FlagStatus, FolderId,
    MessageId, RemoteMessage, ServerId, Timestamp,
};
use rusqlite::params;

use super::organise::{CategoryWork, FolderWork, SenderWork};
use super::value::{Field, Value};
use super::{DeletionWork, Touched, deletions, organise, overlay, steps};
use crate::StoreError;
use crate::db::Db;
use crate::messages;

/// How many messages one piece of work is about.
const MESSAGES: usize = 100;
/// How many messages are asked for at a time.
const QUESTIONS: i64 = 20;
/// How many messages are deleted for good at a time.
const DELETIONS: i64 = 20;
/// How many times the server may fail at one thing before it counts as refused.
const TRIES: i64 = 5;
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
    /// Ask the server how these messages are, and [tell the store](crate::Store::learn).
    Ask(Vec<ServerId>),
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
    /// All its categories.
    Categories(Vec<CategoryName>),
    /// Its folder.
    Move {
        /// Our id of it.
        folder: FolderId,
        /// The server's.
        server_id: ServerId,
    },
}

/// What became of one [`Send`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sent {
    /// The server has it.
    Done,
    /// The server refused it.
    Refused(FailureReason, Option<String>),
    /// The server failed at this one; to be tried again later.
    Failing,
    /// No answer, or it was not sent: the message has to be asked for.
    Unknown,
}

/// What the server says about a message that was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// It is there, in the folder with this id.
    There(Box<RemoteMessage>, ServerId),
    /// It is gone.
    Gone,
}

/// The next work of `account`, if there is any now.
pub(crate) fn next(db: Db<'_>, account: &str, now: Timestamp) -> Result<Option<Work>, StoreError> {
    let questions = db.all(
        "SELECT server_id FROM ( \
         SELECT m.server_id FROM message_shadows AS s INDEXED BY message_shadows_unsure \
           CROSS JOIN messages AS m ON m.id = s.message_id \
           WHERE s.unsure = 1 AND m.account_id = ?1 AND (s.retry_at IS NULL OR s.retry_at <= ?2) \
         UNION ALL \
         SELECT m.server_id FROM message_changes AS c INDEXED BY message_changes_of_categories \
           CROSS JOIN message_shadows AS s ON s.message_id = c.message_id \
           CROSS JOIN messages AS m ON m.id = c.message_id \
           WHERE c.field = 3 AND s.unsure = 0 AND coalesce(s.asked_at, 0) < ?2 - ?3 \
           AND m.account_id = ?1 AND (s.retry_at IS NULL OR s.retry_at <= ?2)) LIMIT ?4",
        params![account, now.unix_millis(), FRESH_MILLIS, QUESTIONS],
        |row| row.get::<_, String>(0),
    )?;
    if !questions.is_empty() {
        return questions
            .into_iter()
            .map(|id| id.parse().map_err(|_| db.invalid("messages", "server_id")))
            .collect::<Result<_, _>>()
            .map(|ids| Some(Work::Ask(ids)));
    }
    if let Some(work) = organise::folder_work(db, account, now)? {
        return Ok(Some(Work::Folder(work)));
    }
    let messages = messages_to_send(db, account, now)?;
    if !messages.is_empty() {
        return Ok(Some(Work::Messages(messages)));
    }
    let deletions = deletions::work(db, account, now, DELETIONS)?;
    if !deletions.is_empty() {
        return Ok(Some(Work::Deletions(deletions)));
    }
    if let Some(work) = organise::category_work(db, account, now)? {
        return Ok(Some(Work::Category(work)));
    }
    Ok(organise::sender_work(db, account, now)?.map(Work::Sender))
}

/// When something that was put off is due again.
pub(crate) fn next_retry(db: Db<'_>, account: &str) -> Result<Option<Timestamp>, StoreError> {
    let next: Option<Option<i64>> = db.first(
        "SELECT min(at) FROM ( \
         SELECT s.retry_at AS at FROM message_shadows AS s INDEXED BY message_shadows_put_off \
           CROSS JOIN messages AS m ON m.id = s.message_id WHERE m.account_id = ?1 AND s.retry_at IS NOT NULL \
         UNION ALL SELECT retry_at FROM message_deletions \
           WHERE account_id = ?1 AND retry_at IS NOT NULL \
         UNION ALL SELECT c.retry_at FROM folder_changes AS c JOIN folders AS f \
           ON f.id = c.folder_id WHERE f.account_id = ?1 AND c.retry_at IS NOT NULL \
         UNION ALL SELECT retry_at FROM categories \
           WHERE account_id = ?1 AND retry_at IS NOT NULL AND step_id IS NOT NULL \
         UNION ALL SELECT retry_at FROM sender_rules \
           WHERE account_id = ?1 AND retry_at IS NOT NULL AND step_id IS NOT NULL)",
        [account],
        |row| row.get(0),
    )?;
    Ok(next.flatten().map(Timestamp::from_unix_millis))
}

/// The oldest changes that can be sent now, as messages with all of theirs, marked unsure.
fn messages_to_send(
    db: Db<'_>,
    account: &str,
    now: Timestamp,
) -> Result<Vec<MessageWork>, StoreError> {
    // A move into a folder the server does not have yet waits for it.
    let rows = db.all(
        "SELECT c.message_id FROM message_changes AS c INDEXED BY message_changes_by_step \
         JOIN message_shadows AS s ON s.message_id = c.message_id \
         JOIN messages AS m ON m.id = c.message_id \
         WHERE m.account_id = ?1 AND s.unsure = 0 AND (s.retry_at IS NULL OR s.retry_at <= ?2) \
         AND (c.field <> 4 OR NOT EXISTS (SELECT 1 FROM folders AS f WHERE f.id = m.folder_id \
              AND f.server_id LIKE 'my-mail:new:%')) \
         ORDER BY c.step_id LIMIT ?3",
        params![
            account,
            now.unix_millis(),
            i64::try_from(MESSAGES * 2).unwrap_or(i64::MAX)
        ],
        |row| row.get::<_, i64>(0),
    )?;
    let mut work: Vec<MessageWork> = Vec::new();
    for id in rows {
        if work.len() == MESSAGES || work.iter().any(|one| one.message.raw() == id) {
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
            "UPDATE message_shadows SET unsure = 1 WHERE message_id = ?1",
            [id],
        )?;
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
        Value::Categories(delta) => Some(Send::Categories(
            delta
                .applied_to(&server.categories)
                .iter()
                .filter_map(|name| CategoryName::new(name))
                .collect(),
        )),
        Value::Place {
            folder: Some(folder),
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
            })
        }
        Value::Place { folder: None } | Value::Snooze { .. } | Value::Gone => None,
    })
}

/// The value a [`Send`] sets on the server.
fn value_of(send: &Send) -> Option<Value> {
    Some(match send {
        Send::Read(read) => Value::Read(*read),
        Send::Flag { status, dates, .. } => Value::Flag(super::value::Flag::new(*status, *dates)),
        Send::Focus(to) => Value::focus(*to),
        Send::Categories(_) => return None,
        Send::Move { folder, .. } => Value::place(folder.raw()),
    })
}

/// What became of the changes that were sent: one [`Sent`] for each [`Send`].
pub(crate) fn sent(
    db: Db<'_>,
    report: &[(MessageWork, Vec<Sent>)],
    now: Timestamp,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    for (work, outcomes) in report {
        let id = work.message.raw();
        let Some(mut shadow) = overlay::shadow(db, id)? else {
            continue;
        };
        let mut unknown = false;
        let mut failing = false;
        let mut refused = Vec::new();
        for (index, send) in work.sends.iter().enumerate() {
            // What has no outcome was not reported on: nobody knows.
            match outcomes.get(index).unwrap_or(&Sent::Unknown) {
                Sent::Done => match (value_of(send), send) {
                    (Some(value), _) => {
                        shadow.state.set(&value);
                        if let Value::Place {
                            folder: Some(folder),
                            ..
                        } = value
                        {
                            overlay::arrived(db, id, folder)?;
                            // The folder may be in the middle of a full pass that has read past
                            // where the message is now.
                            mark_seen(db, id, folder)?;
                        }
                    }
                    (None, Send::Categories(names)) => {
                        shadow.state.categories =
                            names.iter().map(|name| name.as_str().to_owned()).collect();
                    }
                    (None, _) => {}
                },
                Sent::Refused(reason, details) => {
                    refused.push((send, *reason, details.as_deref()));
                }
                Sent::Failing => failing = true,
                Sent::Unknown => unknown = true,
            }
        }
        overlay::write_shadow(db, id, &shadow.state)?;
        let certain = !unknown && !failing;
        db.run(
            "UPDATE message_shadows SET unsure = ?2 WHERE message_id = ?1",
            params![id, !certain],
        )?;
        if failing {
            put_off(db, id, now)?;
        }
        for (send, reason, details) in refused {
            let field = match send {
                Send::Read(_) => Field::Read,
                Send::Flag { .. } => Field::Flag,
                Send::Focus(_) => Field::Focus,
                Send::Categories(_) => Field::Categories,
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
        "UPDATE messages SET sync_mark = max(sync_mark, coalesce((SELECT pass FROM message_sync \
         WHERE folder_id = ?2), 0)) WHERE id = ?1",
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
        "UPDATE message_shadows SET tries = tries + 1 WHERE message_id = ?1 RETURNING tries",
        [id],
        |row| row.get(0),
    )?;
    // The last time it is only asked for, and what is not done then is refused.
    let retry_at = retry_at(tries.unwrap_or(1), now).unwrap_or(now);
    db.run(
        "UPDATE message_shadows SET retry_at = ?2 WHERE message_id = ?1",
        params![id, retry_at.unix_millis()],
    )?;
    Ok(())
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
        Answer::There(message, folder) => {
            let folder: Option<i64> = db.first(
                "SELECT id FROM folders WHERE account_id = ?1 AND server_id = ?2",
                [&key, folder.as_str()],
                |row| row.get(0),
            )?;
            match folder.and_then(FolderId::from_raw) {
                Some(folder) => {
                    let folder = crate::folders::require(db.connection, db.path, folder)?;
                    let (pass, reading_all): (i64, bool) = db
                        .first(
                            "SELECT pass, pass_open FROM message_sync WHERE folder_id = ?1",
                            [folder.id.raw()],
                            |row| Ok((row.get(0)?, row.get(1)?)),
                        )?
                        .unwrap_or_default();
                    let before = match existing {
                        Some(id) => (server_folder(db, id)?, overlay::arriving(db, id)?),
                        None => (None, None),
                    };
                    let written =
                        messages::upsert(db.connection, db.path, &key, &folder, message, pass)?;
                    if let messages::Written::Added(id) = written {
                        touched.message(db, id.raw())?;
                    }
                    if let Some(id) = overlay::find(db, &key, server_id.as_str())? {
                        // A full pass takes the message for one it has seen now. When it goes before
                        // the pass comes to it, no page will name it, and none say that it went.
                        let had = before.0.filter(|_| !reading_all);
                        overlay::answered(db, id, folder.id.raw(), had, before.1)?;
                    }
                }
                None => {
                    // In a folder that is not known here (yet): what the user changed is still
                    // sent, and then the message goes until that folder is read.
                    if let Some(id) = existing {
                        let then = overlay::heard(db, id, &messages::state_of(message, None))?;
                        if let Some(now) = overlay::shown(db, id)? {
                            overlay::show(db, id, &now, &then)?;
                        }
                    }
                }
            }
        }
    }
    let Some(id) = existing else {
        return Ok(());
    };
    let tries: Option<i64> = db.first(
        "UPDATE message_shadows SET unsure = 0, asked_at = ?2, retry_at = NULL \
         WHERE message_id = ?1 RETURNING tries",
        params![id, now.unix_millis()],
        |row| row.get(0),
    )?;
    overlay::settle(db, id)?;
    if tries.is_some_and(|tries| tries >= TRIES) {
        for change in overlay::changes(db, id)? {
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
    }
    touched.message(db, id)
}

/// The server failed to answer about `server_id`: it is asked for again later. This does not count
/// against its changes.
pub(crate) fn ask_later(
    db: Db<'_>,
    account: AccountId,
    server_id: &ServerId,
    now: Timestamp,
) -> Result<(), StoreError> {
    if let Some(id) = overlay::find(db, &account.to_string(), server_id.as_str())? {
        let at = now.unix_millis().saturating_add(FIRST_WAIT_MILLIS * 4);
        db.run(
            "UPDATE message_shadows SET retry_at = ?2 WHERE message_id = ?1",
            params![id, at],
        )?;
    }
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
    deletions::end(db, &key, server_id.as_str(), Some((reason, details)))?;
    learn(db, account, server_id, answer, now, touched)
}
