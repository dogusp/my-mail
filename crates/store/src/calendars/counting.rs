//! When series take place, counted by the core: the store knows no rules. It notes what has to be counted in the transaction
//! that changed it, hands out everything the counting needs, and takes the rows back only when nothing changed meanwhile. The
//! old ones stay until then.

use std::collections::HashSet;
use std::sync::Arc;

use my_mail_model::{
    AccountId, CalendarId, Counting, Day, EventId, EventTime, OccurrenceKey, OccurrenceRow,
    OccurrenceTime, Timestamp,
};
use rusqlite::params;

use super::rows::{self, EventRow};
use super::shown::{self, Base, Touched};
use super::windows::WindowRow;
use crate::db::Db;
use crate::{Store, StoreError};

/// So many occurrences are written at once.
const PIECE: usize = 500;

/// What `events.is_cut_off` says.
pub(super) const CUT_OFF: i64 = 1;
pub(super) const CANNOT_COUNT: i64 = 2;

type Keys = HashSet<String>;

/// Something to be counted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToCount {
    /// The event the rows belong to.
    pub event: EventId,
    /// The account whose server said what is counted: its provider reads it. An event on its way to another account is still this one's.
    pub account: AccountId,
    /// The calendar there.
    pub calendar: CalendarId,
    /// Which state of it this is; handed back with the rows.
    pub revision: i64,
    /// What.
    pub what: Counting,
    /// The occurrences from this moment on are wanted.
    pub from: Timestamp,
    /// And those before this one.
    pub until: Timestamp,
    /// In this zone.
    pub zone: String,
}

/// What counting came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Counted {
    /// The occurrences.
    pub rows: Vec<OccurrenceRow>,
    /// There are more than are given.
    pub is_cut_off: bool,
    /// Nobody here can say when it takes place (an error of the provider's `Calendars::counted`): then its first day is shown, and the views name it
    /// ([`CalendarView::first_day_only`](super::CalendarView::first_day_only)).
    pub is_unknown: bool,
}

impl Store {
    /// The events whose occurrences have to be counted, a few at a time.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn events_to_count(&self, most: u32) -> Result<Vec<ToCount>, StoreError> {
        let marked = self
            .call(move |connection, path| to_count(Db::new(connection, path), most))
            .await?;
        for (event, revision) in marked.unknown {
            let unknown = Counted {
                rows: Vec::new(),
                is_cut_off: false,
                is_unknown: true,
            };
            self.put_occurrences(event, revision, unknown).await?;
        }
        let marked = marked.known;
        let mut found = Vec::with_capacity(marked.len());
        for mut to_count in marked {
            if let Counting::Series { event, .. } = &mut to_count.what {
                match self.whole(event.kept.take()).await? {
                    Ok(kept) => event.kept = kept,
                    Err(hash) => {
                        self.forget_file(hash).await?;
                        continue;
                    }
                }
            }
            found.push(to_count);
        }
        Ok(found)
    }

    /// Stores the occurrences of an event as they were counted. `false` when it changed meanwhile: then it is still to be counted.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn put_occurrences(
        &self,
        event: EventId,
        revision: i64,
        counted: Counted,
    ) -> Result<bool, StoreError> {
        let event = event.raw();
        // One that goes on too long before it comes to these days is not known either.
        let is_unknown = counted.is_unknown || (counted.is_cut_off && counted.rows.is_empty());
        let how = match (is_unknown, counted.is_cut_off) {
            (true, _) => CANNOT_COUNT,
            (false, true) => CUT_OFF,
            (false, false) => 0,
        };
        let mut rows = counted.rows;
        let keys = Arc::new(rows.iter().map(|one| one.key.to_string()).collect::<Keys>());
        // The others go on in between. Until the last step it is still to be counted, whatever happens.
        while rows.len() > PIECE {
            let rest = rows.split_off(PIECE);
            let piece = std::mem::replace(&mut rows, rest);
            let step = self.step(move |db| {
                Ok(is_same(db, event, revision)? && put_some(db, event, &piece).map(|()| true)?)
            });
            if !step.await? {
                return Ok(false);
            }
        }
        let mut has_more = keys.len() > PIECE;
        while has_more {
            let keys = Arc::clone(&keys);
            has_more = self
                .step(move |db| Ok(is_same(db, event, revision)? && drop_some(db, event, &keys)?))
                .await?;
        }
        self.step(move |db| {
            if !is_same(db, event, revision)? {
                return Ok(false);
            }
            if how == CANNOT_COUNT {
                let first: Vec<_> = first_day(db, event)?.into_iter().collect();
                put_some(db, event, &first)?;
                let keys = first.iter().map(|one| one.key.to_string()).collect();
                while drop_some(db, event, &keys)? {}
            } else {
                put_some(db, event, &rows)?;
                while drop_some(db, event, &keys)? {}
            }
            finish(db, event, how)
        })
        .await
    }
}

/// What is marked to be counted.
struct Marked {
    known: Vec<ToCount>,
    /// Nothing says how these are to be counted.
    unknown: Vec<(EventId, i64)>,
}

fn to_count(db: Db<'_>, most: u32) -> Result<Marked, StoreError> {
    let marked: Vec<(i64, i64)> = db.all(
        "SELECT e.id, e.revision FROM events AS e WHERE e.to_count = 1 \
         AND EXISTS (SELECT 1 FROM calendar_windows AS w WHERE w.calendar_id = coalesce(e.shown_in, e.calendar_id)) \
         ORDER BY e.id",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let (mut found, mut unknown) = (Vec::new(), Vec::new());
    for (event, revision) in marked {
        if found.len() >= most as usize {
            break;
        }
        let Some(row) = EventRow::of(db, event)? else {
            continue;
        };
        let Some(what) = what(db, &row)? else {
            // The others are counted all the same.
            tracing::warn!(event, "nothing says how an event is to be counted");
            unknown.push((rows::event_id(db, event)?, revision));
            continue;
        };
        let calendar: Option<i64> = db.first(
            "SELECT coalesce(shown_in, calendar_id) FROM events WHERE id = ?1",
            [event],
            |row| row.get(0),
        )?;
        let windows = WindowRow::all(db, calendar.unwrap_or(row.calendar))?;
        let from = windows.iter().map(|window| window.from).min();
        let until = windows.iter().map(|window| window.until).max();
        let (Some(from), Some(until), Some(first)) = (from, until, windows.first()) else {
            continue;
        };
        found.push(ToCount {
            event: rows::event_id(db, event)?,
            account: rows::account_of(db, row.calendar)?,
            calendar: rows::calendar_id(db, row.calendar)?,
            revision,
            what,
            from: Timestamp::from_unix_millis(from),
            until: Timestamp::from_unix_millis(until),
            zone: first.zone.clone(),
        });
    }
    Ok(Marked {
        known: found,
        unknown,
    })
}

/// What the counting of a row begins with, and what waits.
fn what(db: Db<'_>, row: &EventRow) -> Result<Option<Counting>, StoreError> {
    if let Some(time) = once(db, row)? {
        return Ok(Some(Counting::Once(time)));
    }
    let Some((base, waiting)) = shown::chain(db, row, i64::MAX)? else {
        return Ok(None);
    };
    Ok(match base {
        Base::Stored(event) => shown::stored(db, event)?.map(|event| Counting::Series {
            event: Box::new(event),
            waiting,
        }),
        Base::New(time, rule) => Some(Counting::New {
            time,
            rule,
            waiting,
        }),
    })
}

/// The time of something that takes place once, as it is shown.
fn once(db: Db<'_>, row: &EventRow) -> Result<Option<EventTime>, StoreError> {
    let Some(calendar) = rows::calendar(db, row.calendar)? else {
        return Ok(None);
    };
    let series = EventRow::root(db, row.calendar, row.family())?
        .map(|root| shown::root(db, &calendar, &root, i64::MAX))
        .transpose()?
        .flatten();
    if row.key.is_empty() {
        let single =
            series.filter(|root| !matches!(root.event.kind, my_mail_model::EventKind::Series(_)));
        return Ok(single.map(|root| root.event.time));
    }
    let part = shown::part(db, &calendar, row, series.as_ref())?;
    Ok(part.map(|part| part.event.time))
}

/// Whether an event is still the one that was counted.
fn is_same(db: Db<'_>, event: i64, revision: i64) -> Result<bool, StoreError> {
    db.exists(
        "SELECT 1 FROM events WHERE id = ?1 AND revision = ?2 AND to_count = 1",
        [event, revision],
    )
}

/// Writes some occurrences. Which are on the screen is looked at once more by [`finish`].
fn put_some(db: Db<'_>, event: i64, counted: &[OccurrenceRow]) -> Result<(), StoreError> {
    for one in counted {
        let key = key_of(db, event, &one.key)?;
        let is_shown = db.exists(
            "SELECT 1 FROM events AS s WHERE s.id = ?1 AND s.is_hidden = 0 \
             AND NOT EXISTS (SELECT 1 FROM events AS p WHERE p.calendar_id = s.calendar_id AND p.series = s.remote_id AND p.key = ?2) \
             AND NOT EXISTS (SELECT 1 FROM event_left_out AS l WHERE l.calendar_id = s.calendar_id AND l.series = s.remote_id \
               AND l.key = ?2)",
            params![event, key],
        )?;
        shown::put_occurrence(db, event, &key, rows::numbers(one.time), is_shown)?;
    }
    Ok(())
}

/// What an occurrence is stored under: something that takes place once has the key of its row.
fn key_of(db: Db<'_>, event: i64, counted: &OccurrenceKey) -> Result<String, StoreError> {
    let own = db.first(
        "SELECT key FROM events WHERE id = ?1 AND kind <> 1",
        [event],
        |row| row.get(0),
    )?;
    Ok(own.unwrap_or_else(|| counted.to_string()))
}

/// Takes away some of the occurrences that were not counted. Whether there can be more of them.
fn drop_some(db: Db<'_>, event: i64, keys: &Keys) -> Result<bool, StoreError> {
    if db.exists("SELECT 1 FROM events WHERE id = ?1 AND kind <> 1", [event])? {
        // It has one row, or none when nobody could say when it is.
        if keys.is_empty() {
            db.run("DELETE FROM occurrences WHERE event_id = ?1", [event])?;
        }
        return Ok(false);
    }
    let there: Vec<String> = db.all(
        "SELECT key FROM occurrences WHERE event_id = ?1",
        [event],
        |row| row.get(0),
    )?;
    let old: Vec<_> = there.iter().filter(|key| !keys.contains(*key)).collect();
    for key in old.iter().take(PIECE) {
        db.run(
            "DELETE FROM occurrences WHERE event_id = ?1 AND key = ?2",
            params![event, key],
        )?;
    }
    Ok(old.len() > PIECE)
}

/// The first day of something nobody can count.
fn first_day(db: Db<'_>, event: i64) -> Result<Option<OccurrenceRow>, StoreError> {
    let Some(row) = EventRow::of(db, event)? else {
        return Ok(None);
    };
    let Some(calendar) = rows::calendar(db, row.calendar)? else {
        return Ok(None);
    };
    let series = EventRow::root(db, row.calendar, row.family())?
        .map(|root| shown::root(db, &calendar, &root, i64::MAX))
        .transpose()?
        .flatten();
    let shown = if row.key.is_empty() {
        series.map(|series| series.event)
    } else {
        shown::part(db, &calendar, &row, series.as_ref())?.map(|part| part.event)
    };
    let Some(shown) = shown else {
        return Ok(None);
    };
    let day = shown.time.first_day();
    let time = match (&shown.time, shown.moments) {
        (EventTime::AllDay { first, until }, _) => Some(OccurrenceTime::AllDay(*first, *until)),
        (EventTime::Timed { .. }, Some((from, until))) => Some(OccurrenceTime::Timed(from, until)),
        // On a clock nobody here knows: the day is all that is certain.
        (EventTime::Timed { .. }, None) => Day::from_epoch_days(i64::from(day.epoch_days()) + 1)
            .map(|next| OccurrenceTime::AllDay(day, next)),
    };
    Ok(time.map(|time| OccurrenceRow {
        key: match time {
            OccurrenceTime::Timed(from, _) => {
                OccurrenceKey::at(from).unwrap_or(OccurrenceKey::Day(day))
            }
            OccurrenceTime::AllDay(..) => OccurrenceKey::Day(day),
        },
        time,
        said_by: None,
    }))
}

fn finish(db: Db<'_>, event: i64, how: i64) -> Result<bool, StoreError> {
    db.run(
        "UPDATE events SET to_count = 0, is_cut_off = ?2 WHERE id = ?1",
        [event, how],
    )?;
    if let Some(row) = EventRow::of(db, event)? {
        let mut touched = Touched::default();
        touched.family(row.calendar, row.family());
        shown::work_out(db, touched)?;
    }
    Ok(true)
}
