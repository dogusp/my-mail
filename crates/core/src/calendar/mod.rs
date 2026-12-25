//! The calendar (`docs/DESIGN.md` §3.27 to §3.31): what its views show, and what can be done with an event.
//!
//! Everything here is pure: the time, the time zone and the week come in as values, so that midnight, the days of 23 and of
//! 25 hours and another time zone are values in the tests.
//!
//! - **the wall clock and the days of a view** ([`days`]);
//! - **where everything stands** ([`layout`]): bars, columns, lines and what has no room, in minutes and places, never pixels;
//! - **dragging** ([`drag`]), with the pointer and with the keys;
//! - **where the keys go** ([`keys`]) from one stop to the next;
//! - **days and times in what is typed** ([`typed`]);
//! - **what can be done with an event** ([`allowed`]) and **who hears of it** ([`telling`]);
//! - **the values** the interface sends and receives ([`view`]) and **how calendars look** ([`look`]).
//!
//! The words for days and times are the interface's, which knows how the desktop writes them; so nothing here is a sentence.

mod allowed;
mod days;
mod drag;
mod keys;
mod layout;
mod look;
mod telling;
mod typed;
mod view;

pub use allowed::{Allowed, Deletes, Edits, Facts, Moves, NotNow, Times, allowed};
pub use days::{Direction, Stretch, View, Wall, WallTime, WorkWeek, week_number};
pub use drag::{
    Nudge, Pull, Step, nudged, on_own_clock, overlapping, pulled, series_nudged, series_pulled,
    series_time,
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
    AgendaDays, CalendarCommand, CalendarEvent, DayList, Fits, Key, ListedDay, Meaning, NowLine,
    Row, Saving, SecondClock, ShownDay, ShownView, Title, ViewBody,
};
