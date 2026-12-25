//! The calendar (`docs/DESIGN.md` §3.27 to §3.31): what its views show, and what can be done with an event.
//!
//! **The hub** ([`hub`]) is one task for all accounts. It says to the engines what the user looks at, reads the open view from the
//! store when they say that something changed, and tells the interface when it is not what was told last. Beside it:
//!
//! - **the clients** ([`clients`]) and **the engines** ([`engines`]) of the accounts, begun and ended with them;
//! - **where the calendars are** ([`places`]), so that nobody works with an old server while an account gets another;
//! - **what a view shows** ([`shown`]), out of what the store has;
//! - **what is chosen in it** ([`chosen`]).
//!
//! The rest is pure: the time, the time zone and the week come in as values, so that midnight, the days of 23 and of
//! 25 hours and another time zone are values in the tests.
//!
//! - **the wall clock and the days of a view** ([`days`]);
//! - **where everything stands** ([`layout`]): bars, columns, lines and what has no room, in minutes and places, never pixels;
//! - **the days the clocks change** ([`clocks`]);
//! - **dragging** ([`drag`]), with the pointer and with the keys;
//! - **where the keys go** ([`keys`]) from one stop to the next;
//! - **days and times in what is typed** ([`typed`]);
//! - **what can be done with an event** ([`allowed`]) and **who hears of it** ([`telling`]);
//! - **the values** the interface sends and receives ([`view`]) and **how calendars look** ([`look`]).
//!
//! The words for days and times are the interface's, which knows how the desktop writes them; so nothing here is a sentence.

mod allowed;
mod chosen;
pub(crate) mod clients;
mod clocks;
mod days;
mod drag;
mod engines;
mod hub;
mod keys;
mod layout;
mod look;
pub(crate) mod places;
mod shown;
mod telling;
mod typed;
mod view;

use jiff::tz::TimeZone;
use my_mail_model::{AccountId, Timestamp};
use my_mail_store::Store;
use my_mail_sync::{CalendarConfig, Connectivity};
use tokio::sync::{mpsc, oneshot, watch};

use self::places::Places;
use crate::Event;
use crate::accounts::tokens::Mailboxes;
use crate::agenda::Known;
use crate::agenda::clock::Clock;
use crate::driver::Work;
use crate::event::EventSink;
use crate::mail::Mailbox;
use crate::mail::clients::Clients;

pub use allowed::{Allowed, Deletes, Edits, Facts, Moves, NotNow, Times, allowed};
pub use clocks::ClockChange;
pub use days::{Direction, Stretch, View, Wall, WallTime, WorkHours, WorkWeek, week_number};
pub use drag::{
    Nudge, Overlapped, Pull, Step, nudged, on_own_clock, overlapping, pulled, series_nudged,
    series_pulled, series_time,
};
pub use keys::{
    Cursor, Hours, On, Press, Went, found, landed, pressed, pressed_in_month, stretched,
};
pub use layout::{
    Bar, Block, DayCounts, Grid, GridDay, HALF_HOUR, MARKS, MOST_BARS, MOST_COLUMNS, MonthCell,
    MonthGrid, MonthWeek, More, Room, grid, month,
};
pub use look::{Look, SHAPES, SWATCHES, Shape, looks, nearest_swatch};
pub use telling::{Tell, hears_of, telling};
pub use typed::{Quick, day_named, read_title};
pub use view::{
    AgendaDays, By, CalendarCommand, CalendarEvent, DayList, Fits, Goal, Key, ListedCalendar,
    ListedDay, Meaning, NowLine, Pointed, Row, Saving, SecondClock, ShownDay, ShownView, Title,
    ViewBody,
};

/// What the hub is told.
#[derive(Debug)]
pub(crate) enum Input {
    /// A command from the interface.
    Command(CalendarCommand),
    /// A mail about a meeting came into this account.
    MeetingMail(AccountId),
    /// The window came to the front.
    Looked,
    /// Stop, then answer. The store may be closed after that.
    Shutdown(oneshot::Sender<()>),
}

/// The hub, before it runs.
pub(crate) struct Opened {
    /// Where commands, news and the shutdown go.
    pub(crate) inputs: mpsc::UnboundedSender<Input>,
    /// The hub, to be run.
    pub(crate) run: Work,
}

/// What the hub works with.
pub(crate) struct Parts<M, C> {
    pub(crate) store: Store,
    /// The mail's, for the calendars that are where the mail is.
    pub(crate) clients: Clients<M>,
    pub(crate) mailboxes: watch::Receiver<Mailboxes<M>>,
    pub(crate) places: Places,
    pub(crate) network: watch::Receiver<Connectivity>,
    pub(crate) config: CalendarConfig,
    /// How the user's week is.
    pub(crate) week: WorkWeek,
    /// When they work.
    pub(crate) work: WorkHours,
    pub(crate) clock: C,
    pub(crate) events: EventSink,
}

/// Makes the hub.
pub(crate) fn open<M: Mailbox, C: Clock>(parts: Parts<M, C>) -> Opened {
    let (inputs, receiver) = mpsc::unbounded_channel();
    Opened {
        inputs,
        run: Box::pin(hub::run(parts, receiver)),
    }
}

/// Answers `command` in a core that has no calendars.
pub(crate) fn answer_without_mail(command: &CalendarCommand, events: &EventSink) {
    if let CalendarCommand::Show {
        request,
        view,
        goal,
        fits,
    } = command
    {
        let here = shown::Here {
            now: Timestamp::now(),
            wall: Wall::new(TimeZone::system()),
            week: WorkWeek::default(),
            work: WorkHours::default(),
        };
        let day = match goal {
            Goal::Day(day) => *day,
            Goal::Today | Goal::Here | Goal::Go { .. } => here.today(),
        };
        let asked = shown::Asked {
            request: *request,
            stretch: Stretch::new(*view, day, fits.days, &here.week),
            fits: *fits,
        };
        let shown = shown::empty(&asked, Known::NoCalendar, &here);
        events.emit(Event::Calendar(CalendarEvent::Shown(Box::new(shown))));
    }
}

#[cfg(test)]
mod tests;
