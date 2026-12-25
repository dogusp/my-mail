//! What is ahead, of all accounts: the next meeting for the card under the folders, and the reminders (`docs/DESIGN.md` §3.15 and §3.28).
//!
//! Pure functions of the events, the marks and the time. **Nothing is lost silently**: a reminder that rang is held until the user
//! is done with it or the event is over, one that came due while my-mail was closed, or that nobody had dealt with when it was, is in a list
//! after the start, and one of a hidden calendar rings like any other. **And nothing comes twice**: what the user is done with or put off is
//! marked in the store, by the occurrence and its time, so an event that is moved reminds anew; and of the same meeting in two accounts
//! every copy is marked, whichever of them rang.

use std::collections::{HashMap, HashSet};
use std::fmt;

use my_mail_model::{AccountId, Day, EventId, OccurrenceKey, OccurrenceTime, RemoteId, Timestamp};
use my_mail_provider::calendar::DueReminders;
use my_mail_store::{EventName, ReminderMark, ShownCalendar, ViewRow, Waits};

use super::days::{DAY_MINUTES, WallTime};
use super::look::Look;
use super::shown::{Here, joins, phase};
use super::view::{Key, Meaning, Row};
use crate::agenda::{AsOf, Countdown, Phase, Place, Span, countdown, next_tick};

const MINUTE: i64 = 60_000;
/// What has no length is taken to last this long, or its reminder would be over when it rings.
const MOMENT: i64 = 15 * MINUTE;
/// From here on a countdown is counted in minutes.
const COUNTED: i64 = 59 * MINUTE;

/// The next-meeting card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    /// What it says.
    pub content: CardContent,
    /// When it was read, if it may not be so any more.
    pub as_of: Option<AsOf>,
}

/// What the card says.
#[derive(Clone, PartialEq, Eq)]
pub enum CardContent {
    /// There is no card: no calendar is known, or the user does not want it.
    Hidden,
    /// A meeting that goes on, or the next one today.
    Meeting(CardMeeting),
    /// Nothing but what lasts all day is left today.
    AllDay {
        /// The first of them.
        id: Key,
        /// Its title.
        title: String,
        /// How many more there are.
        more: usize,
    },
    /// Today's meetings are over.
    NothingElseToday,
    /// There was no meeting today; tomorrow's first, if there is one.
    NothingToday {
        /// Tomorrow's first.
        tomorrow: Option<CardMeeting>,
    },
}

impl fmt::Debug for CardContent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Hidden => f.write_str("Hidden"),
            Self::Meeting(meeting) => f.debug_tuple("Meeting").field(meeting).finish(),
            Self::AllDay { id, more, .. } => f
                .debug_struct("AllDay")
                .field("id", id)
                .field("more", more)
                .finish_non_exhaustive(),
            Self::NothingElseToday => f.write_str("NothingElseToday"),
            Self::NothingToday { tomorrow } => f
                .debug_struct("NothingToday")
                .field("tomorrow", tomorrow)
                .finish(),
        }
    }
}

/// A meeting on the card.
#[derive(Clone, PartialEq, Eq)]
pub struct CardMeeting {
    /// Which.
    pub id: Key,
    /// The title; may be empty.
    pub title: String,
    /// Its start.
    pub start: Timestamp,
    /// Its end.
    pub end: Timestamp,
    /// "in 12 min", "ends in 9 min" or a time.
    pub countdown: Countdown,
    /// Where it is. As in [`Row`], the service is only known of what the agenda had kept.
    pub place: Place,
    /// It is held online.
    pub is_online: bool,
    /// "Join" is there.
    pub joins: bool,
    /// The title of a meeting it overlaps with that is not over: the next to begin, else one that
    /// goes on.
    pub overlaps: Option<String>,
}

impl fmt::Debug for CardMeeting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CardMeeting")
            .field("id", &self.id)
            .field("countdown", &self.countdown)
            .field("is_online", &self.is_online)
            .field("joins", &self.joins)
            .field("overlaps", &self.overlaps.is_some())
            .finish_non_exhaustive()
    }
}

/// A reminder the user is to deal with, in place of the card. `Debug` shows neither title nor place.
#[derive(Clone, PartialEq, Eq)]
pub struct Reminder {
    /// Of which event.
    pub key: Key,
    /// How its calendar looks.
    pub look: Look,
    /// The title; may be empty.
    pub title: String,
    /// When it is.
    pub time: OccurrenceTime,
    /// How far it is; `None` for what lasts all day.
    pub countdown: Option<Countdown>,
    /// Where it is, as in [`CardMeeting::place`].
    pub place: Place,
    /// It is held online.
    pub is_online: bool,
    /// "Join" is there.
    pub joins: bool,
    /// The number of this ringing: another one is said anew by a screen reader, the same with another countdown is not.
    pub ring: u64,
    /// How it can be put off, in the order of the menu.
    pub snoozes: Vec<Snooze>,
}

impl fmt::Debug for Reminder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Reminder")
            .field("key", &self.key)
            .field("ring", &self.ring)
            .field("countdown", &self.countdown)
            .field("joins", &self.joins)
            .field("snoozes", &self.snoozes)
            .finish_non_exhaustive()
    }
}

/// How long a reminder is put off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SnoozeBy {
    /// Five minutes from now.
    FiveMinutes,
    /// Ten minutes from now.
    TenMinutes,
    /// Until the event begins.
    UntilStart,
}

/// A way to put a reminder off, and when it comes again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Snooze {
    /// Which.
    pub by: SnoozeBy,
    /// When it would come again, if it was chosen now.
    pub until: Timestamp,
}

/// What the user does with a reminder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemindAct {
    /// They are done with it.
    Done,
    /// It comes again later.
    Snooze(SnoozeBy),
}

/// A reminder in a list: of those that came while my-mail was closed, or of those left when more came at once than the desktop was told of.
/// `Debug` does not show the title.
#[derive(Clone, PartialEq, Eq)]
pub struct MissedReminder {
    /// Of which event.
    pub key: Key,
    /// How its calendar looks.
    pub look: Look,
    /// The title; may be empty.
    pub title: String,
    /// When it is.
    pub time: OccurrenceTime,
    /// Whether it goes on or is to come. What is over is not in the list.
    pub phase: Phase,
    /// "Join" is there.
    pub joins: bool,
}

impl fmt::Debug for MissedReminder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MissedReminder")
            .field("key", &self.key)
            .field("phase", &self.phase)
            .field("joins", &self.joins)
            .finish_non_exhaustive()
    }
}

/// What the desktop's notifications are told of the reminders.
#[derive(Debug)]
pub(crate) enum Note {
    /// One rings.
    Rings(Box<Ringing>),
    /// It is over: the user is done with it here or on another device, it was put off, or the event is over.
    Over(Key),
    /// So many ring, all in all, that the desktop was told of in no other way, as too many came at once. Said when there are more of them, and
    /// when the last one is gone: then it is 0.
    More(usize),
    /// So many of them are left, and it is no news: where they are still told of, the number changes in silence.
    Fewer(usize),
}

/// A reminder that has just begun to ring, as a notification needs it. `Debug` shows neither title nor place.
pub(crate) struct Ringing {
    pub(crate) key: Key,
    pub(crate) title: String,
    pub(crate) place: Place,
    pub(crate) is_online: bool,
    /// There is a link to join with; the notification is still there when it is time.
    pub(crate) can_join: bool,
    /// The day it begins, and how many days from today that is.
    pub(crate) day: Day,
    pub(crate) days_ahead: i32,
    /// From when to when, in minutes of the day; `None` for what lasts all day.
    pub(crate) minutes: Option<(u16, u16)>,
    pub(crate) countdown: Option<Countdown>,
}

impl fmt::Debug for Ringing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ringing")
            .field("key", &self.key)
            .field("days_ahead", &self.days_ahead)
            .field("countdown", &self.countdown)
            .finish_non_exhaustive()
    }
}

/// One of the places the same event is in: an account's calendar, with a mark and a server of its own.
#[derive(Clone)]
pub(super) struct Held {
    pub(super) key: Key,
    pub(super) account: AccountId,
    /// How many minutes before it begins this account reminds of it first; a server that keeps reminders has this one alone.
    pub(super) reminder: Option<u32>,
    /// Its id at its server, when that has it as it is here.
    pub(super) remote: Option<RemoteId>,
    /// It is an occurrence without an own id here: its calendar and its series at the server.
    pub(super) series: Option<(RemoteId, RemoteId)>,
    /// It is in the account's main calendar.
    pub(super) is_in_main: bool,
}

/// An event of the next weeks.
#[derive(Clone)]
pub(super) struct Coming {
    pub(super) key: Key,
    pub(super) account: AccountId,
    pub(super) look: Look,
    pub(super) title: String,
    pub(super) place: Place,
    pub(super) is_online: bool,
    pub(super) can_join: bool,
    pub(super) time: OccurrenceTime,
    pub(super) meaning: Meaning,
    /// It is in a calendar of the user's own that is shown.
    pub(super) is_on_card: bool,
    /// How many minutes before it begins the user is reminded, each time once: the earliest first.
    pub(super) reminders: Vec<u32>,
    pub(super) uid: Option<[u8; 32]>,
    /// How sure it is that the user goes: of the same meeting in two accounts the one that weighs more counts.
    pub(super) weight: u8,
    /// Everywhere it is, this place first.
    pub(super) held: Vec<Held>,
}

/// Whether a calendar reminds: the user's own do, a colleague's or one that is subscribed to never does, whatever the user may do in it.
pub(super) const fn reminds(calendar: &ShownCalendar) -> bool {
    calendar.record.calendar.is_own && !calendar.is_opened
}

impl Coming {
    /// An event of a calendar; `row` is the same as the views show it.
    pub(super) fn stored(
        stored: &ViewRow,
        row: Row,
        name: Option<&EventName>,
        is_shown: bool,
        is_in_main: bool,
    ) -> Self {
        let (weighs, is_as_there) = (stored.signs.is_own, stored.waits == Waits::Nothing);
        let remote = name
            .and_then(|name| name.remote.clone())
            .filter(|_| is_as_there);
        let (series, remote) = match name {
            Some(name) if name.is_series => (name.calendar.clone().zip(remote), None),
            _ => (None, remote),
        };
        let mut reminders = name.map_or_else(Vec::new, |name| name.reminders.clone());
        if reminders.is_empty() {
            reminders.extend(stored.reminder);
        }
        let held = Held {
            key: row.key.clone(),
            account: row.account,
            reminder: reminders.first().copied(),
            remote,
            series,
            is_in_main,
        };
        Self {
            key: row.key,
            account: row.account,
            look: row.look,
            title: row.title,
            place: row.place,
            is_online: row.is_online,
            can_join: stored.signs.can_join,
            time: row.time,
            meaning: row.meaning,
            is_on_card: is_shown,
            reminders,
            uid: name.and_then(|name| name.uid),
            weight: weight(row.meaning, weighs),
            held: vec![held],
        }
    }

    /// One the agenda had kept, of an account whose calendars are not here yet. Nobody knew its reminder.
    pub(super) fn old(row: Row, is_own: bool) -> Self {
        let held = Held {
            key: row.key.clone(),
            account: row.account,
            reminder: None,
            remote: None,
            series: None,
            is_in_main: true,
        };
        Self {
            key: row.key,
            account: row.account,
            look: row.look,
            can_join: row.place.online.is_some(),
            title: row.title,
            place: row.place,
            is_online: row.is_online,
            time: row.time,
            weight: weight(row.meaning, is_own),
            meaning: row.meaning,
            is_on_card: true,
            reminders: Vec::new(),
            uid: None,
            held: vec![held],
        }
    }

    /// Whether `key` names one of its copies.
    pub(super) fn is(&self, key: &Key) -> bool {
        self.held.iter().any(|held| held.key == *key)
    }

    /// Its copies, each at its time.
    fn ids(&self) -> impl Iterator<Item = (Key, OccurrenceTime)> + '_ {
        self.held.iter().map(|held| (held.key.clone(), self.time))
    }

    /// What the user did with its reminders in any of its copies: whoever is done with one is done with all. Of two that say the same of
    /// different reminders the one that goes further counts, and one that comes again before one that doesn't.
    fn mark(&self, marks: &Marks) -> Option<Mark> {
        let all = self.held.iter().filter_map(|held| {
            let mark = marks.get(&marked(&held.key)?);
            mark.copied()
        });
        all.min_by_key(|mark| (mark.minutes, mark.until.is_none(), mark.until))
    }

    /// From when to when it is, here.
    fn span(&self, here: &Here) -> Span {
        match self.time {
            OccurrenceTime::Timed(start, end) => Span { start, end },
            OccurrenceTime::AllDay(first, until) => Span {
                start: here.wall.start_of(first),
                end: here.wall.start_of(until),
            },
        }
    }

    /// Something with a time that takes the user's.
    fn meeting(&self) -> Option<Span> {
        match self.time {
            OccurrenceTime::Timed(start, end) if self.meaning.takes_time() => {
                Some(Span { start, end })
            }
            _ => None,
        }
    }

    fn joins(&self, here: &Here) -> bool {
        joins(self.can_join, self.meaning, self.time, here.now)
    }

    /// When the reminder so many minutes before comes. Before whole days they count by the clock on the wall: "a day before, at nine" is at
    /// nine also when the clocks change in between.
    fn asks_at(&self, minutes: u32, here: &Here) -> Timestamp {
        let OccurrenceTime::AllDay(first, _) = self.time else {
            return less(self.span(here).start, i64::from(minutes) * MINUTE);
        };
        let days = minutes.div_ceil(u32::from(DAY_MINUTES));
        let into = i64::from(days) * i64::from(DAY_MINUTES) - i64::from(minutes);
        here.wall.moment(WallTime {
            day: first.plus(i32::try_from(days).map_or(i32::MIN, |days| -days)),
            minute: u16::try_from(into).unwrap_or(0),
        })
    }

    /// The reminder that is due, if any: of several the last, as the others say no more. With whether it was put off until now.
    fn due(&self, mark: Option<Mark>, here: &Here) -> Option<(u32, bool)> {
        let mut to_come = self.reminders.iter().copied().filter(|minutes| {
            mark.is_none_or(|mark| *minutes < mark.minutes)
                && self.asks_at(*minutes, here) <= here.now
        });
        let put_off = || {
            let mark = mark?;
            (mark.until? <= here.now).then_some((mark.minutes, true))
        };
        // The earliest are first.
        to_come
            .next_back()
            .map(|minutes| (minutes, false))
            .or_else(put_off)
    }

    fn is_over(&self, here: &Here) -> bool {
        here.now >= self.ends(here)
    }

    /// When nobody is reminded of it any more.
    fn ends(&self, here: &Here) -> Timestamp {
        let span = self.span(here);
        if span.end > span.start {
            span.end
        } else {
            less(span.start, -MOMENT)
        }
    }

    fn has_begun(&self, here: &Here) -> bool {
        here.now >= self.span(here).start
    }
}

fn less(time: Timestamp, millis: i64) -> Timestamp {
    Timestamp::from_unix_millis(time.unix_millis().saturating_sub(millis))
}

fn weight(meaning: Meaning, is_own: bool) -> u8 {
    match meaning {
        _ if is_own => 3,
        Meaning::Maybe => 1,
        Meaning::NotAnswered => 0,
        _ => 2,
    }
}

/// The same meeting in two accounts is there once: where the user holds it or answered it, else in the first. It is on the card when either
/// is, and reminds whenever either does.
pub(super) fn once(all: Vec<Coming>) -> Vec<Coming> {
    let mut known: HashMap<([u8; 32], OccurrenceTime), usize> = HashMap::new();
    let mut kept: Vec<Coming> = Vec::with_capacity(all.len());
    for mut one in all
        .into_iter()
        .filter(|one| one.meaning != Meaning::Cancelled)
    {
        let Some(uid) = one.uid else {
            kept.push(one);
            continue;
        };
        let Some(place) = known.get(&(uid, one.time)) else {
            known.insert((uid, one.time), kept.len());
            kept.push(one);
            continue;
        };
        let other = &mut kept[*place];
        if one.weight > other.weight {
            std::mem::swap(other, &mut one);
        }
        other.is_on_card |= one.is_on_card;
        other.held.append(&mut one.held);
        other.reminders.append(&mut one.reminders);
        let earliest_first = |minutes: &u32| std::cmp::Reverse(*minutes);
        other.reminders.sort_unstable_by_key(earliest_first);
        other.reminders.dedup();
    }
    kept
}

/// What is on one day.
struct OnDay<'a> {
    /// What lasts all of it, meetings of several days among them.
    all_day: Vec<&'a Coming>,
    /// Whether anything else on it is a meeting.
    has_meeting: bool,
}

fn on_day<'a>(events: &[&'a Coming], day: Day, here: &Here) -> OnDay<'a> {
    let (from, until) = (here.wall.start_of(day), here.wall.start_of(day.plus(1)));
    let mut on = OnDay {
        all_day: Vec::new(),
        has_meeting: false,
    };
    for event in events {
        match event.time {
            OccurrenceTime::AllDay(first, after) => {
                if first <= day && day < after.max(first.plus(1)) {
                    on.all_day.push(event);
                }
            }
            OccurrenceTime::Timed(start, end) if start <= from && end >= until => {
                on.all_day.push(event);
            }
            OccurrenceTime::Timed(start, end) => {
                on.has_meeting |=
                    event.meeting().is_some() && start < until && (end > from || start >= from);
            }
        }
    }
    on
}

/// What the card says, and the meeting whose countdown is on it.
///
/// A meeting that goes on stays until it ends, so that "Join" does not go away while somebody is late; of several, the one that began
/// last. Then comes the next one of today, and one after midnight once it is under an hour away. A meeting it overlaps with is named
/// beside it.
pub(super) fn card(events: &[Coming], here: &Here) -> (CardContent, Option<Span>) {
    let now = here.now;
    let mut events: Vec<&Coming> = events.iter().filter(|event| event.is_on_card).collect();
    events.sort_by_key(|event| {
        let span = event.span(here);
        (span.start, span.end)
    });
    let today = on_day(&events, here.today(), here);
    let tomorrow = here.wall.start_of(here.today().plus(1));
    let lasts_all_day = |event: &Coming| today.all_day.iter().any(|other| other.key == event.key);
    // In the order of their start.
    let meetings: Vec<(&Coming, Span)> = events
        .iter()
        .filter_map(|event| Some((*event, event.meeting()?)))
        .filter(|(event, span)| span.phase(now) != Phase::Past && !lasts_all_day(event))
        .collect();
    let running = meetings
        .iter()
        .rev()
        .find(|(_, span)| span.phase(now) == Phase::Now);
    let next = || {
        meetings.iter().find(|(_, span)| {
            span.phase(now) == Phase::Ahead
                && (span.start < tomorrow
                    || matches!(countdown(*span, now), Countdown::StartsIn(_)))
        })
    };
    if let Some((event, span)) = running.or_else(next) {
        let others = || {
            meetings
                .iter()
                .filter(|(other, theirs)| other.key != event.key && span.overlaps(*theirs))
        };
        let overlaps = others()
            .find(|(_, theirs)| theirs.phase(now) == Phase::Ahead)
            .or_else(|| others().next())
            .map(|(other, _)| other.title.clone());
        return (
            CardContent::Meeting(on_card(event, *span, here, overlaps)),
            Some(*span),
        );
    }
    if let Some(first) = today.all_day.first() {
        let content = CardContent::AllDay {
            id: first.key.clone(),
            title: first.title.clone(),
            more: today.all_day.len() - 1,
        };
        return (content, None);
    }
    if today.has_meeting {
        return (CardContent::NothingElseToday, None);
    }
    let after = here.wall.start_of(here.today().plus(2));
    let first = meetings
        .iter()
        .find(|(_, span)| span.start >= tomorrow && span.start < after);
    let content = CardContent::NothingToday {
        tomorrow: first.map(|(event, span)| on_card(event, *span, here, None)),
    };
    (content, first.map(|(_, span)| *span))
}

fn on_card(event: &Coming, span: Span, here: &Here, overlaps: Option<String>) -> CardMeeting {
    CardMeeting {
        id: event.key.clone(),
        title: event.title.clone(),
        start: span.start,
        end: span.end,
        countdown: countdown(span, here.now),
        place: event.place.clone(),
        is_online: event.is_online,
        joins: event.joins(here),
        overlaps,
    }
}

/// Which occurrence of which event, as the store marks it.
pub(super) type Marked = (EventId, Option<OccurrenceKey>);
/// What the user did with an event's reminders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Mark {
    /// The reminder so many minutes before is meant, and all earlier ones.
    pub(super) minutes: u32,
    /// It was put off until then; `None`: they are done with it.
    pub(super) until: Option<Timestamp>,
}

pub(super) type Marks = HashMap<Marked, Mark>;

const fn marked(key: &Key) -> Option<Marked> {
    match key {
        Key::Stored { event, occurrence } => Some((*event, *occurrence)),
        Key::Old(_) | Key::Draft(_) => None,
    }
}

/// What is to be marked, for every copy of the event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ToMark {
    /// The copies.
    pub(super) names: Vec<Key>,
    pub(super) time: OccurrenceTime,
    pub(super) mark: Mark,
}

impl ToMark {
    /// As the store has them.
    pub(super) fn marks(&self) -> impl Iterator<Item = ReminderMark> + '_ {
        self.names.iter().filter_map(|key| {
            let (event, key) = marked(key)?;
            Some(ReminderMark {
                event,
                key,
                minutes: self.mark.minutes,
                snoozed_until: self.mark.until,
            })
        })
    }
}

/// A reminder that rings, or that waits in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Ring {
    /// The event as it was called when it rang.
    pub(super) key: Key,
    /// Every name it had since. When the user's answer changes, another copy of the meeting speaks for it, and it is the same reminder.
    names: Vec<Key>,
    uid: Option<[u8; 32]>,
    pub(super) time: OccurrenceTime,
    /// So many minutes before.
    pub(super) minutes: u32,
    pub(super) number: u64,
}

impl Ring {
    fn of(event: &Coming, minutes: u32, number: u64) -> Self {
        Self {
            key: event.key.clone(),
            names: event.held.iter().map(|held| held.key.clone()).collect(),
            uid: event.uid,
            time: event.time,
            minutes,
            number,
        }
    }

    /// Whether it is a reminder of this event. One that is moved is reminded of anew.
    pub(super) fn is_of(&self, event: &Coming) -> bool {
        self.time == event.time
            && (self.names.iter().any(|name| event.is(name))
                || (self.uid.is_some() && self.uid == event.uid))
    }

    /// The event may be called something else by now.
    fn follow(&mut self, event: &Coming) {
        for held in &event.held {
            if !self.names.contains(&held.key) {
                self.names.push(held.key.clone());
            }
        }
    }

    fn ends(self, until: Option<Timestamp>) -> ToMark {
        ToMark {
            names: self.names,
            time: self.time,
            mark: Mark {
                minutes: self.minutes,
                until,
            },
        }
    }
}

/// The reminders as long as my-mail runs.
#[derive(Debug, Default)]
pub(super) struct Reminding {
    /// Those that rang and that the user is not done with, the last one last.
    ringing: Vec<Ring>,
    /// Those that came while my-mail was closed, or that nobody had dealt with when it was.
    missed: Vec<Ring>,
    /// Those the desktop was only told the number of, since the user asked for them.
    opened: Vec<Ring>,
    /// They came to this computer when the event had already begun: nobody is reminded of the past.
    late: HashSet<(Key, OccurrenceTime)>,
    /// The events of the look before.
    known: HashSet<(Key, OccurrenceTime)>,
    /// The first look is over: what is due from now on came while my-mail runs.
    has_looked: bool,
    numbers: u64,
}

impl Reminding {
    /// Looks at what is due now. What has begun to ring comes back, the one that begins last first.
    ///
    /// `marks` are as the store has them, with what was written since.
    pub(super) fn look(
        &mut self,
        events: &[Coming],
        marks: &Marks,
        here: &Here,
        is_wanted: bool,
    ) -> Vec<Ring> {
        let is_first = !std::mem::replace(&mut self.has_looked, true);
        let before = std::mem::take(&mut self.known);
        let live: Vec<&Coming> = events
            .iter()
            .filter(|event| is_wanted && !event.reminders.is_empty() && !event.is_over(here))
            .collect();
        for open in [&mut self.ringing, &mut self.missed, &mut self.opened] {
            open.retain_mut(|ring| {
                let event = live.iter().find(|event| ring.is_of(event));
                event.inspect(|event| ring.follow(event)).is_some()
            });
        }
        let still: HashSet<_> = live.iter().flat_map(|event| event.ids()).collect();
        self.late.retain(|one| still.contains(one));
        let mut rang = Vec::new();
        for event in live {
            if event.ids().any(|id| self.late.contains(&id)) {
                continue;
            }
            let Some((minutes, was_put_off)) = event.due(event.mark(marks), here) else {
                continue;
            };
            // It is there already, unless this is a later one of the same event.
            if self.open(event).is_some_and(|open| open.minutes <= minutes) {
                continue;
            }
            let is_new = !event.ids().any(|id| before.contains(&id));
            if is_first {
                self.missed.push(Ring::of(event, minutes, 0));
            } else if !was_put_off && event.has_begun(here) && is_new {
                self.late.extend(event.ids());
            } else {
                self.ringing.retain(|ring| !ring.is_of(event));
                self.missed.retain(|ring| !ring.is_of(event));
                self.opened.retain(|ring| !ring.is_of(event));
                self.numbers += 1;
                rang.push(Ring::of(event, minutes, self.numbers));
            }
        }
        rang.sort_by_key(|ring| std::cmp::Reverse(starts(ring.time, here)));
        self.ringing.extend(rang.iter().cloned());
        self.known = events.iter().flat_map(Coming::ids).collect();
        rang
    }

    /// Those that ring or are in a list.
    fn all(&self) -> impl Iterator<Item = &Ring> {
        let lists = self.missed.iter().chain(&self.opened);
        self.ringing.iter().chain(lists)
    }

    /// The reminder of an event that rings or is in a list.
    fn open(&self, event: &Coming) -> Option<&Ring> {
        self.all().find(|ring| ring.is_of(event))
    }

    /// The event a key is of, also when it is called something else since it rang.
    pub(super) fn event<'a>(&self, key: &Key, events: &'a [Coming]) -> Option<&'a Coming> {
        let known = events.iter().find(|event| event.is(key));
        known.or_else(|| {
            let ring = self.all().find(|ring| ring.names.contains(key))?;
            events.iter().find(|event| ring.is_of(event))
        })
    }

    /// The user or another device is done with a reminder, or put it off; `None` when there is none to be done with.
    pub(super) fn end(&mut self, key: &Key, until: Option<Timestamp>) -> Option<ToMark> {
        for open in [&mut self.ringing, &mut self.missed, &mut self.opened] {
            if let Some(place) = open.iter().position(|ring| ring.names.contains(key)) {
                return Some(open.remove(place).ends(until));
            }
        }
        None
    }

    /// The user has seen the list of those that came while my-mail was closed.
    pub(super) fn got_it(&mut self) -> Vec<ToMark> {
        let missed = std::mem::take(&mut self.missed).into_iter();
        missed.map(|ring| ring.ends(None)).collect()
    }

    /// The user wants to see those with these numbers together: they go from the card into a list.
    pub(super) fn open_more(&mut self, numbers: &[u64]) {
        let ringing = std::mem::take(&mut self.ringing).into_iter();
        let (more, others): (Vec<_>, Vec<_>) =
            ringing.partition(|ring| numbers.contains(&ring.number));
        self.ringing = others;
        self.opened.extend(more);
    }

    /// The user has seen that list.
    pub(super) fn got_more(&mut self) -> Vec<ToMark> {
        let opened = std::mem::take(&mut self.opened).into_iter();
        opened.map(|ring| ring.ends(None)).collect()
    }

    /// What another device did, by what the server of `account` says: a reminder that is due here and not there any more was dealt with,
    /// and one that comes later there was put off.
    ///
    /// `seen` are the events it ever named. Of an event outside the main calendar that it never named nothing is known: a server that
    /// only says those of the main one would silence all others.
    pub(super) fn elsewhere(
        &mut self,
        account: AccountId,
        there: &DueReminders,
        seen: &mut HashSet<RemoteId>,
        events: &[Coming],
        marks: &Marks,
        here: &Here,
    ) -> Vec<ToMark> {
        let mut changed = Vec::new();
        for event in events {
            for held in event.held.iter().filter(|held| held.account == account) {
                let named = held.remote.as_ref();
                let due = named.and_then(|name| there.all.iter().find(|one| one.event == *name));
                if let (Some(name), Some(_)) = (named, due) {
                    seen.insert(name.clone());
                }
                let put_off = event.mark(marks).filter(|mark| mark.until.is_some());
                let open = self.open(event).map(|ring| ring.minutes);
                let Some((name, minutes)) = named.zip(open.or(put_off.map(|mark| mark.minutes)))
                else {
                    continue;
                };
                // What it says of a reminder that is not the one meant here, of another account or still to come, is no word on this one.
                if held.reminder != Some(minutes) {
                    continue;
                }
                let until = match due {
                    // Servers keep whole seconds.
                    Some(due) if due.at > here.now => {
                        let is_same = put_off.and_then(|mark| mark.until).is_some_and(|until| {
                            until.unix_millis().abs_diff(due.at.unix_millis()) < 1_000
                        });
                        if is_same {
                            continue;
                        }
                        Some(due.at)
                    }
                    Some(_) => continue,
                    None if there.unreadable == 0 && (held.is_in_main || seen.contains(name)) => {
                        None
                    }
                    None => continue,
                };
                changed.push(
                    self.end(&held.key, until)
                        .unwrap_or_else(|| Ring::of(event, minutes, 0).ends(until)),
                );
                break;
            }
        }
        changed
    }

    /// The accounts of which a reminder is open or was put off, whose servers can know more by now.
    pub(super) fn is_open_in(&self, account: AccountId, events: &[Coming], marks: &Marks) -> bool {
        let is_there = |held: &Held| {
            held.account == account
                && held.reminder.is_some()
                && (held.remote.is_some() || held.series.is_some())
        };
        events
            .iter()
            .any(|event| event.held.iter().any(is_there) && self.is_open(event, marks))
    }

    /// A reminder that rings, was missed or was put off.
    pub(super) fn is_open(&self, event: &Coming, marks: &Marks) -> bool {
        self.open(event).is_some() || event.mark(marks).is_some_and(|mark| mark.until.is_some())
    }

    /// All that ring.
    pub(super) fn ringing(&self) -> &[Ring] {
        &self.ringing
    }

    /// The reminder on the card: the one that rang last.
    pub(super) fn shown(&self, events: &[Coming], here: &Here) -> Option<Reminder> {
        let ring = self.ringing.last()?;
        let event = events.iter().find(|event| ring.is_of(event))?;
        Some(reminder(event, ring.number, here))
    }

    /// The list after a start, by the time the events begin.
    pub(super) fn missed(&self, events: &[Coming], here: &Here) -> Vec<MissedReminder> {
        listed(&self.missed, events, here)
    }

    /// The list of those the user asked for, in the same order.
    pub(super) fn more(&self, events: &[Coming], here: &Here) -> Vec<MissedReminder> {
        listed(&self.opened, events, here)
    }
}

fn listed(rings: &[Ring], events: &[Coming], here: &Here) -> Vec<MissedReminder> {
    let mut listed: Vec<&Coming> = events
        .iter()
        .filter(|event| rings.iter().any(|ring| ring.is_of(event)))
        .collect();
    listed.sort_by_key(|event| event.span(here).start);
    let listed = listed.into_iter().map(|event| MissedReminder {
        key: event.key.clone(),
        look: event.look,
        title: event.title.clone(),
        time: event.time,
        phase: phase(event.time, here),
        joins: event.joins(here),
    });
    listed.collect()
}

fn starts(time: OccurrenceTime, here: &Here) -> Timestamp {
    match time {
        OccurrenceTime::Timed(start, _) => start,
        OccurrenceTime::AllDay(first, _) => here.wall.start_of(first),
    }
}

/// A reminder as the card shows it.
fn reminder(event: &Coming, number: u64, here: &Here) -> Reminder {
    let span = event.span(here);
    let is_timed = matches!(event.time, OccurrenceTime::Timed(..));
    Reminder {
        key: event.key.clone(),
        look: event.look,
        title: event.title.clone(),
        time: event.time,
        countdown: is_timed.then(|| countdown(span, here.now)),
        place: event.place.clone(),
        is_online: event.is_online,
        joins: event.joins(here),
        ring: number,
        snoozes: snoozes(event, here),
    }
}

/// A reminder as the desktop's notification needs it.
pub(super) fn ringing(event: &Coming, here: &Here) -> Ringing {
    let span = event.span(here);
    let day = here.wall.day_of(span.start);
    let is_timed = matches!(event.time, OccurrenceTime::Timed(..));
    Ringing {
        key: event.key.clone(),
        title: event.title.clone(),
        place: event.place.clone(),
        is_online: event.is_online,
        can_join: event.can_join,
        day,
        days_ahead: day.epoch_days() - here.today().epoch_days(),
        minutes: is_timed.then(|| {
            (
                here.wall.at(span.start).minute,
                here.wall.at(span.end).minute,
            )
        }),
        countdown: is_timed.then(|| countdown(span, here.now)),
    }
}

/// When a reminder that is put off now comes again; `None` when that would be of no use any more.
pub(super) fn until(event: &Coming, by: SnoozeBy, here: &Here) -> Option<Timestamp> {
    let until = match by {
        SnoozeBy::FiveMinutes => less(here.now, -5 * MINUTE),
        SnoozeBy::TenMinutes => less(here.now, -10 * MINUTE),
        // Midnight is no time to be reminded at.
        SnoozeBy::UntilStart if matches!(event.time, OccurrenceTime::AllDay(..)) => return None,
        SnoozeBy::UntilStart => event.span(here).start,
    };
    (until > here.now && until < event.ends(here)).then_some(until)
}

fn snoozes(event: &Coming, here: &Here) -> Vec<Snooze> {
    use SnoozeBy::{FiveMinutes, TenMinutes, UntilStart};
    let all = [FiveMinutes, TenMinutes, UntilStart];
    let all = all.into_iter();
    all.filter_map(|by| {
        let until = until(event, by, here)?;
        Some(Snooze { by, until })
    })
    .collect()
}

/// When anything about the card or the reminders is next different because time went by. `counted` is the meeting whose countdown is on the
/// card.
pub(super) fn next_change(
    events: &[Coming],
    marks: &Marks,
    counted: Option<Span>,
    here: &Here,
) -> Timestamp {
    let now = here.now;
    let tick = |span: Span| match span.phase(now) {
        Phase::Ahead => next_tick(now, span.start),
        Phase::Now | Phase::Past => next_tick(now, span.end),
    };
    let turns = events.iter().flat_map(|event| {
        let span = event.span(here);
        let mark = event.mark(marks);
        let to_come = event
            .reminders
            .iter()
            .filter(move |minutes| mark.is_none_or(|mark| **minutes < mark.minutes));
        let rings = to_come.map(move |minutes| event.asks_at(*minutes, here));
        let rings = rings.chain(mark.and_then(|mark| mark.until));
        let before = |millis| Some(less(span.start, millis));
        [
            before(COUNTED),
            before(crate::agenda::JOIN_EARLY),
            Some(span.start),
            Some(span.end),
            Some(event.ends(here)),
        ]
        .into_iter()
        .flatten()
        .chain(rings)
    });
    turns
        .chain(counted.map(tick))
        .filter(|time| *time > now)
        .chain([here.wall.start_of(here.today().plus(1))])
        .min()
        .unwrap_or(now)
}
