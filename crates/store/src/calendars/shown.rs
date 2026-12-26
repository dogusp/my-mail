//! What is shown of an event: the server's word with what waits laid over it. It is worked out again, for everything of one
//! series at once, in the transaction that changed either; nothing else writes these columns.
//!
//! **What failed, or waits for the user, stays laid over**, so that no word the user wrote disappears. Only what would take
//! something away (deleting, ending a series, moving) is not: then the event is there with its sign.
//!
//! **What is wished of a series, and the meetings in it that differ.** They are shown as the server will have them, and the servers do not agree:
//! - In a file (`CalDAV`) a meeting that differs is written too. It takes what it had from the series
//!   ([`EventRecord::with_series_wish`]), and comes along into the new series of a cut.
//! - At Google and Microsoft it stays as it is, and what differs after a cut is lost, as the user was told.
//! - Microsoft puts all of them back, and those that were called off, when the series takes place otherwise.
//!
//! The user's changes of a meeting and those of its series are laid in the order they were made: from its first change on a meeting differs.

use std::collections::{BTreeMap, BTreeSet};

use my_mail_model::{
    Answer, CalendarRecord, Day, EventKind, EventRecord, EventTime, EventWish, EventWork,
    OccurrenceKey, OccurrenceTime, Reminder, RepeatEnd, Repeats, StoredEvent, Timestamp,
    WaitingWork,
};
use rusqlite::params;

use super::changes::{ItemCall, ItemState};
use super::rows::{self, CalendarRow, ChangeRow, EventRow};
use super::windows::WindowRow;
use crate::StoreError;
use crate::db::Db;

/// What was touched in one transaction, by calendar and series.
#[derive(Debug, Default)]
pub(super) struct Touched(BTreeMap<(i64, String), Extent>);

#[derive(Debug)]
enum Extent {
    Whole,
    Some(BTreeSet<i64>),
}

impl Touched {
    /// Everything of a series, or a single event.
    pub(super) fn family(&mut self, calendar: i64, family: &str) {
        self.0.insert((calendar, family.to_owned()), Extent::Whole);
    }

    /// The series itself, and which of its occurrences are on the screen.
    pub(super) fn root(&mut self, calendar: i64, series: &str) {
        self.0
            .entry((calendar, series.to_owned()))
            .or_insert_with(|| Extent::Some(BTreeSet::new()));
    }

    /// One occurrence of it.
    pub(super) fn part(&mut self, event: &EventRow) {
        let key = (event.calendar, event.family().to_owned());
        let extent = self
            .0
            .entry(key)
            .or_insert_with(|| Extent::Some(BTreeSet::new()));
        if let Extent::Some(rows) = extent {
            rows.insert(event.id);
        }
    }
}

/// Whether a change is laid over what the server has.
fn is_laid(change: &ChangeRow) -> bool {
    let takes_away = match &change.call {
        ItemCall::Event(call) => {
            matches!(call.work, EventWork::Delete { .. } | EventWork::End { .. })
        }
        ItemCall::Move(_) => true,
        ItemCall::Calendar(_) | ItemCall::Contact(_) => return false,
    };
    !(takes_away && matches!(change.state, ItemState::Question | ItemState::Failed))
}

const fn waits(state: ItemState) -> i64 {
    match state {
        ItemState::Held | ItemState::Ready | ItemState::Asked => 1,
        ItemState::Question => 2,
        ItemState::Failed => 3,
    }
}

/// What is wished of a series.
struct Wished {
    /// The change that says so.
    change: i64,
    /// The series as it was before.
    before: EventRecord,
    wish: EventWish,
}

/// What a new series has from the one it is cut from, beside what that says itself: by the keys of its occurrences.
#[derive(Default)]
struct Along {
    /// The meetings that differ, and whether their description is that of an older version.
    apart: BTreeMap<String, (EventRecord, bool)>,
    /// Those that were called off.
    off: BTreeSet<String>,
}

/// A single event or a series as it is shown.
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
pub(super) struct Root {
    pub(super) event: EventRecord,
    /// Its time when its occurrences got their names, and the moments of it.
    named: (EventTime, Option<(Timestamp, Timestamp)>),
    /// The laid changes that are about when it takes place.
    moves: bool,
    is_deleted: bool,
    /// It ends before this occurrence.
    ends_before: Option<OccurrenceKey>,
    goes_to: Option<i64>,
    /// What is wished of all of it, in order.
    wishes: Vec<Wished>,
    /// The last change by which it takes place otherwise.
    placed_by: Option<i64>,
    along: Along,
    waits: i64,
    /// The server has said nothing of it yet.
    pub(super) is_new: bool,
    /// The description is that of an older version.
    pub(super) is_old: bool,
}

impl Root {
    /// One occurrence as the series has it.
    pub(super) fn at(&self, key: OccurrenceKey) -> EventRecord {
        self.at_when(&self.event, key)
    }

    /// The same when the series was `event`.
    fn at_when(&self, event: &EventRecord, key: OccurrenceKey) -> EventRecord {
        let named = EventRecord {
            time: self.named.0.clone(),
            moments: self.named.1,
            ..event.clone()
        };
        let there = named.occurrence(key);
        if event.time == self.named.0 {
            return there;
        }
        let days = i64::from(there.time.first_day().epoch_days())
            - i64::from(self.named.0.first_day().epoch_days());
        let time = event.time.moved(days);
        EventRecord {
            time: time.unwrap_or_else(|| event.time.clone()),
            moments: None,
            ..there
        }
    }

    /// The meetings that come along into this new series, as they are with what is wished of it since.
    pub(super) fn along(&self, usual: &[Reminder]) -> BTreeMap<String, EventRecord> {
        let all = self.along.apart.iter();
        all.map(|(key, (event, _))| {
            let event = self.wishes.iter().fold(event.clone(), |event, wished| {
                event.with_series_wish(&wished.before, &wished.wish, usual)
            });
            (key.clone(), event)
        })
        .collect()
    }

    fn lay(&mut self, change: &ChangeRow, record: &CalendarRecord) {
        self.waits = self.waits.max(waits(change.state));
        if !is_laid(change) {
            return;
        }
        let work = match &change.call {
            ItemCall::Event(call) => &call.work,
            ItemCall::Move(_) => {
                self.goes_to = change.other;
                return;
            }
            ItemCall::Calendar(_) | ItemCall::Contact(_) => return,
        };
        self.moves |= work.moves();
        match work {
            EventWork::Change { wish, .. } => {
                let after = self.event.with(wish, &record.usual_reminders);
                let before = std::mem::replace(&mut self.event, after);
                if (&before.time, &before.kind) != (&self.event.time, &self.event.kind) {
                    self.placed_by = Some(change.id);
                }
                self.wishes.push(Wished {
                    change: change.id,
                    before,
                    wish: (**wish).clone(),
                });
            }
            EventWork::Answer { reply, .. } => self.event = self.event.answered(reply),
            EventWork::Delete { .. } => self.is_deleted = true,
            EventWork::Cut { .. } | EventWork::End { .. } => self.end(work.ends_before()),
            // What else is in the mail is shown when the calendar has it.
            EventWork::Take { answer, .. } => {
                if let Some(reply) = answer {
                    self.event = self.event.answered(reply);
                }
            }
            EventWork::Create { .. } => {}
        }
    }

    fn end(&mut self, before: Option<OccurrenceKey>) {
        let Some(before) = before else { return };
        let last = i64::from(self.at(before).time.first_day().epoch_days()) - 1;
        if let EventKind::Series(Repeats::By(rule)) = &mut self.event.kind
            && let Some(last) = Day::from_epoch_days(last)
        {
            rule.ends = RepeatEnd::On(last);
        }
        self.ends_before = Some(self.ends_before.map_or(before, |now| now.min(before)));
    }
}

/// `row` as it is with the changes before `upto`. `None` when nothing is known of it: the server took it away.
pub(super) fn root(
    db: Db<'_>,
    calendar: &CalendarRow,
    row: &EventRow,
    upto: i64,
) -> Result<Option<Root>, StoreError> {
    let usual = &calendar.record.usual_reminders;
    let plain = |event: EventRecord| Root {
        named: (event.time.clone(), event.moments),
        event,
        moves: false,
        is_deleted: false,
        ends_before: None,
        goes_to: None,
        wishes: Vec::new(),
        placed_by: None,
        along: Along::default(),
        waits: 0,
        is_new: false,
        is_old: false,
    };
    let maker = ChangeRow::maker(db, row.id)?;
    let mut root = if let Some(text) = rows::text(db, row.id)? {
        let is_old = text.is_old();
        Root {
            is_old,
            ..plain(text.event)
        }
    } else {
        let Some(ItemCall::Event(call)) = maker.as_ref().map(|maker| &maker.call) else {
            return Ok(None);
        };
        let id = rows::remote(db, &row.remote)?;
        let made = match (&call.work, maker.as_ref().and_then(|maker| maker.event)) {
            (EventWork::Create { draft, .. }, _) => plain(EventRecord::of_draft(id, draft, usual)),
            (
                EventWork::Take {
                    shown: Some(draft),
                    answer,
                    ..
                },
                _,
            ) => plain(EventRecord {
                is_own: false,
                answer: answer.as_ref().map(|reply| reply.answer),
                changeable: my_mail_model::Changeable::OwnPart,
                ..EventRecord::of_draft(id, draft, usual)
            }),
            (EventWork::Cut { seen, wish, .. }, Some(from)) => {
                let Some(key) = seen.occurrence else {
                    return Ok(None);
                };
                let Some(from) = EventRow::of(db, from)? else {
                    return Ok(None);
                };
                let before = maker.as_ref().map_or(0, |maker| maker.id);
                let Some(series) = self::root(db, calendar, &from, before)? else {
                    return Ok(None);
                };
                let along = comes_along(db, calendar, (&from, &series), (key, before), &id, wish)?;
                Root {
                    along,
                    ..later_part(&series, key, id, wish, calendar)
                }
            }
            _ => return Ok(None),
        };
        Root {
            is_new: true,
            ..made
        }
    };
    if let Some(maker) = &maker {
        root.waits = waits(maker.state);
    }
    for change in ChangeRow::of_event(db, row.id)? {
        if change.id < upto && change.makes != Some(row.id) {
            root.lay(&change, &calendar.record);
            if root.goes_to.is_some() && change.goes_with_removed(db)? {
                // It is where it was as long as nobody knows whether the other account stays.
                root.goes_to = None;
            }
        }
    }
    Ok(Some(root))
}

/// The new series a cut begins at `key`.
fn later_part(
    series: &Root,
    key: OccurrenceKey,
    id: my_mail_model::RemoteId,
    wish: &EventWish,
    calendar: &CalendarRow,
) -> Root {
    let first = series.at(key);
    let named = EventRecord {
        time: series.named.0.clone(),
        moments: series.named.1,
        ..series.event.clone()
    }
    .occurrence(key);
    let first = EventRecord {
        id,
        version: None,
        kind: series.event.kind.clone(),
        ..first
    };
    Root {
        event: first.with(wish, &calendar.record.usual_reminders),
        named: (named.time, named.moments),
        moves: true,
        is_deleted: series.is_deleted,
        ends_before: None,
        goes_to: None,
        wishes: Vec::new(),
        placed_by: None,
        along: Along::default(),
        waits: 0,
        is_new: true,
        is_old: series.is_old,
    }
}

/// What the new series called `to` has from `from`, by a cut at a key, with the changes before that cut (`cut`).
fn comes_along(
    db: Db<'_>,
    calendar: &CalendarRow,
    from: (&EventRow, &Root),
    cut: (OccurrenceKey, i64),
    to: &my_mail_model::RemoteId,
    wish: &EventWish,
) -> Result<Along, StoreError> {
    let ((row, series), (first, upto)) = (from, cut);
    let first = first.to_string();
    let mut off = called_off(db, calendar, row.family(), Some(series))?;
    let mut apart = BTreeMap::new();
    for part in EventRow::parts(db, row.calendar, row.family())? {
        if part.key < first {
            continue;
        }
        let Some(shown) = part_before(db, calendar, &part, Some(series), upto)? else {
            continue;
        };
        if shown.is_deleted {
            off.insert(part.key);
        } else if shown.speaks {
            apart.insert(part.key, (shown.event, shown.is_old));
        }
    }
    let usual = &calendar.record.usual_reminders;
    // It waits itself, and may not have been worked out yet.
    for (key, event) in series.along(usual) {
        let is_old = series
            .along
            .apart
            .get(&key)
            .is_some_and(|(_, is_old)| *is_old);
        apart.entry(key).or_insert((event, is_old));
    }
    off.retain(|key| *key >= first);
    apart.retain(|key, _| calendar.is_in_files && *key >= first && !off.contains(key));
    for (event, _) in apart.values_mut() {
        *event = event.with_series_wish(&series.event, wish, usual);
        event.id = to.clone();
        event.version = None;
        if let EventKind::Occurrence {
            series, differs, ..
        } = &mut event.kind
        {
            *series = to.clone();
            *differs = true;
        }
    }
    Ok(Along { apart, off })
}

/// The change of a series after which its server puts back what differs in it.
fn put_back(calendar: &CalendarRow, series: Option<&Root>) -> Option<i64> {
    series
        .and_then(|series| series.placed_by)
        .filter(|_| calendar.is_counted_there)
}

/// The occurrences of a series that do not take place, as it is shown.
pub(super) fn called_off(
    db: Db<'_>,
    calendar: &CalendarRow,
    name: &str,
    series: Option<&Root>,
) -> Result<BTreeSet<String>, StoreError> {
    if put_back(calendar, series).is_some() {
        return Ok(BTreeSet::new());
    }
    let mut off = left_out(db, calendar.id, name)?;
    off.extend(
        series
            .iter()
            .flat_map(|series| series.along.off.iter().cloned()),
    );
    Ok(off)
}

/// The occurrences of a series the server says do not take place.
fn left_out(db: Db<'_>, calendar: i64, series: &str) -> Result<BTreeSet<String>, StoreError> {
    let keys: Vec<String> = db.all(
        "SELECT key FROM event_left_out WHERE calendar_id = ?1 AND series = ?2",
        params![calendar, series],
        |row| row.get(0),
    )?;
    Ok(keys.into_iter().collect())
}

/// One occurrence with a row of its own.
pub(super) struct Part {
    pub(super) event: EventRecord,
    pub(super) is_deleted: bool,
    waits: i64,
    /// It says something of its own.
    pub(super) speaks: bool,
    pub(super) is_old: bool,
}

/// An occurrence as it is shown. `None` when neither it nor its series is known.
pub(super) fn part(
    db: Db<'_>,
    calendar: &CalendarRow,
    row: &EventRow,
    series: Option<&Root>,
) -> Result<Option<Part>, StoreError> {
    part_before(db, calendar, row, series, i64::MAX)
}

/// The same with the changes before `upto` alone, as [`root`] has them.
pub(super) fn part_before(
    db: Db<'_>,
    calendar: &CalendarRow,
    row: &EventRow,
    series: Option<&Root>,
    upto: i64,
) -> Result<Option<Part>, StoreError> {
    let usual = &calendar.record.usual_reminders;
    let put_back = put_back(calendar, series);
    let mut changes = ChangeRow::of_event(db, row.id)?;
    changes.retain(|change| change.id < upto && put_back.is_none_or(|by| change.id > by));
    let said = if row.is_set_aside() || put_back.is_some() {
        None
    } else {
        rows::text(db, row.id)?
    };
    let wishes = series.map_or(&[][..], |series| series.wishes.as_slice());
    let along = series.and_then(|series| series.along.apart.get(&row.key));
    // `left` begins with the first wish that is not in `event`.
    let (mut event, differs, is_old, left) = if let Some(text) = said {
        let is_old = text.is_old();
        let differs = matches!(text.event.kind, EventKind::Occurrence { differs: true, .. });
        (text.event, differs, is_old, wishes)
    } else if let Some((event, is_old)) = along {
        (event.clone(), true, *is_old, wishes)
    } else {
        let (Some(series), Some(key)) = (series, row.occurrence(db)?) else {
            return Ok(None);
        };
        // It says what the series said when the user first made it differ.
        let first = changes.iter().find(|change| speaks_for_one(change));
        let has = first.map_or(wishes.len(), |first| {
            wishes.partition_point(|wished| wished.change < first.id)
        });
        let left = wishes.get(has..).unwrap_or_default();
        let when = left.first().map_or(&series.event, |next| &next.before);
        let event = EventRecord {
            answer: series.event.answer,
            ..series.at_when(when, key)
        };
        (event, false, series.is_old, left)
    };
    let mut left = left.iter().peekable();
    let mut is_apart = differs;
    let under = |event: EventRecord, wished: &Wished, is_apart: bool| {
        if !is_apart {
            // It says what its series says, so it will say what is wished of that.
            let wish = EventWish {
                time: None,
                repeats: None,
                ..wished.wish.clone()
            };
            event.with(&wish, usual)
        } else if calendar.is_in_files {
            event.with_series_wish(&wished.before, &wished.wish, usual)
        } else {
            event
        }
    };
    let mut part_waits = series.map_or(0, |series| series.waits);
    let mut is_deleted = false;
    for change in &changes {
        while let Some(wished) = left.next_if(|wished| wished.change < change.id) {
            event = under(event, wished, is_apart);
        }
        is_apart |= speaks_for_one(change);
        part_waits = part_waits.max(waits(change.state));
        if !is_laid(change) {
            continue;
        }
        let ItemCall::Event(call) = &change.call else {
            continue;
        };
        match &call.work {
            EventWork::Change { wish, .. } => event = event.with(wish, usual),
            EventWork::Answer { reply, .. }
            | EventWork::Take {
                answer: Some(reply),
                ..
            } => event = event.answered(reply),
            EventWork::Delete { .. } => is_deleted = true,
            _ => {}
        }
    }
    for wished in left {
        event = under(event, wished, is_apart);
    }
    Ok(Some(Part {
        event,
        is_deleted,
        waits: part_waits,
        speaks: differs || !changes.is_empty(),
        is_old,
    }))
}

/// Whether a change of one occurrence is laid over it and says something of it: from then on it differs from its series.
fn speaks_for_one(change: &ChangeRow) -> bool {
    let ItemCall::Event(call) = &change.call else {
        return false;
    };
    let says = matches!(
        call.work,
        EventWork::Change { .. }
            | EventWork::Answer { .. }
            | EventWork::Take {
                answer: Some(_),
                ..
            }
    );
    says && is_laid(change)
}

/// What the table says of a row.
#[derive(Debug, PartialEq, Eq)]
struct Columns {
    kind: i64,
    title: String,
    place: String,
    all_day: bool,
    span: Option<(i64, i64)>,
    show_as: i64,
    privacy: i64,
    answer: Option<i64>,
    reminder: Option<u32>,
    signs: i64,
    waits: i64,
    is_hidden: bool,
    shown_in: Option<i64>,
}

/// When something is, as far as that is known without counting.
pub(super) fn known(event: &EventRecord) -> Option<(bool, i64, i64)> {
    match (&event.time, event.moments) {
        (EventTime::AllDay { first, until }, _) => {
            Some(rows::numbers(OccurrenceTime::AllDay(*first, *until)))
        }
        (EventTime::Timed { .. }, Some((from, until))) => {
            Some(rows::numbers(OccurrenceTime::Timed(from, until)))
        }
        (EventTime::Timed { .. }, None) => None,
    }
}

fn write(
    db: Db<'_>,
    row: &EventRow,
    event: &EventRecord,
    calendar: &CalendarRow,
    state: (i64, bool, Option<i64>),
) -> Result<(), StoreError> {
    let known = known(event);
    let (waits, is_hidden, shown_in) = state;
    let now = Columns {
        kind: match event.kind {
            EventKind::Single => 0,
            EventKind::Series(_) => 1,
            EventKind::Occurrence { .. } => 2,
        },
        title: event.title.as_str().to_owned(),
        place: event.place.as_str().to_owned(),
        all_day: matches!(event.time, EventTime::AllDay { .. }),
        span: known.map(|(_, from, until)| (from, until)),
        show_as: rows::show_as_code(event.show_as),
        privacy: rows::privacy_code(event.privacy),
        answer: event.answer.map(rows::answer_code),
        reminder: event.reminders.shown(&calendar.record.usual_reminders),
        signs: rows::signs(event),
        waits,
        is_hidden: is_hidden || event.answer == Some(Answer::Declined),
        shown_in,
    };
    db.run(
        "UPDATE events SET kind = ?2, title = ?3, place = ?4, all_day = ?5, \
         starts = coalesce(?6, (SELECT o.starts FROM occurrences AS o WHERE o.event_id = events.id AND o.key = events.key \
           AND o.all_day = ?5)), \
         ends = coalesce(?7, (SELECT o.ends FROM occurrences AS o WHERE o.event_id = events.id AND o.key = events.key \
           AND o.all_day = ?5)), show_as = ?8, \
         privacy = ?9, answer = ?10, reminder = ?11, signs = ?12, waits = ?13, is_hidden = ?14, shown_in = ?15 \
         WHERE id = ?1",
        params![
            row.id,
            now.kind,
            now.title,
            now.place,
            now.all_day,
            now.span.map(|(from, _)| from),
            now.span.map(|(_, until)| until),
            now.show_as,
            now.privacy,
            now.answer,
            now.reminder,
            now.signs,
            now.waits,
            now.is_hidden,
            now.shown_in,
        ],
    )?;
    Ok(())
}

/// Something without anything to show: it waits for the outcome of a change.
fn hide(db: Db<'_>, row: &EventRow) -> Result<(), StoreError> {
    let state = ChangeRow::of_event(db, row.id)?
        .iter()
        .map(|change| waits(change.state))
        .max();
    db.run(
        "UPDATE events SET is_hidden = 1, waits = ?2, shown_in = NULL, counts = '', to_count = 0, is_cut_off = 0 \
         WHERE id = ?1",
        params![row.id, state.unwrap_or(0)],
    )?;
    db.run("DELETE FROM occurrences WHERE event_id = ?1", [row.id])?;
    Ok(())
}

/// How the occurrences of a row come about.
enum Rows {
    /// There is one, and this is when.
    One((bool, i64, i64)),
    /// They have to be counted, and this is what the counting goes by.
    Counted(String),
    /// Each has a row of its own.
    None,
}

/// Whether an occurrence is on the screen, by its key and its time.
type IsShown<'a> = dyn Fn(&str, (bool, i64, i64)) -> bool + 'a;

/// Brings `occurrences` up to what is known now. What has to be counted keeps its old rows until it was.
fn occurrences(
    db: Db<'_>,
    row: &EventRow,
    rows: &Rows,
    is_shown: &IsShown<'_>,
) -> Result<(), StoreError> {
    if let Rows::Counted(counts) = rows {
        db.run(
            "UPDATE events SET counts = ?2, to_count = 1, revision = revision + 1 WHERE id = ?1 AND counts <> ?2",
            params![row.id, counts],
        )?;
        let there: Vec<(String, bool, (bool, i64, i64))> = db.all(
            "SELECT key, is_shown, all_day, starts, ends FROM occurrences WHERE event_id = ?1",
            [row.id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    (row.get(2)?, row.get(3)?, row.get(4)?),
                ))
            },
        )?;
        for (key, was, time) in there {
            let is = is_shown(&key, time);
            if is != was {
                db.run(
                    "UPDATE occurrences SET is_shown = ?3 WHERE event_id = ?1 AND key = ?2",
                    params![row.id, key, is],
                )?;
            }
        }
        return Ok(());
    }
    db.run(
        "UPDATE events SET counts = '', to_count = 0, is_cut_off = 0 WHERE id = ?1",
        [row.id],
    )?;
    let Rows::One(time) = rows else {
        db.run("DELETE FROM occurrences WHERE event_id = ?1", [row.id])?;
        return Ok(());
    };
    db.run(
        "DELETE FROM occurrences WHERE event_id = ?1 AND key <> ?2",
        params![row.id, row.key],
    )?;
    put_occurrence(db, row.id, &row.key, *time, is_shown(&row.key, *time))
}

pub(super) fn put_occurrence(
    db: Db<'_>,
    event: i64,
    key: &str,
    time: (bool, i64, i64),
    is_shown: bool,
) -> Result<(), StoreError> {
    let (all_day, starts, ends) = time;
    db.run(
        "INSERT INTO occurrences (event_id, key, all_day, starts, ends, is_long, is_shown, calendar_id, title, place, show_as, \
           privacy, answer, reminder, signs, waits) \
         SELECT id, ?2, ?3, ?4, ?5, ?6, ?7, coalesce(shown_in, calendar_id), title, place, show_as, privacy, answer, reminder, \
           signs, waits FROM events WHERE id = ?1 ON CONFLICT (event_id, key) DO UPDATE SET all_day = excluded.all_day, \
         starts = excluded.starts, ends = excluded.ends, is_long = excluded.is_long, is_shown = excluded.is_shown \
         WHERE (all_day, starts, ends, is_shown) IS NOT (excluded.all_day, excluded.starts, excluded.ends, excluded.is_shown)",
        params![event, key, all_day, starts, ends, rows::is_long(time), is_shown],
    )?;
    Ok(())
}

fn once(event: &EventRecord) -> Rows {
    known(event).map_or_else(
        || {
            Rows::Counted(hex(&rows::print_of(&[
                Some("once"),
                Some(&format!("{:?}", event.time)),
            ])))
        },
        Rows::One,
    )
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

/// What the counting of a series begins with.
pub(super) enum Base {
    /// The server has it.
    Stored(i64),
    /// It is new.
    New(EventTime, Option<my_mail_model::RepeatRule>),
}

/// How a series that waits comes about: from what, and by which changes. `None` when nothing is known of it.
pub(super) fn chain(
    db: Db<'_>,
    row: &EventRow,
    upto: i64,
) -> Result<Option<(Base, Vec<WaitingWork>)>, StoreError> {
    let has_text = db.exists("SELECT 1 FROM event_texts WHERE event_id = ?1", [row.id])?;
    let (base, mut waiting) = if has_text {
        (Base::Stored(row.id), Vec::new())
    } else {
        let Some(maker) = ChangeRow::maker(db, row.id)? else {
            return Ok(None);
        };
        let ItemCall::Event(call) = &maker.call else {
            return Ok(None);
        };
        match (&call.work, maker.event) {
            (
                EventWork::Create { draft, .. }
                | EventWork::Take {
                    shown: Some(draft), ..
                },
                _,
            ) => (
                Base::New(draft.time.clone(), draft.says.repeats.flatten()),
                Vec::new(),
            ),
            (EventWork::Cut { .. }, Some(from)) => {
                let Some(from) = EventRow::of(db, from)? else {
                    return Ok(None);
                };
                let Some((base, mut waiting)) = chain(db, &from, maker.id)? else {
                    return Ok(None);
                };
                waiting.push(WaitingWork {
                    work: call.work.clone(),
                    is_followed: true,
                });
                (base, waiting)
            }
            _ => return Ok(None),
        }
    };
    for change in ChangeRow::of_event(db, row.id)? {
        if let ItemCall::Event(call) = &change.call
            && change.id < upto
            && change.makes != Some(row.id)
            && call.work.moves()
            && is_laid(&change)
        {
            waiting.push(WaitingWork {
                work: call.work.clone(),
                is_followed: false,
            });
        }
    }
    Ok(Some((base, waiting)))
}

/// What the counting of a series goes by, as one text.
fn counts(db: Db<'_>, row: &EventRow) -> Result<String, StoreError> {
    let Some((base, waiting)) = chain(db, row, i64::MAX)? else {
        return Ok(String::new());
    };
    let mut texts = vec![match base {
        Base::Stored(event) => {
            rows::text(db, event)?.map_or_else(String::new, |text| hex(&text.print))
        }
        Base::New(time, rule) => format!("{time:?} {rule:?}"),
    }];
    // The debug form of a wish leaves its words out, and has to: the times are what counts.
    texts.extend(waiting.iter().map(|one| {
        let (time, repeats) = match &one.work {
            EventWork::Change { wish, .. } | EventWork::Cut { wish, .. } => {
                (wish.time.as_ref(), wish.repeats)
            }
            _ => (None, None),
        };
        let before = one.work.ends_before();
        format!("{} {before:?} {time:?} {repeats:?}", one.is_followed)
    }));
    let texts: Vec<_> = texts.iter().map(|text| Some(text.as_str())).collect();
    Ok(hex(&rows::print_of(&texts)))
}

/// Works out again what is shown of everything that was touched, and of the series that come of it by a cut, each after the one it comes of.
/// Rows nothing speaks for go first.
pub(super) fn work_out(db: Db<'_>, touched: Touched) -> Result<(), StoreError> {
    let mut to_do = touched.0;
    let mut calendar: Option<CalendarRow> = None;
    let mut done = BTreeSet::new();
    while let Some(next) = next(db, &to_do)? {
        let Some(extent) = to_do.remove(&next) else {
            break;
        };
        let (id, name) = next;
        if calendar.as_ref().is_none_or(|calendar| calendar.id != id) {
            calendar = rows::calendar(db, id)?;
        }
        let Some(calendar) = &calendar else { continue };
        tidy(db, id, &name)?;
        let made = family(db, calendar, &name, &extent)?;
        done.insert((id, name));
        for (id, name) in made {
            if !done.contains(&(id, name.clone())) {
                to_do.insert((id, name), Extent::Whole);
            }
        }
    }
    Ok(())
}

/// Which is worked out next: none before the series it is cut from, however far back, when that is to be worked out too.
fn next(
    db: Db<'_>,
    to_do: &BTreeMap<(i64, String), Extent>,
) -> Result<Option<(i64, String)>, StoreError> {
    let Some(mut found) = to_do.keys().next().cloned() else {
        return Ok(None);
    };
    let mut passed = BTreeSet::from([found.clone()]);
    let mut at = found.clone();
    loop {
        let from = db.first(
            "SELECT s.calendar_id, s.remote_id FROM events AS m JOIN item_changes AS c ON c.makes_id = m.id \
             JOIN events AS s ON s.id = c.event_id \
             WHERE m.calendar_id = ?1 AND m.remote_id = ?2 AND m.key = '' AND s.id <> m.id",
            params![at.0, at.1],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let Some(from) = from.filter(|from| passed.insert(from.clone())) else {
            return Ok(Some(found));
        };
        if to_do.contains_key(&from) {
            found = from.clone();
        }
        at = from;
    }
}

/// Neither the server nor the user speaks for such a row.
const UNSPOKEN: &str = "NOT EXISTS (SELECT 1 FROM event_texts AS t WHERE t.event_id = events.id) \
     AND NOT EXISTS (SELECT 1 FROM item_changes AS c WHERE c.event_id = events.id OR c.makes_id = events.id)";

/// Takes away the row of a single event or a series that nobody speaks for any more. Those of its occurrences go by [`settle_parts`].
fn tidy(db: Db<'_>, calendar: i64, family: &str) -> Result<(), StoreError> {
    db.run(
        &format!(
            "DELETE FROM events WHERE calendar_id = ?1 AND remote_id = ?2 AND key = '' AND {UNSPOKEN}"
        ),
        params![calendar, family],
    )?;
    Ok(())
}

/// The rows of the occurrences of a series that have one: those nobody speaks for go, and what comes along into a new series gets one each. The
/// ones that are new now.
fn settle_parts(
    db: Db<'_>,
    calendar: i64,
    family: &str,
    series: Option<&Root>,
) -> Result<BTreeSet<i64>, StoreError> {
    let is_along = |key: &str| series.is_some_and(|series| series.along.apart.contains_key(key));
    let unspoken: Vec<(i64, String)> = db.all(
        &format!(
            "SELECT id, key FROM events WHERE calendar_id = ?1 AND series = ?2 AND {UNSPOKEN}"
        ),
        params![calendar, family],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    for (id, _) in unspoken.iter().filter(|(_, key)| !is_along(key)) {
        db.run("DELETE FROM events WHERE id = ?1", [id])?;
    }
    let mut new = BTreeSet::new();
    for key in series.iter().flat_map(|series| series.along.apart.keys()) {
        if EventRow::part(db, calendar, family, key)?.is_none() {
            db.run(
                "INSERT INTO events (calendar_id, remote_id, series, key, kind) VALUES (?1, ?2, ?2, ?3, 2)",
                params![calendar, family, key],
            )?;
            new.insert(db.connection.last_insert_rowid());
        }
    }
    Ok(new)
}

/// Works out one family. Says which others were made of it by a cut and have to follow.
fn family(
    db: Db<'_>,
    calendar: &CalendarRow,
    name: &str,
    extent: &Extent,
) -> Result<Vec<(i64, String)>, StoreError> {
    let row = EventRow::root(db, calendar.id, name)?;
    let series = match &row {
        Some(row) => root(db, calendar, row, i64::MAX)?,
        None => None,
    };
    let new = settle_parts(db, calendar.id, name, series.as_ref())?;
    let is_series = series
        .as_ref()
        .is_some_and(|series| matches!(series.event.kind, EventKind::Series(_)));
    let is_counted = is_series
        && row
            .as_ref()
            .zip(series.as_ref())
            .is_some_and(|(row, series)| {
                !calendar.is_counted_there || row.ours > 0 || series.moves || series.is_new
            });
    let heard = match (&row, &series) {
        (Some(row), Some(series)) if is_counted => heard(db, calendar, row, series)?,
        _ => Vec::new(),
    };
    let is_said = |time| heard.iter().any(|window| window.has(time));
    // The occurrences the server counts out give way to those counted here.
    let gives_way = is_counted && calendar.is_counted_there;
    let mut speaking = called_off(db, calendar, name, series.as_ref())?;
    let left_out = speaking.clone();
    let ends = series
        .as_ref()
        .and_then(|series| series.ends_before)
        .map(|key| key.to_string());
    let is_over = |key: &str| ends.as_deref().is_some_and(|ends| key >= ends);
    for member in EventRow::parts(db, calendar.id, name)? {
        let is_asked = match extent {
            Extent::Whole => true,
            Extent::Some(rows) => rows.contains(&member.id) || new.contains(&member.id),
        };
        if !is_asked && !gives_way {
            // As it was: it speaks for itself wherever we count.
            speaking.insert(member.key);
            continue;
        }
        let Some(part) = part(db, calendar, &member, series.as_ref())? else {
            hide(db, &member)?;
            continue;
        };
        let speaks = !gives_way
            || part.speaks
            || (!member.is_set_aside() && known(&part.event).is_some_and(is_said));
        let is_hidden = !speaks
            || part.is_deleted
            || left_out.contains(&member.key)
            || is_over(&member.key)
            || series.as_ref().is_some_and(|series| series.is_deleted);
        if speaks {
            speaking.insert(member.key.clone());
        }
        let goes_to = series.as_ref().and_then(|series| series.goes_to);
        write(
            db,
            &member,
            &part.event,
            calendar,
            (part.waits, is_hidden, goes_to),
        )?;
        let is_shown = !is_hidden && part.event.answer != Some(Answer::Declined);
        occurrences(db, &member, &once(&part.event), &|_, _| is_shown)?;
    }
    let Some(row) = row else {
        return Ok(Vec::new());
    };
    let Some(series) = series else {
        hide(db, &row)?;
        return made_of(db, &row);
    };
    let state = (series.waits, series.is_deleted, series.goes_to);
    write(db, &row, &series.event, calendar, state)?;
    let rows = match (is_series, is_counted) {
        (false, _) => once(&series.event),
        (true, true) => Rows::Counted(counts(db, &row)?),
        (true, false) => Rows::None,
    };
    let is_shown = !series.is_deleted && series.event.answer != Some(Answer::Declined);
    occurrences(db, &row, &rows, &|key, time| {
        is_shown && !speaking.contains(key) && !is_over(key) && !is_said(time)
    })?;
    made_of(db, &row)
}

/// The windows that have said already what became of our own call. In these the server's occurrences speak and no counted
/// one; nowhere yet as long as something waits that moves them.
fn heard(
    db: Db<'_>,
    calendar: &CalendarRow,
    row: &EventRow,
    series: &Root,
) -> Result<Vec<WindowRow>, StoreError> {
    if !calendar.is_counted_there || row.ours == 0 || series.moves || series.is_new {
        return Ok(Vec::new());
    }
    let windows = WindowRow::all(db, calendar.id)?;
    Ok(windows
        .into_iter()
        .filter(|window| window.has_heard(row.ours))
        .collect())
}

/// The series that come of this one by a cut that waits.
fn made_of(db: Db<'_>, row: &EventRow) -> Result<Vec<(i64, String)>, StoreError> {
    db.all(
        "SELECT m.calendar_id, m.remote_id FROM item_changes AS c JOIN events AS m ON m.id = c.makes_id \
         WHERE c.event_id = ?1 AND c.makes_id <> ?1",
        [row.id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
}

/// The stored event with its kept text, for counting.
pub(super) fn stored(db: Db<'_>, event: i64) -> Result<Option<StoredEvent>, StoreError> {
    let (Some(row), Some(text)) = (EventRow::of(db, event)?, rows::text(db, event)?) else {
        return Ok(None);
    };
    Ok(Some(StoredEvent {
        event: text.event,
        kept: rows::kept(db, &row)?,
        kept_with: None,
    }))
}
