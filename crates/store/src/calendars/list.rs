//! The calendars themselves: what the server says of them, what the user made of them on this computer, and what would go with
//! one that is deleted.

use my_mail_model::{
    AccountId, CalendarCall, CalendarId, CalendarRecord, CalendarRights, CalendarWork, EventId,
    ItemVersion, NewItemKey, RemoteCalendar, RemoteId, Rgb, Subject, Timestamp,
};
use rusqlite::params;

use super::changes::{self, ItemCall, ItemState};
use super::outcomes::CALENDAR_GONE;
use super::rows::{self, ChangeRow, DAY, OWN, PEOPLE};
use super::shown::{self, Touched};
use crate::db::Db;
use crate::{Store, StoreError, folders};

/// A calendar as the left pane shows it. `Debug` shows no name.
#[derive(Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
pub struct ShownCalendar {
    /// Its number here.
    pub id: CalendarId,
    /// The account.
    pub account: AccountId,
    /// What the server says of it, with a waiting change of its name or colour laid over it.
    pub record: CalendarRecord,
    /// Its events are not shown. Only this computer knows.
    pub is_hidden: bool,
    /// The colour it has on this computer instead of the server's.
    pub own_colour: Option<Rgb>,
    /// The shape it has on this computer.
    pub own_shape: Option<u32>,
    /// It was opened here, and is on no list of the server.
    pub is_opened: bool,
    /// Something about it is not at the server yet.
    pub waits: bool,
    /// It is just being deleted.
    pub is_going: bool,
    /// An event is on its way into it or out of it.
    pub is_moving: bool,
    /// The user chose it for new events.
    pub is_for_new: bool,
}

impl std::fmt::Debug for ShownCalendar {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ShownCalendar")
            .field("id", &self.id)
            .field("is_hidden", &self.is_hidden)
            .field("is_opened", &self.is_opened)
            .field("waits", &self.waits)
            .field("is_going", &self.is_going)
            .finish_non_exhaustive()
    }
}

/// How a calendar looks on this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CalendarLook {
    /// Its events are not shown.
    pub is_hidden: bool,
    /// Another colour than the server's.
    pub own_colour: Option<Rgb>,
    /// Its shape.
    pub own_shape: Option<u32>,
}

/// What would go with a calendar, to be said before it is deleted. No provider says it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CalendarContents {
    /// So many events are in it, a series counted once.
    pub events: u32,
    /// That is all of them. Otherwise it was not read to its end, or only a part of it is on this computer.
    pub is_all: bool,
    /// The next one that is still to come.
    pub next: Option<NextEvent>,
    /// Events to come that the user invited people to, in the order they take place, a series once; the first few.
    pub invited: Vec<NextEvent>,
    /// How many of those there are.
    pub invited_count: u32,
    /// So many things the user did in it have not reached the server.
    pub changes: u32,
}

/// An event still to come.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NextEvent {
    /// Which one.
    pub event: EventId,
    /// Its title.
    pub title: Subject,
    /// When it is.
    pub time: my_mail_model::OccurrenceTime,
}

/// So many titles are handed out for the question.
const NAMED: usize = 3;

impl Store {
    /// Stores the calendars of an account as the server lists them. When some could not be read (`unreadable`), one that is
    /// missing is not known to be gone and stays.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn put_calendars(
        &self,
        account: AccountId,
        calendars: Vec<CalendarRecord>,
        unreadable: usize,
        now: Timestamp,
    ) -> Result<(), StoreError> {
        self.step(move |db| put(db, account, &calendars, unreadable, now))
            .await
    }

    /// Adds a calendar that no list names, as a colleague's is, or brings it up to date.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn open_calendar(
        &self,
        account: AccountId,
        record: CalendarRecord,
    ) -> Result<CalendarId, StoreError> {
        self.durable_step(move |db| {
            folders::require_account(db.connection, db.path, account)?;
            let position = next_position(db, account)?;
            let id = write(db, account, &record, position)?;
            db.run(
                "UPDATE calendars SET is_opened = 1, is_hidden = 0, gone_since = NULL WHERE id = ?1",
                [id],
            )?;
            rows::calendar_id(db, id)
        })
        .await
    }

    /// Takes a calendar that was opened here out of the list. The server hears nothing of it. `false` when it is none of those,
    /// or something waits in it.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn close_calendar(&self, calendar: CalendarId) -> Result<bool, StoreError> {
        self
            .durable_step(move |db| {
                if !ChangeRow::of_calendar(db, calendar.raw())?.is_empty() {
                    return Ok(false);
                }
                let closed = db.run(
                    "UPDATE calendars SET gone_since = 0 WHERE id = ?1 AND is_opened = 1 AND gone_since IS NULL",
                    [calendar.raw()],
                )?;
                leave(db, calendar.raw())?;
                Ok(closed > 0)
            })
            .await
    }

    /// Deletes some of what is left of calendars that are nobody's any more; whether more is left. It is a part of
    /// [`Store::index_waiting`], so that nobody waits for it, and what a crash left is found there.
    pub(crate) async fn drop_left_calendars(&self) -> Result<bool, StoreError> {
        let is_left = self
            .call(|connection, path| Ok(first_left(Db::new(connection, path))?.is_some()))
            .await?;
        if is_left {
            self.step(drop_some).await
        } else {
            Ok(false)
        }
    }

    /// The calendars of every account, in the order of their accounts and lists.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn calendars(&self) -> Result<Vec<ShownCalendar>, StoreError> {
        self.views()
            .read(|connection, path| all(Db::new(connection, path)))
            .await
    }

    /// Changes how a calendar looks on this computer, all of it at once.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn set_calendar_look(
        &self,
        calendar: CalendarId,
        look: CalendarLook,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| {
            let colour = look.own_colour.map(|Rgb([red, green, blue])| {
                i64::from(red) << 16 | i64::from(green) << 8 | i64::from(blue)
            });
            db.run(
                "UPDATE calendars SET is_hidden = ?2, own_colour = ?3, own_shape = ?4 WHERE id = ?1",
                params![calendar.raw(), look.is_hidden, colour, look.own_shape],
            )?;
            Ok(())
        })
        .await
    }

    /// The server says that a calendar is not there any more. What waits in it ends as failed, and is shown until the user
    /// lets it go; what was asked already keeps until it has its outcome.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn calendar_is_gone(
        &self,
        calendar: CalendarId,
        now: Timestamp,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| gone(db, calendar.raw(), now))
            .await
    }

    /// What would go with a calendar if it were deleted.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn calendar_contents(
        &self,
        calendar: CalendarId,
        now: Timestamp,
    ) -> Result<CalendarContents, StoreError> {
        self.views()
            .read(move |connection, path| contents(Db::new(connection, path), calendar.raw(), now))
            .await
    }
}

fn next_position(db: Db<'_>, account: AccountId) -> Result<i64, StoreError> {
    let last: Option<i64> = db.first(
        "SELECT coalesce(max(position) + 1, 0) FROM calendars WHERE account_id = ?1",
        [account.to_string()],
        |row| row.get(0),
    )?;
    Ok(last.unwrap_or(0))
}

fn write(
    db: Db<'_>,
    account: AccountId,
    record: &CalendarRecord,
    position: i64,
) -> Result<i64, StoreError> {
    let text = record
        .to_stored()
        .map_err(|_| db.invalid("calendars", "record"))?;
    let id = db.first(
        "INSERT INTO calendars (account_id, remote_id, record, position) VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT (account_id, remote_id) DO UPDATE SET record = excluded.record RETURNING id",
        params![
            account.to_string(),
            record.calendar.id.as_str(),
            text,
            position
        ],
        |row| row.get(0),
    )?;
    id.ok_or_else(|| db.invalid("calendars", "id"))
}

fn put(
    db: Db<'_>,
    account: AccountId,
    calendars: &[CalendarRecord],
    unreadable: usize,
    now: Timestamp,
) -> Result<(), StoreError> {
    folders::require_account(db.connection, db.path, account)?;
    let mut named = Vec::new();
    for (position, record) in (0..).zip(calendars) {
        let before: Option<String> = db.first(
            "SELECT record FROM calendars WHERE account_id = ?1 AND remote_id = ?2",
            params![account.to_string(), record.calendar.id.as_str()],
            |row| row.get(0),
        )?;
        let id = write(db, account, record, position)?;
        db.run(
            "UPDATE calendars SET position = ?2, is_opened = 0, gone_since = NULL WHERE id = ?1",
            params![id, position],
        )?;
        named.push(id);
        let before = before.and_then(|text| CalendarRecord::from_stored(&text).ok());
        if before.is_some_and(|before| before.usual_reminders != record.usual_reminders) {
            work_out_all(db, id)?;
        }
    }
    if unreadable > 0 {
        return Ok(());
    }
    // What is only here still has its call before it.
    let there: Vec<i64> = db.all(
        "SELECT id FROM calendars WHERE account_id = ?1 AND is_opened = 0 AND gone_since IS NULL AND remote_id NOT LIKE 'new:%'",
        [account.to_string()],
        |row| row.get(0),
    )?;
    for calendar in there.into_iter().filter(|id| !named.contains(id)) {
        gone(db, calendar, now)?;
    }
    Ok(())
}

/// Every event of a calendar goes by its usual reminders.
fn work_out_all(db: Db<'_>, calendar: i64) -> Result<(), StoreError> {
    let families: Vec<String> = db.all(
        "SELECT DISTINCT coalesce(series, remote_id) FROM events WHERE calendar_id = ?1",
        [calendar],
        |row| row.get(0),
    )?;
    let mut touched = Touched::default();
    for family in families {
        touched.family(calendar, &family);
    }
    shown::work_out(db, touched)
}

/// A calendar nobody has any more.
pub(super) fn gone(db: Db<'_>, calendar: i64, now: Timestamp) -> Result<(), StoreError> {
    for change in ChangeRow::of_calendar(db, calendar)? {
        let is_wished = changes::deletes_calendar(&change);
        if is_wished {
            db.run("DELETE FROM item_changes WHERE id = ?1", [change.id])?;
            super::handed::settle(db, change.id)?;
        } else if !change.may_be_done && change.state != ItemState::Failed {
            changes::stop(db, change.id, ItemState::Failed, CALENDAR_GONE)?;
        }
    }
    db.run(
        "UPDATE calendars SET gone_since = coalesce(gone_since, ?2) WHERE id = ?1",
        params![calendar, now.unix_millis()],
    )?;
    for change in ChangeRow::of_calendar(db, calendar)? {
        changes::end_without_words(db, change.id)?;
    }
    leave(db, calendar)
}

/// Leaves a calendar that is gone, or was never made, once nothing waits in it. It is nobody's from then on: its id is one no server
/// can have, so the same calendar can come again. Its events can be many, and are deleted a few at a time by
/// [`Store::drop_left_calendars`].
pub(super) fn leave(db: Db<'_>, calendar: i64) -> Result<(), StoreError> {
    let left = db.run(
        "UPDATE calendars SET remote_id = char(1) || id, gone_since = coalesce(gone_since, 0) \
         WHERE id = ?1 AND (gone_since IS NOT NULL OR remote_id LIKE 'new:%') \
         AND NOT EXISTS (SELECT 1 FROM item_changes AS c WHERE c.calendar_id = calendars.id \
           OR c.other_calendar_id = calendars.id)",
        [calendar],
    )?;
    if left > 0 {
        db.run(
            "DELETE FROM calendar_windows WHERE calendar_id = ?1",
            [calendar],
        )?;
    }
    Ok(())
}

fn first_left(db: Db<'_>) -> Result<Option<i64>, StoreError> {
    db.first(
        "SELECT id FROM calendars WHERE substr(remote_id, 1, 1) = char(1) LIMIT 1",
        [],
        |row| row.get(0),
    )
}

/// Deletes some events of a calendar that was left, or the calendar when it has none; whether more can be left.
pub(super) fn drop_some(db: Db<'_>) -> Result<bool, StoreError> {
    let Some(calendar) = first_left(db)? else {
        return Ok(false);
    };
    let dropped = db.run(
        "DELETE FROM events WHERE id IN (SELECT id FROM events WHERE calendar_id = ?1 LIMIT ?2)",
        params![calendar, super::PIECE],
    )?;
    if dropped == 0 {
        db.run("DELETE FROM calendars WHERE id = ?1", [calendar])?;
    }
    Ok(true)
}

/// A calendar no server has yet, as it is shown until it does.
pub(super) fn make(
    db: Db<'_>,
    account: AccountId,
    key: &NewItemKey,
    name: &str,
    colour: Option<Rgb>,
) -> Result<i64, StoreError> {
    folders::require_account(db.connection, db.path, account)?;
    let id = key
        .as_id()
        .ok_or_else(|| db.invalid("item_changes", "new_key"))?;
    let record = CalendarRecord {
        calendar: RemoteCalendar {
            id,
            version: None::<ItemVersion>,
            name: name.to_owned(),
            colour,
            is_main: false,
            is_own: true,
            rights: CalendarRights {
                see_details: true,
                see_private: true,
                add: true,
                change: true,
                delete: true,
                rename: true,
                remove: true,
            },
        },
        keeps_colour: false,
        usual_reminders: Vec::new(),
        makes_links: None,
    };
    let position = next_position(db, account)?;
    write(db, account, &record, position)
}

/// The server made or changed a calendar: the row has its id and record now. One a list brought under that id meanwhile is
/// taken in.
pub(super) fn saved(db: Db<'_>, calendar: i64, record: &CalendarRecord) -> Result<(), StoreError> {
    let to = &record.calendar.id;
    let Some(before) = rows::calendar(db, calendar)? else {
        return Ok(());
    };
    let other: Option<i64> = db.first(
        "SELECT b.id FROM calendars AS a JOIN calendars AS b ON b.account_id = a.account_id \
         WHERE a.id = ?1 AND b.id <> a.id AND b.remote_id = ?2",
        params![calendar, to.as_str()],
        |row| row.get(0),
    )?;
    if let Some(other) = other {
        for (table, column) in [
            ("events", "calendar_id"),
            ("events", "shown_in"),
            ("event_left_out", "calendar_id"),
            ("calendar_windows", "calendar_id"),
            ("item_changes", "calendar_id"),
            ("item_changes", "other_calendar_id"),
            ("event_drafts", "calendar_id"),
        ] {
            if table == "calendar_windows" {
                // Ours were for a calendar without an id, so they have read nothing.
                db.run(
                    "DELETE FROM calendar_windows WHERE calendar_id = ?1 \
                     AND EXISTS (SELECT 1 FROM calendar_windows WHERE calendar_id = ?2)",
                    [calendar, other],
                )?;
            }
            db.run(
                &format!("UPDATE {table} SET {column} = ?1 WHERE {column} = ?2"),
                [calendar, other],
            )?;
        }
        db.run("DELETE FROM calendars WHERE id = ?1", [other])?;
    }
    let text = record
        .to_stored()
        .map_err(|_| db.invalid("calendars", "record"))?;
    db.run(
        "UPDATE calendars SET remote_id = ?2, record = ?3 WHERE id = ?1",
        params![calendar, to.as_str(), text],
    )?;
    let from: RemoteId = rows::remote(db, &before.remote)?;
    if from != *to {
        for change in ChangeRow::of_calendar(db, calendar)? {
            change.set_call(db, &change.call.renamed(&from, to))?;
        }
    }
    if before.record.usual_reminders != record.usual_reminders {
        work_out_all(db, calendar)?;
    }
    Ok(())
}

fn all(db: Db<'_>) -> Result<Vec<ShownCalendar>, StoreError> {
    type Row = (
        i64,
        String,
        String,
        bool,
        Option<i64>,
        Option<u32>,
        bool,
        bool,
    );
    let rows: Vec<Row> = db.all(
        "SELECT c.id, c.account_id, c.record, c.is_hidden, c.own_colour, c.own_shape, c.is_opened, c.for_new \
         FROM calendars AS c \
         JOIN accounts AS a ON a.id = c.account_id WHERE c.gone_since IS NULL AND a.removal_pending = 0 \
         ORDER BY a.position, c.is_opened, c.position, c.id",
        [],
        |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
                row.get(7)?,
            ))
        },
    )?;
    rows.into_iter()
        .map(
            |(id, account, record, is_hidden, colour, own_shape, is_opened, is_for_new)| {
                let mut record = CalendarRecord::from_stored(&record)
                    .map_err(|_| db.invalid("calendars", "record"))?;
                let (mut waits, mut is_going, mut is_moving) = (false, false, false);
                for change in ChangeRow::of_calendar(db, id)? {
                    is_moving |= super::managing::is_moving(&change);
                    let ItemCall::Calendar(CalendarCall { work, .. }) = &change.call else {
                        continue;
                    };
                    waits = true;
                    is_going |= changes::deletes_calendar(&change);
                    if let CalendarWork::Change { name, colour, .. } = work {
                        if let Some(name) = name {
                            record.calendar.name.clone_from(name);
                        }
                        record.calendar.colour = colour.or(record.calendar.colour);
                    }
                }
                Ok(ShownCalendar {
                    id: rows::calendar_id(db, id)?,
                    account: account
                        .parse()
                        .map_err(|_| db.invalid("calendars", "account_id"))?,
                    record,
                    is_hidden,
                    own_colour: colour.map(colour_of),
                    own_shape,
                    is_opened,
                    waits,
                    is_going,
                    is_moving,
                    is_for_new,
                })
            },
        )
        .collect()
}

fn colour_of(colour: i64) -> Rgb {
    // Three bytes, which the table checks.
    let [.., red, green, blue] = colour.to_be_bytes();
    Rgb([red, green, blue])
}

fn contents(db: Db<'_>, calendar: i64, now: Timestamp) -> Result<CalendarContents, StoreError> {
    let Some(row) = rows::calendar(db, calendar)? else {
        return Ok(CalendarContents::default());
    };
    let events = db.count(
        "SELECT count(DISTINCT coalesce(series, remote_id)) FROM events \
         WHERE coalesce(shown_in, calendar_id) = ?1 AND is_hidden = 0",
        [calendar],
    )?;
    let is_read = db.exists(
        "SELECT 1 FROM calendar_windows WHERE calendar_id = ?1 AND is_main = 1 AND synced_at IS NOT NULL",
        [calendar],
    )?;
    let coming = coming(db, calendar, now)?;
    let invited: Vec<_> = coming
        .iter()
        .filter(|(signs, _)| signs & OWN != 0 && signs & PEOPLE != 0)
        .collect();
    let changes = db.count(
        "SELECT count(DISTINCT step) FROM item_changes WHERE calendar_id = ?1 OR other_calendar_id = ?1",
        [calendar],
    )?;
    Ok(CalendarContents {
        events,
        // A server that counts gives a span and no more.
        is_all: is_read && !row.is_counted_there,
        next: coming.first().map(|(_, event)| event.clone()),
        invited_count: u32::try_from(invited.len()).unwrap_or(u32::MAX),
        invited: invited
            .into_iter()
            .take(NAMED)
            .map(|(_, event)| event.clone())
            .collect(),
        changes,
    })
}

/// What is still to come in a calendar, each series once, with its signs.
fn coming(db: Db<'_>, calendar: i64, now: Timestamp) -> Result<Vec<(i64, NextEvent)>, StoreError> {
    type Row = (i64, i64, String, bool, i64, i64);
    let now = now.unix_millis();
    let rows: Vec<Row> = db.all(
        "SELECT e.id, e.signs, e.title, o.all_day, min(o.starts), o.ends FROM events AS e \
         JOIN occurrences AS o ON o.event_id = e.id \
         WHERE coalesce(e.shown_in, e.calendar_id) = ?1 AND o.is_shown = 1 \
           AND o.starts >= CASE o.all_day WHEN 1 THEN ?3 ELSE ?2 END \
         GROUP BY coalesce(e.series, e.remote_id) \
         ORDER BY CASE o.all_day WHEN 1 THEN min(o.starts) * 86400000 ELSE min(o.starts) END, e.id",
        params![calendar, now, now.div_euclid(DAY)],
        |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ))
        },
    )?;
    rows.into_iter()
        .map(|(event, signs, title, all_day, from, until)| {
            let time = super::view::time(all_day, from, until)
                .ok_or_else(|| db.invalid("occurrences", "starts"))?;
            Ok((
                signs,
                NextEvent {
                    event: rows::event_id(db, event)?,
                    title: Subject::new(&title),
                    time,
                },
            ))
        })
        .collect()
}
