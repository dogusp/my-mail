//! The calendar (`docs/DESIGN.md` §3.27 to §3.31): what its views show, and what can be done with an event.
//!
//! **The hub** ([`hub`]) is one task for all accounts. It says to the engines what the user looks at, reads the open view from the
//! store when they say that something changed, and tells the interface when it is not what was told last. Beside it:
//!
//! - **the clients** ([`clients`]) and **the engines** ([`engines`]) of the accounts, begun and ended with them;
//! - **what there is of a meeting a mail is about** ([`by_mail`]), for the reading pane's cards;
//! - **where the calendars are** ([`places`]), so that nobody works with an old server while an account gets another;
//! - **what a view shows** ([`shown`]), out of what the store has;
//! - **what is chosen in it** ([`chosen`]);
//! - **the mails to guests** ([`mails`]) whose calendar server doesn't tell them;
//! - **the next meeting and the reminders** ([`ahead`]), whether the calendar is on the screen or not.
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
//! - **an event while it is written** ([`form`]), its files ([`files`]), and what keeps it from being sent;
//! - **when everybody can** ([`free`]), and the places used before;
//! - **what can be done with an event** ([`allowed`]) and **who hears of it** ([`telling`]);
//! - **what can be done with the calendars themselves**, and the small month ([`pane`]);
//! - **what counts for the user's week and hours** ([`preferences`]);
//! - **looking for events** ([`search`]);
//! - **opening a colleague's calendar** ([`shared`]);
//! - **the values** the interface sends and receives ([`view`]) and **how calendars look** ([`look`]).
//!
//! The words for days and times are the interface's, which knows how the desktop writes them; so nothing here is a sentence.

mod acting;
mod ahead;
mod allowed;
pub(crate) mod by_mail;
mod chosen;
pub(crate) mod clients;
mod clocks;
mod days;
mod details;
mod drag;
mod engines;
mod files;
mod form;
mod free;
mod hub;
mod keys;
mod layout;
mod look;
mod mails;
mod pane;
pub(crate) mod places;
mod preferences;
mod search;
mod shared;
mod shown;
mod telling;
mod typed;
mod view;
mod waiting;

use std::path::PathBuf;
use std::sync::Arc;

use jiff::tz::TimeZone;
use my_mail_model::{AccountId, Timestamp};
use my_mail_store::Store;
use my_mail_sync::{CalendarConfig, Connectivity};
use tokio::sync::{mpsc, oneshot, watch};

use self::places::Places;
use crate::accounts::tokens::Mailboxes;
use crate::agenda::Known;
use crate::agenda::clock::Clock;
use crate::driver::Work;
use crate::event::EventSink;
use crate::mail::Mailbox;
use crate::mail::clients::Clients;
use crate::protection::Protects;
use crate::reading::{self, Desktop};
use crate::{Event, Settings, writing};

pub use crate::protection::Marked;
pub use crate::settings::{CalendarChange, CalendarSettings, REMINDERS, ZoneName};
pub use acting::{Act, Agreed, Cannot, Question, Shift, Which};
pub use ahead::{
    Card, CardContent, CardMeeting, MissedReminder, RemindAct, Reminder, Snooze, SnoozeBy,
};
pub(crate) use ahead::{Note, Ringing};
pub use allowed::{Allowed, Deletes, Edits, Facts, Moves, NotNow, Times, allowed};
pub use chosen::half_hours;
pub use clocks::ClockChange;
pub use days::{Direction, Stretch, View, Wall, WallTime, WorkHours, WorkWeek, week_number};
pub use details::{After, AfterCut, CutMeeting, Details, Looked, Overlap};
pub use drag::{
    Nudge, Overlapped, Pull, Step, nudged, on_own_clock, on_the_wall, overlapping, pulled,
    series_nudged, series_pulled, series_time,
};
pub use files::{FileAct, FormFile, is_program, link_host};
pub use form::{
    Elsewhere, FormAct, FormEnd, FormFields, FormOffers, FormProblem, FormValue, Keeping, Paths,
    ShownForm, ShownWords, WordsStand, WrittenEvent, moments,
};
pub use free::{FreeTimes, NotFree, NotFreeThen, PersonsTimes, Taken, Verdict, matching_places};
pub use keys::{
    Cursor, Hours, On, Press, Went, found, landed, pressed, pressed_in_month, stretched,
};
pub use layout::{
    Bar, Block, DayCounts, Grid, GridDay, HALF_HOUR, MARKS, MOST_BARS, MOST_COLUMNS, MonthCell,
    MonthGrid, MonthWeek, More, Room, grid, month,
};
pub use look::{Look, SHAPES, SWATCHES, Shape, looks, nearest_swatch};
pub use my_mail_model::{
    Answer, AttendeeKind, CalendarRights, Changeable, ClaimedAddress, Clock as EventClock,
    CutLosses, CutPart, CutSince, DisplayName, EventCall, EventDraft, EventField, EventFile,
    EventId, EventKind, EventRecord, EventSeen, EventTime, EventWish, EventWork, FileAt, FilesWish,
    Invitations, Invited, Invitee, ItemChangeId, LinkLoss, LocalTime, LostAnswer, LostChange,
    MeetingService, MoveCall, MoveLosses, MoveMails, NewEventFile, NewItemKey, OccurrenceKey,
    Online, PlaceName, Privacy, Reminder as EventReminder, ReminderAt, Reminders, RemoteId,
    RepeatEnd, RepeatOn, RepeatProblem, RepeatRule, Repeats, Reply, ShowAs, SinceCut, Telling,
    TellingChoice, Told, Weekday as RepeatDay, Weekdays, WhichWeek, WholeLosses,
};
pub use my_mail_provider::calendar::Colleague;
pub use my_mail_store::{
    CalendarContents, ItemCall, MissingMeetings, NextEvent, SeriesInPart, ToldGuests, UsedPlace,
};
pub use my_mail_sync::WhyNot;
pub use pane::{Goes, ListAct, ListAnswer, ListCannot, Offers, Removal};
pub use preferences::Preferences;
pub use search::{EventDates, EventSearch, EventsFound, FoundRow, RecentsAct};
pub use shared::{OpenedCalendar, SharedAct, SharedAnswer, SharedCannot, SharingAccount};
pub use telling::{Tell, hears_of, telling};
pub use typed::{Quick, day_named, read_title};
pub use view::{
    AccountStatus, AgendaDays, By, CalendarCommand, CalendarEvent, CalendarsStatus, DayList, Fits,
    Goal, Key, ListedCalendar, ListedDay, Meaning, NowLine, Pointed, Row, Saving, SecondClock,
    ShownDay, ShownView, Title, ViewBody,
};
pub use waiting::{Asks, Decision, Deed, MovePlace, Moving, Stands, WaitingChange};

/// What the hub is told.
#[derive(Debug)]
pub(crate) enum Input {
    /// A command from the interface.
    Command(CalendarCommand),
    /// A mail about a meeting came into this account.
    MeetingMail(AccountId),
    /// An import stored changes of this account.
    Imported(AccountId),
    /// Who shows the invitations in mail, and who sends the answers to them: they hear when a calendar changed. Told once, at the start.
    Mails {
        reading: mpsc::UnboundedSender<reading::Input>,
        writing: mpsc::UnboundedSender<writing::Input>,
    },
    /// The window came to the front.
    Looked,
    /// The writing hub hears here: it sends the mails to guests.
    Writer(mpsc::UnboundedSender<writing::Input>),
    /// Such mails were sent, thrown away, or taken back.
    Mailed,
    /// Stop, then answer. The store may be closed after that.
    Shutdown(oneshot::Sender<()>),
}

/// The hub, before it runs.
pub(crate) struct Opened {
    /// Where commands, news and the shutdown go.
    pub(crate) inputs: mpsc::UnboundedSender<Input>,
    /// What the desktop's notifications show of the reminders.
    pub(crate) notes: mpsc::UnboundedReceiver<Note>,
    /// The hub, to be run.
    pub(crate) run: Work,
}

/// What the hub works with.
pub(crate) struct Parts<M, D, C> {
    pub(crate) store: Store,
    /// The mail's, for the calendars that are where the mail is.
    pub(crate) clients: Clients<M>,
    pub(crate) mailboxes: watch::Receiver<Mailboxes<M>>,
    pub(crate) places: Places,
    pub(crate) network: watch::Receiver<Connectivity>,
    pub(crate) settings: watch::Receiver<Settings>,
    pub(crate) config: CalendarConfig,
    /// Where copies of files go that are opened; `None` for my-mail's own folder.
    pub(crate) cache: Option<PathBuf>,
    /// What opens the links of meetings.
    pub(crate) desktop: D,
    pub(crate) clock: C,
    /// Knows to whom the user always encrypts; only tests are without it.
    pub(crate) protects: Option<Arc<dyn Protects>>,
    pub(crate) events: EventSink,
}

/// Makes the hub.
pub(crate) fn open<M: Mailbox, D: Desktop, C: Clock>(parts: Parts<M, D, C>) -> Opened {
    let (inputs, receiver) = mpsc::unbounded_channel();
    let (writer, notes) = mpsc::unbounded_channel();
    Opened {
        inputs,
        notes,
        run: Box::pin(hub::run(parts, writer, receiver)),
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
            has_week_numbers: true,
            second: None,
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
