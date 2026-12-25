//! The days of the agenda and an event's details, made from what is kept of the calendars. Pure:
//! the time and the time zone come in with [`Here`], so midnight, daylight saving and another time
//! zone are values in the tests.

use jiff::civil;
use jiff::tz::TimeZone;
use my_mail_model::{Day, EmailAddress, Timestamp, address_key};
use my_mail_store::{CalendarAnswer, CalendarEntry, CalendarTime, KeptAgenda};

use super::join;
use super::view::{
    AgendaDay, AgendaRow, Countdown, EventDetails, EventKey, LinkText, Participant, Phase, Place,
    Repeats, Upcoming,
};

/// How many days after today the agenda shows.
pub(super) const DAYS_AHEAD: u8 = 7;

/// How long before its start a meeting can be joined from the agenda.
pub(crate) const JOIN_EARLY: i64 = 15 * MINUTE;

/// Below this much, a time is counted in minutes.
const COUNTED: i64 = 59 * MINUTE;

/// The most meetings a row names that it overlaps with.
pub(super) const MAX_OVERLAPS: usize = 3;

const MINUTE: i64 = 60_000;

/// The present, where the user is.
pub(super) struct Here<'a> {
    now: Timestamp,
    zone: &'a TimeZone,
    today: Day,
}

impl<'a> Here<'a> {
    pub(super) fn new(now: Timestamp, zone: &'a TimeZone) -> Self {
        let today = day_of(now, zone);
        Self { now, zone, today }
    }

    pub(super) fn now(&self) -> Timestamp {
        self.now
    }

    pub(super) fn today(&self) -> Day {
        self.today
    }

    /// When `day` begins here. Not always at midnight: some places change their clocks then.
    pub(super) fn start_of(&self, day: Day) -> Timestamp {
        let (year, month, of_month) = day.date();
        let local = || {
            let date = civil::Date::new(
                year.try_into().ok()?,
                month.try_into().ok()?,
                of_month.try_into().ok()?,
            )
            .ok()?;
            let start = date
                .to_zoned_datetime(self.zone.clone())
                .and_then(|noon| noon.start_of_day())
                .ok()?;
            Some(Timestamp::from_unix_millis(
                start.timestamp().as_millisecond(),
            ))
        };
        // Only the last day there is has no local start.
        local().unwrap_or_else(|| {
            Timestamp::from_unix_millis(i64::from(day.epoch_days()) * 24 * 60 * MINUTE)
        })
    }

    fn day_of(&self, time: Timestamp) -> Day {
        day_of(time, self.zone)
    }

    /// How many days after today `day` is.
    fn ahead(&self, day: Day) -> u8 {
        u8::try_from(day.epoch_days() - self.today.epoch_days()).unwrap_or(0)
    }
}

/// The day it is at `time` in `zone`.
fn day_of(time: Timestamp, zone: &TimeZone) -> Day {
    let millis = time.unix_millis();
    jiff::Timestamp::from_millisecond(millis)
        .ok()
        .and_then(|moment| {
            let date = zone.to_datetime(moment).date();
            Day::new(
                date.year().try_into().ok()?,
                date.month().try_into().ok()?,
                date.day().try_into().ok()?,
            )
        })
        .or_else(|| Day::from_epoch_days(millis.div_euclid(24 * 60 * MINUTE)))
        // A clock set to a year with five digits.
        .unwrap_or_else(|| nearest_day(millis))
}

/// The first or the last day there is.
fn nearest_day(millis: i64) -> Day {
    // The sum ends at the nearest one.
    let far = if millis < 0 { i32::MIN } else { i32::MAX };
    Day::EPOCH.plus(far)
}

/// An event that is shown: not cancelled and not declined.
#[derive(Debug, Clone)]
pub(super) struct Item {
    pub(super) id: EventKey,
    pub(super) entry: CalendarEntry,
}

/// A timed event's start and end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Span {
    pub(crate) start: Timestamp,
    pub(crate) end: Timestamp,
}

impl Span {
    pub(crate) fn overlaps(self, other: Self) -> bool {
        self.start < other.end && other.start < self.end
            // A moment takes no time from anything.
            && self.start < self.end
            && other.start < other.end
    }

    /// Whether some of it is between `from` and `until`.
    fn touches(self, from: Timestamp, until: Timestamp) -> bool {
        self.start < until && (self.end > from || self.start >= from)
    }

    pub(crate) fn phase(self, now: Timestamp) -> Phase {
        if now < self.start {
            Phase::Ahead
        } else if now < self.end {
            Phase::Now
        } else {
            Phase::Past
        }
    }
}

impl Item {
    pub(super) fn span(&self) -> Option<Span> {
        match self.entry.time {
            CalendarTime::Timed { start, end } => Some(Span { start, end }),
            CalendarTime::AllDay { .. } => None,
        }
    }

    /// The span of a meeting: something with a time that takes the user's.
    pub(super) fn meeting(&self) -> Option<Span> {
        self.span().filter(|_| self.entry.facts.busy)
    }

    pub(super) fn place(&self) -> Place {
        place(&self.entry)
    }
}

fn place(entry: &CalendarEntry) -> Place {
    let online = entry
        .join_link
        .as_deref()
        .and_then(join::stored)
        .map(|(_, service)| service);
    let room = if online.is_some() && join::says_online(&entry.location) {
        String::new()
    } else {
        entry.location.clone()
    };
    Place { room, online }
}

/// Whether an event is shown at all. A cancelled one is told of by its mail, and a declined one is
/// none of the user's.
pub(super) fn is_shown(entry: &CalendarEntry) -> bool {
    !entry.facts.cancelled && entry.answer != CalendarAnswer::Declined
}

/// The events of all accounts, sorted by their start. A meeting two of the accounts were invited to
/// is there once: in the account that organises it or answered it, else in the first.
pub(super) fn items<'a>(kept: impl IntoIterator<Item = &'a KeptAgenda>) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    let mut known = std::collections::HashMap::new();
    for agenda in kept {
        for entry in agenda.entries.iter().filter(|entry| is_shown(entry)) {
            let item = || Item {
                id: EventKey {
                    account: agenda.account,
                    event: entry.server_id.clone(),
                },
                entry: entry.clone(),
            };
            let Some(uid) = &entry.uid else {
                items.push(item());
                continue;
            };
            match known.entry((uid.clone(), entry.time)) {
                std::collections::hash_map::Entry::Occupied(at) => {
                    let other: &mut Item = &mut items[*at.get()];
                    if other.id.account == agenda.account {
                        items.push(item());
                    } else if weight(entry.answer) > weight(other.entry.answer) {
                        *other = item();
                    }
                }
                std::collections::hash_map::Entry::Vacant(at) => {
                    at.insert(items.len());
                    items.push(item());
                }
            }
        }
    }
    items.sort_by(|a, b| order(a).cmp(&order(b)));
    items
}

fn weight(answer: CalendarAnswer) -> u8 {
    match answer {
        CalendarAnswer::Organiser => 3,
        CalendarAnswer::Accepted => 2,
        CalendarAnswer::Tentative => 1,
        CalendarAnswer::None | CalendarAnswer::Declined => 0,
    }
}

fn order(item: &Item) -> (i64, i64, &EventKey) {
    match item.entry.time {
        CalendarTime::Timed { start, end } => (start.unix_millis(), end.unix_millis(), &item.id),
        CalendarTime::AllDay { first, until } => (
            first.epoch_days().into(),
            until.epoch_days().into(),
            &item.id,
        ),
    }
}

/// What is on one day.
pub(super) struct OnDay<'a> {
    /// What lasts all of it, meetings of several days among them.
    pub(super) all_day: Vec<&'a Item>,
    /// The rest.
    pub(super) timed: Vec<(&'a Item, Span)>,
}

pub(super) fn on_day<'a>(items: &'a [Item], here: &Here<'_>, day: Day) -> OnDay<'a> {
    let (from, until) = (here.start_of(day), here.start_of(day.plus(1)));
    let mut on = OnDay {
        all_day: Vec::new(),
        timed: Vec::new(),
    };
    for item in items {
        match item.entry.time {
            CalendarTime::AllDay {
                first,
                until: after,
            } => {
                if first <= day && day < after.max(first.plus(1)) {
                    on.all_day.push(item);
                }
            }
            CalendarTime::Timed { start, end } => {
                let span = Span { start, end };
                if start <= from && end >= until {
                    on.all_day.push(item);
                } else if span.touches(from, until) {
                    on.timed.push((item, span));
                }
            }
        }
    }
    on
}

/// The days shown and what is counted in them.
pub(super) struct Days {
    pub(super) shown: Vec<AgendaDay>,
    pub(super) begun: usize,
    pub(super) meetings_today: usize,
    pub(super) upcoming: Option<Upcoming>,
}

pub(super) fn days(items: &[Item], here: &Here<'_>) -> Days {
    let mut found = Days {
        shown: Vec::new(),
        begun: 0,
        meetings_today: 0,
        upcoming: items
            .iter()
            .filter_map(|item| Some((item, item.meeting()?)))
            .find(|(_, span)| span.start > here.now)
            .map(|(item, span)| Upcoming {
                id: item.id.clone(),
                start: span.start,
                ahead: here.ahead(here.day_of(span.start)),
            }),
    };
    for ahead in 0..=DAYS_AHEAD {
        let day = here.today.plus(ahead.into());
        let on = on_day(items, here, day);
        if ahead == 0 {
            found.begun = on
                .timed
                .iter()
                .filter(|(_, span)| span.start <= here.now)
                .count();
            found.meetings_today = on
                .timed
                .iter()
                .filter(|(item, _)| item.meeting().is_some())
                .count();
        } else if on.all_day.is_empty() && on.timed.is_empty() {
            continue;
        }
        found.shown.push(AgendaDay {
            day,
            ahead,
            all_day: on
                .all_day
                .iter()
                .map(|item| row(item, here, day, Vec::new()))
                .collect(),
            timed: on
                .timed
                .iter()
                .enumerate()
                .map(|(index, (item, _))| row(item, here, day, overlaps(&on.timed, index)))
                .collect(),
        });
    }
    found
}

/// The titles of the meetings the one at `index` overlaps with.
fn overlaps(timed: &[(&Item, Span)], index: usize) -> Vec<String> {
    let Some(own) = timed.get(index).and_then(|(item, _)| item.meeting()) else {
        return Vec::new();
    };
    timed
        .iter()
        .enumerate()
        .filter(|(other, _)| *other != index)
        .filter(|(_, (item, _))| item.meeting().is_some_and(|span| own.overlaps(span)))
        .map(|(_, (item, _))| item.entry.title.clone())
        .take(MAX_OVERLAPS)
        .collect()
}

fn row(item: &Item, here: &Here<'_>, day: Day, overlaps: Vec<String>) -> AgendaRow {
    let (from_earlier, goes_on, phase, join_time) = match item.entry.time {
        CalendarTime::AllDay { first, until } => {
            let until = until.max(first.plus(1));
            let phase = if here.today < first {
                Phase::Ahead
            } else if here.today < until {
                Phase::Now
            } else {
                Phase::Past
            };
            (first < day, until > day.plus(1), phase, false)
        }
        CalendarTime::Timed { start, end } => {
            let span = Span { start, end };
            let soon = here.now.unix_millis() >= start.unix_millis().saturating_sub(JOIN_EARLY);
            (
                start < here.start_of(day),
                end > here.start_of(day.plus(1)),
                span.phase(here.now),
                soon && here.now < end,
            )
        }
    };
    let place = item.place();
    AgendaRow {
        id: item.id.clone(),
        title: item.entry.title.clone(),
        time: item.entry.time,
        from_earlier,
        goes_on,
        join: join_time && place.online.is_some(),
        place,
        phase,
        overlaps,
        answer: item.entry.answer,
        private: item.entry.facts.private,
    }
}

/// How far a meeting is at `now`.
pub(crate) fn countdown(span: Span, now: Timestamp) -> Countdown {
    match span.phase(now) {
        Phase::Ahead => minutes(now, span.start).map_or(Countdown::StartsAt, Countdown::StartsIn),
        Phase::Now => minutes(now, span.end).map_or(Countdown::EndsAt, Countdown::EndsIn),
        Phase::Past => Countdown::Over,
    }
}

/// The minutes from `now` to `then`, begun ones counted, when that is under an hour.
fn minutes(now: Timestamp, then: Timestamp) -> Option<u8> {
    let left = then.unix_millis().saturating_sub(now.unix_millis());
    if left > COUNTED {
        return None;
    }
    u8::try_from(left.saturating_add(MINUTE - 1) / MINUTE).ok()
}

/// When the countdown to `then` says something else.
pub(crate) fn next_tick(now: Timestamp, then: Timestamp) -> Timestamp {
    let left = match minutes(now, then) {
        Some(minutes) => i64::from(minutes.saturating_sub(1)) * MINUTE,
        None => COUNTED,
    };
    Timestamp::from_unix_millis(then.unix_millis().saturating_sub(left))
}

/// When anything shown is next different because time went by: a meeting that begins or ends, can
/// be joined or is counted in minutes, and midnight. `counted` are the meetings whose countdown is
/// shown.
pub(super) fn next_change(
    items: &[Item],
    counted: impl IntoIterator<Item = Span>,
    here: &Here<'_>,
) -> Timestamp {
    let now = here.now;
    let ticks = counted.into_iter().map(|span| match span.phase(now) {
        Phase::Ahead => next_tick(now, span.start),
        Phase::Now | Phase::Past => next_tick(now, span.end),
    });
    let turns = items.iter().filter_map(Item::span).flat_map(|span| {
        let before =
            |millis| Timestamp::from_unix_millis(span.start.unix_millis().saturating_sub(millis));
        [before(COUNTED), before(JOIN_EARLY), span.start, span.end]
    });
    ticks
        .chain(turns)
        .filter(|time| *time > now)
        .chain([here.start_of(here.today.plus(1))])
        .min()
        .unwrap_or(now)
}

/// The details of an event for the account at `own`.
pub(super) fn details(
    id: EventKey,
    entry: &CalendarEntry,
    own: Option<&EmailAddress>,
    repeats: Repeats,
    now: Timestamp,
) -> EventDetails {
    let countdown = match entry.time {
        CalendarTime::Timed { start, end } => Some(countdown(Span { start, end }, now)),
        CalendarTime::AllDay { .. } => None,
    };
    EventDetails {
        id,
        title: entry.title.clone(),
        time: entry.time,
        countdown,
        place: place(entry),
        join_link: entry
            .join_link
            .as_deref()
            .and_then(join::stored)
            .map(|(url, _)| LinkText(url.into())),
        in_browser: entry.web_link.is_some(),
        repeats,
        organiser: entry.organiser.clone(),
        people: people(entry, own),
        preview: entry.preview.clone(),
        answer: entry.answer,
        private: entry.facts.private,
    }
}

fn people(entry: &CalendarEntry, own: Option<&EmailAddress>) -> Vec<Participant> {
    let mine = entry.answer == CalendarAnswer::Organiser;
    if entry.people.is_empty() && mine {
        return Vec::new();
    }
    let is = |mailbox: &my_mail_model::Mailbox, address: &str| {
        mailbox.address.key() == address_key(address)
    };
    let you = |mailbox| own.is_some_and(|own| is(mailbox, own.as_str()));
    let is_organiser = |mailbox| {
        entry
            .organiser
            .as_ref()
            .is_some_and(|organiser| is(mailbox, organiser.address.as_str()))
    };
    // Exchange says "none" both for somebody who has not answered and for one whose answer only the
    // organiser gets to know. Another's answer in the list shows that it tells them.
    let told = mine
        || entry.people.iter().any(|person| {
            !you(&person.mailbox)
                && !is_organiser(&person.mailbox)
                && !matches!(
                    person.answer,
                    CalendarAnswer::None | CalendarAnswer::Organiser
                )
        });
    let organiser = entry.organiser.iter().map(|mailbox| Participant {
        mailbox: mailbox.clone(),
        you: mine || you(mailbox),
        optional: false,
        answer: Some(CalendarAnswer::Organiser),
    });
    let mut others: Vec<Participant> = entry
        .people
        .iter()
        .filter(|person| !is_organiser(&person.mailbox))
        .map(|person| {
            let you = you(&person.mailbox);
            Participant {
                mailbox: person.mailbox.clone(),
                you,
                optional: person.optional,
                answer: if you {
                    Some(entry.answer)
                } else {
                    Some(person.answer).filter(|answer| told || *answer != CalendarAnswer::None)
                },
            }
        })
        .collect();
    others.sort_by_key(|person| !person.you);
    organiser.chain(others).collect()
}
