//! The words calendars are spoken of in, whoever keeps them: what Microsoft, Google and `CalDAV` servers agree on.
//!
//! An occurrence of a series is named by the time it was first planned for ([`OccurrenceKey`]), never by an id of the
//! server: a `CalDAV` server has none, and the others say the time too.

use std::fmt;
use std::str::FromStr;

use crate::{Day, ItemVersion, RemoteId, Timestamp};

/// Seconds in a day.
const DAY: u32 = 86_400;

/// A time as a clock on the wall shows it, to the second, in the years 1 to 9999.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LocalTime {
    day: Day,
    second: u32,
}

impl LocalTime {
    /// The time on `day`. `None` when no clock shows it (24 o'clock, the 60th second).
    #[must_use]
    pub fn new(day: Day, hour: u8, minute: u8, second: u8) -> Option<Self> {
        (hour < 24 && minute < 60 && second < 60).then(|| Self {
            day,
            second: u32::from(hour) * 3600 + u32::from(minute) * 60 + u32::from(second),
        })
    }

    /// What a clock in UTC shows at `at`, without the parts of a second. `None` outside the years 1 to 9999.
    #[must_use]
    pub fn in_utc(at: Timestamp) -> Option<Self> {
        let seconds = at.unix_millis().div_euclid(1000);
        Some(Self {
            day: Day::from_epoch_days(seconds.div_euclid(i64::from(DAY)))?,
            second: u32::try_from(seconds.rem_euclid(i64::from(DAY))).ok()?,
        })
    }

    /// The moment a clock in UTC shows this.
    #[must_use]
    pub fn as_utc(self) -> Timestamp {
        let seconds = i64::from(self.day.epoch_days()) * i64::from(DAY) + i64::from(self.second);
        Timestamp::from_unix_millis(seconds * 1000)
    }

    /// The same time on another day.
    #[must_use]
    pub const fn on(self, day: Day) -> Self {
        Self { day, ..self }
    }

    /// Its day.
    #[must_use]
    pub const fn day(self) -> Day {
        self.day
    }

    /// How many seconds the clock shows since midnight.
    #[must_use]
    pub const fn second_of_day(self) -> u32 {
        self.second
    }
}

impl fmt::Display for LocalTime {
    /// `20261215T094800`.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (hour, minute, second) = (self.second / 3600, self.second / 60 % 60, self.second % 60);
        write!(
            formatter,
            "{}T{hour:02}{minute:02}{second:02}",
            Digits(self.day)
        )
    }
}

impl fmt::Debug for LocalTime {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "LocalTime({self})")
    }
}

/// A day as `20261215`.
struct Digits(Day);

impl fmt::Display for Digits {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (year, month, day) = self.0.date();
        write!(formatter, "{year:04}{month:02}{day:02}")
    }
}

/// Whose clock a time is on.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Clock {
    /// UTC.
    Utc,
    /// That of a zone, by its IANA name.
    Zone(String),
    /// Whichever one has at hand ("floating"): nine o'clock wherever one is. Only `CalDAV` has it.
    Floating,
}

/// When an event is.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum EventTime {
    /// From one time to another. The two can be on different clocks.
    Timed {
        /// The start.
        start: (LocalTime, Clock),
        /// The end.
        end: (LocalTime, Clock),
    },
    /// On whole days, which are days and never moments.
    AllDay {
        /// The first day.
        first: Day,
        /// The day after the last.
        until: Day,
    },
}

/// Which occurrence of a series: when it was planned before anybody moved it. As text it is what `RECURRENCE-ID` holds,
/// `20261215`, `20261215T084800Z` or `20261215T094800`, and that is how it is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OccurrenceKey {
    /// One of whole days.
    Day(Day),
    /// One of a series on a floating clock.
    Floating(LocalTime),
    /// Any other, as a clock in UTC shows it.
    Utc(LocalTime),
}

impl OccurrenceKey {
    /// The occurrence planned for `at`. `None` outside the years 1 to 9999.
    #[must_use]
    pub fn at(at: Timestamp) -> Option<Self> {
        LocalTime::in_utc(at).map(Self::Utc)
    }
}

impl fmt::Display for OccurrenceKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Day(day) => Digits(*day).fmt(formatter),
            Self::Floating(time) => time.fmt(formatter),
            Self::Utc(time) => write!(formatter, "{time}Z"),
        }
    }
}

/// A text that names no occurrence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("this names no occurrence")]
pub struct ParseOccurrenceError;

impl FromStr for OccurrenceKey {
    type Err = ParseOccurrenceError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        parse_key(text).ok_or(ParseOccurrenceError)
    }
}

fn parse_key(text: &str) -> Option<OccurrenceKey> {
    /// The number in some digits, nothing but digits.
    fn number<T: FromStr>(digits: &str) -> Option<T> {
        let is_plain = !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit());
        is_plain.then(|| digits.parse().ok()).flatten()
    }
    let day = Day::new(
        number(text.get(..4)?)?,
        number(text.get(4..6)?)?,
        number(text.get(6..8)?)?,
    )?;
    let rest = text.get(8..)?;
    if rest.is_empty() {
        return Some(OccurrenceKey::Day(day));
    }
    let clock = rest.strip_prefix('T')?;
    let (clock, is_utc) = clock
        .strip_suffix('Z')
        .map_or((clock, false), |clock| (clock, true));
    if clock.len() != 6 {
        return None;
    }
    let time = LocalTime::new(
        day,
        number(clock.get(..2)?)?,
        number(clock.get(2..4)?)?,
        number(clock.get(4..)?)?,
    )?;
    Some(if is_utc {
        OccurrenceKey::Utc(time)
    } else {
        OccurrenceKey::Floating(time)
    })
}

/// How an event shows its owner to others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShowAs {
    /// Free.
    Free,
    /// Maybe busy.
    Tentative,
    /// Busy.
    Busy,
    /// Out of the office.
    Away,
    /// Working somewhere else, and free to meet.
    Elsewhere,
}

/// Who may see what an event is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Privacy {
    /// Everybody who sees the calendar.
    Normal,
    /// The owner. Others see that there is something. Microsoft's "personal" is this too.
    Private,
    /// As private, in a stronger word.
    Confidential,
}

/// What somebody said to an invitation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Answer {
    /// Nothing yet.
    None,
    /// Yes.
    Accepted,
    /// Maybe.
    Tentative,
    /// No.
    Declined,
}

/// Who or what is invited, and how much depends on them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AttendeeKind {
    /// Somebody who is needed.
    Required,
    /// Somebody the meeting goes on without.
    Optional,
    /// A room or equipment.
    Resource,
}

/// A colour a server gave, as red, green and blue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rgb(pub [u8; 3]);

impl fmt::Display for Rgb {
    /// `#0f6cbd`.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [red, green, blue] = self.0;
        write!(formatter, "#{red:02x}{green:02x}{blue:02x}")
    }
}

/// What the user may do in a calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a right of its own, given or not"
)]
pub struct CalendarRights {
    /// See what events are, not only that there is something.
    pub see_details: bool,
    /// See private events too.
    pub see_private: bool,
    /// Make events.
    pub add: bool,
    /// Change events.
    pub change: bool,
    /// Delete events.
    pub delete: bool,
    /// Give the calendar another name.
    pub rename: bool,
    /// Delete the calendar with everything in it.
    pub remove: bool,
}

/// A calendar as its server says it is.
#[derive(Clone, PartialEq, Eq)]
pub struct RemoteCalendar {
    /// Its id at the server.
    pub id: RemoteId,
    /// The version of what is said here, where the server has one.
    pub version: Option<ItemVersion>,
    /// Its name, cleaned for showing.
    pub name: String,
    /// Its colour, when it has one.
    pub colour: Option<Rgb>,
    /// It is the account's main one, where invitations land.
    pub is_main: bool,
    /// It is the user's own: neither somebody else's that is shared with them, whatever they may do in it, nor one they subscribed to. Only
    /// their own remind them.
    pub is_own: bool,
    /// What the user may do in it.
    pub rights: CalendarRights,
}

impl fmt::Debug for RemoteCalendar {
    /// Without its name, which can be a person's.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RemoteCalendar")
            .field("is_main", &self.is_main)
            .field("is_own", &self.is_own)
            .field("rights", &self.rights)
            .finish_non_exhaustive()
    }
}

/// Who tells people that they are invited, or that something changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Invitations {
    /// The server.
    ByServer,
    /// my-mail, by mail.
    ByMail,
    /// It is not known yet. Nothing that could invite anybody is written until it is.
    Unknown,
    /// The server was asked twice and does not say. The user decides, each time or once for the account
    /// ([`Telling::Chosen`](crate::Telling::Chosen)).
    Undecided,
}

/// What the calendars of an account can do. Each field says what is missing without it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a question the interface asks by itself"
)]
pub struct CalendarAbilities {
    /// Who tells people about a meeting.
    pub invitations: Invitations,
    /// Whether people hear of a change is the user's choice. Without it they always do.
    pub telling_is_a_choice: bool,
    /// When others are free. Without it only the user's own day is known.
    pub free_busy: bool,
    /// Colleagues' calendars.
    pub colleagues_calendars: bool,
    /// A few words with a cancellation.
    pub cancel_message: bool,
    /// Proposing another time with an answer.
    pub propose_time: bool,
    /// Categories with colours.
    pub categories: bool,
    /// Private events.
    pub private: bool,
    /// Snoozing and dismissing on every device.
    pub shared_reminders: bool,
    /// How many reminders an event has; `None` when nobody says a number.
    pub reminders: Option<u8>,
    /// Files on this computer can be attached to an event.
    pub files: bool,
    /// Calendars can be made.
    pub new_calendars: bool,
    /// How an event can show its owner to others.
    pub show_as: Vec<ShowAs>,
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn day(year: u16, month: u8, day: u8) -> Day {
        Day::new(year, month, day).unwrap()
    }

    #[test]
    fn occurrences_are_written_as_the_standard_does() {
        let time = LocalTime::new(day(2026, 12, 15), 9, 48, 0).unwrap();
        for (key, text) in [
            (OccurrenceKey::Day(day(2026, 12, 15)), "20261215"),
            (OccurrenceKey::Floating(time), "20261215T094800"),
            (OccurrenceKey::Utc(time), "20261215T094800Z"),
        ] {
            assert_eq!(key.to_string(), text);
            assert_eq!(text.parse(), Ok(key));
        }
        assert_eq!(
            (time.day(), time.second_of_day()),
            (day(2026, 12, 15), 35_280)
        );
        assert_eq!(format!("{time:?}"), "LocalTime(20261215T094800)");
    }

    #[test]
    fn what_names_no_occurrence_is_refused() {
        for text in [
            "",
            "2026121",
            "20261332",
            "+0261215",
            "20261215T",
            "20261215Z",
            "20261215 094800",
            "20261215T0948",
            "20261215T240000",
            "20261215T096000",
            "20261215T094860",
            "20261215T09480Z",
            "20261215T0948000",
            "2026121ä",
            "20261215Tä9480",
        ] {
            assert_eq!(
                text.parse::<OccurrenceKey>(),
                Err(ParseOccurrenceError),
                "{text}"
            );
        }
    }

    #[test]
    fn a_moment_loses_its_parts_of_a_second_towards_the_past() {
        let at = |millis| OccurrenceKey::at(Timestamp::from_unix_millis(millis));
        assert_eq!(at(1_999), at(1_000));
        assert_eq!(at(-1).unwrap().to_string(), "19691231T235959Z");
        assert_eq!(at(i64::MAX), None);
        assert_eq!(at(i64::MIN), None);
    }

    #[test]
    fn a_calendar_does_not_say_whose_it_is() {
        let calendar = RemoteCalendar {
            id: "ann@example.com".parse().unwrap(),
            version: None,
            name: "Ann".to_owned(),
            colour: Some(Rgb([15, 108, 189])),
            is_main: true,
            is_own: true,
            rights: CalendarRights::default(),
        };
        let shown = format!("{calendar:?}").to_lowercase();
        assert!(
            !shown.contains("ann@") && !shown.contains("\"ann\""),
            "{shown}"
        );
        assert_eq!(calendar.colour.unwrap().to_string(), "#0f6cbd");
    }

    proptest! {
        #[test]
        fn every_second_comes_back(seconds in -62_135_596_800_i64..253_402_300_800) {
            let at = Timestamp::from_unix_millis(seconds * 1000);
            let key = OccurrenceKey::at(at).unwrap();
            prop_assert_eq!(key.to_string().parse(), Ok(key));
            prop_assert_eq!(LocalTime::in_utc(at).unwrap().as_utc(), at);
        }

        #[test]
        fn any_text_is_read_or_refused(text in "\\PC{0,20}") {
            if let Ok(key) = text.parse::<OccurrenceKey>() {
                prop_assert_eq!(key.to_string(), text);
            }
        }
    }
}
