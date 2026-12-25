//! How dates and times are written (DESIGN §3.1 "Date groups" and "Time format", §6): the words are
//! always English, the conventions the system's (`LC_TIME`): 12 or 24 hours, day or month first,
//! the first day of the week.

use cxx::UniquePtr;
use cxx_qt_lib::{QDateTime, QTimeZone};
use my_mail_core::{DateOrder, Day, NotifyCommand, Timestamp, Weekday};

use super::desktop::ffi;

const WEEKDAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// The Julian day number of 1 January 1970.
const UNIX_EPOCH: i64 = 2_440_588;

/// The system's conventions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Style {
    /// "2:00 PM" rather than "14:00".
    twelve_hours: bool,
    /// "Dec 12" rather than "12 Dec".
    month_first: bool,
    /// The day a week starts on: 0 is Monday.
    week_starts: i64,
}

impl Style {
    /// Reads the conventions from short formats in Qt's letters, and the first day of the week (1
    /// is Monday).
    fn of(date: &str, time: &str, first_day: i32) -> Self {
        let place = |letter| date.find(letter).unwrap_or(usize::MAX);
        Self {
            twelve_hours: time.contains(['a', 'A']),
            month_first: place('M') < place('d'),
            week_starts: i64::from(first_day.clamp(1, 7) - 1),
        }
    }

    fn system() -> Self {
        Self::of(
            &ffi::system_date_format().to_string(),
            &ffi::system_time_format().to_string(),
            ffi::system_first_day_of_week(),
        )
    }
}

/// A moment on the wall clock and the calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Local {
    /// The day, counted (Julian day numbers): Mondays are the multiples of 7.
    day: i64,
    year: i32,
    /// 1 to 12.
    month: i32,
    date: i32,
    hour: i32,
    minute: i32,
}

impl Local {
    fn at(time: Timestamp, zone: &QTimeZone) -> Self {
        let local = QDateTime::from_msecs_since_epoch(time.unix_millis(), zone);
        let (date, time) = (local.date(), local.time());
        Self {
            day: date.to_julian_day(),
            year: date.year(),
            month: date.month(),
            date: date.day(),
            hour: time.hour(),
            minute: time.minute(),
        }
    }

    /// Midnight at the start of a day of the calendar, which is the same everywhere.
    fn on(day: Day) -> Self {
        let (year, month, date) = day.date();
        Self {
            day: i64::from(day.epoch_days()) + UNIX_EPOCH,
            year: i32::from(year),
            month: i32::from(month),
            date: i32::from(date),
            hour: 0,
            minute: 0,
        }
    }

    fn weekday(self) -> &'static str {
        name(&WEEKDAYS, self.day.rem_euclid(7))
    }

    fn month_name(self) -> &'static str {
        name(&MONTHS, i64::from(self.month) - 1)
    }
}

fn name(names: &[&'static str], index: i64) -> &'static str {
    usize::try_from(index)
        .ok()
        .and_then(|index| names.get(index))
        .copied()
        .unwrap_or_default()
}

/// The first three letters: "Mon", "Dec".
fn short(name: &str) -> &str {
    name.get(..3).unwrap_or(name)
}

/// A day as the date tile shows it: "DEC", "17", "Thu".
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Tile {
    pub(crate) month: String,
    pub(crate) day: String,
    pub(crate) weekday: String,
}

impl Tile {
    fn of(day: Local) -> Self {
        Self {
            month: short(day.month_name()).to_ascii_uppercase(),
            day: day.date.to_string(),
            weekday: short(day.weekday()).to_owned(),
        }
    }
}

/// The calendar as it is now: what "today" and "this week" are.
pub(crate) struct Calendar {
    style: Style,
    zone: UniquePtr<QTimeZone>,
    at: Timestamp,
    now: Local,
}

impl Calendar {
    /// The user's: the system's conventions and time zone.
    pub(crate) fn system(now: Timestamp) -> Self {
        Self::new(Style::system(), QTimeZone::system_time_zone(), now)
    }

    fn new(style: Style, zone: UniquePtr<QTimeZone>, now: Timestamp) -> Self {
        Self {
            style,
            at: now,
            now: Local::at(now, &zone),
            zone,
        }
    }

    /// The present.
    pub(crate) fn now(&self) -> Timestamp {
        self.at
    }

    /// What days and words depend on: while this is the same, nothing has to be written again.
    pub(crate) fn day(&self) -> (i64, Style) {
        (self.now.day, self.style)
    }

    /// How the core writes times and days in a notification.
    pub(crate) fn clock_command(&self) -> NotifyCommand {
        NotifyCommand::Clock {
            twelve_hours: self.style.twelve_hours,
            month_first: self.style.month_first,
        }
    }

    /// The first day of the week today is in.
    fn week(&self) -> i64 {
        self.now.day - (self.now.day - self.style.week_starts).rem_euclid(7)
    }

    /// The time of a row: "09:58" today, "Mon" this week, "12 Dec" this year, else "12 Dec 2025".
    /// A time that has not come yet (another clock runs ahead) is one of today.
    pub(crate) fn time(&self, time: Timestamp) -> String {
        let then = Local::at(time, &self.zone);
        if then.day >= self.now.day {
            return self.clock(then);
        }
        if then.day >= self.week() {
            return short(then.weekday()).to_owned();
        }
        self.dated(then, short(then.month_name()))
    }

    /// The day with its month as it is written there, and its year when that is not this one.
    fn dated(&self, at: Local, month: &str) -> String {
        let (date, year) = (at.date, at.year);
        match (self.style.month_first, year == self.now.year) {
            (false, true) => format!("{date} {month}"),
            (false, false) => format!("{date} {month} {year}"),
            (true, true) => format!("{month} {date}"),
            (true, false) => format!("{month} {date}, {year}"),
        }
    }

    /// When a message came, under its sender: "Today 09:42", "Yesterday 18:05", "Monday 08:00" this
    /// week, "12 Dec 09:42" this year, else "12 Dec 2025 09:42".
    pub(crate) fn moment(&self, time: Timestamp) -> String {
        let then = Local::at(time, &self.zone);
        let day = if then.day >= self.now.day {
            "Today".to_owned()
        } else if then.day == self.now.day - 1 {
            "Yesterday".to_owned()
        } else if then.day >= self.week() {
            then.weekday().to_owned()
        } else {
            self.time(time)
        };
        format!("{day} {}", self.clock(then))
    }

    /// The date in full: "Tuesday 15 December 2026, 08:05".
    pub(crate) fn full(&self, time: Timestamp) -> String {
        let then = Local::at(time, &self.zone);
        format!("{}, {}", self.long(then, true), self.clock(then))
    }

    /// "Thursday 17 December"; the year when it is asked for.
    fn long(&self, at: Local, year: bool) -> String {
        let (weekday, month, date) = (at.weekday(), at.month_name(), at.date);
        match (self.style.month_first, year) {
            (false, false) => format!("{weekday} {date} {month}"),
            (false, true) => format!("{weekday} {date} {month} {}", at.year),
            (true, false) => format!("{weekday}, {month} {date}"),
            (true, true) => format!("{weekday}, {month} {date}, {}", at.year),
        }
    }

    /// The days from one time to another: "24 November to 13 December", "3 to 13 December", "13
    /// December"; with the years when they are not this one.
    pub(crate) fn days(&self, from: Timestamp, until: Timestamp) -> String {
        let (from, until) = (Local::at(from, &self.zone), Local::at(until, &self.zone));
        let same_year = from.year == until.year;
        let same_month = same_year && from.month == until.month;
        let day = |at: Local, month: bool, year: bool| {
            let date = at.date;
            let day = match (month, self.style.month_first) {
                (false, _) => date.to_string(),
                (true, false) => format!("{date} {}", at.month_name()),
                (true, true) => format!("{} {date}", at.month_name()),
            };
            match (year, self.style.month_first) {
                (false, _) => day,
                (true, false) => format!("{day} {}", at.year),
                (true, true) => format!("{day}, {}", at.year),
            }
        };
        let years = from.year != self.now.year || until.year != self.now.year;
        if from.day == until.day {
            return day(until, true, years);
        }
        // The month is said once, where the date order has it: "3 to 13 December", "December 3 to 13".
        let (first, last) = if self.style.month_first {
            (true, !same_month)
        } else {
            (!same_month, true)
        };
        format!(
            "{} to {}",
            day(from, first, years && !same_year),
            day(until, last, years)
        )
    }

    // ----- The agenda's (DESIGN §3.15) -----

    /// Today where the user is.
    pub(crate) fn today(&self) -> Option<Day> {
        Day::from_epoch_days(self.now.day - UNIX_EPOCH)
    }

    /// The day `time` is on.
    pub(crate) fn day_of(&self, time: Timestamp) -> Option<Day> {
        Day::from_epoch_days(Local::at(time, &self.zone).day - UNIX_EPOCH)
    }

    /// The time of day: "14:00".
    pub(crate) fn time_of_day(&self, time: Timestamp) -> String {
        self.clock(Local::at(time, &self.zone))
    }

    /// As wide as any time of day is.
    pub(crate) fn widest_time(&self) -> &'static str {
        if self.style.twelve_hours {
            "10:00 AM"
        } else {
            "00:00"
        }
    }

    /// "Tuesday 15 December"; with the year when that is not this one.
    pub(crate) fn date(&self, day: Day) -> String {
        self.meeting_day(Local::on(day))
    }

    /// "Tuesday".
    pub(crate) fn weekday(day: Day) -> &'static str {
        Local::on(day).weekday()
    }

    /// "15 December", of any year; empty for a month there is not.
    pub(crate) fn day_of_the_year(&self, month: u8, date: u8) -> String {
        let month = name(&MONTHS, i64::from(month) - 1);
        match self.style.month_first {
            _ if month.is_empty() => String::new(),
            false => format!("{date} {month}"),
            true => format!("{month} {date}"),
        }
    }

    /// "December".
    pub(crate) fn month(month: u8) -> &'static str {
        name(&MONTHS, i64::from(month) - 1)
    }

    /// "Monday" for 0 to "Sunday" for 6.
    pub(crate) fn day_of_the_week(day: u8) -> &'static str {
        name(&WEEKDAYS, i64::from(day))
    }

    /// The day of a meeting: with its year when that is not this one.
    fn meeting_day(&self, at: Local) -> String {
        self.long(at, at.year != self.now.year)
    }

    /// When a meeting is: "Thursday 17 December, 14:00–15:00", over midnight "Thursday 17 December,
    /// 22:00 – Friday 18 December, 02:00". With the first day, for the date tile.
    pub(crate) fn meeting(&self, start: Timestamp, end: Timestamp) -> (String, Tile) {
        let first = Local::at(start, &self.zone);
        let last = Local::at(end, &self.zone);
        let from = format!("{}, {}", self.meeting_day(first), self.clock(first));
        let when = if last.day == first.day {
            format!("{from}–{}", self.clock(last))
        } else {
            format!("{from} – {}, {}", self.meeting_day(last), self.clock(last))
        };
        (when, Tile::of(first))
    }

    /// The same for one that lasts whole days: "Thursday 17 December, all day".
    pub(crate) fn whole_days(&self, first: Day, last: Day) -> (String, Tile) {
        let (first, last) = (Local::on(first), Local::on(last));
        let when = if last.day <= first.day {
            format!("{}, all day", self.meeting_day(first))
        } else {
            format!("{} – {}", self.meeting_day(first), self.meeting_day(last))
        };
        (when, Tile::of(first))
    }

    // ----- Searching (DESIGN §3.16) -----

    /// "3 Dec"; with its year when that is not this one.
    pub(crate) fn brief(&self, day: Day) -> String {
        let day = Local::on(day);
        self.dated(day, short(day.month_name()))
    }

    /// "15 September"; with its year when that is not this one.
    pub(crate) fn since(&self, time: Timestamp) -> String {
        let then = Local::at(time, &self.zone);
        self.dated(then, then.month_name())
    }

    /// What 5/6 means to this user.
    pub(crate) fn date_order(&self) -> DateOrder {
        if self.style.month_first {
            DateOrder::MonthFirst
        } else {
            DateOrder::DayFirst
        }
    }

    /// The first day of this user's week.
    pub(crate) fn week_start(&self) -> Weekday {
        i8::try_from(self.style.week_starts)
            .ok()
            .and_then(|day| Weekday::from_monday_zero_offset(day).ok())
            .unwrap_or(Weekday::Monday)
    }

    // ----- What is put off (DESIGN §3.13) -----

    /// A time of day of its own: "08:00".
    pub(crate) fn hour(&self, hour: u8, minute: u8) -> String {
        self.clock(Local {
            hour: i32::from(hour),
            minute: i32::from(minute),
            ..self.now
        })
    }

    /// When something comes back, the day and the time: "today", "tomorrow", "Saturday" in the next
    /// six days, else "22 December" (with its year when that is not this one), and "08:00".
    pub(crate) fn ahead(&self, time: Timestamp) -> (String, String) {
        let then = Local::at(time, &self.zone);
        let day = match then.day - self.now.day {
            0 => "today".to_owned(),
            1 => "tomorrow".to_owned(),
            2..=6 => then.weekday().to_owned(),
            _ => {
                let day = if self.style.month_first {
                    format!("{} {}", then.month_name(), then.date)
                } else {
                    format!("{} {}", then.date, then.month_name())
                };
                if then.year == self.now.year {
                    day
                } else {
                    format!("{day} {}", then.year)
                }
            }
        };
        (day, self.clock(then))
    }

    /// When something was, as [`Calendar::ahead`] says what is to come: "today", "yesterday", "Monday" in
    /// the last six days, else "12 December"; and "08:00".
    pub(crate) fn behind(&self, time: Timestamp) -> (String, String) {
        let then = Local::at(time, &self.zone);
        let day = match self.now.day - then.day {
            // The clock was set back since.
            ..=0 => "today".to_owned(),
            1 => "yesterday".to_owned(),
            2..=6 => then.weekday().to_owned(),
            _ => self.dated(then, then.month_name()),
        };
        (day, self.clock(then))
    }

    /// The same as [`Calendar::ahead`], short and with the date when it is far: "Thu 08:00", "Mon 4 Jan
    /// 08:00".
    pub(crate) fn until_short(&self, time: Timestamp) -> String {
        let then = Local::at(time, &self.zone);
        if then.day - self.now.day <= 6 {
            return self.ahead_short(time);
        }
        let month = short(then.month_name());
        format!(
            "{} {} {}",
            short(then.weekday()),
            self.dated(then, month),
            self.clock(then)
        )
    }

    /// A date without its weekday: "20 January 2027".
    pub(crate) fn plain(&self, day: Day) -> String {
        let (year, month, date) = day.date();
        let day = self.day_of_the_year(month, date);
        if self.style.month_first {
            format!("{day}, {year}")
        } else {
            format!("{day} {year}")
        }
    }

    /// A date with everything: "Fri 18 December 2026".
    pub(crate) fn whole(&self, day: Day) -> String {
        let day = Local::on(day);
        let (weekday, month) = (short(day.weekday()), day.month_name());
        if self.style.month_first {
            format!("{weekday}, {month} {}, {}", day.date, day.year)
        } else {
            format!("{weekday} {} {month} {}", day.date, day.year)
        }
    }

    /// The same as short as the lines of a menu say it: "13:00" today, else "Wed 08:00".
    pub(crate) fn ahead_short(&self, time: Timestamp) -> String {
        let then = Local::at(time, &self.zone);
        if then.day == self.now.day {
            self.clock(then)
        } else {
            format!("{} {}", short(then.weekday()), self.clock(then))
        }
    }

    /// "Tue 15 Dec".
    pub(crate) fn short_date(&self, day: Day) -> String {
        let day = Local::on(day);
        let (weekday, month) = (short(day.weekday()), short(day.month_name()));
        if self.style.month_first {
            format!("{weekday}, {month} {}", day.date)
        } else {
            format!("{weekday} {} {month}", day.date)
        }
    }

    /// A date in full, always with its weekday, and its year when that is not this one: "Friday 18
    /// December".
    pub(crate) fn due(&self, day: Day) -> String {
        self.meeting_day(Local::on(day))
    }

    /// The same as short as a row of the list says it: "Due Fri", "Overdue".
    pub(crate) fn due_short(&self, day: Day) -> String {
        let then = Local::on(day);
        match then.day - self.now.day {
            ..0 => "Overdue".to_owned(),
            0 => "Due today".to_owned(),
            1 => "Due tomorrow".to_owned(),
            2..=6 => format!("Due {}", short(then.weekday())),
            _ => {
                let month = short(then.month_name());
                if self.style.month_first {
                    format!("Due {month} {}", then.date)
                } else {
                    format!("Due {} {month}", then.date)
                }
            }
        }
    }

    /// Whether the day is gone by.
    pub(crate) fn is_past(&self, day: Day) -> bool {
        Local::on(day).day < self.now.day
    }

    // ----- The calendar's views (DESIGN §3.27) -----

    /// "Tuesday 15 December 2026", its year always.
    pub(crate) fn in_full(&self, day: Day) -> String {
        self.long(Local::on(day), true)
    }

    /// "Tuesday 15 December", never its year: the title of the view has it.
    pub(crate) fn long_date(&self, day: Day) -> String {
        self.long(Local::on(day), false)
    }

    /// "Tue".
    pub(crate) fn weekday_short(day: Day) -> &'static str {
        short(Self::weekday(day))
    }

    /// "30 Nov", "Dec 1".
    pub(crate) fn month_and_day(&self, day: Day) -> String {
        let day = Local::on(day);
        let month = short(day.month_name());
        if self.style.month_first {
            format!("{month} {}", day.date)
        } else {
            format!("{} {month}", day.date)
        }
    }

    /// The days of a view: "14–18 December 2026", "30 November – 4 December 2026", "December 14–18, 2026"; `brief` as short as a
    /// narrow window needs it: "14–18 Dec".
    pub(crate) fn stretch(&self, first: Day, last: Day, brief: bool) -> String {
        let (first, last) = (Local::on(first), Local::on(last));
        let month = |day: Local| {
            if brief {
                short(day.month_name())
            } else {
                day.month_name()
            }
        };
        let same_year = first.year == last.year;
        let day = |day: Local, year: bool| {
            let (month, date, of) = (month(day), day.date, day.year);
            match (self.style.month_first, year && !brief) {
                (false, false) => format!("{date} {month}"),
                (false, true) => format!("{date} {month} {of}"),
                (true, false) => format!("{month} {date}"),
                (true, true) => format!("{month} {date}, {of}"),
            }
        };
        if first.day == last.day {
            return day(last, true);
        }
        if !same_year || first.month != last.month {
            return format!("{} – {}", day(first, !same_year), day(last, true));
        }
        let (from, to, month) = (first.date, last.date, month(last));
        match (self.style.month_first, brief) {
            (false, true) => format!("{from}–{to} {month}"),
            (false, false) => format!("{from}–{to} {month} {}", last.year),
            (true, true) => format!("{month} {from}–{to}"),
            (true, false) => format!("{month} {from}–{to}, {}", last.year),
        }
    }

    /// The name of a full hour at the side of a day: "08:00", "8 AM".
    pub(crate) fn hour_name(&self, hour: u8) -> String {
        let name = self.hour(hour, 0);
        if self.style.twelve_hours {
            name.replace(":00", "")
        } else {
            name
        }
    }

    fn clock(&self, at: Local) -> String {
        let Local { hour, minute, .. } = at;
        if self.style.twelve_hours {
            let half = if hour < 12 { "AM" } else { "PM" };
            let hour = (hour + 11) % 12 + 1;
            format!("{hour}:{minute:02} {half}")
        } else {
            format!("{hour:02}:{minute:02}")
        }
    }

    /// The date section a row is in: "Today", "Yesterday", "Monday", "Last week", "Earlier this
    /// month", "November", "November 2025".
    pub(crate) fn section(&self, time: Timestamp) -> String {
        let then = Local::at(time, &self.zone);
        let week = self.week();
        if then.day >= self.now.day {
            "Today".to_owned()
        } else if then.day == self.now.day - 1 {
            "Yesterday".to_owned()
        } else if then.day >= week {
            then.weekday().to_owned()
        } else if then.day >= week - 7 {
            "Last week".to_owned()
        } else if then.year != self.now.year {
            format!("{} {}", then.month_name(), then.year)
        } else if then.month == self.now.month {
            "Earlier this month".to_owned()
        } else {
            then.month_name().to_owned()
        }
    }

    /// The [`section`](Self::section) of a day before this week, which a row's own time tells least
    /// about: "Mon" names its day, "13 Dec" does not say how long ago that is. `None` for the days of
    /// this week and yesterday.
    pub(crate) fn older_section(&self, time: Timestamp) -> Option<String> {
        let day = Local::at(time, &self.zone).day;
        (day < self.week().min(self.now.day - 1)).then(|| self.section(time))
    }

    /// The section of a flagged message in Flagged, by the day it is due.
    pub(crate) fn due_section(&self, due: Option<Day>) -> &'static str {
        let Some(due) = due else {
            return "No date";
        };
        let day = Local::on(due).day;
        match day - self.now.day {
            ..0 => "Overdue",
            0 => "Today",
            1 => "Tomorrow",
            _ if day < self.week() + 7 => "This week",
            _ => "Later",
        }
    }

    /// The section of a snoozed message in Snoozed, by the time it comes back.
    pub(crate) fn back_section(&self, until: Timestamp) -> &'static str {
        let day = Local::at(until, &self.zone).day;
        match day - self.now.day {
            ..=0 => "Back today",
            1 => "Back tomorrow",
            _ if day < self.week() + 7 => "Back this week",
            _ => "Back later",
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use cxx_qt_lib::QByteArray;

    use super::*;

    const MINUTE: i64 = 60_000;
    const DAY: i64 = 24 * 60 * MINUTE;
    /// Thursday 17 December 2026, 10:00 UTC.
    pub(crate) const NOW: i64 = 1_797_501_600_000;

    fn style() -> Style {
        Style::of("dd/MM/yyyy", "HH:mm", 1)
    }

    /// 24 hours, day first, weeks from Monday, UTC.
    pub(crate) fn calendar(now: i64) -> Calendar {
        Calendar::new(style(), QTimeZone::utc(), Timestamp::from_unix_millis(now))
    }

    fn at(millis: i64) -> Timestamp {
        Timestamp::from_unix_millis(millis)
    }

    #[test]
    fn conventions_come_from_the_short_formats() {
        let us = Style::of("M/d/yy", "h:mm AP", 7);
        assert!(us.twelve_hours && us.month_first);
        assert_eq!(us.week_starts, 6);
        let german = Style::of("dd.MM.yy", "HH:mm", 1);
        assert!(!german.twelve_hours && !german.month_first);
        assert_eq!(german.week_starts, 0);
        assert!(Style::of("yyyy-MM-dd", "HH:mm", 1).month_first);
        // Nonsense stays in range.
        assert_eq!(Style::of("", "", 0).week_starts, 0);
        assert_eq!(Style::of("", "", 99).week_starts, 6);
        // The system's can be read, whatever they are.
        assert!((0..7).contains(&Style::system().week_starts));
    }

    #[test]
    fn times_get_coarser_with_age() {
        let calendar = calendar(NOW);
        for (back, time) in [
            (0, "10:00"),
            (9 * 60 * MINUTE + 55 * MINUTE, "00:05"),
            (DAY, "Wed"),
            (3 * DAY, "Mon"),
            (4 * DAY, "13 Dec"),
            (340 * DAY, "11 Jan"),
            (351 * DAY, "31 Dec 2025"),
            // From a clock that runs ahead.
            (-2 * DAY, "10:00"),
        ] {
            assert_eq!(calendar.time(at(NOW - back)), time, "{back}");
        }
    }

    #[test]
    fn what_was_and_what_will_be_have_their_day_and_their_time() {
        let calendar = calendar(NOW);
        for (back, day) in [
            (-2 * DAY, "today"),
            (0, "today"),
            (DAY, "yesterday"),
            (3 * DAY, "Monday"),
            (7 * DAY, "10 December"),
            (351 * DAY, "31 December 2025"),
        ] {
            let expected = (day.to_owned(), "10:00".to_owned());
            assert_eq!(calendar.behind(at(NOW - back)), expected, "{back}");
        }
        for (ahead, text) in [
            (0, "10:00"),
            (DAY, "Fri 10:00"),
            (6 * DAY, "Wed 10:00"),
            (7 * DAY, "Thu 24 Dec 10:00"),
            (18 * DAY, "Mon 4 Jan 2027 10:00"),
        ] {
            assert_eq!(calendar.until_short(at(NOW + ahead)), text, "{ahead}");
        }
        let day = Day::new(2026, 12, 18).expect("a day");
        assert_eq!(calendar.whole(day), "Fri 18 December 2026");
        assert_eq!(american(NOW).whole(day), "Fri, December 18, 2026");
        assert_eq!(american(NOW).until_short(at(NOW)), "10:00 AM");
    }

    #[test]
    fn a_system_can_put_the_month_first_and_count_to_twelve() {
        let style = Style::of("M/d/yy", "h:mm AP", 7);
        let calendar = Calendar::new(style, QTimeZone::utc(), at(NOW));
        assert_eq!(calendar.time(at(NOW)), "10:00 AM");
        assert_eq!(calendar.time(at(NOW - 10 * 60 * MINUTE)), "12:00 AM");
        assert_eq!(calendar.time(at(NOW + 2 * 60 * MINUTE)), "12:00 PM");
        assert_eq!(calendar.time(at(NOW + 3 * 60 * MINUTE + MINUTE)), "1:01 PM");
        // The week began on Sunday the 13th.
        assert_eq!(calendar.time(at(NOW - 4 * DAY)), "Sun");
        assert_eq!(calendar.time(at(NOW - 5 * DAY)), "Dec 12");
        assert_eq!(calendar.time(at(NOW - 351 * DAY)), "Dec 31, 2025");
    }

    #[test]
    fn moments_and_whole_dates_are_the_designs() {
        let calendar = calendar(NOW);
        for (back, moment) in [
            (2 * MINUTE, "Today 09:58"),
            (DAY, "Yesterday 10:00"),
            (3 * DAY, "Monday 10:00"),
            (5 * DAY, "12 Dec 10:00"),
            (351 * DAY, "31 Dec 2025 10:00"),
            (-DAY, "Today 10:00"),
        ] {
            assert_eq!(calendar.moment(at(NOW - back)), moment, "{back}");
        }
        assert_eq!(
            calendar.full(at(NOW - 2 * DAY - 115 * MINUTE)),
            "Tuesday 15 December 2026, 08:05"
        );
        let us = Calendar::new(Style::of("M/d/yy", "h:mm AP", 7), QTimeZone::utc(), at(NOW));
        assert_eq!(us.full(at(NOW)), "Thursday, December 17, 2026, 10:00 AM");
        assert_eq!(
            us.meeting(at(NOW), at(NOW + 60 * MINUTE)).0,
            "Thursday, December 17, 10:00 AM–11:00 AM"
        );
    }

    #[test]
    fn meetings_say_when_they_are() {
        let calendar = calendar(NOW);
        let (when, tile) = calendar.meeting(at(NOW), at(NOW + 90 * MINUTE));
        assert_eq!(when, "Thursday 17 December, 10:00–11:30");
        let expected = Tile {
            month: "DEC".to_owned(),
            day: "17".to_owned(),
            weekday: "Thu".to_owned(),
        };
        assert_eq!(tile, expected);
        assert_eq!(
            calendar.meeting(at(NOW), at(NOW + 16 * 60 * MINUTE)).0,
            "Thursday 17 December, 10:00 – Friday 18 December, 02:00"
        );
        assert_eq!(
            calendar.meeting(at(NOW + 20 * DAY), at(NOW + 20 * DAY)).0,
            "Wednesday 6 January 2027, 10:00–10:00"
        );
        let day = |year, month, day| Day::new(year, month, day).expect("a day");
        let (when, tile) = calendar.whole_days(day(2026, 12, 17), day(2026, 12, 17));
        assert_eq!(when, "Thursday 17 December, all day");
        assert_eq!(tile, expected);
        assert_eq!(
            calendar.whole_days(day(2026, 12, 31), day(2027, 1, 1)).0,
            "Thursday 31 December – Friday 1 January 2027"
        );
    }

    /// 12 hours, month first, UTC.
    pub(crate) fn american(now: i64) -> Calendar {
        Calendar::new(Style::of("M/d/yy", "h:mm AP", 7), QTimeZone::utc(), at(now))
    }

    #[test]
    fn the_agenda_s_days_and_times() {
        let (here, us) = (calendar(NOW), american(NOW));
        let today = Day::new(2026, 12, 17).expect("a day");
        assert_eq!(here.today(), Some(today));
        assert_eq!(here.day_of(at(NOW + 14 * 60 * MINUTE)), Some(today.plus(1)));
        assert_eq!(here.time_of_day(at(NOW + 3 * DAY)), "10:00");
        assert_eq!(us.time_of_day(at(NOW + 5 * 60 * MINUTE)), "3:00 PM");
        assert_eq!(
            (here.widest_time(), us.widest_time()),
            ("00:00", "10:00 AM")
        );
        assert_eq!(here.date(today), "Thursday 17 December");
        assert_eq!(us.date(today), "Thursday, December 17");
        assert_eq!(here.date(today.plus(20)), "Wednesday 6 January 2027");
        assert_eq!(Calendar::weekday(today), "Thursday");
        assert_eq!(here.day_of_the_year(12, 5), "5 December");
        assert_eq!(us.day_of_the_year(12, 5), "December 5");
        assert_eq!(here.day_of_the_year(13, 5), "");
        assert_eq!(Calendar::month(1), "January");
        assert_eq!(Calendar::day_of_the_week(6), "Sunday");
        assert_eq!(Calendar::day_of_the_week(7), "");
    }

    #[test]
    fn a_search_has_short_days_and_the_users_dates() {
        let (here, us) = (calendar(NOW), american(NOW));
        let day = Day::new(2026, 12, 3).expect("a day");
        assert_eq!(
            (here.brief(day), us.brief(day)),
            ("3 Dec".into(), "Dec 3".into())
        );
        let before = Day::new(2025, 12, 3).expect("a day");
        assert_eq!(here.brief(before), "3 Dec 2025");
        assert_eq!(here.since(at(NOW - 93 * DAY)), "15 September");
        assert_eq!(us.since(at(NOW - 458 * DAY)), "September 15, 2025");
        assert_eq!(here.date_order(), DateOrder::DayFirst);
        assert_eq!(us.date_order(), DateOrder::MonthFirst);
        assert_eq!(here.week_start(), Weekday::Monday);
        assert_eq!(us.week_start(), Weekday::Sunday);
    }

    #[test]
    fn a_span_of_days_says_each_month_and_year_once() {
        let us = Calendar::new(Style::of("M/d/yy", "h:mm AP", 7), QTimeZone::utc(), at(NOW));
        let here = calendar(NOW);
        for (from, until, day_first, month_first) in [
            (0, 0, "17 December", "December 17"),
            (14, 4, "3 to 13 December", "December 3 to 13"),
            (
                23,
                4,
                "24 November to 13 December",
                "November 24 to December 13",
            ),
            (
                352,
                351,
                "30 to 31 December 2025",
                "December 30 to 31, 2025",
            ),
            (
                351,
                0,
                "31 December 2025 to 17 December 2026",
                "December 31, 2025 to December 17, 2026",
            ),
        ] {
            let (from, until) = (at(NOW - from * DAY), at(NOW - until * DAY));
            assert_eq!(here.days(from, until), day_first);
            assert_eq!(us.days(from, until), month_first);
        }
    }

    #[test]
    fn sections_are_the_designs() {
        let calendar = calendar(NOW);
        for (back, section) in [
            (-DAY, "Today"),
            (0, "Today"),
            (DAY, "Yesterday"),
            (2 * DAY, "Tuesday"),
            (3 * DAY, "Monday"),
            (4 * DAY, "Last week"),
            (10 * DAY, "Last week"),
            (11 * DAY, "Earlier this month"),
            (16 * DAY, "Earlier this month"),
            (17 * DAY, "November"),
            (340 * DAY, "January"),
            (351 * DAY, "December 2025"),
        ] {
            assert_eq!(calendar.section(at(NOW - back)), section, "{back}");
            let older = (back >= 4 * DAY).then(|| section.to_owned());
            assert_eq!(calendar.older_section(at(NOW - back)), older, "{back}");
        }
    }

    #[test]
    fn what_is_due_and_what_comes_back_have_their_sections() {
        // A Thursday; the week ends on Sunday.
        let thursday = calendar(NOW);
        let today = thursday.today().expect("a day");
        for (ahead, due, back) in [
            (-1, "Overdue", "Back today"),
            (0, "Today", "Back today"),
            (1, "Tomorrow", "Back tomorrow"),
            (2, "This week", "Back this week"),
            (3, "This week", "Back this week"),
            (4, "Later", "Back later"),
            (40, "Later", "Back later"),
        ] {
            assert_eq!(thursday.due_section(Some(today.plus(ahead))), due);
            let until = at(NOW + i64::from(ahead) * DAY);
            assert_eq!(thursday.back_section(until), back, "{ahead}");
        }
        assert_eq!(thursday.due_section(None), "No date");
        // On a Sunday tomorrow is next week, and says so before anything else.
        let sunday = calendar(NOW + 3 * DAY);
        assert_eq!(sunday.due_section(Some(today.plus(4))), "Tomorrow");
        assert_eq!(sunday.due_section(Some(today.plus(5))), "Later");
    }

    #[test]
    fn the_first_days_of_a_week_and_a_year_keep_the_order_of_the_sections() {
        // Monday 4 January 2027: yesterday was last week, and last week began last year.
        let monday = calendar(NOW + 18 * DAY);
        assert_eq!(monday.section(at(NOW + 17 * DAY)), "Yesterday");
        assert_eq!(monday.time(at(NOW + 17 * DAY)), "3 Jan");
        assert_eq!(monday.section(at(NOW + 16 * DAY)), "Last week");
        assert_eq!(monday.section(at(NOW + 11 * DAY)), "Last week");
        assert_eq!(monday.section(at(NOW + 10 * DAY)), "December 2026");
    }

    #[test]
    fn days_are_the_time_zones() {
        let zone = QTimeZone::from_iana(&QByteArray::from("Pacific/Auckland"));
        // 23:00 in Auckland, 13 hours ahead: the day began 23 hours ago.
        let calendar = Calendar::new(style(), zone, at(NOW));
        assert_eq!(calendar.time(at(NOW)), "23:00");
        assert_eq!(calendar.section(at(NOW - 23 * 60 * MINUTE)), "Today");
        let before = at(NOW - 23 * 60 * MINUTE - MINUTE);
        assert_eq!(calendar.section(before), "Yesterday");
    }

    #[test]
    fn what_comes_back_says_when() {
        let calendar = calendar(NOW);
        let hour = 60 * MINUTE;
        let ahead = |time: i64| {
            let (day, clock) = calendar.ahead(at(time));
            format!("{day} {clock}")
        };
        assert_eq!(ahead(NOW + 3 * hour), "today 13:00");
        assert_eq!(ahead(NOW + DAY - 2 * hour), "tomorrow 08:00");
        assert_eq!(ahead(NOW + 2 * DAY), "Saturday 10:00");
        assert_eq!(ahead(NOW + 6 * DAY), "Wednesday 10:00");
        assert_eq!(ahead(NOW + 7 * DAY), "24 December 10:00");
        assert_eq!(ahead(NOW + 20 * DAY), "6 January 2027 10:00");
        assert_eq!(calendar.ahead_short(at(NOW + 3 * hour)), "13:00");
        assert_eq!(calendar.ahead_short(at(NOW + 2 * DAY)), "Sat 10:00");
        assert_eq!(calendar.hour(8, 0), "08:00");
        let friday = calendar.today().expect("a day").plus(1);
        assert_eq!(calendar.short_date(friday), "Fri 18 Dec");
        assert_eq!(calendar.due(friday), "Friday 18 December");
        assert_eq!(calendar.due_short(friday), "Due tomorrow");
        assert_eq!(calendar.due_short(friday.plus(1)), "Due Sat");
        assert!(!calendar.is_past(friday));
        let us = american(NOW);
        assert_eq!(us.hour(13, 5), "1:05 PM");
        assert_eq!(us.short_date(friday), "Fri, Dec 18");
        assert_eq!(us.ahead(at(NOW + 7 * DAY)).0, "December 24");
    }

    #[test]
    fn the_title_of_a_view_says_its_days() {
        let day = |year, month, date| Day::new(year, month, date).unwrap();
        let (ours, theirs) = (calendar(NOW), american(NOW));
        let title = |first, last| {
            let of = |calendar: &Calendar| {
                (
                    calendar.stretch(first, last, false),
                    calendar.stretch(first, last, true),
                )
            };
            (of(&ours), of(&theirs))
        };
        let both = |long: &str, brief: &str| (long.to_owned(), brief.to_owned());
        assert_eq!(
            title(day(2026, 12, 14), day(2026, 12, 18)),
            (
                both("14–18 December 2026", "14–18 Dec"),
                both("December 14–18, 2026", "Dec 14–18")
            )
        );
        assert_eq!(
            title(day(2026, 11, 30), day(2026, 12, 4)),
            (
                both("30 November – 4 December 2026", "30 Nov – 4 Dec"),
                both("November 30 – December 4, 2026", "Nov 30 – Dec 4")
            )
        );
        assert_eq!(
            title(day(2026, 12, 28), day(2027, 1, 1)).0.0,
            "28 December 2026 – 1 January 2027"
        );
        assert_eq!(
            title(day(2026, 12, 15), day(2026, 12, 15)).0,
            both("15 December 2026", "15 Dec")
        );
        assert_eq!(ours.in_full(day(2026, 12, 15)), "Tuesday 15 December 2026");
        assert_eq!(ours.long_date(day(2027, 1, 4)), "Monday 4 January");
        assert_eq!(theirs.month_and_day(day(2026, 11, 30)), "Nov 30");
        assert_eq!(ours.month_and_day(day(2026, 11, 30)), "30 Nov");
        assert_eq!(
            (ours.hour_name(8), theirs.hour_name(20)),
            ("08:00".to_owned(), "8 PM".to_owned())
        );
        assert_eq!(Calendar::weekday_short(day(2026, 12, 15)), "Tue");
    }
}
