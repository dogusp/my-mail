//! What the interface sends to and hears from the calendar.
//!
//! A view is one value: the days, what stands where, and the events once each. The interface keeps nothing of it and works
//! nothing out; it draws, and it writes days and times as the desktop does.
//!
//! Titles, places and names come from whoever wrote the event: untrusted, cleaned for one line. `Debug` shows none of them.

use std::fmt;

use my_mail_model::{
    AccountId, Answer, CalendarId, Day, EventId, OccurrenceKey, OccurrenceTime, ShowAs, Timestamp,
};

use super::days::{View, Wall, WallTime};
use super::layout::{Grid, MonthGrid, Room};
use super::look::Look;
use crate::agenda::{AccountTrouble, EventKey, Known, Phase, Place};

/// Which event, and which occurrence of a series.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Key {
    /// One of a calendar.
    Stored {
        /// The event, or the series.
        event: EventId,
        /// Which occurrence; `None` for a single event.
        occurrence: Option<OccurrenceKey>,
    },
    /// One of the agenda as it was kept before, until its calendar is read through. It can be looked at and not changed.
    Old(EventKey),
    /// One being written, which only this computer has, by its number.
    Draft(i64),
}

/// What the interface asks of the calendar's views.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum CalendarCommand {
    /// The calendar is on the screen, or shows something else now. Answered with [`CalendarEvent::Shown`], and again whenever
    /// something in it changes.
    Show {
        /// The number of this request, higher each time. What comes for an older one is dropped.
        request: u64,
        /// Which view.
        view: View,
        /// Around which day.
        day: Day,
        /// What has room.
        fits: Fits,
    },
    /// The calendar left the screen.
    Hide,
    /// The list of one day, over the month or at "+2". Answered with [`CalendarEvent::DayList`], and again whenever something
    /// in it changes. `None` closes it.
    ListDay {
        /// Which day.
        day: Option<Day>,
    },
    /// Read every calendar again now.
    Refresh,
}

/// What has room on the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fits {
    /// So many days beside each other.
    pub days: usize,
    /// So many events beside each other in a day.
    pub columns: u8,
    /// What a day of a month has room for.
    pub month: Room,
}

/// What the calendar tells.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum CalendarEvent {
    /// What the view shows.
    Shown(Box<ShownView>),
    /// What a day has.
    DayList(Box<DayList>),
}

impl CalendarEvent {
    /// The event's name without its contents, for logs.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Shown(_) => "Calendar.Shown",
            Self::DayList(_) => "Calendar.DayList",
        }
    }
}

/// What a view shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShownView {
    /// The [`CalendarCommand::Show`] it answers.
    pub request: u64,
    /// Which view.
    pub view: View,
    /// What stands in the view bar.
    pub title: Title,
    /// The number of the week, where the title has room for one and all days are of it.
    pub week: Option<u8>,
    /// The day to show for "Earlier".
    pub earlier: Day,
    /// The day to show for "Later".
    pub later: Day,
    /// The days, in order.
    pub days: Vec<ShownDay>,
    /// Every event of these days once: whole days first, then by the time they begin. The rest of this value names them by
    /// their place here.
    pub rows: Vec<Row>,
    /// Where they stand.
    pub body: ViewBody,
    /// The present, when it is on one of the days.
    pub now: Option<NowLine>,
    /// The second column of hours.
    pub second_clock: Option<SecondClock>,
    /// What the view is based on.
    pub known: Known,
    /// The accounts whose calendars are not as they are now.
    pub troubles: Vec<AccountTrouble>,
    /// Calendars of which these days are not on this computer yet, or not all of them. Nobody may say "Nothing this week"
    /// then.
    pub not_here: Vec<CalendarId>,
    /// A series has more occurrences than are shown.
    pub is_cut_off: bool,
}

/// The title of a view, without the words for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Title {
    /// "Tuesday 15 December 2026".
    Day(Day),
    /// "14–18 December 2026", its first and its last day.
    Days(Day, Day),
    /// "December 2026", by its first day.
    Month(Day),
    /// "Agenda", "From Tuesday 15 December".
    AgendaFrom(Day),
}

/// A day on the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShownDay {
    /// Which.
    pub day: Day,
    /// It is today.
    pub is_today: bool,
    /// One works on it.
    pub is_work_day: bool,
    /// It is of the month the view is about. Days of others stand in a month too.
    pub is_of_month: bool,
    /// The number of its week.
    pub week: u8,
    /// How many events it has, those among them that found no room.
    pub events: usize,
    /// How many of these last all day.
    pub all_day: usize,
}

/// Where the events of a view stand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewBody {
    /// Among the hours: a day, a work week or a week.
    Hours(Grid),
    /// In a month.
    Month(MonthGrid),
    /// In a list.
    Agenda(AgendaDays),
}

/// The days of the agenda. Today is always there, and the others when they have something.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AgendaDays {
    /// The days, in order.
    pub days: Vec<ListedDay>,
    /// How many of today's events with a time have begun: the line of the present is under them.
    pub begun: usize,
}

/// A day of a list, with its events as places in the rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedDay {
    /// Which.
    pub day: Day,
    /// What lasts all of it.
    pub all_day: Vec<usize>,
    /// The rest, in the order they begin.
    pub timed: Vec<usize>,
}

/// One day with everything it has, for "+3 more".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayList {
    /// The day.
    pub list: ListedDay,
    /// Its events.
    pub rows: Vec<Row>,
}

/// The line of the present.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NowLine {
    /// The day it is on, as a place in [`ShownView::days`].
    pub day: usize,
    /// Its minute since midnight.
    pub minute: u16,
    /// The present itself, to be written.
    pub at: Timestamp,
}

impl NowLine {
    /// The line of `now` among `days`; `None` when it is on none of them.
    #[must_use]
    pub fn on(days: &[Day], now: Timestamp, wall: &Wall) -> Option<Self> {
        let WallTime { day, minute } = wall.at(now);
        Some(Self {
            day: days.iter().position(|shown| *shown == day)?,
            minute,
            at: now,
        })
    }
}

/// A second column of hours.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecondClock {
    /// The zone of the first column, by its IANA name.
    pub here: String,
    /// The other one.
    pub there: String,
    /// What the clock there shows at each full hour here, on the first of the days.
    pub hours: Vec<WallTime>,
}

/// An event in a view.
#[derive(Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools, reason = "each is a sign of its own")]
pub struct Row {
    /// Which.
    pub key: Key,
    /// The account it is in.
    pub account: AccountId,
    /// The calendar it is in; `None` for one of the agenda as it was kept before.
    pub calendar: Option<CalendarId>,
    /// How that calendar looks.
    pub look: Look,
    /// The title; may be empty.
    pub title: String,
    /// Where it is.
    pub place: Place,
    /// When it is.
    pub time: OccurrenceTime,
    /// How the time is meant.
    pub meaning: Meaning,
    /// Whether it is over, going on or to come.
    pub phase: Phase,
    /// Whether the server has it as it is shown.
    pub saving: Saving,
    /// Only the user sees what it is.
    pub is_private: bool,
    /// It is one of a series.
    pub repeats: bool,
    /// Somebody else is in it.
    pub has_people: bool,
    /// "Join" is offered now.
    pub joins: bool,
    /// Nobody can say when it takes place after this day.
    pub is_first_only: bool,
    /// What it overlaps with, as places in the rows, the earliest first.
    pub overlaps: Vec<usize>,
}

impl fmt::Debug for Row {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Row")
            .field("key", &self.key)
            .field("time", &self.time)
            .field("meaning", &self.meaning)
            .field("phase", &self.phase)
            .field("saving", &self.saving)
            .finish_non_exhaustive()
    }
}

/// Whether the server has an event as it is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Saving {
    /// It has.
    Saved,
    /// A change is on its way: "Waiting to be saved."
    Waiting,
    /// The user has to decide something first.
    Asks,
    /// "Not saved."
    Failed,
}

/// How the time of an event is meant, which its form shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Meaning {
    /// Filled.
    Busy,
    /// Working somewhere else, and free to meet.
    Elsewhere,
    /// Stripes.
    Maybe,
    /// A dashed outline.
    NotAnswered,
    /// An outline.
    Free,
    /// Filled, with a sign.
    Away,
    /// Struck through.
    Cancelled,
    /// Dashed and grey: it is only on this computer.
    Draft,
}

impl Meaning {
    /// What an event of a calendar means. `answer` is the user's, `None` when they were not asked.
    #[must_use]
    pub const fn of(
        show_as: ShowAs,
        answer: Option<Answer>,
        is_tentative: bool,
        is_cancelled: bool,
    ) -> Self {
        if is_cancelled {
            return Self::Cancelled;
        }
        match (answer, show_as) {
            (Some(Answer::None), _) => Self::NotAnswered,
            (Some(Answer::Tentative), _) | (_, ShowAs::Tentative) => Self::Maybe,
            _ if is_tentative => Self::Maybe,
            (_, ShowAs::Free) => Self::Free,
            (_, ShowAs::Away) => Self::Away,
            (_, ShowAs::Elsewhere) => Self::Elsewhere,
            (_, ShowAs::Busy) => Self::Busy,
        }
    }

    /// Whether it takes the user's time, so that another event at the same time overlaps with it.
    #[must_use]
    pub const fn takes_time(self) -> bool {
        matches!(
            self,
            Self::Busy | Self::Maybe | Self::NotAnswered | Self::Away | Self::Draft
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::days::tests::{day, time, wall};
    use super::*;

    #[test]
    fn the_present_is_on_its_day() {
        let (berlin, tuesday) = (wall("Europe/Berlin"), day(2026, 12, 15));
        let at = berlin.moment(time(tuesday, 9, 48));
        let line = NowLine {
            day: 1,
            minute: 588,
            at,
        };
        let days = [tuesday.plus(-1), tuesday];
        assert_eq!(NowLine::on(&days, at, &berlin), Some(line));
        assert_eq!(NowLine::on(&days[..1], at, &berlin), None);
    }

    #[test]
    fn the_form_says_the_most_important_thing() {
        use Answer::{Accepted, Declined, None as Nothing, Tentative};
        for (show_as, answer, is_tentative, is_cancelled, meaning) in [
            (ShowAs::Busy, None, false, false, Meaning::Busy),
            (ShowAs::Busy, Some(Accepted), false, false, Meaning::Busy),
            (ShowAs::Free, None, false, false, Meaning::Free),
            (ShowAs::Away, None, false, false, Meaning::Away),
            (ShowAs::Elsewhere, None, false, false, Meaning::Elsewhere),
            (ShowAs::Tentative, None, false, false, Meaning::Maybe),
            (ShowAs::Free, Some(Tentative), false, false, Meaning::Maybe),
            (ShowAs::Busy, None, true, false, Meaning::Maybe),
            // Microsoft shows an invitation without an answer as "tentative".
            (
                ShowAs::Tentative,
                Some(Nothing),
                true,
                false,
                Meaning::NotAnswered,
            ),
            (ShowAs::Busy, Some(Nothing), false, true, Meaning::Cancelled),
            (ShowAs::Busy, Some(Declined), false, false, Meaning::Busy),
        ] {
            assert_eq!(
                Meaning::of(show_as, answer, is_tentative, is_cancelled),
                meaning
            );
        }
        assert!(Meaning::NotAnswered.takes_time() && Meaning::Draft.takes_time());
        assert!(!Meaning::Free.takes_time() && !Meaning::Elsewhere.takes_time());
        assert!(!Meaning::Cancelled.takes_time());
    }

    #[test]
    fn a_log_shows_no_words() {
        let row = Row {
            key: Key::Draft(1),
            account: AccountId::random(),
            calendar: None,
            look: Look {
                swatch: 0,
                shape: super::super::look::Shape::Square,
            },
            title: "Dinner with Ben".to_owned(),
            place: Place {
                room: "Ben's house".to_owned(),
                online: None,
            },
            time: OccurrenceTime::AllDay(Day::EPOCH, Day::EPOCH.plus(1)),
            meaning: Meaning::Draft,
            phase: Phase::Ahead,
            saving: Saving::Saved,
            is_private: false,
            repeats: false,
            has_people: false,
            joins: false,
            is_first_only: false,
            overlaps: Vec::new(),
        };
        let shown = format!("{row:?}");
        assert!(!shown.contains("Ben"), "{shown}");
        let list = CalendarEvent::DayList(Box::new(DayList {
            list: ListedDay {
                day: Day::EPOCH,
                all_day: vec![0],
                timed: Vec::new(),
            },
            rows: vec![row],
        }));
        assert_eq!(list.kind(), "Calendar.DayList");
        assert!(!format!("{list:?}").contains("Ben"));
    }
}
