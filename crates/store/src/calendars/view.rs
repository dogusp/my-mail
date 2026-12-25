//! What the calendar's views show, and an event when it is opened. A view reads columns and never a record.
//!
//! All of it is read on a connection of its own ([`Store::views`]), so nobody looking at the calendar waits for what is being
//! written. `occurrences` has what is drawn in the order of time; a month counts in an index and reads the few rows it has room for.

use std::collections::HashSet;

use my_mail_model::{
    AccountId, Answer, CalendarId, Day, EventId, EventRecord, Kept, OccurrenceKey, OccurrenceTime,
    PlaceName, Privacy, RemoteId, ShowAs, Subject, Timestamp,
};
use rusqlite::params;

use super::counting::{CANNOT_COUNT, CUT_OFF};
use super::rows::{
    self, CANCELLED, DAY, EventRow, FILES, LONG_DAYS, ONLINE, OWN, PEOPLE, REPEATS, TENTATIVE,
    WANTS_ANSWER,
};
use super::shown;
use crate::db::Db;
use crate::{Store, StoreError};

/// How the server and what is shown differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Waits {
    /// They don't.
    Nothing,
    /// A change is on its way.
    ToBeSaved,
    /// The user has to decide something.
    Question,
    /// A change failed.
    Failed,
}

/// The signs of an event in a view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools, reason = "each is a sign of its own")]
pub struct EventSigns {
    /// It is one of a series.
    pub repeats: bool,
    /// Somebody else is in it.
    pub has_people: bool,
    /// It is held online.
    pub is_online: bool,
    /// Files belong to it.
    pub has_files: bool,
    /// The user holds it.
    pub is_own: bool,
    /// It was called off.
    pub is_cancelled: bool,
    /// It is not certain yet.
    pub is_tentative: bool,
    /// An answer is wanted.
    pub wants_answer: bool,
}

/// One occurrence in a view. `Debug` shows no title and no place.
#[derive(Clone, PartialEq, Eq)]
pub struct ViewRow {
    /// The event that says what it is: the series, or the occurrence itself when it has a row of its own.
    pub event: EventId,
    /// Which occurrence; `None` for a single event.
    pub key: Option<OccurrenceKey>,
    /// The calendar it is shown in.
    pub calendar: CalendarId,
    /// The title.
    pub title: Subject,
    /// Where.
    pub place: PlaceName,
    /// When.
    pub time: OccurrenceTime,
    /// How it shows the user to others.
    pub show_as: ShowAs,
    /// Who may see what it is.
    pub privacy: Privacy,
    /// What the user said.
    pub answer: Option<Answer>,
    /// The reminder that is shown, in minutes before.
    pub reminder: Option<u32>,
    /// Its signs.
    pub signs: EventSigns,
    /// Whether the server has it as it is shown.
    pub waits: Waits,
}

impl std::fmt::Debug for ViewRow {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ViewRow")
            .field("event", &self.event)
            .field("key", &self.key)
            .field("time", &self.time)
            .field("waits", &self.waits)
            .finish_non_exhaustive()
    }
}

/// A part of time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewSpan {
    /// From this moment.
    pub from: Timestamp,
    /// To this one.
    pub until: Timestamp,
    /// The first day of it.
    pub first: Day,
    /// The day after its last.
    pub end: Day,
}

/// What a view shows, and what it cannot say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarView {
    /// Whole days first, then by the time they begin.
    pub rows: Vec<ViewRow>,
    /// Calendars of which this span is not on this computer yet, or not all of it.
    pub not_here: Vec<CalendarId>,
    /// A series has more occurrences than are counted, or more that differ from it than are kept ([`MOST_PARTS`](super::MOST_PARTS)).
    pub is_cut_off: bool,
    /// Of these events only the first day is shown: nobody here can say when they take place.
    pub first_day_only: Vec<EventId>,
    /// Accounts whose main calendar was not read through yet: what the agenda kept before stands for them.
    pub from_agenda: Vec<AccountId>,
}

/// The days of a month's view, or of any grid that has room for a few events a day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonthSpan {
    /// The first of them.
    pub first: Day,
    /// When each begins, one after the other; days can have 23 or 25 hours.
    pub begins: Vec<Timestamp>,
    /// When the last one ends.
    pub until: Timestamp,
    /// So many events a day are wanted at most.
    pub most: usize,
}

/// A day of a [`CalendarMonth`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MonthDay {
    /// The first events of the day, as places in [`CalendarMonth::rows`].
    pub shown: Vec<usize>,
    /// How many it has, with those that are shown.
    pub all: usize,
}

/// What a month shows, and what it cannot say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarMonth {
    /// Every event that one of the days shows, once: whole days first, then by the time they begin.
    pub rows: Vec<ViewRow>,
    /// The days, in the order of [`MonthSpan::begins`].
    pub days: Vec<MonthDay>,
    /// As [`CalendarView::not_here`].
    pub not_here: Vec<CalendarId>,
    /// As [`CalendarView::is_cut_off`].
    pub is_cut_off: bool,
    /// As [`CalendarView::first_day_only`].
    pub first_day_only: Vec<EventId>,
    /// As [`CalendarView::from_agenda`].
    pub from_agenda: Vec<AccountId>,
}

/// An event that is to be read whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToRead {
    /// Which row.
    pub event: EventId,
    /// The account whose server has it.
    pub account: AccountId,
    /// Its calendar there, for [`Store::put_read_event`].
    pub calendar: CalendarId,
    /// Its id there, unique only within the account.
    pub id: RemoteId,
}

/// An event with everything it says. `Debug` shows what the record's shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenEvent {
    /// Its number here.
    pub id: EventId,
    /// The calendar it is in at the server.
    pub calendar: CalendarId,
    /// As it is shown.
    pub event: EventRecord,
    /// The description is that of an older version, or was not read at all: it is read again before it is changed.
    pub has_to_be_read: bool,
    /// What goes with a change of just this. With one of the whole series goes that of [`series`](Self::series).
    pub kept: Option<Kept>,
    /// The series of an occurrence. Whoever changes all of it opens that one: what is kept of an occurrence that speaks for itself is
    /// its own, and can be older.
    pub series: Option<EventId>,
    /// Whether the server has it as it is shown.
    pub waits: Waits,
    /// Nobody can say whether the guests were told.
    pub told_unknown: bool,
    /// It could not be read since then.
    pub stuck_since: Option<Timestamp>,
}

impl Store {
    /// The events of a span in the calendars that are shown.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn calendar_view(&self, span: ViewSpan) -> Result<CalendarView, StoreError> {
        self.views()
            .read(move |connection, path| view(Db::new(connection, path), span))
            .await
    }

    /// The first events of every day of a month, and how many there are, in the calendars that are shown. The rest of a day is a
    /// [`Store::calendar_view`] of it.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn calendar_month(&self, span: MonthSpan) -> Result<CalendarMonth, StoreError> {
        self.views()
            .read(move |connection, path| month(Db::new(connection, path), &span))
            .await
    }

    /// An event, or one occurrence of a series, with everything it says. `None` when it is not there any more.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn open_event(
        &self,
        event: EventId,
        key: Option<OccurrenceKey>,
    ) -> Result<Option<OpenEvent>, StoreError> {
        let mut again = true;
        loop {
            let found = self
                .views()
                .read(move |connection, path| open(Db::new(connection, path), event.raw(), key))
                .await?;
            let Some(open) = found else {
                return Ok(None);
            };
            match self.whole(open.kept).await? {
                Ok(kept) => return Ok(Some(OpenEvent { kept, ..open })),
                // The event changed in between, or the file is broken.
                Err(_) if again => again = false,
                Err(hash) => {
                    self.forget_file(hash).await?;
                    return Ok(Some(OpenEvent {
                        kept: None,
                        has_to_be_read: true,
                        ..open
                    }));
                }
            }
        }
    }

    /// Events that came by our own changes and were not said whole, a few at a time: they are read whole before anything else
    /// is done with them.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn events_to_read(&self, most: u32) -> Result<Vec<ToRead>, StoreError> {
        self.call(move |connection, path| {
            let db = Db::new(connection, path);
            let rows: Vec<(i64, i64, String)> = db.all(
                "SELECT e.id, e.calendar_id, e.remote_id FROM events AS e JOIN calendars AS c ON c.id = e.calendar_id \
                 WHERE e.to_read = 1 AND c.gone_since IS NULL ORDER BY e.id LIMIT ?1",
                [most],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?;
            rows.into_iter()
                .map(|(event, calendar, remote)| {
                    Ok(ToRead {
                        event: rows::event_id(db, event)?,
                        account: rows::account_of(db, calendar)?,
                        calendar: rows::calendar_id(db, calendar)?,
                        id: remote.parse()
                            .map_err(|_| db.invalid("events", "remote_id"))?,
                    })
                })
                .collect()
        })
        .await
    }
}

pub(super) fn time(all_day: bool, from: i64, until: i64) -> Option<OccurrenceTime> {
    Some(if all_day {
        OccurrenceTime::AllDay(Day::from_epoch_days(from)?, Day::from_epoch_days(until)?)
    } else {
        OccurrenceTime::Timed(
            Timestamp::from_unix_millis(from),
            Timestamp::from_unix_millis(until),
        )
    })
}

fn waits(db: Db<'_>, code: i64) -> Result<Waits, StoreError> {
    Ok(match code {
        0 => Waits::Nothing,
        1 => Waits::ToBeSaved,
        2 => Waits::Question,
        3 => Waits::Failed,
        _ => return Err(db.invalid("events", "waits")),
    })
}

const fn signs(code: i64) -> EventSigns {
    EventSigns {
        repeats: code & REPEATS != 0,
        has_people: code & PEOPLE != 0,
        is_online: code & ONLINE != 0,
        has_files: code & FILES != 0,
        is_own: code & OWN != 0,
        is_cancelled: code & CANCELLED != 0,
        is_tentative: code & TENTATIVE != 0,
        wants_answer: code & WANTS_ANSWER != 0,
    }
}

const DRAWN: &str = "SELECT o.event_id, o.key, o.calendar_id, o.title, o.place, o.all_day, o.starts, o.ends, o.show_as, o.privacy, \
     o.answer, o.reminder, o.signs, o.waits FROM occurrences AS o";

/// Something without any length is there when it begins in the span.
const TOUCHES: &str = "(o.ends > ?2 OR (o.ends = o.starts AND o.starts >= ?2))";

/// Long ones are looked for by their end, the others from two days before: no view goes through all that was ever there. The
/// indexes are named, so that SQLite never picks one that has each row looked up somewhere else.
pub(super) fn statements() -> [String; 2] {
    [
        format!(
            "{DRAWN} INDEXED BY occurrences_drawn WHERE o.all_day = ?1 AND o.is_long = 0 AND o.is_shown = 1 AND o.starts > ?2 - ?4 \
             AND o.starts < ?3 AND {TOUCHES}"
        ),
        format!(
            "{DRAWN} INDEXED BY occurrences_long WHERE o.all_day = ?1 AND o.is_long = 1 AND o.is_shown = 1 AND o.ends > ?2 \
             AND o.starts < ?3 AND ?4 > 0"
        ),
    ]
}

/// The same for a month: when and which, from the indexes alone.
pub(super) fn month_statements() -> [String; 2] {
    let placed = "SELECT o.calendar_id, o.starts, o.ends, o.event_id, o.key FROM occurrences AS o INDEXED BY";
    [
        format!(
            "{placed} occurrences_in_days WHERE o.all_day = ?1 AND o.is_long = 0 AND o.is_shown = 1 AND o.starts > ?2 - ?4 \
             AND o.starts < ?3 AND {TOUCHES}"
        ),
        format!(
            "{placed} occurrences_long WHERE o.all_day = ?1 AND o.is_long = 1 AND o.is_shown = 1 AND o.ends > ?2 AND o.starts < ?3 \
             AND ?4 > 0"
        ),
    ]
}

/// One row that a month draws: where the others of its day are, and long ones, which are few, by their event.
pub(super) fn row_statements() -> [String; 2] {
    let one = "o.all_day = ?1 AND o.starts = ?2 AND o.ends = ?3 AND o.event_id = ?4 AND o.key = ?5";
    [
        format!(
            "{DRAWN} INDEXED BY occurrences_drawn WHERE o.is_long = 0 AND o.is_shown = 1 AND {one} AND o.calendar_id = ?6"
        ),
        format!("{DRAWN} WHERE {one} AND o.calendar_id = ?6"),
    ]
}

struct Raw {
    ids: (i64, i64),
    key: String,
    title: String,
    place: String,
    time: (bool, i64, i64),
    codes: (i64, i64, Option<i64>),
    reminder: Option<u32>,
    signs: i64,
    waits: i64,
}

fn raw(row: &rusqlite::Row<'_>) -> rusqlite::Result<Raw> {
    Ok(Raw {
        ids: (row.get(0)?, row.get(2)?),
        key: row.get(1)?,
        title: row.get(3)?,
        place: row.get(4)?,
        time: (row.get(5)?, row.get(6)?, row.get(7)?),
        codes: (row.get(8)?, row.get(9)?, row.get(10)?),
        reminder: row.get(11)?,
        signs: row.get(12)?,
        waits: row.get(13)?,
    })
}

impl Raw {
    fn place(&self) -> Place<'_> {
        let (all_day, starts, ends) = self.time;
        (!all_day, starts, -ends, self.ids.0, &self.key)
    }

    fn row(self, db: Db<'_>) -> Result<ViewRow, StoreError> {
        let bad = |column| db.invalid("events", column);
        let (all_day, from, until) = self.time;
        let (show_as, privacy, answer) = self.codes;
        Ok(ViewRow {
            event: rows::event_id(db, self.ids.0)?,
            calendar: rows::calendar_id(db, self.ids.1)?,
            key: if self.key.is_empty() {
                None
            } else {
                Some(self.key.parse().map_err(|_| bad("key"))?)
            },
            title: Subject::new(&self.title),
            place: PlaceName::new(&self.place),
            time: time(all_day, from, until).ok_or_else(|| db.invalid("occurrences", "starts"))?,
            show_as: rows::show_as_of(show_as).ok_or_else(|| bad("show_as"))?,
            privacy: rows::privacy_of(privacy).ok_or_else(|| bad("privacy"))?,
            answer: answer
                .map(|answer| rows::answer_of(answer).ok_or_else(|| bad("answer")))
                .transpose()?,
            reminder: self.reminder,
            signs: signs(self.signs),
            waits: waits(db, self.waits)?,
        })
    }
}

/// The calendars that are on the screen.
fn visible(db: Db<'_>) -> Result<HashSet<i64>, StoreError> {
    let ids = db.all(
        "SELECT c.id FROM calendars AS c JOIN accounts AS a ON a.id = c.account_id WHERE c.is_hidden = 0 \
         AND c.gone_since IS NULL AND a.removal_pending = 0",
        [],
        |row| row.get(0),
    )?;
    Ok(ids.into_iter().collect())
}

/// What a span of days or of moments goes back, so that what began before and still lasts is found: an event of just two days
/// that ends with the first moment of the span is not in it.
const fn back(unit: i64) -> i64 {
    LONG_DAYS * unit + 1
}

fn view(db: Db<'_>, span: ViewSpan) -> Result<CalendarView, StoreError> {
    let days = (
        i64::from(span.first.epoch_days()),
        i64::from(span.end.epoch_days()),
    );
    let moments = (span.from.unix_millis(), span.until.unix_millis());
    let visible = visible(db)?;
    let mut found: Vec<Raw> = Vec::new();
    for (all_day, (from, until), unit) in [(true, days, 1), (false, moments, DAY)] {
        for sql in statements() {
            let some = db.all(&sql, params![all_day, from, until, back(unit)], |row| {
                Ok(if visible.contains(&row.get(2)?) {
                    Some(raw(row)?)
                } else {
                    None
                })
            })?;
            found.extend(some.into_iter().flatten());
        }
    }
    found.sort_by(|one, other| one.place().cmp(&other.place()));
    let said = said(db, moments)?;
    Ok(CalendarView {
        rows: found
            .into_iter()
            .map(|raw| raw.row(db))
            .collect::<Result<_, _>>()?,
        not_here: said.not_here,
        is_cut_off: said.is_cut_off,
        first_day_only: said.first_day_only,
        from_agenda: said.from_agenda,
    })
}

/// Where a row stands: whole days first, then by when they begin, the longer ones before.
type Place<'a> = (bool, i64, i64, i64, &'a str);

/// A row that a day may show.
struct Candidate {
    all_day: bool,
    starts: i64,
    ends: i64,
    event: i64,
    key: String,
    calendar: i64,
}

impl Candidate {
    fn place(&self) -> Place<'_> {
        (
            !self.all_day,
            self.starts,
            -self.ends,
            self.event,
            &self.key,
        )
    }
}

fn month(db: Db<'_>, span: &MonthSpan) -> Result<CalendarMonth, StoreError> {
    let count = span.begins.len();
    let first = i64::from(span.first.epoch_days());
    let days: Vec<i64> = (first..).take(count + 1).collect();
    let mut moments: Vec<i64> = span.begins.iter().map(|day| day.unix_millis()).collect();
    moments.push(span.until.unix_millis());
    let visible = visible(db)?;
    let mut candidates: Vec<Candidate> = Vec::new();
    let mut found = vec![MonthDay::default(); count];
    for (all_day, limits, unit) in [(true, &days, 1), (false, &moments, DAY)] {
        for sql in month_statements() {
            let (from, until) = (limits[0], limits[count]);
            // Read one by one: a year of a busy calendar is thousands of rows, of which a few are kept.
            db.each(&sql, params![all_day, from, until, back(unit)], |row| {
                let calendar = row.get(0)?;
                if !visible.contains(&calendar) {
                    return Ok(());
                }
                let (starts, ends) = (row.get(1)?, row.get(2)?);
                let mut kept = None;
                for day in touched_days(limits, starts, ends) {
                    let MonthDay { shown, all } = &mut found[day];
                    *all += 1;
                    let event = row.get(3)?;
                    let key = row.get_ref(4)?.as_str()?;
                    let place: Place<'_> = (!all_day, starts, -ends, event, key);
                    let at = shown.partition_point(|one| candidates[*one].place() < place);
                    if at >= span.most {
                        continue;
                    }
                    let index = *kept.get_or_insert_with(|| {
                        candidates.push(Candidate {
                            all_day,
                            starts,
                            ends,
                            event,
                            key: key.to_owned(),
                            calendar,
                        });
                        candidates.len() - 1
                    });
                    shown.insert(at, index);
                    shown.truncate(span.most);
                }
                Ok(())
            })?;
        }
    }
    let rows = draw(db, &candidates, &mut found)?;
    let said = said(db, (moments[0], moments[count]))?;
    Ok(CalendarMonth {
        rows,
        days: found,
        not_here: said.not_here,
        is_cut_off: said.is_cut_off,
        first_day_only: said.first_day_only,
        from_agenda: said.from_agenda,
    })
}

/// Which of the days between `limits` something touches. What has no length is on the day it begins.
fn touched_days(limits: &[i64], starts: i64, ends: i64) -> std::ops::Range<usize> {
    let begins = &limits[..limits.len() - 1];
    let first = limits[1..].partition_point(|end| *end <= starts);
    let last = if starts == ends {
        begins.partition_point(|begin| *begin <= starts)
    } else {
        begins.partition_point(|begin| *begin < ends)
    };
    first..last.max(first)
}

/// Reads the rows the days show, and has the days name them by their places in it.
fn draw(
    db: Db<'_>,
    candidates: &[Candidate],
    days: &mut [MonthDay],
) -> Result<Vec<ViewRow>, StoreError> {
    let mut shown: Vec<usize> = days.iter().flat_map(|day| day.shown.clone()).collect();
    shown.sort_by(|one, other| candidates[*one].place().cmp(&candidates[*other].place()));
    shown.dedup();
    let mut drawn_rows = Vec::with_capacity(shown.len());
    let mut places = vec![0; candidates.len()];
    let statements = row_statements();
    for one in shown {
        let candidate = &candidates[one];
        let time = (candidate.all_day, candidate.starts, candidate.ends);
        let drawn = db.first(
            &statements[usize::from(rows::is_long(time))],
            params![
                candidate.all_day,
                candidate.starts,
                candidate.ends,
                candidate.event,
                candidate.key,
                candidate.calendar
            ],
            raw,
        )?;
        places[one] = drawn_rows.len();
        // It is of the same transaction as the index.
        drawn_rows.push(
            drawn
                .ok_or_else(|| db.invalid("occurrences", "starts"))?
                .row(db)?,
        );
    }
    for day in days {
        for one in &mut day.shown {
            *one = places[*one];
        }
    }
    Ok(drawn_rows)
}

/// What a view says beside its rows.
struct Said {
    not_here: Vec<CalendarId>,
    is_cut_off: bool,
    first_day_only: Vec<EventId>,
    from_agenda: Vec<AccountId>,
}

fn said(db: Db<'_>, moments: (i64, i64)) -> Result<Said, StoreError> {
    let mut not_here = Vec::new();
    let calendars: Vec<i64> = db.all(
        "SELECT c.id FROM calendars AS c JOIN accounts AS a ON a.id = c.account_id WHERE c.is_hidden = 0 \
         AND c.gone_since IS NULL AND a.removal_pending = 0 AND c.remote_id NOT LIKE 'new:%' ORDER BY c.id",
        [],
        |row| row.get(0),
    )?;
    for calendar in calendars {
        if !is_here(db, calendar, moments)? {
            not_here.push(rows::calendar_id(db, calendar)?);
        }
    }
    Ok(Said {
        not_here,
        is_cut_off: !cut_off(db, CUT_OFF)?.is_empty() || has_left_out(db)?,
        first_day_only: cut_off(db, CANNOT_COUNT)?,
        from_agenda: from_agenda(db)?,
    })
}

/// The events of the calendars on the screen that are shown in part, for this reason.
fn cut_off(db: Db<'_>, how: i64) -> Result<Vec<EventId>, StoreError> {
    let ids: Vec<i64> = db.all(
        "SELECT e.id FROM events AS e JOIN calendars AS c ON c.id = coalesce(e.shown_in, e.calendar_id) \
         JOIN accounts AS a ON a.id = c.account_id WHERE e.is_cut_off > 0 AND e.is_cut_off = ?1 AND e.is_hidden = 0 \
           AND c.is_hidden = 0 AND c.gone_since IS NULL AND a.removal_pending = 0 ORDER BY e.id",
        [how],
        |row| row.get(0),
    )?;
    ids.into_iter().map(|id| rows::event_id(db, id)).collect()
}

/// Whether a series on the screen had no room for all that differs from it.
fn has_left_out(db: Db<'_>) -> Result<bool, StoreError> {
    db.exists(
        "SELECT 1 FROM event_left_out AS l JOIN calendars AS c ON c.id = l.calendar_id \
         JOIN accounts AS a ON a.id = c.account_id \
         WHERE l.for_room = 1 AND c.is_hidden = 0 AND c.gone_since IS NULL AND a.removal_pending = 0",
        [],
    )
}

/// Whether the windows of a calendar that were read through have the whole span between them.
fn is_here(db: Db<'_>, calendar: i64, (from, until): (i64, i64)) -> Result<bool, StoreError> {
    let windows: Vec<(i64, i64)> = db.all(
        "SELECT starts, ends FROM calendar_windows WHERE calendar_id = ?1 AND synced_at IS NOT NULL AND cursor IS NOT NULL \
         ORDER BY starts",
        [calendar],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let mut reached = from;
    for (starts, ends) in windows {
        if starts <= reached {
            reached = reached.max(ends);
        }
    }
    Ok(reached >= until)
}

fn from_agenda(db: Db<'_>) -> Result<Vec<AccountId>, StoreError> {
    let accounts: Vec<String> = db.all(
        "SELECT g.account_id FROM agendas AS g JOIN accounts AS a ON a.id = g.account_id \
         WHERE a.removal_pending = 0 ORDER BY a.position",
        [],
        |row| row.get(0),
    )?;
    accounts
        .iter()
        .map(|account| {
            account
                .parse()
                .map_err(|_| db.invalid("agendas", "account_id"))
        })
        .collect()
}

fn open(db: Db<'_>, id: i64, key: Option<OccurrenceKey>) -> Result<Option<OpenEvent>, StoreError> {
    let Some(asked) = EventRow::of(db, id)? else {
        return Ok(None);
    };
    let Some(calendar) = rows::calendar(db, asked.calendar)? else {
        return Ok(None);
    };
    // The series was asked for an occurrence that has a row of its own by now.
    let is_by_series = match key {
        Some(key) => db.exists(
            "SELECT 1 FROM occurrences WHERE event_id = ?1 AND key = ?2 AND is_shown = 1",
            params![asked.id, key.to_string()],
        )?,
        None => false,
    };
    let own = match key.filter(|_| asked.key.is_empty() && !is_by_series) {
        Some(key) => EventRow::part(db, asked.calendar, &asked.remote, &key.to_string())?,
        None => None,
    };
    let row = own.unwrap_or(asked);
    let root = EventRow::root(db, row.calendar, row.family())?;
    let is_part = key.is_some() || !row.key.is_empty();
    let of = root.as_ref().filter(|_| is_part).map(|root| root.id);
    let series = root
        .map(|root| shown::root(db, &calendar, &root, i64::MAX))
        .transpose()?
        .flatten();
    let shown = if row.key.is_empty() {
        series.map(|root| {
            let event = match key {
                Some(key) => root.at(key),
                None => root.event,
            };
            (event, root.is_old)
        })
    } else {
        shown::part(db, &calendar, &row, series.as_ref())?.map(|part| (part.event, part.is_old))
    };
    let Some((event, is_old)) = shown else {
        return Ok(None);
    };
    let state = db.first(
        "SELECT waits, told_unknown, stuck_since, to_read FROM events WHERE id = ?1",
        [row.id],
        |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, bool>(1)?,
                row.get::<_, Option<i64>>(2)?,
                row.get::<_, bool>(3)?,
            ))
        },
    )?;
    let Some((code, told_unknown, stuck_since, to_read)) = state else {
        return Ok(None);
    };
    Ok(Some(OpenEvent {
        id: rows::event_id(db, row.id)?,
        calendar: rows::calendar_id(db, row.calendar)?,
        has_to_be_read: to_read || is_old || event.description.is_none(),
        event,
        kept: rows::kept(db, &row)?,
        series: of.map(|id| rows::event_id(db, id)).transpose()?,
        waits: waits(db, code)?,
        told_unknown,
        stuck_since: stuck_since.map(Timestamp::from_unix_millis),
    }))
}
