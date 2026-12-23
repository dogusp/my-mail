//! Days, times, lengths and periods as iCalendar writes them (RFC 5545 3.3).

use std::fmt;

use jiff::civil::{Date, DateTime, Time};
use jiff::tz::Offset;
use jiff::{SignedDuration, Timestamp};

use crate::content::Property;

/// The longest length that is read, in days: a hundred years.
const MAX_DAYS: i64 = 36_600;

/// The longest name of a zone, in bytes.
const MAX_ZONE_NAME: usize = 255;

/// When something is, as it is written: a day, or a time on some clock.
///
/// **A time in a zone is what the clock shows there**, not a moment: that comes from
/// [`Zones::moment`](crate::Zones::moment), and changes when a country changes its rules.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum CalendarTime {
    /// A whole day, the same everywhere: a birthday, a day off.
    Day(Date),
    /// A time on whatever clock one has at hand ("floating").
    Floating(DateTime),
    /// A time in UTC.
    Utc(DateTime),
    /// A time on the clock of a zone, which is named as the file names it.
    Zoned(DateTime, String),
}

impl CalendarTime {
    /// A moment in UTC, to the second.
    #[must_use]
    pub fn from_moment(at: Timestamp) -> Self {
        Self::Utc(whole_second(Offset::UTC.to_datetime(at)))
    }

    /// Reads a property such as `DTSTART;TZID=Europe/Berlin:20261215T094800`. For a list, its first value.
    #[must_use]
    pub fn read(property: &Property) -> Option<Self> {
        Self::read_all(property).next()
    }

    /// Reads a property with a list of times (`EXDATE`), leaving out what is none.
    pub(crate) fn read_all(property: &Property) -> impl Iterator<Item = Self> + '_ {
        let zone = property.parameter("TZID");
        let is_day = property.has("VALUE", "DATE");
        property.value().split(',').filter_map(move |value| {
            let time = Self::parse(value, zone.as_deref())?;
            Some(if is_day { Self::Day(time.date()) } else { time })
        })
    }

    /// Reads a value. A `Z` at its end counts more than a zone beside it.
    #[must_use]
    pub fn parse(value: &str, zone: Option<&str>) -> Option<Self> {
        let value = value.trim();
        let (date, time) = match value.split_once(['T', 't', ' ']) {
            Some((date, time)) => (date, Some(time)),
            None => (value, None),
        };
        let date = parse_date(date)?;
        let Some(time) = time else {
            return Some(Self::Day(date));
        };
        let utc = time.strip_suffix(['Z', 'z']);
        let at = parse_time(date, utc.unwrap_or(time))?;
        Some(
            match zone
                .map(str::trim)
                // No zone has a longer name, and a long one would be kept for every date of a list.
                .filter(|zone| !zone.is_empty() && zone.len() <= MAX_ZONE_NAME)
            {
                _ if utc.is_some() => Self::Utc(at),
                Some(zone) => Self::Zoned(at, zone.to_owned()),
                None => Self::Floating(at),
            },
        )
    }

    /// The property that says it.
    pub(crate) fn to_property(&self, name: &str) -> Property {
        let property = Property::raw(name, self.value());
        match self {
            Self::Day(_) => property.with("VALUE", "DATE"),
            Self::Zoned(_, zone) => property.with("TZID", zone),
            Self::Floating(_) | Self::Utc(_) => property,
        }
    }

    /// The value alone: `20261215` or `20261215T094800`, with `Z` in UTC.
    #[must_use]
    pub fn value(&self) -> String {
        match self {
            Self::Day(day) => write_date(*day),
            Self::Floating(at) | Self::Zoned(at, _) => write_datetime(*at),
            Self::Utc(at) => write_datetime(*at) + "Z",
        }
    }

    /// Its day, on its own clock.
    #[must_use]
    pub fn date(&self) -> Date {
        match self {
            Self::Day(day) => *day,
            Self::Floating(at) | Self::Utc(at) | Self::Zoned(at, _) => at.date(),
        }
    }

    /// What the clock shows; midnight for a whole day.
    #[must_use]
    pub fn clock(&self) -> DateTime {
        match self {
            Self::Day(day) => day.to_datetime(Time::midnight()),
            Self::Floating(at) | Self::Utc(at) | Self::Zoned(at, _) => *at,
        }
    }

    /// Whether it is a whole day.
    #[must_use]
    pub const fn is_day(&self) -> bool {
        matches!(self, Self::Day(_))
    }

    /// The zone it names.
    #[must_use]
    pub fn zone(&self) -> Option<&str> {
        match self {
            Self::Zoned(_, zone) => Some(zone),
            _ => None,
        }
    }

    /// The same clock with another time on it.
    #[must_use]
    pub fn at(&self, clock: DateTime) -> Self {
        match self {
            Self::Day(_) => Self::Day(clock.date()),
            Self::Floating(_) => Self::Floating(clock),
            Self::Utc(_) => Self::Utc(clock),
            Self::Zoned(_, zone) => Self::Zoned(clock, zone.clone()),
        }
    }
}

/// `20261215`, or `2026-12-15` as some programs write.
pub(crate) fn parse_date(text: &str) -> Option<Date> {
    let digits = match text.len() {
        8 => text.to_owned(),
        10 => {
            let mut parts = text.split('-');
            let whole = [parts.next()?, parts.next()?, parts.next()?].concat();
            (whole.len() == 8 && parts.next().is_none()).then_some(whole)?
        }
        _ => return None,
    };
    if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Date::new(
        digits[..4].parse().ok()?,
        digits[4..6].parse().ok()?,
        digits[6..].parse().ok()?,
    )
    .ok()
}

/// `094800`, `0948` or `09:48:00`, on `date`; 24:00 is the day after it.
fn parse_time(date: Date, text: &str) -> Option<DateTime> {
    let text = text.split(['.', ',']).next()?;
    let digits: String = text.chars().filter(|letter| *letter != ':').collect();
    if !matches!(digits.len(), 4 | 6) || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let part = |at: usize| digits.get(at..at + 2).map_or(Ok(0), str::parse::<i8>).ok();
    let (hour, minute, second) = (part(0)?, part(2)?, part(4)?);
    if (hour, minute, second) == (24, 0, 0) {
        return Some(date.tomorrow().ok()?.to_datetime(Time::midnight()));
    }
    // No clock here shows a leap second.
    let time = Time::new(
        hour,
        minute,
        second.min(if second == 60 { 59 } else { second }),
        0,
    )
    .ok()?;
    Some(date.to_datetime(time))
}

fn write_date(date: Date) -> String {
    // A year before 0 has no way to be written; nothing that is read has one.
    format!(
        "{:04}{:02}{:02}",
        date.year().max(0),
        date.month(),
        date.day()
    )
}

fn write_datetime(at: DateTime) -> String {
    format!(
        "{}T{:02}{:02}{:02}",
        write_date(at.date()),
        at.hour(),
        at.minute(),
        at.second()
    )
}

pub(crate) fn whole_second(at: DateTime) -> DateTime {
    let time = at.time();
    let whole = Time::new(time.hour(), time.minute(), time.second(), 0).unwrap_or(time);
    at.date().to_datetime(whole)
}

/// How long something is (`P1DT2H`): days as the calendar counts them, and an exact time beside them.
///
/// The two are not the same: a day has 23 hours when the clocks go forward.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Length {
    /// Days; a week has seven.
    pub days: i64,
    /// Seconds. They have the same sign as the days.
    pub seconds: i64,
}

impl Length {
    /// Minutes, forward or (below 0) back.
    #[must_use]
    pub const fn minutes(minutes: i32) -> Self {
        Self {
            days: 0,
            seconds: minutes as i64 * 60,
        }
    }

    /// Whole days.
    #[must_use]
    pub const fn days(days: i32) -> Self {
        Self {
            days: days as i64,
            seconds: 0,
        }
    }

    /// Reads `P15DT5H0M20S`, `-PT15M` or `P7W`. Longer than a hundred years is none.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (sign, text) = match text.strip_prefix('-') {
            Some(rest) => (-1, rest),
            None => (1, text.strip_prefix('+').unwrap_or(text)),
        };
        let text = text.strip_prefix(['P', 'p'])?;
        let (mut days, mut seconds) = (0_i64, 0_i64);
        let mut number = None;
        let mut is_time = false;
        let mut is_any = false;
        for letter in text.chars() {
            if let Some(digit) = letter.to_digit(10) {
                let so_far: i64 = number.unwrap_or(0);
                number = Some(so_far.checked_mul(10)?.checked_add(i64::from(digit))?);
                continue;
            }
            if matches!(letter, 'T' | 't') && number.is_none() && !is_time {
                is_time = true;
                continue;
            }
            let count = number.take()?;
            let (total, unit) = match (letter.to_ascii_uppercase(), is_time) {
                ('W', false) => (&mut days, 7),
                ('D', false) => (&mut days, 1),
                ('H', true) => (&mut seconds, 3600),
                ('M', true) => (&mut seconds, 60),
                ('S', true) => (&mut seconds, 1),
                _ => return None,
            };
            *total = total.checked_add(count.checked_mul(unit)?)?;
            is_any = true;
        }
        let fits = days <= MAX_DAYS && seconds <= MAX_DAYS * 86_400;
        (is_any && number.is_none() && fits).then_some(Self {
            days: sign * days,
            seconds: sign * seconds,
        })
    }

    /// Its exact length, with days of 24 hours.
    #[must_use]
    pub const fn exact(self) -> SignedDuration {
        SignedDuration::from_secs(
            self.days
                .saturating_mul(86_400)
                .saturating_add(self.seconds),
        )
    }

    /// The clock this much later.
    pub(crate) fn after(self, at: DateTime) -> Option<DateTime> {
        at.checked_add(self.exact()).ok()
    }
}

impl fmt::Display for Length {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let is_negative = self.days < 0 || self.seconds < 0;
        // Both have one sign when they were read; when they were not, the exact length is what counts.
        let (days, seconds) =
            if (self.days < 0) == (self.seconds < 0) || self.days == 0 || self.seconds == 0 {
                (self.days.unsigned_abs(), self.seconds.unsigned_abs())
            } else {
                (0, self.exact().as_secs().unsigned_abs())
            };
        formatter.write_str(if is_negative { "-P" } else { "P" })?;
        if seconds == 0 {
            return if days > 0 && days % 7 == 0 {
                write!(formatter, "{}W", days / 7)
            } else if days > 0 {
                write!(formatter, "{days}D")
            } else {
                formatter.write_str("T0S")
            };
        }
        if days > 0 {
            write!(formatter, "{days}D")?;
        }
        formatter.write_str("T")?;
        for (unit, count) in [
            ('H', seconds / 3600),
            ('M', seconds / 60 % 60),
            ('S', seconds % 60),
        ] {
            if count > 0 {
                write!(formatter, "{count}{unit}")?;
            }
        }
        Ok(())
    }
}

/// From one time to another, or for some time (`RDATE;VALUE=PERIOD`, `FREEBUSY`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PeriodEnd {
    At(CalendarTime),
    After(Length),
}

/// Reads `start/end` or `start/length`.
pub(crate) fn parse_period(value: &str, zone: Option<&str>) -> Option<(CalendarTime, PeriodEnd)> {
    let (start, end) = value.trim().split_once('/')?;
    let start = CalendarTime::parse(start, zone).filter(|start| !start.is_day())?;
    let end = if end.trim_start().starts_with(['P', 'p', '+', '-']) {
        PeriodEnd::After(Length::parse(end)?)
    } else {
        PeriodEnd::At(CalendarTime::parse(end, zone)?)
    };
    Some((start, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_as_they_are_written() {
        let read = |text: &str, zone| CalendarTime::parse(text, zone);
        let value = |text: &str| read(text, None).map(|time| time.value());
        for text in [
            "20261215",
            "20261215T094800",
            "20261215T094800Z",
            "00010101",
        ] {
            assert_eq!(value(text).as_deref(), Some(text));
        }
        assert_eq!(
            read("20261215T094800", Some("Europe/Berlin"))
                .and_then(|time| time.zone().map(str::to_owned))
                .as_deref(),
            Some("Europe/Berlin")
        );
        // Z says more than a zone beside it, and a day has none.
        assert!(matches!(
            read("20261215T094800Z", Some("Europe/Berlin")),
            Some(CalendarTime::Utc(_))
        ));
        assert!(matches!(
            read("20261215", Some("Europe/Berlin")),
            Some(CalendarTime::Day(_))
        ));
        // Dashes and colons, as some write them, and a leap second.
        assert_eq!(
            value("2026-12-15T09:48:00Z").as_deref(),
            Some("20261215T094800Z")
        );
        assert_eq!(
            value("20161231T235960Z").as_deref(),
            Some("20161231T235959Z")
        );
        for broken in [
            "",
            "2026",
            "20261315",
            "20260230",
            "20261215T25",
            "20261215T246000",
            "20261215X",
            "２０２６１２１５",
            "+0261215",
        ] {
            assert_eq!(value(broken), None, "{broken}");
        }
    }

    #[test]
    fn lengths_as_they_are_written() {
        let shown = |text: &str| Length::parse(text).map(|length| length.to_string());
        for text in ["PT15M", "-PT15M", "P1D", "P1DT2H", "PT1H30M5S", "PT0S"] {
            assert_eq!(shown(text).as_deref(), Some(text));
        }
        for (text, same) in [
            ("P2W", "P14D"),
            ("+PT60M", "PT1H"),
            ("-P0DT0H10M0S", "-PT10M"),
            ("pt5m", "PT5M"),
        ] {
            assert_eq!(Length::parse(text), Length::parse(same), "{text}");
        }
        for broken in [
            "",
            "P",
            "PT",
            "15M",
            "P1",
            "PT1X",
            "PT99999999999999999999H",
            "P1M",
            "P-1D",
        ] {
            assert_eq!(shown(broken), None, "{broken}");
        }
        // A day by the calendar is 24 hours only where the clocks do not change.
        assert_eq!(Length::days(1).exact(), Length::minutes(24 * 60).exact());
        assert_ne!(Length::days(1), Length::minutes(24 * 60));
    }
}
