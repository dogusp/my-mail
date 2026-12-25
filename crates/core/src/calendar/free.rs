//! "When everybody can" (`docs/DESIGN.md` §3.29): when the people of an event are not free, what that means for a time, and the times that suit
//! them best. Pure functions of what is known; asking for it is the hub's (`hub/free.rs`).
//!
//! **What nobody knows is not free.** Somebody of whom nothing is known has no times at all, is named as such, and speaks neither for a time nor
//! against it.

use std::fmt;

use my_mail_model::{Answer, AttendeeKind, Day, EmailAddress, OccurrenceTime, ShowAs, Timestamp};
use my_mail_provider::calendar::BusyTime;
use my_mail_store::{UsedPlace, ViewRow};

use super::days::{DAY_MINUTES, WallTime, WorkHours};
use super::shown::Here;
use super::view::Meaning;

/// How many times are suggested.
const SUGGESTED: usize = 3;
/// Suggested times begin at every half hour.
const STEP: u16 = 30;
/// How many places are offered for what is typed.
const PLACES: usize = 6;

/// How somebody is not free, the least first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NotFree {
    /// They may be.
    Maybe,
    /// They are busy.
    Busy,
    /// They are away.
    Away,
}

/// Some time somebody is not free.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Taken {
    /// From here on.
    pub from: Timestamp,
    /// Up to here.
    pub until: Timestamp,
    /// How.
    pub how: NotFree,
}

/// Somebody of the event, or a room, and when they are not free. `Debug` does not show who it is.
#[derive(Clone, PartialEq, Eq)]
pub struct PersonsTimes {
    /// Whose.
    pub who: EmailAddress,
    /// Their name; may be empty.
    pub name: String,
    /// What they are to the event.
    pub kind: AttendeeKind,
    /// When they are not free, by the start; they can overlap. `None`: it is not known.
    pub taken: Option<Vec<Taken>>,
}

impl fmt::Debug for PersonsTimes {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PersonsTimes")
            .field("kind", &self.kind)
            .field("taken", &self.taken.as_ref().map(Vec::len))
            .finish_non_exhaustive()
    }
}

/// When the people of an event are free, as far as that is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FreeTimes {
    /// Whether the account can ask when others are free; `None` until its server was asked for that.
    pub can_ask: Option<bool>,
    /// Somebody's times are being asked for.
    pub is_asking: bool,
    /// The days of which something is known: from this one on.
    pub first: Day,
    /// Up to this one, which is none of them.
    pub end: Day,
    /// When the user is not free, without the event itself; `None` where not all of their calendars are here.
    pub mine: Option<Vec<Taken>>,
    /// Everybody invited, in the order they are in the event. Nobody where the account can't ask.
    pub people: Vec<PersonsTimes>,
    /// The times that suit them best, the best first.
    pub suggestions: Vec<(Timestamp, Timestamp)>,
    /// When the user works.
    pub work: WorkHours,
}

/// Somebody who is not free at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotFreeThen {
    /// Their place in [`FreeTimes::people`].
    pub person: usize,
    /// How.
    pub how: NotFree,
    /// Until when that lasts, also when it goes on after the time that was asked about.
    pub until: Timestamp,
}

/// What a time means for the people of an event.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Verdict {
    /// How many are free, rooms left out, and the user as well.
    pub free: usize,
    /// Who is not, in the order they are in the event.
    pub not_free: Vec<NotFreeThen>,
    /// Those of whom it is not known, as places in [`FreeTimes::people`].
    pub not_known: Vec<usize>,
}

impl FreeTimes {
    /// What the time from `from` to `until` means for the people. Something without a length is at a moment.
    #[must_use]
    pub fn verdict(&self, from: Timestamp, until: Timestamp) -> Verdict {
        let mut verdict = Verdict::default();
        for (person, one) in self.people.iter().enumerate() {
            let Some(taken) = &one.taken else {
                verdict.not_known.push(person);
                continue;
            };
            match not_free(taken, from, until) {
                Some((how, until)) => verdict.not_free.push(NotFreeThen { person, how, until }),
                None if one.kind != AttendeeKind::Resource => verdict.free += 1,
                None => {}
            }
        }
        verdict
    }

    /// Whether what is known is about this day.
    #[must_use]
    pub fn covers(&self, day: Day) -> bool {
        self.first <= day && day < self.end
    }
}

/// How somebody is not free in that time, the most that can be said, and until when. What follows without a gap counts along.
fn not_free(taken: &[Taken], from: Timestamp, until: Timestamp) -> Option<(NotFree, Timestamp)> {
    let end = until.max(Timestamp::from_unix_millis(
        from.unix_millis().saturating_add(1),
    ));
    let there = taken
        .iter()
        .filter(|one| one.from < end && one.until > from);
    let how = there.clone().map(|one| one.how).max()?;
    let same = |one: &&Taken| one.how == how;
    let mut last = there.filter(same).map(|one| one.until).max()?;
    // By the start: one pass is enough.
    for one in taken.iter().filter(same) {
        if one.from <= last && one.until > last {
            last = one.until;
        }
    }
    Some((how, last))
}

/// What the event that is written to takes of the time of somebody who is in it, by what they answered. A server doesn't say what somebody is
/// busy with, so nothing but their answer shows that it is this event: whoever accepted is busy then, whoever has not may be. With any other
/// answer they are busy with something else, and that is said.
pub(super) fn of_answer(answer: Answer, (from, until): (Timestamp, Timestamp)) -> Option<Taken> {
    let how = match answer {
        Answer::Accepted => NotFree::Busy,
        Answer::Tentative | Answer::None => NotFree::Maybe,
        Answer::Declined => return None,
    };
    Some(Taken { from, until, how })
}

/// What a server said of somebody, but for `except`, which is the event itself.
pub(super) fn of_server(busy: &[BusyTime], mut except: Option<Taken>) -> Vec<Taken> {
    let mut taken = Vec::with_capacity(busy.len());
    for one in busy {
        let how = match one.show_as {
            ShowAs::Busy => NotFree::Busy,
            ShowAs::Tentative => NotFree::Maybe,
            ShowAs::Away => NotFree::Away,
            // Whoever works somewhere else can be met.
            ShowAs::Elsewhere | ShowAs::Free => continue,
        };
        let one = Taken {
            from: one.from,
            until: one.until,
            how,
        };
        // Once: another one at the same time is another one.
        if except.take_if(|own| *own == one).is_none() {
            taken.push(one);
        }
    }
    taken.sort_by_key(|one| (one.from, one.until));
    taken
}

/// What an event of the user's own calendars takes of their time.
pub(super) fn of_row(row: &ViewRow, here: &Here) -> Option<Taken> {
    let signs = row.signs;
    let how = match Meaning::of(
        row.show_as,
        row.answer,
        signs.is_tentative,
        signs.is_cancelled,
    ) {
        Meaning::Busy | Meaning::Draft => NotFree::Busy,
        Meaning::Maybe | Meaning::NotAnswered => NotFree::Maybe,
        Meaning::Away => NotFree::Away,
        Meaning::Elsewhere | Meaning::Free | Meaning::Cancelled => return None,
    };
    let (from, until) = match row.time {
        OccurrenceTime::Timed(from, until) => (from, until),
        OccurrenceTime::AllDay(first, until) => {
            (here.wall.start_of(first), here.wall.start_of(until))
        }
    };
    (from < until).then_some(Taken { from, until, how })
}

/// How much is against a time: people who are needed, people who aren't, and those who may not be free.
type Against = (usize, usize, usize);

/// The times of this length in millis that suit the people best: on the days one works on, inside the working hours, not before now and never
/// while the user has something else. Of the best ones the first, and none at the time of another. None where nothing is known of anybody.
pub(super) fn suggestions(
    days: &[Day],
    length: i64,
    mine: Option<&[Taken]>,
    people: &[PersonsTimes],
    here: &Here,
) -> Vec<(Timestamp, Timestamp)> {
    let known: Vec<(AttendeeKind, &[Taken])> = people
        .iter()
        .filter_map(|one| Some((one.kind, one.taken.as_deref()?)))
        .collect();
    let guests = known
        .iter()
        .filter(|(kind, _)| *kind != AttendeeKind::Resource)
        .count();
    let (Some(mine), true, true) = (mine, guests > 0, length > 0) else {
        return Vec::new();
    };
    let mut found: Vec<(Against, Timestamp, Timestamp)> = Vec::new();
    for day in days.iter().filter(|day| here.week.is_work_day(**day)) {
        for (from, until) in slots(*day, length, here) {
            if from < here.now {
                continue;
            }
            let own = not_free(mine, from, until).map(|(how, _)| how);
            if matches!(own, Some(NotFree::Busy | NotFree::Away)) {
                continue;
            }
            let mut against = (0, 0, usize::from(own.is_some()));
            let mut guests_free = 0;
            for (kind, taken) in &known {
                let is_guest = *kind != AttendeeKind::Resource;
                match (not_free(taken, from, until).map(|(how, _)| how), kind) {
                    (None, _) => guests_free += usize::from(is_guest),
                    (Some(NotFree::Maybe), _) => {
                        against.2 += 1;
                        guests_free += usize::from(is_guest);
                    }
                    (Some(_), AttendeeKind::Optional) => against.1 += 1,
                    (Some(_), _) => against.0 += 1,
                }
            }
            // A time nobody can come at is no suggestion.
            if guests_free > 0 {
                found.push((against, from, until));
            }
        }
    }
    found.sort_by_key(|(against, from, _)| (*against, *from));
    let mut best: Vec<(Timestamp, Timestamp)> = Vec::new();
    for (_, from, until) in found {
        if best.len() == SUGGESTED {
            break;
        }
        if best.iter().all(|one| until <= one.0 || one.1 <= from) {
            best.push((from, until));
        }
    }
    best
}

/// The times of a length in the working hours of a day, by the clock on the wall: a day on which it changes has none in the hour that is left out.
fn slots(day: Day, length: i64, here: &Here) -> impl Iterator<Item = (Timestamp, Timestamp)> {
    let work = here.work;
    let wall = here.wall.clone();
    let ends = wall.moment(WallTime {
        day,
        minute: work.until.min(DAY_MINUTES),
    });
    let first = work.from.div_ceil(STEP);
    let last = work.until.min(DAY_MINUTES) / STEP;
    (first..last)
        .map(move |step| WallTime {
            day,
            minute: step * STEP,
        })
        .filter_map(move |at| {
            let from = wall.moment(at);
            let until = Timestamp::from_unix_millis(from.unix_millis().saturating_add(length));
            (wall.at(from) == at && until <= ends).then_some((from, until))
        })
}

/// The places that fit what is typed, the last one that was used first: every word typed begins a word of theirs. All of them where nothing is
/// typed, and never the one that stands there already.
#[must_use]
pub fn matching_places(places: &[UsedPlace], typed: &str) -> Vec<usize> {
    let typed = typed.trim().to_lowercase();
    let words: Vec<&str> = typed.split_whitespace().collect();
    let fits = |place: &UsedPlace| {
        let name = place.name.as_str().to_lowercase();
        let begins = |word: &&str| {
            let mut own = name.split(|one: char| !one.is_alphanumeric());
            name.starts_with(word) || own.any(|own| own.starts_with(*word))
        };
        name != typed && words.iter().all(begins)
    };
    let found = places.iter().enumerate().filter(|(_, place)| fits(place));
    found.map(|(at, _)| at).take(PLACES).collect()
}
