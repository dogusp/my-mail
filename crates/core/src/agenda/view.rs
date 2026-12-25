//! What the interface sends to and hears from the agenda (`docs/ARCHITECTURE.md` §9.9).
//!
//! Titles, places and names come from whoever sent an invitation: untrusted, cleaned for one line.
//! `Debug` shows none of them, and no link.

use std::fmt;

use my_mail_model::{AccountId, Day, Mailbox, MeetingService, ServerId, Timestamp};
use my_mail_store::{CalendarAnswer, CalendarTime};
use serde::{Deserialize, Serialize};

use crate::ParentWindow;

/// Which event of which account.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EventKey {
    /// The account.
    pub account: AccountId,
    /// The server's id of the event.
    pub event: ServerId,
}

/// What the interface asks of the agenda.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum AgendaCommand {
    /// Tell everything again: answered with [`AgendaEvent::Agenda`] and [`AgendaEvent::Card`], and
    /// [`AgendaEvent::Details`] when some are open.
    Query,
    /// The agenda came on the screen, or left it. While it is there, [`AgendaEvent::Now`] comes
    /// every minute, for the line at the present time.
    Show {
        /// Whether it is on the screen.
        shown: bool,
    },
    /// Read every calendar again now ("Try again", "Sync now").
    Refresh,
    /// Show the details of an event, in place of those open. Answered with
    /// [`AgendaEvent::Details`], or [`AgendaEvent::DetailsGone`].
    OpenDetails {
        /// The event.
        event: EventKey,
    },
    /// No details are shown any more.
    CloseDetails,
    /// Join the meeting: its link is opened in the browser, which hands it to the meeting's
    /// application if there is one.
    Join {
        /// The event.
        event: EventKey,
        /// The window it is opened for.
        window: ParentWindow,
    },
    /// Open the event in Outlook on the web.
    OpenInBrowser {
        /// The event.
        event: EventKey,
        /// The window it is opened for.
        window: ParentWindow,
    },
}

/// What the agenda tells.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum AgendaEvent {
    /// Today and the next 7 days, whenever something in them changed: also by itself, when a
    /// meeting begins or ends, when "Join" appears, and at midnight.
    Agenda(Agenda),
    /// The card under the folders, whenever it says something else.
    Card(Card),
    /// The details that are open, first and whenever they changed.
    Details(Box<EventDetails>),
    /// The event whose details were asked for or open is not in the calendar any more, or was
    /// cancelled or declined.
    DetailsGone {
        /// The event.
        event: EventKey,
    },
    /// The present minute, while the agenda is shown.
    Now(Timestamp),
    /// The browser could not be opened.
    LinkFailed {
        /// The event.
        event: EventKey,
        /// The link, so that it can be copied.
        link: LinkText,
    },
}

impl AgendaEvent {
    /// The event's name without its contents, for logs.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Agenda(_) => "Agenda.Agenda",
            Self::Card(_) => "Agenda.Card",
            Self::Details(_) => "Agenda.Details",
            Self::DetailsGone { .. } => "Agenda.DetailsGone",
            Self::Now(_) => "Agenda.Now",
            Self::LinkFailed { .. } => "Agenda.LinkFailed",
        }
    }
}

/// A web address, which `Debug` does not show: a meeting's link lets anybody in.
#[derive(Clone, PartialEq, Eq)]
pub struct LinkText(pub String);

impl fmt::Debug for LinkText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("LinkText(<redacted>)")
    }
}

/// Today and the next 7 days, of every account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agenda {
    /// What it is based on. With [`Known::Loading`], [`Known::Unavailable`] and
    /// [`Known::NoCalendar`] there is nothing in it.
    pub known: Known,
    /// The accounts whose calendars are not in it, or not as they are now.
    pub troubles: Vec<AccountTrouble>,
    /// Today first, also when there is nothing, then the days that have something.
    pub days: Vec<AgendaDay>,
    /// How many of today's rows with a time have begun: the line at the present time is under them.
    pub begun: usize,
    /// How many meetings today has in all, those over among them, without what lasts all day.
    pub meetings_today: usize,
    /// The first meeting to begin from now on, today or later, for "The next meeting is …".
    pub upcoming: Option<Upcoming>,
}

/// What is known of the calendars.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Known {
    /// Nothing is on this computer yet; it is being read.
    Loading,
    /// The days as they are.
    Current,
    /// The days as they were read last.
    AsOf {
        /// When that was.
        read_at: Timestamp,
        /// It is for want of a connection.
        offline: bool,
    },
    /// Nothing is on this computer, and it could not be read.
    Unavailable {
        /// It is for want of a connection.
        offline: bool,
    },
    /// No account has a calendar that can be read, or there is no account.
    NoCalendar,
}

/// Why an account's calendar is not there, or not as it is now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccountTrouble {
    /// The account.
    pub account: AccountId,
    /// Why.
    pub trouble: Trouble,
}

/// What keeps a calendar from being read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Trouble {
    /// There is no connection.
    Offline,
    /// The account has to be signed in again.
    SignInAgain,
    /// The keyring is locked; a refresh asks for it again.
    KeyringLocked,
    /// The account has no calendar, or may not read it. No reason to alarm anybody.
    NoCalendar,
    /// The user's organisation does not allow what my-mail asked for. It is not tried again by itself.
    Forbidden,
    /// Microsoft asks to wait, fails, or answers something that makes no sense.
    NoAnswer,
}

/// A day of the agenda.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgendaDay {
    /// Which.
    pub day: Day,
    /// How many days after today: 0 is "Today", 1 "Tomorrow".
    pub ahead: u8,
    /// What lasts all day, on top.
    pub all_day: Vec<AgendaRow>,
    /// The rest in the order of its start.
    pub timed: Vec<AgendaRow>,
}

/// An event on a day.
#[derive(Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
pub struct AgendaRow {
    /// Which.
    pub id: EventKey,
    /// The title; may be empty.
    pub title: String,
    /// When it is, as a whole.
    pub time: CalendarTime,
    /// It began on an earlier day.
    pub from_earlier: bool,
    /// It goes on after this day.
    pub goes_on: bool,
    /// Where it is.
    pub place: Place,
    /// Whether it is over, going on or to come.
    pub phase: Phase,
    /// Show "Join": it can be joined online, and it starts within 15 minutes or goes on.
    pub join: bool,
    /// The titles of the meetings it overlaps with, the earliest first.
    pub overlaps: Vec<String>,
    /// The user's answer.
    pub answer: CalendarAnswer,
    /// The user marked it as private.
    pub private: bool,
}

impl fmt::Debug for AgendaRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgendaRow")
            .field("id", &self.id)
            .field("time", &self.time)
            .field("phase", &self.phase)
            .field("join", &self.join)
            .field("overlaps", &self.overlaps.len())
            .field("answer", &self.answer)
            .finish_non_exhaustive()
    }
}

/// Where a meeting is. `Debug` does not show the room.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Place {
    /// The room, or whatever the organiser wrote; empty when there is none, or when it only said
    /// that the meeting is online.
    pub room: String,
    /// The service it can be joined with.
    pub online: Option<MeetingService>,
}

impl fmt::Debug for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Place")
            .field("room", &!self.room.is_empty())
            .field("online", &self.online)
            .finish()
    }
}

/// Where an event is in time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Phase {
    /// It is over.
    Past,
    /// It goes on now.
    Now,
    /// It is to come.
    Ahead,
}

/// A meeting to come.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upcoming {
    /// Which.
    pub id: EventKey,
    /// Its start.
    pub start: Timestamp,
    /// How many days after today that is.
    pub ahead: u8,
}

/// The next-meeting card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    /// What it says.
    pub content: CardContent,
    /// When it was read, if it may not be so any more.
    pub as_of: Option<AsOf>,
}

/// How old what is shown is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AsOf {
    /// When it was read.
    pub read_at: Timestamp,
    /// There is no connection.
    pub offline: bool,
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
        id: EventKey,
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
    pub id: EventKey,
    /// The title; may be empty.
    pub title: String,
    /// Its start.
    pub start: Timestamp,
    /// Its end.
    pub end: Timestamp,
    /// "in 12 min", "ends in 9 min" or a time.
    pub countdown: Countdown,
    /// Where it is; "Join" is there when it is online.
    pub place: Place,
    /// The title of a meeting it overlaps with that is not over: the next to begin, else one that
    /// goes on.
    pub overlaps: Option<String>,
}

impl fmt::Debug for CardMeeting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CardMeeting")
            .field("id", &self.id)
            .field("countdown", &self.countdown)
            .field("place", &self.place)
            .field("overlaps", &self.overlaps.is_some())
            .finish_non_exhaustive()
    }
}

/// How far a meeting is: in minutes (1 to 59) when that is under an hour, else as a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Countdown {
    /// "in 12 min".
    StartsIn(u8),
    /// It starts at its time.
    StartsAt,
    /// It goes on: "ends in 9 min".
    EndsIn(u8),
    /// It goes on until its time.
    EndsAt,
    /// It is over.
    Over,
}

/// The details of an event. `Debug` shows no words of it.
#[derive(Clone, PartialEq, Eq)]
pub struct EventDetails {
    /// Which.
    pub id: EventKey,
    /// The title; may be empty.
    pub title: String,
    /// When it is.
    pub time: CalendarTime,
    /// How far it is; `None` for what lasts all day.
    pub countdown: Option<Countdown>,
    /// Where it is.
    pub place: Place,
    /// The link to join it, for "Join" and "Copy the link".
    pub join_link: Option<LinkText>,
    /// Whether it can be opened in Outlook on the web.
    pub in_browser: bool,
    /// Whether and how it repeats.
    pub repeats: Repeats,
    /// Who organises it.
    pub organiser: Option<Mailbox>,
    /// Everybody in it: the organiser first, then the user, then the others as they were invited.
    /// Empty for an appointment of the user's own.
    pub people: Vec<Participant>,
    /// The first words of its description; may be empty.
    pub preview: String,
    /// The user's answer.
    pub answer: CalendarAnswer,
    /// The user marked it as private.
    pub private: bool,
}

impl fmt::Debug for EventDetails {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EventDetails")
            .field("id", &self.id)
            .field("time", &self.time)
            .field("countdown", &self.countdown)
            .field("place", &self.place)
            .field("repeats", &self.repeats)
            .field("people", &self.people.len())
            .field("answer", &self.answer)
            .finish_non_exhaustive()
    }
}

/// Somebody in a meeting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Participant {
    /// Who.
    pub mailbox: Mailbox,
    /// It is the user.
    pub you: bool,
    /// The meeting goes on without them.
    pub optional: bool,
    /// The answer; `None` when this calendar does not tell it, which is not the same as no answer.
    pub answer: Option<CalendarAnswer>,
}

/// Whether and how an event repeats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Repeats {
    /// It does not.
    No,
    /// It is one of a series; how that repeats is not known (yet).
    Yes,
    /// Like this.
    Pattern(RepeatPattern),
}

/// How a series repeats. Days of the week are 0 for Monday to 6 for Sunday, in that order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepeatPattern {
    /// Every `every` days.
    Daily {
        /// 1 or more.
        every: u32,
    },
    /// On `days` of every `every` weeks.
    Weekly {
        /// 1 or more.
        every: u32,
        /// At least one.
        days: Vec<u8>,
    },
    /// On a day of every `every` months.
    Monthly {
        /// 1 or more.
        every: u32,
        /// Which.
        on: MonthDay,
    },
    /// On a day of a month, every `every` years.
    Yearly {
        /// 1 or more.
        every: u32,
        /// The month, 1 to 12.
        month: u8,
        /// Which day of it.
        on: MonthDay,
    },
}

/// A day of a month.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonthDay {
    /// The day with this number, 1 to 31.
    Number(u8),
    /// The first (1) to fourth (4) or the last (5) of these days of the week.
    Weekday {
        /// 1 to 5.
        week: u8,
        /// At least one.
        days: Vec<u8>,
    },
}
