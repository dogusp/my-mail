//! Looking for events: what is asked for, and what is shown of what was found.

use std::cmp::Reverse;
use std::fmt;

use my_mail_model::{CalendarId, Day, EventId, OccurrenceTime, Timestamp};
use my_mail_search::{Field, Highlighter};
use my_mail_store::{ViewRow, ViewSpan};

use super::shown::{Here, Listed, stored_row};
use super::view::{Row, Saving};
use crate::search::utf16_marks;
use crate::times::plus_months;

/// At most so many events in each part of what is found.
const MOST: u32 = 200;
/// The calendars are on this computer as many months back and ahead.
const MONTHS: i32 = 12;

/// Which events are looked for. `Debug` shows no words.
#[derive(Clone, PartialEq, Eq)]
pub struct EventSearch {
    /// The words, as they were typed: an event has all of them, each as the beginning of one of its own.
    pub text: String,
    /// Only in this calendar.
    pub calendar: Option<CalendarId>,
    /// Only on these days.
    pub dates: EventDates,
}

impl fmt::Debug for EventSearch {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("EventSearch")
            .field("calendar", &self.calendar)
            .field("dates", &self.dates)
            .finish_non_exhaustive()
    }
}

/// The days in which events are looked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EventDates {
    /// All there are: a year back and ahead.
    #[default]
    Any,
    /// Today.
    Today,
    /// So many days, today the first of them.
    Ahead(u16),
    /// The year it is.
    ThisYear,
    /// From one day to another, and both of them.
    Between(Day, Day),
}

impl EventDates {
    /// The first day and the one after the last.
    fn days(self, today: Day) -> (Day, Day) {
        match self {
            Self::Any => (
                plus_months(today, -MONTHS),
                plus_months(today, MONTHS).plus(1),
            ),
            Self::Today => (today, today.plus(1)),
            Self::Ahead(count) => (today, today.plus(i32::from(count.max(1)))),
            Self::ThisYear => {
                let (year, ..) = today.date();
                let first = |year| Day::new(year, 1, 1);
                match (first(year), first(year.saturating_add(1))) {
                    (Some(first), Some(end)) => (first, end),
                    // Only at the end of the calendar.
                    _ => (today, today.plus(1)),
                }
            }
            Self::Between(one, other) => (one.min(other), one.max(other).plus(1)),
        }
    }
}

/// What is done with the searches of before.
#[derive(Clone, PartialEq, Eq)]
pub enum RecentsAct {
    /// Tell them.
    Tell,
    /// Forget this one.
    Forget(String),
    /// Forget all.
    Clear,
}

impl fmt::Debug for RecentsAct {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Tell => "Tell",
            Self::Forget(_) => "Forget",
            Self::Clear => "Clear",
        })
    }
}

/// What a search found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventsFound {
    /// The [`CalendarCommand::Search`](super::CalendarCommand::Search) it answers.
    pub request: u64,
    /// What is still to come or going on, the soonest first.
    pub coming: Vec<FoundRow>,
    /// What is over, the latest first.
    pub earlier: Vec<FoundRow>,
    /// More was found than is here.
    pub is_cut_off: bool,
}

/// An event that was found, with the places of what matched. There may be none: its people or its text matched.
#[derive(Clone, PartialEq, Eq)]
pub struct FoundRow {
    /// The event; of a series the next one, or the last that is over.
    pub row: Row,
    /// The places in its title, as [`utf16_marks`] has them.
    pub title_marks: String,
    /// Those in the name of its place.
    pub place_marks: String,
}

impl fmt::Debug for FoundRow {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The marks would say how long the words are.
        fmt::Debug::fmt(&self.row, formatter)
    }
}

/// What the store is asked for.
pub(super) fn wanted(search: &EventSearch, here: &Here) -> my_mail_store::EventSearch {
    let today = here.today();
    let (first, end) = search.dates.days(today);
    my_mail_store::EventSearch {
        text: search.text.clone(),
        calendar: search.calendar,
        span: ViewSpan {
            from: here.wall.start_of(first),
            until: here.wall.start_of(end),
            first,
            end,
        },
        now: here.now,
        today,
        most: MOST,
    }
}

/// What is shown of it; `moves`: the events that are on their way to another calendar, or didn't get there.
pub(super) fn found(
    request: u64,
    text: &str,
    stored: &my_mail_store::EventsFound,
    (listed, moves): (&Listed, &[(EventId, Saving)]),
    here: &Here,
) -> EventsFound {
    let marks = Highlighter::of_words(text);
    let marked = |text: &str| utf16_marks(text, &marks.matches(Field::Subject, text));
    let rows = |rows: &[ViewRow]| -> Vec<FoundRow> {
        let rows = rows.iter().filter_map(|row| {
            let shown = stored_row(row, &[], listed, here)?;
            // On its way to another calendar, or didn't get there: said as the calendar says it.
            let on_its_way = moves.iter().find(|(event, _)| *event == row.event);
            Some(Row {
                saving: on_its_way.map_or(shown.saving, |(_, saving)| *saving),
                ..shown
            })
        });
        rows.map(|row| FoundRow {
            title_marks: marked(&row.title),
            place_marks: marked(&row.place.room),
            row,
        })
        .collect()
    };
    // The store has whole days as if everybody lived in London.
    let begins = |row: &FoundRow| -> Timestamp {
        match row.row.time {
            OccurrenceTime::Timed(from, _) => from,
            OccurrenceTime::AllDay(first, _) => here.wall.start_of(first),
        }
    };
    let (mut coming, mut earlier) = (rows(&stored.coming), rows(&stored.earlier));
    coming.sort_by_key(begins);
    earlier.sort_by_key(|row| Reverse(begins(row)));
    EventsFound {
        request,
        coming,
        earlier,
        is_cut_off: stored.is_cut_off,
    }
}

#[cfg(test)]
mod tests {
    use super::super::days::tests::day;
    use super::super::tests::shown::here;
    use super::*;

    #[test]
    fn the_days_are_those_the_filter_says() {
        let today = day(2026, 12, 22);
        let days = |dates: EventDates| dates.days(today);
        assert_eq!(
            days(EventDates::Any),
            (day(2025, 12, 22), day(2027, 12, 23))
        );
        assert_eq!(days(EventDates::Today), (today, day(2026, 12, 23)));
        assert_eq!(days(EventDates::Ahead(7)), (today, day(2026, 12, 29)));
        assert_eq!(days(EventDates::Ahead(0)), days(EventDates::Today));
        assert_eq!(
            days(EventDates::ThisYear),
            (day(2026, 1, 1), day(2027, 1, 1))
        );
        let both = (day(2026, 12, 1), day(2026, 12, 6));
        let last = day(2026, 12, 5);
        assert_eq!(days(EventDates::Between(both.0, last)), both);
        assert_eq!(days(EventDates::Between(last, both.0)), both);
    }

    #[test]
    fn a_day_is_one_of_the_users_clock() {
        let search = EventSearch {
            text: "planning".to_owned(),
            calendar: None,
            dates: EventDates::Today,
        };
        let here = here("2026-12-22T00:30");
        let wanted = wanted(&search, &here);
        assert_eq!(wanted.today, day(2026, 12, 22));
        assert_eq!(wanted.span.from, here.wall.start_of(day(2026, 12, 22)));
        assert_eq!(wanted.span.until, here.wall.start_of(day(2026, 12, 23)));
        assert!(!format!("{search:?}").contains("planning"));
        let forget = RecentsAct::Forget("planning".to_owned());
        assert_eq!(format!("{forget:?}"), "Forget");
    }
}
