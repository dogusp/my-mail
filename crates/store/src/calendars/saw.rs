//! What the user saw of an event when they made a change of it: the server's word with their own earlier changes laid over it.
//!
//! **A later change is always compared with that**, and never with what the server has by the time an earlier one is done. From the
//! answer to the earlier one only the parts it wrote itself are taken over ([`Seen::is_still`]); as soon as anything else is another, somebody else wrote it, and
//! the user is asked. The contacts do the same.
//!
//! What the user could not see they are asked about too. An own change that waits lies over what the server says: where somebody else wrote
//! something under it, a later change was made without knowing of that ([`hides`]), and does not go out before the user was asked.
//!
//! Stored are hashes of the parts and the times, so that it is small, and says little.

use std::collections::{BTreeMap, BTreeSet};

use my_mail_model::{Description, EventKind, EventRecord, EventTime, EventWish, EventWork};
use serde::{Deserialize, Serialize};

use super::changes::ItemCall;
use super::rows::{self, CalendarRow, ChangeRow, EventRow};
use super::shown;
use crate::StoreError;
use crate::db::Db;

/// The parts of an event that somebody writes. What changes by itself, or is somebody's answer, is none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
enum Part {
    Title,
    Words,
    Place,
    Clock,
    Length,
    Repeats,
    People,
    ShowAs,
    Privacy,
    Categories,
    Reminders,
    Online,
    Files,
    Standing,
}

/// One event, or one occurrence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Says {
    /// When it begins, by its own clock, in milliseconds.
    begins: i64,
    /// A hash of each part. Words that were not read are not there.
    parts: BTreeMap<Part, String>,
}

/// An event with everything of its series, or one occurrence.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Seen {
    /// The single event, or the series.
    root: Option<Says>,
    /// The occurrence the change is about.
    one: Option<Says>,
    /// Where the change is about all of a series: its occurrences that say something else than it does.
    apart: BTreeMap<String, Says>,
    /// And those that do not take place.
    off: BTreeSet<String>,
    /// The user's own changes before this one hid from them what somebody else had written. **It stays so however those end**: done, refused,
    /// taken back or let go. Only the user's yes, when they were asked about that, ends it ([`note_agreed`]).
    #[serde(default)]
    is_hiding: bool,
    /// What the server said when the user, asked whether to go on over what somebody else wrote, said yes.
    #[serde(default)]
    agreed: Option<String>,
}

/// What a change wrote.
#[derive(Default)]
struct Written {
    parts: BTreeSet<Part>,
    /// The key of the occurrence it is about; `None` for all of it.
    of: Option<String>,
    /// The occurrences of the series are at other times by it, or not there any more.
    moves: bool,
    /// All of it is new where it is.
    is_all: bool,
}

fn print(value: &impl Serialize) -> String {
    use std::fmt::Write as _;

    // None of these can fail to be JSON; one that did would be equal to nothing it is not.
    let text = serde_json::to_string(value).unwrap_or_default();
    let mut print = String::with_capacity(16);
    for byte in rows::print_of(&[Some(&text)]).iter().take(8) {
        // Writing into a text cannot fail.
        let _ = write!(print, "{byte:02x}");
    }
    print
}

impl Says {
    fn of(event: &EventRecord, is_new: bool) -> Self {
        const DAY: i64 = 86_400_000;
        let (begins, ends, clock) = match &event.time {
            EventTime::AllDay { first, until } => (
                i64::from(first.epoch_days()) * DAY,
                i64::from(until.epoch_days()) * DAY,
                String::new(),
            ),
            EventTime::Timed { start, end } => (
                start.0.as_utc().unix_millis(),
                end.0.as_utc().unix_millis(),
                print(&(&start.1, &end.1)),
            ),
        };
        let mut people: Vec<_> = event
            .people
            .iter()
            .map(|one| (one.who.address.key(), one.kind))
            .collect();
        people.sort_unstable_by(|one, other| one.0.cmp(&other.0));
        let mut categories = event.categories.clone();
        categories.sort_unstable();
        let repeats = match &event.kind {
            EventKind::Series(repeats) => Some(repeats),
            EventKind::Single | EventKind::Occurrence { .. } => None,
        };
        let mut parts = BTreeMap::from([
            (Part::Title, print(&event.title.as_str())),
            (Part::Place, print(&event.place.as_str())),
            (Part::Clock, clock),
            (Part::Length, (ends - begins).to_string()),
            (Part::Repeats, print(&repeats)),
            (Part::People, print(&(people, event.unread_people))),
            (Part::ShowAs, print(&event.show_as)),
            (Part::Privacy, print(&event.privacy)),
            (Part::Categories, print(&categories)),
            (Part::Reminders, print(&event.reminders)),
            (Part::Online, print(&event.online)),
            (Part::Files, print(&event.has_files)),
            (
                Part::Standing,
                print(&(event.is_cancelled, event.is_tentative)),
            ),
        ]);
        let words = match &event.description {
            Some(Description::Plain(text) | Description::Html(text)) => Some(text.trim()),
            // Nothing was said of something new.
            None if is_new => Some(""),
            None => None,
        };
        if let Some(words) = words {
            parts.insert(Part::Words, print(&words));
        }
        Self { begins, parts }
    }

    /// Whether every part is the same but those `may_differ` lets through. Words nobody read say nothing.
    fn is_like(&self, other: &Self, may_differ: impl Fn(Part, &str) -> bool) -> bool {
        self.parts.iter().all(|(part, now)| {
            let was = other.parts.get(part);
            was.map_or(*part == Part::Words, |was| was == now) || may_differ(*part, now)
        })
    }
}

impl Written {
    fn by(db: Db<'_>, change: &ChangeRow) -> Result<Self, StoreError> {
        let mut written = Self::default();
        let work = match &change.call {
            ItemCall::Event(call) => &call.work,
            ItemCall::Move(_) => {
                written.is_all = true;
                return Ok(written);
            }
            ItemCall::Calendar(_) | ItemCall::Contact(_) => return Ok(written),
        };
        match work {
            EventWork::Create { draft, .. } => {
                written.wish(&draft.says);
                written.time();
            }
            EventWork::Change { wish, .. } => {
                written.wish(wish);
                written.moves = wish.time.is_some() || wish.repeats.is_some();
            }
            EventWork::Cut { wish, .. } => {
                written.wish(wish);
                written.time();
                written.moves = true;
            }
            EventWork::End { .. } => {
                written.parts.insert(Part::Repeats);
                written.moves = true;
            }
            // Servers show an accepted meeting as busy, and remind of it.
            EventWork::Answer { .. } => {
                written.parts.extend([Part::ShowAs, Part::Reminders]);
            }
            // The user read what came before they took it. What was taken by itself is news to them.
            EventWork::Take { .. } => written.is_all = !work.is_by_itself(),
            EventWork::Delete { .. } => {}
        }
        if let Some(event) = change.event.filter(|_| change.makes.is_none()) {
            let row = EventRow::of(db, event)?;
            written.of = row.map(|row| row.key).filter(|key| !key.is_empty());
        }
        Ok(written)
    }

    fn time(&mut self) {
        self.parts
            .extend([Part::Clock, Part::Length, Part::Repeats]);
    }

    fn wish(&mut self, wish: &EventWish) {
        // Every part by its name, so that a new one is not forgotten here.
        let EventWish {
            title,
            description,
            place,
            time,
            repeats,
            people,
            show_as,
            privacy,
            categories,
            reminder,
            online,
            files,
        } = wish;
        let parts = [
            (title.is_some(), Part::Title),
            (description.is_some(), Part::Words),
            (place.is_some(), Part::Place),
            (repeats.is_some(), Part::Repeats),
            (people.is_some(), Part::People),
            (show_as.is_some(), Part::ShowAs),
            (privacy.is_some(), Part::Privacy),
            (categories.is_some(), Part::Categories),
            (reminder.is_some(), Part::Reminders),
            (online.is_some(), Part::Online),
            (files.is_some(), Part::Files),
        ];
        let written = parts.into_iter().filter(|(is_written, _)| *is_written);
        self.parts.extend(written.map(|(_, part)| part));
        if time.is_some() {
            self.time();
        }
    }

    fn has_time(&self) -> bool {
        self.parts.contains(&Part::Clock)
    }
}

impl Seen {
    /// What there is to see of what `change` is about, with the changes before it. `None` when that is nothing.
    pub(super) fn before(db: Db<'_>, change: &ChangeRow) -> Result<Option<Self>, StoreError> {
        Self::until(db, change, change.id)
    }

    /// The same with the changes before `upto`.
    fn until(db: Db<'_>, change: &ChangeRow, upto: i64) -> Result<Option<Self>, StoreError> {
        if change.event.is_none() || change.event == change.makes {
            return Ok(None);
        }
        let Some(row) = change
            .event
            .map(|event| EventRow::of(db, event))
            .transpose()?
            .flatten()
        else {
            return Ok(None);
        };
        let Some(calendar) = rows::calendar(db, row.calendar)? else {
            return Ok(None);
        };
        let Some(root) = EventRow::root(db, row.calendar, row.family())? else {
            return Ok(None);
        };
        if row.key.is_empty() {
            return Self::whole(db, &calendar, &root, upto).map(Some);
        }
        let series = shown::root(db, &calendar, &root, upto)?;
        let one = shown::part_before(db, &calendar, &row, series.as_ref(), upto)?;
        Ok(one.map(|one| Self {
            root: series.map(|series| Says::of(&series.event, series.is_new)),
            one: Some(Says::of(&one.event, false)),
            ..Self::default()
        }))
    }

    /// A single event, or a series with all that differs in it.
    fn whole(
        db: Db<'_>,
        calendar: &CalendarRow,
        row: &EventRow,
        upto: i64,
    ) -> Result<Self, StoreError> {
        let series = shown::root(db, calendar, row, upto)?;
        let mut seen = Self {
            root: series
                .as_ref()
                .map(|series| Says::of(&series.event, series.is_new)),
            off: shown::left_out(db, row.calendar, row.family())?,
            ..Self::default()
        };
        for part in EventRow::parts(db, row.calendar, row.family())? {
            let Some(shown) = shown::part_before(db, calendar, &part, series.as_ref(), upto)?
            else {
                continue;
            };
            if shown.is_deleted {
                seen.off.insert(part.key);
                continue;
            }
            let says = Says::of(&shown.event, false);
            let plain = match (&series, part.occurrence(db)?) {
                (Some(series), Some(key)) => Some(Says::of(&series.at(key), false)),
                _ => None,
            };
            let is_plain = plain.is_some_and(|plain| {
                plain.begins == says.begins && says.is_like(&plain, |part, _| part == Part::Repeats)
            });
            if shown.speaks && !is_plain {
                seen.apart.insert(part.key, says);
            }
        }
        if series.is_some_and(|series| series.is_new) {
            seen.come_along(db, calendar, row)?;
        }
        Ok(seen)
    }

    /// What differs in the series a new one was cut from is in the new one too, once the server has it.
    fn come_along(
        &mut self,
        db: Db<'_>,
        calendar: &CalendarRow,
        row: &EventRow,
    ) -> Result<(), StoreError> {
        let Some(maker) = ChangeRow::maker(db, row.id)? else {
            return Ok(());
        };
        let ItemCall::Event(call) = &maker.call else {
            return Ok(());
        };
        let (EventWork::Cut { seen, .. }, Some(from)) = (&call.work, maker.event) else {
            return Ok(());
        };
        let from = EventRow::of(db, from)?;
        let (Some(from), Some(key)) = (from, seen.occurrence) else {
            return Ok(());
        };
        let key = key.to_string();
        let old = Self::whole(db, calendar, &from, maker.id)?;
        self.apart
            .extend(old.apart.into_iter().filter(|(one, _)| *one >= key));
        self.off
            .extend(old.off.into_iter().filter(|one| *one >= key));
        Ok(())
    }

    /// Whether both say the same of the event.
    fn is_same(&self, other: &Self) -> bool {
        (&self.root, &self.one, &self.apart, &self.off)
            == (&other.root, &other.one, &other.apart, &other.off)
    }

    /// Whether what there is to see now is what was seen but for what `written` says, which went through as wished.
    fn is_still(&self, was: &Self, written: &Written) -> bool {
        if written.is_all {
            return true;
        }
        let is_of_all = written.of.is_none();
        // How far the series was moved.
        let by = match (&self.root, &was.root) {
            (Some(now), Some(was)) => now.begins - was.begins,
            _ => 0,
        };
        // An occurrence says what its series says now, or what it said; anything else is somebody else's.
        let follows = |part: Part, now: &str| {
            is_of_all
                && written.parts.contains(&part)
                && self
                    .root
                    .as_ref()
                    .is_none_or(|root| root.parts.get(&part).is_none_or(|says| says == now))
        };
        let is_with_it = |now: &Says, was: &Says| {
            let is_there = now.begins == was.begins
                || (is_of_all && written.moves && now.begins - was.begins == by);
            is_there && now.is_like(was, follows)
        };
        let is_ours = |now: &Says, was: &Says| {
            (now.begins == was.begins || written.has_time())
                && now.is_like(was, |part, _| written.parts.contains(&part))
        };
        if let Some(now) = &self.one {
            return was
                .one
                .as_ref()
                .is_some_and(|was| is_with_it(now, was) || (!is_of_all && is_ours(now, was)));
        }
        let is_root = match (&self.root, &was.root) {
            (Some(now), Some(was)) if is_of_all => is_ours(now, was),
            (Some(now), Some(was)) => {
                now == was || (now.begins == was.begins && now.is_like(was, |_, _| false))
            }
            _ => false,
        };
        let is_moved = is_of_all && written.moves;
        let is_apart = |(key, now): (&String, &Says)| {
            if is_moved {
                return was.apart.values().any(|was| is_with_it(now, was));
            }
            was.apart.get(key).is_some_and(|was| {
                is_with_it(now, was) || (written.of.as_ref() == Some(key) && is_ours(now, was))
            })
        };
        let is_off = if is_moved {
            self.off.len() <= was.off.len()
        } else {
            self.off.is_subset(&was.off)
        };
        is_root && is_off && self.apart.iter().all(is_apart)
    }
}

/// What there is to see of an event with everything of its series, the user's own waiting changes laid over it: the same again as long
/// as nobody else writes to it ([`Store::event_sight`](crate::Store::event_sight)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventSight(Seen);

impl EventSight {
    pub(super) fn of(db: Db<'_>, event: i64) -> Result<Option<Self>, StoreError> {
        let Some(row) = EventRow::of(db, event)? else {
            return Ok(None);
        };
        let calendar = rows::calendar(db, row.calendar)?;
        let root = EventRow::root(db, row.calendar, row.family())?;
        let (Some(calendar), Some(root)) = (calendar, root) else {
            return Ok(None);
        };
        Seen::whole(db, &calendar, &root, i64::MAX).map(|seen| Some(Self(seen)))
    }
}

/// Notes what the user sees now of what a change is about.
pub(super) fn note(db: Db<'_>, change: i64) -> Result<(), StoreError> {
    let Some(change) = ChangeRow::of(db, change)? else {
        return Ok(());
    };
    let Some(mut seen) = Seen::before(db, &change)? else {
        return write(db, change.id, None);
    };
    let was = noted(db, change.id)?;
    seen.is_hiding =
        was.as_ref().is_some_and(|was| was.is_hiding) || hides(db, &change, &Written::default())?;
    // What they said yes to stays that.
    seen.agreed = was.and_then(|was| was.agreed);
    write(db, change.id, Some(&seen))
}

/// The same after the user was asked about the change and said how it goes on: they know of what lies under their changes.
pub(super) fn note_agreed(db: Db<'_>, change: i64) -> Result<(), StoreError> {
    note(db, change)?;
    let Some(change) = ChangeRow::of(db, change)? else {
        return Ok(());
    };
    let Some(seen) = noted(db, change.id)? else {
        return Ok(());
    };
    let seen = Seen {
        is_hiding: false,
        agreed: beneath(db, &change)?,
        ..seen
    };
    write(db, change.id, Some(&seen))
}

/// Before `going` go: the changes after them learn that these hid something, as nobody can tell it any more once they are gone. `written` was
/// written by one of the user's own that is done.
pub(super) fn remember(
    db: Db<'_>,
    going: &[&ChangeRow],
    written: Option<&Done>,
) -> Result<(), StoreError> {
    let nothing = Written::default();
    let written = written.map_or(&nothing, |done| &done.written);
    for change in going {
        for event in [change.event, change.makes].into_iter().flatten() {
            let Some(row) = EventRow::of(db, event)? else {
                continue;
            };
            for later in super::changes::family_changes(db, &row)? {
                let is_left = later.id > change.id && going.iter().all(|one| one.id != later.id);
                if is_left && hides(db, &later, written)? {
                    hide(db, later.id)?;
                }
            }
        }
    }
    Ok(())
}

/// Before an event is another one, in another calendar: the changes after `moving` that were not made of what there is to see now learn that
/// somebody else wrote. Afterwards everything about it is new, and nobody could tell.
pub(super) fn remember_before_move(db: Db<'_>, moving: &ChangeRow) -> Result<(), StoreError> {
    let row = moving.event.map(|event| EventRow::of(db, event));
    let Some(row) = row.transpose()?.flatten() else {
        return Ok(());
    };
    for later in super::changes::family_changes(db, &row)? {
        if later.id <= moving.id {
            continue;
        }
        let is_other = match (Seen::before(db, &later)?, noted(db, later.id)?) {
            (Some(now), Some(was)) => !now.is_same(&was),
            _ => false,
        };
        if is_other || hides(db, &later, &Written::default())? {
            hide(db, later.id)?;
        }
    }
    Ok(())
}

/// The user was asked what somebody else wrote where `asked` is, and saw it: `later`, about the same, hides nothing of that any more. What still lies
/// under another change is noted after this ([`note`]).
pub(super) fn shown_with(db: Db<'_>, later: i64, asked: &ChangeRow) -> Result<(), StoreError> {
    let Some(change) = ChangeRow::of(db, later)? else {
        return Ok(());
    };
    let of = asked.event.map(|event| EventRow::of(db, event));
    let is_of_all = of
        .transpose()?
        .flatten()
        .is_some_and(|row| row.key.is_empty());
    if !is_of_all && change.event != asked.event {
        // They saw one occurrence, and this is about another one, or about all.
        return Ok(());
    }
    match noted(db, later)? {
        Some(seen) => {
            let seen = Seen {
                is_hiding: false,
                ..seen
            };
            write(db, later, Some(&seen))
        }
        None => Ok(()),
    }
}

/// Something of what a change is about was not on the screen when it was made.
pub(super) fn hide(db: Db<'_>, change: i64) -> Result<(), StoreError> {
    let seen = Seen {
        is_hiding: true,
        ..noted(db, change)?.unwrap_or_default()
    };
    write(db, change, Some(&seen))
}

/// Whether somebody else wrote something of what `change` is about that the user does not see as long as it waits: under it, or under an
/// earlier one of theirs.
pub(super) fn is_hidden(db: Db<'_>, change: &ChangeRow) -> Result<bool, StoreError> {
    let nothing = Written::default();
    let was = noted(db, change.id)?;
    if let Some(agreed) = was.as_ref().and_then(|was| was.agreed.as_ref())
        && beneath(db, change)?.as_ref() == Some(agreed)
    {
        return Ok(false);
    }
    Ok(was.is_some_and(|was| was.is_hiding)
        || !is_known(db, change, &nothing)?
        || hides(db, change, &nothing)?)
}

/// The server's word about what a change is about, without any change of the user's.
fn beneath(db: Db<'_>, change: &ChangeRow) -> Result<Option<String>, StoreError> {
    Ok(Seen::until(db, change, i64::MIN)?.map(|seen| print(&seen)))
}

/// Whether a change of the user's before `later`, about the same event, hides what somebody else wrote since they made it. `written` was
/// written by one of their own that is done.
fn hides(db: Db<'_>, later: &ChangeRow, written: &Written) -> Result<bool, StoreError> {
    let row = later.event.map(|event| EventRow::of(db, event));
    let Some(row) = row.transpose()?.flatten() else {
        return Ok(false);
    };
    if let Some(agreed) = noted(db, later.id)?.and_then(|seen| seen.agreed)
        && beneath(db, later)?.as_ref() == Some(&agreed)
    {
        return Ok(false);
    }
    for before in super::changes::family_changes(db, &row)? {
        if before.id >= later.id {
            break;
        }
        let of = before.event.map(|event| EventRow::of(db, event));
        // One of a series is not hidden by a change of another one of it.
        let is_about_it = of
            .transpose()?
            .flatten()
            .is_some_and(|of| of.id == row.id || of.key.is_empty() || row.key.is_empty());
        if is_about_it && !is_known(db, &before, written)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the server's word under a waiting change is what the user saw when they made it.
fn is_known(db: Db<'_>, change: &ChangeRow, written: &Written) -> Result<bool, StoreError> {
    let Some(now) = Seen::before(db, change)? else {
        // It makes the event, or the event is gone.
        return Ok(true);
    };
    let Some(was) = noted(db, change.id)? else {
        return Ok(false);
    };
    if now.is_still(&was, written) {
        return Ok(true);
    }
    if !change.has_begun {
        return Ok(false);
    }
    // Its answer was lost, and the server did it: what is there is what it wrote.
    let after = Seen::until(db, change, change.id.saturating_add(1))?;
    Ok(after.is_some_and(|after| after.is_same(&now))
        && now.is_still(&was, &Written::by(db, change)?))
}

/// Whether the user has to be asked before a change goes out for the first time: it was made without knowing what somebody else wrote. What
/// comes by mail never is: it says itself how the meeting is, and is judged against what the server has when it is written there.
pub(super) fn is_blind(db: Db<'_>, change: &ChangeRow) -> Result<bool, StoreError> {
    if let ItemCall::Event(call) = &change.call
        && matches!(call.work, EventWork::Take { .. })
    {
        return Ok(false);
    }
    Ok(!change.has_begun && noted(db, change.id)?.is_some_and(|seen| seen.is_hiding))
}

fn write(db: Db<'_>, change: i64, seen: Option<&Seen>) -> Result<(), StoreError> {
    let text = seen
        .map(serde_json::to_string)
        .transpose()
        .map_err(|_| db.invalid("item_changes", "seen"))?;
    db.run(
        "UPDATE item_changes SET seen = ?2 WHERE id = ?1",
        rusqlite::params![change, text],
    )?;
    Ok(())
}

/// What was noted. One that nobody can read is nothing that anything equals.
fn noted(db: Db<'_>, change: i64) -> Result<Option<Seen>, StoreError> {
    let text: Option<Option<String>> = db.first(
        "SELECT seen FROM item_changes WHERE id = ?1",
        [change],
        |row| row.get(0),
    )?;
    Ok(text
        .flatten()
        .and_then(|text| serde_json::from_str(&text).ok()))
}

/// Whether nobody else wrote anything of what `later` is about since the user made it, now that `done` is done. `is_as_wished`: what `done`
/// wrote is there as it was wished; otherwise somebody else can have written there too.
pub(super) fn is_as_seen(db: Db<'_>, later: &ChangeRow, done: &Done) -> Result<bool, StoreError> {
    let (Some(now), Some(was)) = (Seen::before(db, later)?, noted(db, later.id)?) else {
        return Ok(false);
    };
    Ok(done.is_as_wished
        && now.is_still(&was, &done.written)
        && !was.is_hiding
        && !hides(db, later, &done.written)?)
}

/// Whether nobody else wrote anything of what a change is about since the user made it.
pub(super) fn is_untouched(db: Db<'_>, change: &ChangeRow) -> Result<bool, StoreError> {
    let (Some(now), Some(was)) = (Seen::before(db, change)?, noted(db, change.id)?) else {
        return Ok(false);
    };
    let nothing = Written::default();
    Ok(now.is_still(&was, &nothing) && !was.is_hiding && !hides(db, change, &nothing)?)
}

/// A change that was done.
pub(super) struct Done {
    written: Written,
    is_as_wished: bool,
}

impl Done {
    /// Before its row goes.
    pub(super) fn of(
        db: Db<'_>,
        change: &ChangeRow,
        is_as_wished: bool,
    ) -> Result<Self, StoreError> {
        Ok(Self {
            written: Written::by(db, change)?,
            is_as_wished,
        })
    }
}

/// The later changes of the same events as `changes` that nothing came between: when these go, or are other ones, what the user sees of
/// what is left is noted anew ([`note`]).
pub(super) fn untouched(db: Db<'_>, changes: &[&ChangeRow]) -> Result<Vec<i64>, StoreError> {
    let mut found = BTreeSet::new();
    for change in changes {
        for event in [change.event, change.makes].into_iter().flatten() {
            let Some(row) = EventRow::of(db, event)? else {
                continue;
            };
            for later in super::changes::family_changes(db, &row)? {
                if later.id <= change.id || changes.iter().any(|one| one.id == later.id) {
                    continue;
                }
                let is_same = match (Seen::before(db, &later)?, noted(db, later.id)?) {
                    (Some(now), Some(was)) => now.is_same(&was),
                    (None, None) => true,
                    _ => false,
                };
                if is_same {
                    found.insert(later.id);
                }
            }
        }
    }
    Ok(found.into_iter().collect())
}
