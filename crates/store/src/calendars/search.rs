//! Finding events by their words. What is **shown** is indexed, so a change that waits is found at once; it is indexed a little
//! later than it is written, as cleaning a description takes time.

use my_mail_model::{
    CalendarId, Day, Description, EventId, OccurrenceKey, OccurrenceTime, Subject, Timestamp,
};
use my_mail_search::fold;
use rusqlite::params;

use super::rows::{self, DAY, EventRow};
use super::shown;
use super::view::{self, COLUMNS, ViewRow, ViewSpan};
use crate::address;
use crate::db::Db;
use crate::search::fill::plain;
use crate::{Store, StoreError};

/// So many events are indexed at once.
const PIECE: u32 = 100;

/// So many events with somebody are looked at, those that were stored last.
const MOST_WITH: u32 = 500;

/// An event that was found. `Debug` shows no title.
#[derive(Clone, PartialEq, Eq)]
pub struct FoundEvent {
    /// Which one; of a series the series.
    pub event: EventId,
    /// Which occurrence of it.
    pub key: Option<OccurrenceKey>,
    /// Its calendar.
    pub calendar: CalendarId,
    /// The title.
    pub title: Subject,
    /// When it is.
    pub time: OccurrenceTime,
}

impl std::fmt::Debug for FoundEvent {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FoundEvent")
            .field("event", &self.event)
            .field("time", &self.time)
            .finish_non_exhaustive()
    }
}

/// What was found: a series is one line in each part.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FoundEvents {
    /// What is still to come or going on, the next one first.
    pub coming: Vec<FoundEvent>,
    /// What is over, the last one first.
    pub earlier: Vec<FoundEvent>,
}

/// What is looked for among the events. `Debug` shows no words.
#[derive(Clone, PartialEq, Eq)]
pub struct EventSearch {
    /// The words; an event has all of them, each as the beginning of one of its own.
    pub text: String,
    /// Only in this calendar; `None` for all that are shown.
    pub calendar: Option<CalendarId>,
    /// Only what touches this part of time.
    pub span: ViewSpan,
    /// The present: what has ended by then is over.
    pub now: Timestamp,
    /// The day it is: a whole day before it is over.
    pub today: Day,
    /// At most so many in each part.
    pub most: u32,
}

impl std::fmt::Debug for EventSearch {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("EventSearch")
            .field("calendar", &self.calendar)
            .field("span", &self.span)
            .field("most", &self.most)
            .finish_non_exhaustive()
    }
}

/// What a search found, as the views have it. A series is one row in each part.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EventsFound {
    /// What is still to come or going on, the next one first.
    pub coming: Vec<ViewRow>,
    /// What is over, the last one first.
    pub earlier: Vec<ViewRow>,
    /// There is more than was asked for.
    pub is_cut_off: bool,
}

/// The words of an event before they are made plain.
struct Words {
    event: i64,
    count: i64,
    title: String,
    place: String,
    people: String,
    description: Option<Description>,
}

impl Store {
    /// How many events wait to be indexed. Mail has a number of its own ([`Store::waiting_to_be_indexed`]).
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn events_to_be_indexed(&self) -> Result<u32, StoreError> {
        self.call(|connection, path| {
            Db::new(connection, path).count("SELECT count(*) FROM events WHERE to_index > 0", [])
        })
        .await
    }

    /// Indexes some of the events that changed; whether more is left. It is a part of [`Store::index_waiting`].
    pub(crate) async fn index_events(&self) -> Result<bool, StoreError> {
        let words = self
            .call(|connection, path| words(Db::new(connection, path)))
            .await?;
        if words.is_empty() {
            return Ok(false);
        }
        let folded = tokio::task::spawn_blocking(move || {
            let description = |description: Option<Description>| match description {
                Some(Description::Html(html)) => fold(&plain(&html)),
                Some(Description::Plain(text)) => fold(&text),
                None => String::new(),
            };
            words
                .into_iter()
                .map(|words| {
                    let texts = [
                        fold(&words.title),
                        fold(&words.place),
                        fold(&words.people),
                        description(words.description),
                    ];
                    (words.event, words.count, texts)
                })
                .collect::<Vec<_>>()
        })
        .await
        .map_err(|_| StoreError::Interrupted)?;
        self.step(move |db| {
            for (event, count, texts) in &folded {
                write(db, *event, *count, texts)?;
            }
            db.exists("SELECT 1 FROM events WHERE to_index > 0", [])
        })
        .await
    }

    /// The events that have every one of these words, in the calendars that are shown.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn search_events(&self, search: EventSearch) -> Result<EventsFound, StoreError> {
        self.views()
            .read(move |connection, path| find(Db::new(connection, path), &search))
            .await
    }
}

/// What the user just did is found at once: title, place and people of these events go into the index in the transaction that
/// changes them. The description, which has to be made plain first, waits for [`Store::index_events`].
pub(super) fn index_now(db: Db<'_>, events: &[i64]) -> Result<(), StoreError> {
    for event in events {
        let rows = db.all(
            "SELECT e.id, e.to_index FROM events AS e JOIN events AS a ON a.id = ?1 AND (e.id = a.id \
               OR (a.key = '' AND e.calendar_id = a.calendar_id AND e.series = a.remote_id)) \
             WHERE e.to_index > 0 LIMIT ?2",
            params![event, PIECE],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        for words in words_of(db, rows)? {
            let texts = [
                fold(&words.title),
                fold(&words.place),
                fold(&words.people),
                String::new(),
            ];
            put(db, words.event, &texts)?;
        }
    }
    Ok(())
}

/// Puts events back in line that are not in the index and do not wait to be; how many.
pub(crate) fn index_missing(db: Db<'_>) -> Result<usize, StoreError> {
    db.run(
        "UPDATE events SET to_index = 1 WHERE to_index = 0 \
         AND NOT EXISTS (SELECT 1 FROM event_index_docsize AS d WHERE d.id = events.id)",
        [],
    )
}

/// Does about so many pages of the work that keeps the index small, and takes deleted words out of the file. Whether there was
/// any.
pub(crate) fn tidy(db: Db<'_>, pages: u16) -> Result<bool, StoreError> {
    let before = db.connection.total_changes();
    // As `my_mail_search::tidy`: negative also begins a merge, and fewer than two changes say that nothing was left.
    db.run(
        "INSERT INTO event_index (event_index, rank) VALUES ('merge', ?1)",
        [-i64::from(pages)],
    )?;
    Ok(db.connection.total_changes() - before >= 2)
}

fn words(db: Db<'_>) -> Result<Vec<Words>, StoreError> {
    let rows = db.all(
        "SELECT id, to_index FROM events WHERE to_index > 0 ORDER BY id LIMIT ?1",
        [PIECE],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    words_of(db, rows)
}

fn words_of(db: Db<'_>, rows: Vec<(i64, i64)>) -> Result<Vec<Words>, StoreError> {
    let mut found = Vec::new();
    for (id, count) in rows {
        let (Some(row), mut words) = (
            EventRow::of(db, id)?,
            Words {
                event: id,
                count,
                title: String::new(),
                place: String::new(),
                people: String::new(),
                description: None,
            },
        ) else {
            continue;
        };
        if let Some(event) = as_shown(db, &row)? {
            event.title.as_str().clone_into(&mut words.title);
            event.place.as_str().clone_into(&mut words.place);
            let people = event.people.iter().map(|one| &one.who);
            let names = people.chain(&event.organizer).flat_map(|who| {
                [
                    who.name.as_str().to_owned(),
                    who.address.as_str().to_owned(),
                ]
            });
            words.people = names.collect::<Vec<_>>().join(" ");
            words.description = event.description;
        }
        found.push(words);
    }
    Ok(found)
}

pub(super) fn as_shown(
    db: Db<'_>,
    row: &EventRow,
) -> Result<Option<my_mail_model::EventRecord>, StoreError> {
    let Some(calendar) = rows::calendar(db, row.calendar)? else {
        return Ok(None);
    };
    let series = EventRow::root(db, row.calendar, row.family())?
        .map(|root| shown::root(db, &calendar, &root, i64::MAX))
        .transpose()?
        .flatten();
    if row.key.is_empty() {
        return Ok(series.map(|root| root.event));
    }
    Ok(shown::part(db, &calendar, row, series.as_ref())?.map(|part| part.event))
}

fn write(db: Db<'_>, event: i64, count: i64, texts: &[String; 4]) -> Result<(), StoreError> {
    // One that changed meanwhile is indexed again.
    let is_same = db.run(
        "UPDATE events SET to_index = 0 WHERE id = ?1 AND to_index = ?2",
        [event, count],
    )? > 0;
    if !is_same {
        return Ok(());
    }
    put(db, event, texts)
}

fn put(
    db: Db<'_>,
    event: i64,
    [title, place, people, description]: &[String; 4],
) -> Result<(), StoreError> {
    db.run("DELETE FROM event_index WHERE rowid = ?1", [event])?;
    db.run(
        "INSERT INTO event_index (rowid, title, place, people, description) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![event, title, place, people, description],
    )?;
    Ok(())
}

/// The words as the index takes them, each as a beginning. `None` without any.
fn query(text: &str) -> Option<String> {
    let folded = fold(text);
    let words: Vec<_> = folded
        .split_whitespace()
        .map(|word| format!("\"{}\"*", word.replace('"', "\"\"")))
        .collect();
    (!words.is_empty()).then(|| words.join(" AND "))
}

/// An occurrence as it is found: event, which, calendar, title, when.
type Hit = (i64, String, i64, String, (bool, i64, i64));

/// The events with somebody who has one of these addresses ([`my_mail_model::ClaimedAddress::key`]), in the calendars that are shown.
pub(crate) fn events_with(
    db: Db<'_>,
    keys: &[String],
    now: Timestamp,
    most: u32,
) -> Result<FoundEvents, StoreError> {
    let phrases: Vec<String> = keys
        .iter()
        .flat_map(|key| address::written(key))
        .map(|key| fold(&key))
        .filter(|key| !key.trim().is_empty())
        .map(|key| format!("\"{}\"", key.replace('"', "\"\"")))
        .collect();
    if phrases.is_empty() {
        return Ok(FoundEvents::default());
    }
    // An address in the middle of a longer one is found as well, so each is looked at.
    let query = format!("people : ({})", phrases.join(" OR "));
    let candidates: Vec<i64> = db.all(
        "SELECT rowid FROM event_index WHERE event_index MATCH ?1 ORDER BY rowid DESC LIMIT ?2",
        params![query, MOST_WITH],
        |row| row.get(0),
    )?;
    let mut with = Vec::new();
    for id in candidates {
        let Some(row) = EventRow::of(db, id)? else {
            continue;
        };
        let is_with = as_shown(db, &row)?.is_some_and(|event| {
            let people = event.people.iter().map(|one| &one.who);
            people
                .chain(&event.organizer)
                .any(|who| keys.contains(&who.address.key()))
        });
        if is_with {
            with.push(id);
        }
    }
    let with = serde_json::to_string(&with).map_err(|_| db.invalid("events", "id"))?;
    found(
        db,
        "e.id IN (SELECT value FROM json_each(?1))",
        &with,
        now,
        most,
    )
}

fn find(db: Db<'_>, search: &EventSearch) -> Result<EventsFound, StoreError> {
    let Some(query) = query(&search.text) else {
        return Ok(EventsFound::default());
    };
    let mut found = EventsFound {
        coming: rows_of(db, search, &query, true)?,
        earlier: rows_of(db, search, &query, false)?,
        is_cut_off: false,
    };
    let most = usize::try_from(search.most).unwrap_or(usize::MAX);
    found.is_cut_off = found.coming.len() > most || found.earlier.len() > most;
    found.coming.truncate(most);
    found.earlier.truncate(most);
    Ok(found)
}

/// One part of what a search found, and one row more than is wanted when there is more.
fn rows_of(
    db: Db<'_>,
    search: &EventSearch,
    query: &str,
    is_coming: bool,
) -> Result<Vec<ViewRow>, StoreError> {
    let (which, order, compare) = if is_coming {
        ("min", "ASC", ">")
    } else {
        ("max", "DESC", "<=")
    };
    // SQLite gives the other columns of the row that has the least or the greatest.
    let sql = format!(
        "SELECT {COLUMNS}, {which}(o.starts * CASE o.all_day WHEN 1 THEN {DAY} ELSE 1 END) AS at \
         FROM events AS e JOIN occurrences AS o ON o.event_id = e.id \
         JOIN calendars AS c ON c.id = o.calendar_id JOIN accounts AS a ON a.id = c.account_id \
         WHERE e.id IN (SELECT rowid FROM event_index WHERE event_index MATCH ?1) \
           AND o.is_shown = 1 AND c.is_hidden = 0 AND c.gone_since IS NULL AND a.removal_pending = 0 \
           AND (?8 IS NULL OR c.id = ?8) \
           AND CASE o.all_day \
             WHEN 1 THEN o.ends {compare} ?3 AND o.ends > ?6 AND o.starts < ?7 \
             ELSE o.ends {compare} ?2 AND (o.ends > ?4 OR (o.ends = o.starts AND o.starts >= ?4)) AND o.starts < ?5 END \
         GROUP BY e.calendar_id, coalesce(e.series, e.remote_id) ORDER BY at {order}, e.id LIMIT ?9"
    );
    let rows = db.all(
        &sql,
        params![
            query,
            search.now.unix_millis(),
            search.today.epoch_days(),
            search.span.from.unix_millis(),
            search.span.until.unix_millis(),
            search.span.first.epoch_days(),
            search.span.end.epoch_days(),
            search.calendar.map(CalendarId::raw),
            search.most.saturating_add(1),
        ],
        view::raw,
    )?;
    rows.into_iter().map(|row| row.row(db)).collect()
}

/// The events that `condition` with `value` for `?1` is true of.
fn found(
    db: Db<'_>,
    condition: &str,
    value: &str,
    now: Timestamp,
    most: u32,
) -> Result<FoundEvents, StoreError> {
    let part = |is_coming: bool| {
        let (which, order, compare) = if is_coming {
            ("min", "ASC", ">")
        } else {
            ("max", "DESC", "<=")
        };
        // SQLite gives the other columns of the row that has the least or the greatest.
        let sql = format!(
            "SELECT e.id, o.key, c.id, e.title, o.all_day, o.starts, o.ends, \
               {which}(o.starts * CASE o.all_day WHEN 1 THEN {DAY} ELSE 1 END) AS at \
             FROM events AS e JOIN occurrences AS o ON o.event_id = e.id \
             JOIN calendars AS c ON c.id = coalesce(e.shown_in, e.calendar_id) JOIN accounts AS a ON a.id = c.account_id \
             WHERE {condition} AND o.is_shown = 1 AND c.is_hidden = 0 AND c.gone_since IS NULL \
               AND a.removal_pending = 0 AND o.ends * CASE o.all_day WHEN 1 THEN {DAY} ELSE 1 END {compare} ?2 \
             GROUP BY e.calendar_id, coalesce(e.series, e.remote_id) ORDER BY at {order}, e.id LIMIT ?3"
        );
        let rows: Vec<Hit> = db.all(&sql, params![value, now.unix_millis(), most], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                (row.get(4)?, row.get(5)?, row.get(6)?),
            ))
        })?;
        rows.into_iter()
            .map(|(event, key, calendar, title, (all_day, from, until))| {
                Ok(FoundEvent {
                    event: rows::event_id(db, event)?,
                    key: if key.is_empty() {
                        None
                    } else {
                        Some(key.parse().map_err(|_| db.invalid("occurrences", "key"))?)
                    },
                    calendar: rows::calendar_id(db, calendar)?,
                    title: Subject::new(&title),
                    time: view::time(all_day, from, until)
                        .ok_or_else(|| db.invalid("occurrences", "starts"))?,
                })
            })
            .collect::<Result<Vec<_>, StoreError>>()
    };
    Ok(FoundEvents {
        coming: part(true)?,
        earlier: part(false)?,
    })
}
