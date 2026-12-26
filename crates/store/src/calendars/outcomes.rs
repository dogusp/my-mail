//! What a change came to: its news, its end, and what follows from it for the later ones, in one transaction that is on the disk
//! before anybody is told.
//!
//! A later change that was never asked is still free to be written anew: it gets the kept text the event has now, the id the
//! server gave what was new, and the new name of the occurrence it means.

use my_mail_model::{
    CalendarOutcome, CalendarWork, ContactOutcome, DraftId, EventNews, EventOutcome, EventSaved,
    EventWork, ItemChangeId, MoveOutcome, Moved, OccurrenceKey, RemoteId, Timestamp, Told,
};
use rusqlite::params;

use super::again;
use super::changes::{self, ItemCall, ItemState};
use super::handed;
use super::large::Safe;
use super::news::{self, From};
use super::rows::{self, ChangeRow, EventRow};
use super::saw;
use super::shown::{self, Touched};
use crate::db::Db;
use crate::meeting_orders::{self, NewMeetingOrder, takes};
use crate::{Store, StoreError};

/// The user has to be told that somebody changed the event meanwhile.
pub const CHANGED_ELSEWHERE: &str = "changed_elsewhere";
/// It is not there any more.
pub const GONE: &str = "gone";
/// Its calendar is not there any more.
pub const CALENDAR_GONE: &str = "calendar_gone";
/// A move ended with the event in both calendars, as somebody changed the new one meanwhile. It is never begun anew: the same call, tried
/// again, goes on once one of the two is gone.
pub const BOTH_STAY: &str = "both_stay";
/// Occurrences that were called off would come back. Which ones stands behind it ([`would_come_back`]).
pub const WOULD_COME_BACK: &str = "would_come_back";

/// The occurrences that would come back, when that is why a change stopped. None are named where an older my-mail wrote it.
#[must_use]
pub fn would_come_back(problem: &str) -> Option<Vec<OccurrenceKey>> {
    let rest = problem.strip_prefix(WOULD_COME_BACK)?;
    if !rest.is_empty() && !rest.starts_with(' ') {
        return None;
    }
    Some(rest.split(' ').filter_map(|key| key.parse().ok()).collect())
}

fn would_bring_back(keys: &[OccurrenceKey]) -> String {
    let mut problem = WOULD_COME_BACK.to_owned();
    for key in keys {
        problem.push(' ');
        problem.push_str(&key.to_string());
    }
    problem
}
/// Something would be lost the user was not shown.
pub const LOSES_SOMETHING: &str = "loses_something";
/// The series was moved, and which occurrence was meant is not certain any more.
pub const WHICH_OCCURRENCE: &str = "which_occurrence";

/// Whether it was done cannot be found out any more, and the event is not as it was wished: people may have heard of it. It is asked
/// again only when the user says so ([`Store::replace_item_change`]), and never by itself.
pub const FATE_UNKNOWN: &str = "fate_unknown";

/// How a call ended, as the provider says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemOutcome {
    /// One to an event.
    Event(EventOutcome),
    /// A move.
    Move(MoveOutcome),
    /// One to a calendar.
    Calendar(CalendarOutcome),
    /// One to contacts.
    Contact(ContactOutcome),
}

/// What is to be said or done after a change, kept until it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemNotice {
    /// Its number.
    pub id: i64,
    /// The account.
    pub account: my_mail_model::AccountId,
    /// The event, while there is one.
    pub event: Option<my_mail_model::EventId>,
    /// What, in the core's words.
    pub what: String,
    /// Since when.
    pub at: Timestamp,
}

/// What became of the change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ItemEnd {
    /// It is over.
    Over,
    /// It goes on: the next stage is to be asked for.
    GoesOn,
    /// The user has to decide.
    Question,
    /// It could not be done.
    Failed,
    /// It was not on its way.
    Unknown,
}

impl Store {
    /// Stores how a change ended. `notice` is what has to be said or done about it afterwards (a mail to the guests, what was lost
    /// in a cut); it is stored in the same transaction, so that a crash does not lose it. So is the mail with the user's answer to a
    /// meeting ([`Store::take_meeting`]), put into the outbox when the server leaves that to my-mail.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`]: then the change is still on its way, and is asked again.
    pub async fn item_change_done(
        &self,
        id: ItemChangeId,
        outcome: ItemOutcome,
        notice: Option<String>,
        now: Timestamp,
    ) -> Result<ItemEnd, StoreError> {
        let notices = notice.into_iter().collect();
        let done = self.item_change_told(id, outcome, notices, Vec::new(), now);
        Ok(done.await?.0)
    }

    /// As [`Store::item_change_done`], with the `mails` that tell the guests what the server doesn't: the outcome and they are stored
    /// together or not at all. So a change whose outcome is known has its mails in the outbox, once, however often my-mail stops on the
    /// way. When the change was not on its way there is none, as they were queued with its outcome before.
    ///
    /// The mails that were queued are returned with how it ended.
    ///
    /// # Errors
    ///
    /// Those of [`Store::item_change_done`].
    pub async fn item_change_told(
        &self,
        id: ItemChangeId,
        outcome: ItemOutcome,
        notices: Vec<String>,
        mails: Vec<NewMeetingOrder>,
        now: Timestamp,
    ) -> Result<(ItemEnd, Vec<DraftId>), StoreError> {
        let mut outcome = outcome;
        for news in all_news(&mut outcome) {
            news::latest_first(news);
        }
        self.step_with(Safe::AtOnce, outcome, move |db, outcome| {
            let end = item_done(db, id, outcome, &notices, now)?;
            if end != ItemEnd::Over {
                return Ok((end, Vec::new()));
            }
            let queued = mails.iter().map(|mail| meeting_orders::queue(db, mail));
            Ok((end, queued.collect::<Result<_, _>>()?))
        })
        .await
    }

    /// What is still to be said or done after changes. What a mail in the outbox is doing is not among it
    /// ([`Store::queue_for_notices`]).
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn item_notices(&self) -> Result<Vec<ItemNotice>, StoreError> {
        self.call(|connection, path| {
            let db = Db::new(connection, path);
            let rows: Vec<(i64, String, Option<i64>, String, i64)> = db.all(
                &format!(
                    "SELECT id, account_id, event_id, what, at FROM item_notices AS n \
                     WHERE NOT {} ORDER BY id",
                    meeting_orders::IS_ANSWERED
                ),
                [],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                },
            )?;
            rows.into_iter()
                .map(|(id, account, event, what, at)| {
                    Ok(ItemNotice {
                        id,
                        account: account
                            .parse()
                            .map_err(|_| db.invalid("item_notices", "account_id"))?,
                        event: event.map(|event| rows::event_id(db, event)).transpose()?,
                        what,
                        at: Timestamp::from_unix_millis(at),
                    })
                })
                .collect()
        })
        .await
    }

    /// It was said or done.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn item_notice_seen(&self, id: i64) -> Result<(), StoreError> {
        self.durable_step(move |db| {
            db.run("DELETE FROM item_notices WHERE id = ?1", [id])?;
            Ok(())
        })
        .await
    }
}

/// Changes that were asked for and can't be asked for in the same words any more, once their event was read again: they are over when
/// it is as it was wished, and otherwise the user has to be asked.
pub(crate) fn look_for_lost(db: Db<'_>) -> Result<(), StoreError> {
    let lost: Vec<i64> = db.all(
        "SELECT id FROM item_changes WHERE state = 'failed' AND began = 1 AND problem = ?1 \
           AND (event_id IS NOT NULL OR contact_id IS NOT NULL) ORDER BY id",
        [changes::KEPT_LOST],
        |row| row.get(0),
    )?;
    let unasked: Vec<i64> = db.all(
        "SELECT id FROM item_changes WHERE lost IS NOT NULL AND began = 0 AND state = 'ready' ORDER BY id",
        [],
        |row| row.get(0),
    )?;
    for id in unasked {
        if let Some(change) = ChangeRow::of(db, id)? {
            changes::settle_lost(db, &change)?;
        }
    }
    for id in lost {
        let Some(change) = ChangeRow::of(db, id)? else {
            continue;
        };
        if super::large::is_to_read(db, &change)? {
            continue;
        }
        if change.contact.is_some() {
            crate::contacts::outcomes::found_again(db, &change)?;
            continue;
        }
        match found(db, &change)? {
            Found::AsWished { is_told } => {
                db.run(
                    "UPDATE events SET told_unknown = 1 WHERE id = ?1 AND ?2",
                    params![change.event, is_told],
                )?;
                finish(db, &change, true, Touched::default())?;
            }
            Found::Gone => changes::stop(db, id, ItemState::Failed, GONE)?,
            Found::NotCertain => changes::stop(db, id, ItemState::Question, FATE_UNKNOWN)?,
        }
    }
    Ok(())
}

/// What the event says of a change nobody has an answer about.
enum Found {
    AsWished { is_told: bool },
    Gone,
    NotCertain,
}

fn found(db: Db<'_>, change: &ChangeRow) -> Result<Found, StoreError> {
    let (Some(event), ItemCall::Event(call)) = (change.event, &change.call) else {
        return Ok(Found::NotCertain);
    };
    let Some(row) = EventRow::of(db, event)? else {
        return Ok(Found::Gone);
    };
    let text = rows::text(db, event)?.map(|text| text.event);
    let as_wished = Found::AsWished {
        is_told: call.telling.is_wanted(),
    };
    let is_there = text.is_some()
        || (is_known(db, &row)?
            && !db.exists(
                "SELECT 1 FROM event_left_out WHERE calendar_id = ?1 AND series = ?2 AND key = ?3 AND for_room = 0",
                params![row.calendar, row.family(), row.key],
            )?);
    if !is_there {
        return Ok(if matches!(call.work, EventWork::Delete { .. }) {
            as_wished
        } else {
            Found::Gone
        });
    }
    let Some(text) = text else {
        return Ok(Found::NotCertain);
    };
    let is_so = match &call.work {
        EventWork::Change { wish, .. } => {
            let usual = rows::calendar(db, row.calendar)?
                .map(|calendar| calendar.record.usual_reminders)
                .unwrap_or_default();
            let after = my_mail_model::EventRecord {
                moments: text.moments,
                ..text.with(wish, &usual)
            };
            after == text
        }
        EventWork::Answer { reply, .. } => text.answer == Some(reply.answer),
        // A cut and an end are more than one thing at some servers: the user looks at what became of them.
        _ => false,
    };
    Ok(if is_so { as_wished } else { Found::NotCertain })
}

fn news_of_event(outcome: &mut EventOutcome) -> Vec<&mut Vec<EventNews>> {
    match outcome {
        EventOutcome::Done(saved) | EventOutcome::Cut { saved, .. } => vec![&mut saved.news],
        EventOutcome::ChangedElsewhere(news) => vec![news],
        EventOutcome::TakenBack(outcome) => news_of_event(outcome),
        EventOutcome::Gone | EventOutcome::WouldComeBack(_) | EventOutcome::WouldLose(_) => {
            Vec::new()
        }
    }
}

fn all_news(outcome: &mut ItemOutcome) -> Vec<&mut Vec<EventNews>> {
    match outcome {
        ItemOutcome::Event(outcome) => news_of_event(outcome),
        ItemOutcome::Move(MoveOutcome::ChangedElsewhere(news) | MoveOutcome::BothStay(news)) => {
            vec![news]
        }
        ItemOutcome::Move(MoveOutcome::Done(moved)) => {
            let moved = &mut **moved;
            vec![&mut moved.here, &mut moved.there]
        }
        _ => Vec::new(),
    }
}

fn done(
    db: Db<'_>,
    change: &ChangeRow,
    outcome: &ItemOutcome,
    now: Timestamp,
) -> Result<ItemEnd, StoreError> {
    match (&change.call, outcome) {
        (ItemCall::Event(call), ItemOutcome::Event(outcome)) => {
            event_done(db, change, &call.work, outcome)
        }
        (ItemCall::Move(_), ItemOutcome::Move(outcome)) => move_done(db, change, outcome),
        (ItemCall::Calendar(call), ItemOutcome::Calendar(outcome)) => {
            calendar_done(db, change, &call.work, outcome, now)
        }
        (ItemCall::Contact(call), ItemOutcome::Contact(outcome)) => {
            crate::contacts::outcomes::done(db, change, call, outcome, now)
        }
        _ => Err(db.invalid("item_changes", "kind")),
    }
}

/// What [`Store::item_change_done`] does. In the caller's transaction, so that what follows from an outcome elsewhere, a mail to the
/// guests above all, is stored with it or not at all.
fn item_done(
    db: Db<'_>,
    id: ItemChangeId,
    outcome: &ItemOutcome,
    notices: &[String],
    now: Timestamp,
) -> Result<ItemEnd, StoreError> {
    let Some(change) =
        ChangeRow::of(db, id.raw())?.filter(|change| change.state == ItemState::Asked)
    else {
        return Ok(ItemEnd::Unknown);
    };
    let answer = takes::Waiting::of(db, change.id)?;
    let end = done(db, &change, outcome, now)?;
    takes::follow(db, answer, &change.call, outcome, end)?;
    crate::imports::things::change_is_over(db, &change, outcome, end)?;
    for what in notices {
        // The event of a finished change can be another row by now, or none.
        let event = change.makes.or(change.event);
        db.run(
            "INSERT INTO item_notices (account_id, event_id, what, at) \
             VALUES (?1, (SELECT id FROM events WHERE id = ?2), ?3, ?4)",
            params![change.account.to_string(), event, what, now.unix_millis()],
        )?;
    }
    Ok(end)
}

/// Stores news of a calendar, as after a round.
fn take(
    db: Db<'_>,
    calendar: Option<i64>,
    news: &[EventNews],
    touched: &mut Touched,
) -> Result<(), StoreError> {
    let calendar = calendar.map(|id| rows::calendar(db, id)).transpose()?;
    match calendar.flatten() {
        Some(calendar) => news::take(db, &calendar, news, From::OurCall, touched),
        None => Ok(()),
    }
}

fn ask_the_user(
    db: Db<'_>,
    change: &ChangeRow,
    news: &[EventNews],
    problem: &str,
) -> Result<ItemEnd, StoreError> {
    let mut touched = Touched::default();
    take(db, change.calendar, news, &mut touched)?;
    shown::work_out(db, touched)?;
    changes::stop(db, change.id, ItemState::Question, problem)?;
    Ok(ItemEnd::Question)
}

fn event_done(
    db: Db<'_>,
    change: &ChangeRow,
    work: &EventWork,
    outcome: &EventOutcome,
) -> Result<ItemEnd, StoreError> {
    let saved = match outcome {
        EventOutcome::Done(saved) | EventOutcome::Cut { saved, .. } => saved,
        EventOutcome::ChangedElsewhere(news) => {
            return ask_the_user(db, change, news, CHANGED_ELSEWHERE);
        }
        EventOutcome::WouldComeBack(keys) => {
            return ask_the_user(db, change, &[], &would_bring_back(keys));
        }
        EventOutcome::WouldLose(news) => return ask_the_user(db, change, news, LOSES_SOMETHING),
        EventOutcome::Gone => return event_gone(db, change, work),
        EventOutcome::TakenBack(outcome) => {
            again::taken_back(db, change.id)?;
            return event_done(db, change, work, outcome);
        }
    };
    saved_event(db, change, work, saved)?;
    Ok(ItemEnd::Over)
}

fn event_gone(db: Db<'_>, change: &ChangeRow, work: &EventWork) -> Result<ItemEnd, StoreError> {
    let mut touched = Touched::default();
    // Of an occurrence nothing is said about its series: the next round has it.
    if let Some(seen) = work.seen()
        && seen.occurrence.is_none()
    {
        let gone = [EventNews::Removed(seen.id.clone())];
        take(db, change.calendar, &gone, &mut touched)?;
    }
    if matches!(work, EventWork::Delete { .. }) {
        // That is what was wished.
        finish(db, change, true, touched)?;
        return Ok(ItemEnd::Over);
    }
    shown::work_out(db, touched)?;
    changes::stop(db, change.id, ItemState::Failed, GONE)?;
    Ok(ItemEnd::Failed)
}

fn saved_event(
    db: Db<'_>,
    change: &ChangeRow,
    work: &EventWork,
    saved: &EventSaved,
) -> Result<(), StoreError> {
    let mut touched = Touched::default();
    let names = new_names(db, change, work)?;
    if let Some(made) = change.makes {
        let old = work.seen().map(|seen| &seen.id);
        let new = saved.news.iter().find_map(|news| match news {
            EventNews::Event(stored)
                if stored.event.key().is_none() && Some(&stored.event.id) != old =>
            {
                Some(&stored.event.id)
            }
            _ => None,
        });
        if let Some(new) = new {
            touched.family(change.calendar.unwrap_or_default(), new.as_str());
            rename(db, change, made, change.calendar, new, &mut touched)?;
        }
    }
    take(db, change.calendar, &saved.news, &mut touched)?;
    let event = change.makes.or(change.event);
    db.run(
        "UPDATE events SET told_unknown = ?2 WHERE id = ?1",
        params![event, saved.told == Told::Unknown],
    )?;
    follow_names(db, &names)?;
    if let (Some(series), Some(end)) = (change.event, work.ends_before()) {
        // They are over, also before the series was counted again.
        db.run(
            "DELETE FROM occurrences WHERE event_id = ?1 AND key >= ?2",
            params![series, end.to_string()],
        )?;
    }
    finish(db, change, saved.is_as_wished, touched)
}

/// What later changes call their occurrences once the series was moved by this one: `None` where that is not certain.
type Names = Vec<(ChangeRow, Option<OccurrenceKey>)>;

fn new_names(db: Db<'_>, change: &ChangeRow, work: &EventWork) -> Result<Names, StoreError> {
    let is_moved = match work {
        EventWork::Change { wish, .. } | EventWork::Cut { wish, .. } => wish.time.is_some(),
        _ => false,
    };
    let Some(root) = change.makes.or(change.event) else {
        return Ok(Vec::new());
    };
    let Some(root) = EventRow::of(db, root)?.filter(|root| is_moved && root.key.is_empty()) else {
        return Ok(Vec::new());
    };
    let later: Vec<_> = changes::family_changes(db, &root)?
        .into_iter()
        .filter(|later| later.id != change.id && !later.has_begun)
        .collect();
    // Moved once more by a later one, what is on the screen is not where this one puts it.
    let is_moved_again = later.iter().any(|later| {
        later.event == Some(root.id)
            && matches!(&later.call, ItemCall::Event(call) if call.work.moves())
    });
    let mut names = Vec::new();
    for later in later {
        let part = later
            .event
            .map(|event| EventRow::of(db, event))
            .transpose()?
            .flatten();
        let Some(part) = part.filter(|part| !part.key.is_empty()) else {
            continue;
        };
        let name = if is_moved_again {
            None
        } else {
            shown_name(db, root.id, &part)?
        };
        names.push((later, name));
    }
    Ok(names)
}

/// What an occurrence is called when it is planned for where it is on the screen.
fn shown_name(db: Db<'_>, root: i64, part: &EventRow) -> Result<Option<OccurrenceKey>, StoreError> {
    if matches!(part.occurrence(db)?, Some(OccurrenceKey::Floating(_))) {
        return Ok(None);
    }
    let there: Option<(bool, i64)> = db.first(
        "SELECT all_day, starts FROM occurrences WHERE event_id = ?1 AND key = ?2",
        params![root, part.key],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok(there.and_then(|(all_day, starts)| {
        if all_day {
            my_mail_model::Day::from_epoch_days(starts).map(OccurrenceKey::Day)
        } else {
            OccurrenceKey::at(Timestamp::from_unix_millis(starts))
        }
    }))
}

fn follow_names(db: Db<'_>, names: &Names) -> Result<(), StoreError> {
    for (change, name) in names {
        // Its call may have another id by now.
        let Some(now) = ChangeRow::of(db, change.id)? else {
            continue;
        };
        let (Some(event), ItemCall::Event(call)) = (now.event, &now.call) else {
            continue;
        };
        let is_taken = match name {
            Some(name) => db.exists(
                "SELECT 1 FROM events AS a JOIN events AS b ON b.calendar_id = a.calendar_id AND b.series = a.series \
                 WHERE a.id = ?1 AND b.key = ?2 AND b.id <> a.id",
                params![event, name.to_string()],
            )?,
            None => false,
        };
        match name.filter(|_| !is_taken) {
            Some(name) => {
                let Some(series) = EventRow::of(db, event)?.and_then(|row| row.series) else {
                    continue;
                };
                // What the server had under the old name is not this one any more.
                db.run("DELETE FROM event_texts WHERE event_id = ?1", [event])?;
                db.run(
                    "UPDATE events SET key = ?2, remote_id = series WHERE id = ?1",
                    params![event, name.to_string()],
                )?;
                let series = rows::remote(db, &series)?;
                now.set_call(db, &ItemCall::Event(call.at_occurrence(&series, name)))?;
            }
            None => changes::stop(db, now.id, ItemState::Question, WHICH_OCCURRENCE)?,
        }
    }
    Ok(())
}

/// Gives a row the id the server has for it now, and its calendar. The row stays the same one, so everything that hangs on it
/// does; one a round brought under that id meanwhile is taken in.
pub(super) fn rename(
    db: Db<'_>,
    change: &ChangeRow,
    event: i64,
    calendar: Option<i64>,
    to: &RemoteId,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    let (Some(row), Some(calendar)) = (EventRow::of(db, event)?, calendar) else {
        return Ok(());
    };
    touched.family(row.calendar, &row.remote);
    touched.family(calendar, to.as_str());
    if row.calendar == calendar && row.remote == to.as_str() {
        return Ok(());
    }
    if let Some(other) = EventRow::root(db, calendar, to.as_str())? {
        take_in(db, row.id, other.id)?;
    }
    db.run(
        "UPDATE events SET calendar_id = ?2, remote_id = ?3 WHERE id = ?1",
        params![event, calendar, to.as_str()],
    )?;
    for part in EventRow::parts(db, row.calendar, &row.remote)? {
        if row.calendar != calendar {
            // They come anew with the news of the other calendar.
            continue;
        }
        if let Some(other) = EventRow::part(db, calendar, to.as_str(), &part.key)? {
            take_in(db, part.id, other.id)?;
        }
        db.run(
            "UPDATE events SET series = ?2, remote_id = CASE WHEN remote_id = ?3 THEN ?2 ELSE remote_id END WHERE id = ?1",
            params![part.id, to.as_str(), row.remote],
        )?;
    }
    let from = rows::remote(db, &row.remote)?;
    for later in changes::family_changes(
        db,
        &EventRow {
            calendar,
            remote: to.as_str().to_owned(),
            ..row
        },
    )? {
        if later.id != change.id {
            later.set_call(db, &later.call.renamed(&from, to))?;
        }
    }
    Ok(())
}

/// `other` is the same event as `row`, which takes over everything that hangs on it.
fn take_in(db: Db<'_>, row: i64, other: i64) -> Result<(), StoreError> {
    for (table, column) in [
        ("item_changes", "event_id"),
        ("item_changes", "makes_id"),
        ("event_drafts", "event_id"),
        ("item_notices", "event_id"),
    ] {
        db.run(
            &format!("UPDATE {table} SET {column} = ?1 WHERE {column} = ?2"),
            [row, other],
        )?;
    }
    db.run(
        "UPDATE OR IGNORE reminder_marks SET event_id = ?1 WHERE event_id = ?2",
        [row, other],
    )?;
    db.run("DELETE FROM events WHERE id = ?1", [other])?;
    Ok(())
}

/// An occurrence the server's word is gone of, or is of before our change, is meant by its series and when it was planned from now on.
fn by_series(db: Db<'_>, later: &ChangeRow, about: &EventRow) -> Result<(), StoreError> {
    let (Some(series), Some(key), ItemCall::Event(call)) =
        (&about.series, about.occurrence(db)?, &later.call)
    else {
        return Ok(());
    };
    let has_text = db.exists("SELECT 1 FROM event_texts WHERE event_id = ?1", [about.id])?;
    if has_text && !about.is_set_aside() {
        return Ok(());
    }
    if !has_text {
        db.run(
            "UPDATE events SET remote_id = series WHERE id = ?1",
            [about.id],
        )?;
    }
    let series = rows::remote(db, series)?;
    later.set_call(db, &ItemCall::Event(call.at_occurrence(&series, key)))
}

/// Whether the server's word about an event, or about its series, is stored.
fn is_known(db: Db<'_>, event: &EventRow) -> Result<bool, StoreError> {
    if rows::text(db, event.id)?.is_some() {
        return Ok(true);
    }
    let root = EventRow::root(db, event.calendar, event.family())?;
    let text = root.map(|root| rows::text(db, root.id)).transpose()?;
    Ok(text.flatten().is_some())
}

/// The change is over: it goes. The others about the same event get what is kept of it now where only this one was written since they were
/// made; where somebody else wrote something, they ask ([`super::saw`]).
fn finish(
    db: Db<'_>,
    change: &ChangeRow,
    is_as_wished: bool,
    mut touched: Touched,
) -> Result<(), StoreError> {
    let done = saw::Done::of(db, change, is_as_wished)?;
    for event in [change.event, change.makes].into_iter().flatten() {
        changes::touch_event(db, event, &mut touched)?;
    }
    let all = ChangeRow::all(db)?;
    let placed = changes::Placed::all(db, &all)?;
    if let Some(one) = placed.iter().find(|one| one.change.id == change.id) {
        let ended: Vec<_> = placed.iter().filter(|other| one.ends(other)).collect();
        let going: Vec<_> = ended.iter().map(|other| other.change).collect();
        saw::remember(db, &going, Some(&done))?;
        for other in ended {
            db.run("DELETE FROM item_changes WHERE id = ?1", [other.change.id])?;
            handed::settle(db, other.change.id)?;
        }
    }
    db.run("DELETE FROM item_changes WHERE id = ?1", [change.id])?;
    handed::settle(db, change.id)?;
    let (mut gone, mut others) = (Vec::new(), Vec::new());
    for event in [change.event, change.makes].into_iter().flatten() {
        let Some(row) = EventRow::of(db, event)? else {
            continue;
        };
        for later in changes::family_changes(db, &row)? {
            let is_free = !later.has_begun && later.state != ItemState::Failed;
            let Some(event) = later.event.filter(|_| is_free) else {
                continue;
            };
            let Some(about) = EventRow::of(db, event)? else {
                continue;
            };
            by_series(db, &later, &about)?;
            // It can name another one now.
            let Some(later) = ChangeRow::of(db, later.id)? else {
                continue;
            };
            let kept = changes::kept_for(db, &later.call, &about)?;
            if kept.is_none() && !is_known(db, &about)? {
                // It was made, and somebody deleted it before we heard of it.
                gone.push(later.id);
                continue;
            }
            if !saw::is_as_seen(db, &later, &done)? {
                others.push(later);
                continue;
            }
            if later.call.has_plan() {
                // What was planned was planned with another event: it has to be planned again.
                changes::keep(db, later.id, None)?;
                changes::end_without_words(db, later.id)?;
            } else {
                changes::keep_or_lose(db, &later, kept.as_ref())?;
            }
            saw::note(db, later.id)?;
        }
    }
    shown::work_out(db, touched)?;
    for later in gone {
        changes::stop(db, later, ItemState::Failed, GONE)?;
    }
    for later in others {
        // What it asks already comes first. What goes with it stays what it was, so the server's word is another one in any case.
        if later.state != ItemState::Question {
            changes::stop(db, later.id, ItemState::Question, CHANGED_ELSEWHERE)?;
        }
    }
    for calendar in [change.calendar, change.other].into_iter().flatten() {
        super::list::leave(db, calendar)?;
    }
    Ok(())
}

fn move_done(db: Db<'_>, change: &ChangeRow, outcome: &MoveOutcome) -> Result<ItemEnd, StoreError> {
    match outcome {
        MoveOutcome::GoesOn(kept) => {
            // What is found out about a lost answer holds for one stage alone, so the next one is told apart from it.
            changes::keep(db, change.id, Some(kept))?;
            db.run(
                "UPDATE item_changes SET state = 'ready', stage = stage + 1, tries = 0, retry_at = NULL WHERE id = ?1",
                [change.id],
            )?;
            Ok(ItemEnd::GoesOn)
        }
        MoveOutcome::ChangedElsewhere(news) => ask_the_user(db, change, news, CHANGED_ELSEWHERE),
        MoveOutcome::BothStay(news) => {
            // How far it came stays with it, for the next try.
            let mut touched = Touched::default();
            take(db, change.calendar, news, &mut touched)?;
            shown::work_out(db, touched)?;
            changes::stop(db, change.id, ItemState::Failed, BOTH_STAY)?;
            Ok(ItemEnd::Failed)
        }
        MoveOutcome::WouldComeBack(keys) => ask_the_user(db, change, &[], &would_bring_back(keys)),
        MoveOutcome::Gone => {
            let mut touched = Touched::default();
            if let ItemCall::Move(call) = &change.call {
                let gone = [EventNews::Removed(call.event.clone())];
                take(db, change.calendar, &gone, &mut touched)?;
            }
            shown::work_out(db, touched)?;
            changes::stop(db, change.id, ItemState::Failed, GONE)?;
            Ok(ItemEnd::Failed)
        }
        MoveOutcome::Done(moved) => {
            moved_event(db, change, moved)?;
            Ok(ItemEnd::Over)
        }
    }
}

fn moved_event(db: Db<'_>, change: &ChangeRow, moved: &Moved) -> Result<(), StoreError> {
    saw::remember_before_move(db, change)?;
    let mut touched = Touched::default();
    let new = moved.there.iter().find_map(|news| match news {
        EventNews::Event(stored) if stored.event.key().is_none() => Some(&stored.event.id),
        _ => None,
    });
    if let (Some(event), Some(new)) = (change.event, new) {
        // What was kept of it belongs to where it was.
        db.run("DELETE FROM event_texts WHERE event_id = ?1", [event])?;
        rename(db, change, event, change.other, new, &mut touched)?;
        follow_event(db, change, event)?;
    }
    take(db, change.calendar, &moved.here, &mut touched)?;
    take(db, change.other, &moved.there, &mut touched)?;
    db.run(
        "UPDATE events SET told_unknown = ?2 WHERE id = ?1",
        params![
            change.event,
            moved.told_here == Told::Unknown || moved.told_there == Told::Unknown
        ],
    )?;
    finish(db, change, moved.is_as_wished, touched)
}

/// What was wished of an event after a move that had failed, and was tried again, is wished of it where it is now: in another
/// calendar, and maybe of another account.
fn follow_event(db: Db<'_>, change: &ChangeRow, event: i64) -> Result<(), StoreError> {
    let Some(row) = EventRow::of(db, event)? else {
        return Ok(());
    };
    let Some(here) = rows::calendar(db, row.calendar)? else {
        return Ok(());
    };
    let calendar = rows::remote(db, &here.remote)?;
    for later in changes::family_changes(db, &row)? {
        if later.id == change.id || later.has_begun || later.calendar == Some(here.id) {
            continue;
        }
        let call = match &later.call {
            ItemCall::Event(call) => Some(ItemCall::Event(call.in_calendar(&calendar))),
            ItemCall::Move(call) => call
                .starting_from(&calendar, later.account, here.account)
                .map(ItemCall::Move),
            ItemCall::Calendar(_) | ItemCall::Contact(_) => continue,
        };
        let Some(call) = call else {
            // It was to go where it is now.
            db.run("DELETE FROM item_changes WHERE id = ?1", [later.id])?;
            handed::settle(db, later.id)?;
            continue;
        };
        later.set_call(db, &call)?;
        db.run(
            "UPDATE item_changes SET calendar_id = ?2, account_id = ?3 WHERE id = ?1",
            params![later.id, here.id, here.account.to_string()],
        )?;
    }
    Ok(())
}

fn calendar_done(
    db: Db<'_>,
    change: &ChangeRow,
    work: &CalendarWork,
    outcome: &CalendarOutcome,
    now: Timestamp,
) -> Result<ItemEnd, StoreError> {
    let Some(calendar) = change.calendar else {
        return Err(db.invalid("item_changes", "calendar_id"));
    };
    match outcome {
        CalendarOutcome::Saved {
            calendar: record, ..
        } => {
            db.run("DELETE FROM item_changes WHERE id = ?1", [change.id])?;
            handed::settle(db, change.id)?;
            super::list::saved(db, calendar, record)?;
            Ok(ItemEnd::Over)
        }
        CalendarOutcome::Gone => {
            db.run("DELETE FROM item_changes WHERE id = ?1", [change.id])?;
            handed::settle(db, change.id)?;
            super::list::gone(db, calendar, now)?;
            Ok(if matches!(work, CalendarWork::Delete { .. }) {
                ItemEnd::Over
            } else {
                ItemEnd::Failed
            })
        }
    }
}
