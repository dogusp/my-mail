//! A rule by which something repeats (`RRULE`, RFC 5545 3.3.10, with `SKIP` of RFC 7529).

use std::fmt;
use std::str::FromStr;

use jiff::civil::{Date, DateTime, Weekday};

use crate::time::CalendarTime;
use crate::zone::day_code;

/// Why a rule is not understood. The event is then shown once, and the rule stays as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum RuleError {
    /// It says nothing, or something that cannot be.
    #[error("the rule is not valid")]
    Invalid,
    /// It counts in another calendar than ours (`RSCALE=CHINESE`).
    #[error("the rule counts in a calendar that is not supported")]
    OtherCalendar,
}

/// What repeats: every so many of these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[allow(missing_docs, reason = "the names say it")]
pub enum Frequency {
    Secondly,
    Minutely,
    Hourly,
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

impl Frequency {
    const NAMES: [(Self, &str); 7] = [
        (Self::Secondly, "SECONDLY"),
        (Self::Minutely, "MINUTELY"),
        (Self::Hourly, "HOURLY"),
        (Self::Daily, "DAILY"),
        (Self::Weekly, "WEEKLY"),
        (Self::Monthly, "MONTHLY"),
        (Self::Yearly, "YEARLY"),
    ];
}

/// What becomes of a day that a month does not have (RFC 7529 4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Skip {
    /// There is none in that month.
    #[default]
    Omit,
    /// The last day before it.
    Backward,
    /// The first day after it.
    Forward,
}

/// A day of the week, and which one of the month or year.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WeekdayOf {
    /// 1 for the first, -1 for the last; 0 for every one.
    pub which: i8,
    /// The day, 1 for Monday to 7 for Sunday.
    day: i8,
}

impl WeekdayOf {
    /// Every such day.
    #[must_use]
    pub const fn every(day: Weekday) -> Self {
        Self::nth(0, day)
    }

    /// The first (1), second, … last (-1) such day.
    #[must_use]
    pub const fn nth(which: i8, day: Weekday) -> Self {
        Self {
            which,
            day: day.to_monday_one_offset(),
        }
    }

    /// The day of the week.
    #[must_use]
    pub fn day(self) -> Weekday {
        Weekday::from_monday_one_offset(self.day).unwrap_or(Weekday::Monday)
    }

    /// 0 for Monday to 6 for Sunday.
    pub(super) const fn index(self) -> i8 {
        self.day - 1
    }
}

/// A rule. Its lists are sorted and hold nothing twice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    /// What it repeats by.
    pub frequency: Frequency,
    /// Every how many of these; at least 1.
    pub interval: u32,
    /// After how many times it ends, the first one included.
    pub count: Option<u32>,
    /// When it ends. What begins then is the last one.
    pub until: Option<CalendarTime>,
    /// In which months, 1 to 12.
    pub months: Vec<u8>,
    /// In which weeks of the year (ISO 8601), 1 to 53, or counted from its end, -1 to -53.
    pub weeks: Vec<i8>,
    /// On which days of the year, 1 to 366 or -1 to -366.
    pub year_days: Vec<i16>,
    /// On which days of the month, 1 to 31 or -1 to -31.
    pub month_days: Vec<i8>,
    /// On which days of the week.
    pub weekdays: Vec<WeekdayOf>,
    /// At which hours.
    pub hours: Vec<i8>,
    /// At which minutes.
    pub minutes: Vec<i8>,
    /// At which seconds.
    pub seconds: Vec<i8>,
    /// Which ones of all these in one year, month, … (`BYSETPOS`): -1 is the last.
    pub positions: Vec<i16>,
    /// The day a week begins on.
    pub week_start: Weekday,
    /// What becomes of a 31st in a shorter month.
    pub skip: Skip,
    /// Parts nobody here knows, as they are written.
    others: Vec<(String, String)>,
}

impl Rule {
    /// Every one, for ever.
    #[must_use]
    pub const fn every(frequency: Frequency) -> Self {
        Self {
            frequency,
            interval: 1,
            count: None,
            until: None,
            months: Vec::new(),
            weeks: Vec::new(),
            year_days: Vec::new(),
            month_days: Vec::new(),
            weekdays: Vec::new(),
            hours: Vec::new(),
            minutes: Vec::new(),
            seconds: Vec::new(),
            positions: Vec::new(),
            week_start: Weekday::Monday,
            skip: Skip::Omit,
            others: Vec::new(),
        }
    }

    /// Whether it never ends.
    #[must_use]
    pub const fn is_endless(&self) -> bool {
        self.count.is_none() && self.until.is_none()
    }

    /// Follows a series that is moved from one day to another: a rule for Mondays becomes one for Tuesdays, the
    /// 3rd the 4th. A rule that names several days, or not the one the series was on, says something of its own
    /// and stays as it is.
    pub fn follow(&mut self, from: Date, to: Date) {
        if from == to {
            return;
        }
        // The first Monday of a month, or of the year where a yearly rule names no month.
        let is_of_year = self.frequency == Frequency::Yearly && self.months.is_empty();
        let place = |day: Date| {
            let (place, length) = if is_of_year {
                (day.day_of_year(), day.days_in_year())
            } else {
                (i16::from(day.day()), i16::from(day.days_in_month()))
            };
            ((place - 1) / 7 + 1, -((length - place) / 7 + 1))
        };
        if let [only] = self.weekdays.as_mut_slice()
            && only.day() == from.weekday()
        {
            let (old_first, old_last) = place(from);
            let (first, last) = place(to);
            let which = i16::from(only.which);
            let new = if which == 0 {
                Some(0)
            } else if which == old_last {
                Some(if last == -1 { -1 } else { first })
            } else {
                (which == old_first).then_some(first)
            };
            if let Some(new) = new.and_then(|new| i8::try_from(new).ok()) {
                *only = WeekdayOf::nth(new, to.weekday());
            }
        }
        if self.month_days == [from.day()] {
            self.month_days = vec![to.day()];
        }
        if self.months == [from.month().unsigned_abs()] {
            self.months = vec![to.month().unsigned_abs()];
        }
    }

    /// The same for the time of day, where the rule names it: some programs always do.
    pub(crate) fn follow_clock(&mut self, from: DateTime, to: DateTime) {
        for (list, from, to) in [
            (&mut self.hours, from.hour(), to.hour()),
            (&mut self.minutes, from.minute(), to.minute()),
            (&mut self.seconds, from.second(), to.second()),
        ] {
            if *list == [from] {
                *list = vec![to];
            }
        }
    }

    /// Whether it names its days, and `moved`, what became of it when its series was moved, has the same.
    pub(crate) fn stays_on_its_days(&self, moved: &Self) -> bool {
        let days = |rule: &Self| (rule.weekdays.clone(), rule.month_days.clone());
        let names_days =
            !(self.weekdays.is_empty() && self.month_days.is_empty() && self.year_days.is_empty());
        names_days && days(self) == days(moved)
    }

    /// The same for the hours.
    pub(crate) fn stays_at_its_times(&self, moved: &Self) -> bool {
        !self.hours.is_empty() && self.hours == moved.hours
    }

    /// Moves every day of it by as much, for a series of which each one is moved by as much. Where a rule has no words for that
    /// it finds others then, which whoever calls this has to look for.
    pub(crate) fn shift(&mut self, from: Date, to: Date) {
        if from == to {
            return;
        }
        let days = to.duration_since(from).as_hours() / 24;
        if self.frequency > Frequency::Weekly {
            if self.shift_in_months(days).is_none() {
                self.follow(from, to);
            }
            return;
        }
        for weekday in &mut self.weekdays {
            *weekday = WeekdayOf::nth(weekday.which, weekday.day().wrapping_add(days));
        }
        tidy(&mut self.weekdays);
        self.week_start = self.week_start.wrapping_add(days);
    }

    /// The days of a month or year moved by `days`, where all of them stay in the same one, however long it is. The day after the
    /// second Monday is the Tuesday from the 9th to the 15th. `None`, and nothing is done, where that cannot be said.
    fn shift_in_months(&mut self, days: i64) -> Option<()> {
        // From the start or from the end, but not from one into the other.
        let moved = |day: i16, most: i64| {
            let new = i64::from(day) + days;
            let is_inside = |day: i64| (1..=most).contains(&day.abs());
            let stays = is_inside(day.into()) && is_inside(new) && (day > 0) == (new > 0);
            i16::try_from(new).ok().filter(|_| stays)
        };
        // Every month has them.
        let in_month = |day: i16| i8::try_from(moved(day, 28)?).ok();
        let on_other_day =
            |day: &WeekdayOf| WeekdayOf::nth(day.which, day.day().wrapping_add(days));
        if !self.weeks.is_empty() {
            return None;
        }
        match (self.weekdays.as_slice(), self.month_days.as_slice()) {
            ([], []) => {
                let new: Option<Vec<i16>> =
                    self.year_days.iter().map(|day| moved(*day, 365)).collect();
                self.year_days = new.filter(|new| !new.is_empty())?;
            }
            _ if !self.year_days.is_empty() => return None,
            (weekdays, month_days @ [_, ..]) if weekdays.iter().all(|day| day.which == 0) => {
                let new: Option<Vec<i8>> = month_days
                    .iter()
                    .map(|day| in_month((*day).into()))
                    .collect();
                let new = new?;
                self.weekdays = weekdays.iter().map(on_other_day).collect();
                self.month_days = new;
            }
            // Of a month, that is, not of the year.
            ([only], [])
                if (1..=4).contains(&only.which.abs())
                    && self.positions.is_empty()
                    && (self.frequency == Frequency::Monthly || !self.months.is_empty()) =>
            {
                let which = i16::from(only.which);
                let first = if which > 0 { which * 7 - 6 } else { which * 7 };
                let new: Option<Vec<i8>> = (first..first + 7).map(in_month).collect();
                let new = new?;
                let weekday = only.day().wrapping_add(days);
                if days % 7 == 0 {
                    let by = i8::try_from(days / 7).ok()?;
                    self.weekdays = vec![WeekdayOf::nth(only.which + by, weekday)];
                } else {
                    self.weekdays = vec![WeekdayOf::every(weekday)];
                    self.month_days = new;
                }
            }
            _ => return None,
        }
        Some(())
    }

    /// Moves every hour, minute and second it names by as much, where they stay on their day, in their hour and in their minute.
    pub(crate) fn shift_clock(&mut self, from: DateTime, to: DateTime) {
        for (list, by, most) in [
            (&mut self.hours, to.hour() - from.hour(), 23),
            (&mut self.minutes, to.minute() - from.minute(), 59),
            (&mut self.seconds, to.second() - from.second(), 59),
        ] {
            let mut new = list.iter().map(|one| one.saturating_add(by));
            if new.all(|one| (0..=most).contains(&one)) {
                for one in list {
                    *one = one.saturating_add(by);
                }
            }
        }
    }

    /// Says what it left to its start (RFC 5545 3.3.10), where another start would say something else.
    pub(crate) fn say(&mut self, start: DateTime, next: DateTime, is_of_days: bool) {
        let says_no_day = self.weeks.is_empty()
            && self.year_days.is_empty()
            && self.month_days.is_empty()
            && self.weekdays.is_empty();
        let is_other_day = start.day() != next.day();
        let is_other_month = start.month() != next.month();
        let weekday = WeekdayOf::every(start.weekday());
        let is_other_weekday = start.weekday() != next.weekday();
        match self.frequency {
            Frequency::Yearly if says_no_day && (is_other_day || is_other_month) => {
                self.month_days = vec![start.day()];
                if self.months.is_empty() {
                    self.months = vec![start.month().unsigned_abs()];
                }
            }
            // The weekday, where the rule says nothing but the week.
            Frequency::Yearly
                if is_other_weekday
                    && !self.weeks.is_empty()
                    && self.year_days.is_empty()
                    && self.month_days.is_empty()
                    && self.weekdays.is_empty() =>
            {
                self.weekdays = vec![weekday];
            }
            Frequency::Monthly if says_no_day && is_other_day => {
                self.month_days = vec![start.day()];
            }
            Frequency::Weekly if self.weekdays.is_empty() && is_other_weekday => {
                self.weekdays = vec![weekday];
            }
            _ => {}
        }
        if is_of_days {
            return;
        }
        for (list, below, from, to) in [
            (&mut self.hours, Frequency::Daily, start.hour(), next.hour()),
            (
                &mut self.minutes,
                Frequency::Hourly,
                start.minute(),
                next.minute(),
            ),
            (
                &mut self.seconds,
                Frequency::Minutely,
                start.second(),
                next.second(),
            ),
        ] {
            if list.is_empty() && self.frequency >= below && from != to {
                *list = vec![from];
            }
        }
    }

    /// Reads a rule.
    ///
    /// # Errors
    /// When it has no frequency, a part holds something that cannot be, or it is in another calendar.
    pub fn parse(text: &str) -> Result<Self, RuleError> {
        let mut rule = Self::every(Frequency::Daily);
        let mut frequency = None;
        for part in text.trim().split(';') {
            let Some((name, value)) = part.split_once('=') else {
                if part.trim().is_empty() {
                    continue;
                }
                return Err(RuleError::Invalid);
            };
            let (name, value) = (name.trim().to_ascii_uppercase(), value.trim());
            // `BYDAY=` is written by programs that mean nothing by it.
            if value.is_empty() {
                continue;
            }
            match name.as_str() {
                "FREQ" => {
                    let found = Frequency::NAMES
                        .iter()
                        .find(|(_, name)| name.eq_ignore_ascii_case(value));
                    frequency = Some(found.ok_or(RuleError::Invalid)?.0);
                }
                "INTERVAL" => {
                    rule.interval = value.parse::<u32>().map_err(|_| RuleError::Invalid)?.max(1);
                }
                "COUNT" => rule.count = Some(value.parse().map_err(|_| RuleError::Invalid)?),
                "UNTIL" => {
                    rule.until = Some(CalendarTime::parse(value, None).ok_or(RuleError::Invalid)?);
                }
                "BYMONTH" => rule.months = numbers(value, 1, 12, false)?,
                "BYWEEKNO" => rule.weeks = numbers(value, 1, 53, true)?,
                "BYYEARDAY" => rule.year_days = numbers(value, 1, 366, true)?,
                "BYMONTHDAY" => rule.month_days = numbers(value, 1, 31, true)?,
                "BYDAY" => rule.weekdays = weekdays(value)?,
                "BYHOUR" => rule.hours = numbers(value, 0, 23, false)?,
                "BYMINUTE" => rule.minutes = numbers(value, 0, 59, false)?,
                // There is no leap second on the clocks here.
                "BYSECOND" => rule.seconds = numbers(value, 0, 60, false)?,
                "BYSETPOS" => rule.positions = numbers(value, 1, 366, true)?,
                "WKST" => rule.week_start = weekday(value).ok_or(RuleError::Invalid)?,
                "RSCALE" if value.eq_ignore_ascii_case("GREGORIAN") => {}
                "RSCALE" => return Err(RuleError::OtherCalendar),
                "SKIP" => {
                    rule.skip = match value.to_ascii_uppercase().as_str() {
                        "OMIT" => Skip::Omit,
                        "BACKWARD" => Skip::Backward,
                        "FORWARD" => Skip::Forward,
                        _ => return Err(RuleError::Invalid),
                    };
                }
                _ => rule.others.push((name, value.to_owned())),
            }
        }
        rule.frequency = frequency.ok_or(RuleError::Invalid)?;
        Ok(rule)
    }
}

/// A list of numbers from `from` to `to`, or the same counted from the end where `is_signed`.
fn numbers<T>(text: &str, from: i16, to: i16, is_signed: bool) -> Result<Vec<T>, RuleError>
where
    T: TryFrom<i16> + Ord,
{
    let mut list = Vec::new();
    for part in text
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
    {
        let number = i16::from_str(part).map_err(|_| RuleError::Invalid)?;
        let size = if is_signed { number.abs() } else { number };
        if !(from..=to).contains(&size) {
            return Err(RuleError::Invalid);
        }
        list.push(T::try_from(number).map_err(|_| RuleError::Invalid)?);
    }
    tidy(&mut list);
    Ok(list)
}

fn tidy<T: Ord>(list: &mut Vec<T>) {
    list.sort_unstable();
    list.dedup();
}

fn weekday(text: &str) -> Option<Weekday> {
    Weekday::Monday
        .cycle_forward()
        .take(7)
        .find(|day| day_code(*day).eq_ignore_ascii_case(text))
}

fn weekdays(text: &str) -> Result<Vec<WeekdayOf>, RuleError> {
    let mut list = Vec::new();
    for part in text
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
    {
        let at = part.len().saturating_sub(2);
        let (which, day) = part.split_at_checked(at).ok_or(RuleError::Invalid)?;
        let day = weekday(day).ok_or(RuleError::Invalid)?;
        let which = match which.trim() {
            "" => 0,
            which => i8::from_str(which)
                .ok()
                .filter(|which| (1..=53).contains(&which.abs()))
                .ok_or(RuleError::Invalid)?,
        };
        list.push(WeekdayOf::nth(which, day));
    }
    tidy(&mut list);
    Ok(list)
}

impl FromStr for Rule {
    type Err = RuleError;

    fn from_str(text: &str) -> Result<Self, RuleError> {
        Self::parse(text)
    }
}

impl fmt::Display for Rule {
    /// As it is written in a file.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fn list<T: fmt::Display>(
            formatter: &mut fmt::Formatter<'_>,
            name: &str,
            values: &[T],
        ) -> fmt::Result {
            for (at, value) in values.iter().enumerate() {
                if at == 0 {
                    write!(formatter, ";{name}={value}")?;
                } else {
                    write!(formatter, ",{value}")?;
                }
            }
            Ok(())
        }
        let name = Frequency::NAMES
            .iter()
            .find_map(|(known, name)| (*known == self.frequency).then_some(*name))
            .unwrap_or("DAILY");
        if self.skip != Skip::Omit {
            formatter.write_str("RSCALE=GREGORIAN;")?;
        }
        write!(formatter, "FREQ={name}")?;
        if let Some(count) = self.count {
            write!(formatter, ";COUNT={count}")?;
        }
        if let Some(until) = &self.until {
            write!(formatter, ";UNTIL={}", until.value())?;
        }
        if self.interval > 1 {
            write!(formatter, ";INTERVAL={}", self.interval)?;
        }
        list(formatter, "BYMONTH", &self.months)?;
        list(formatter, "BYWEEKNO", &self.weeks)?;
        list(formatter, "BYYEARDAY", &self.year_days)?;
        list(formatter, "BYMONTHDAY", &self.month_days)?;
        let days: Vec<String> = self
            .weekdays
            .iter()
            .map(|day| match day.which {
                0 => day_code(day.day()).to_owned(),
                which => format!("{which}{}", day_code(day.day())),
            })
            .collect();
        list(formatter, "BYDAY", &days)?;
        list(formatter, "BYHOUR", &self.hours)?;
        list(formatter, "BYMINUTE", &self.minutes)?;
        list(formatter, "BYSECOND", &self.seconds)?;
        list(formatter, "BYSETPOS", &self.positions)?;
        if self.week_start != Weekday::Monday {
            write!(formatter, ";WKST={}", day_code(self.week_start))?;
        }
        match self.skip {
            Skip::Omit => {}
            Skip::Backward => formatter.write_str(";SKIP=BACKWARD")?,
            Skip::Forward => formatter.write_str(";SKIP=FORWARD")?,
        }
        for (name, value) in &self.others {
            write!(formatter, ";{name}={value}")?;
        }
        Ok(())
    }
}
