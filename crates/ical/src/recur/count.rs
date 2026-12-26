//! Counting a rule out.
//!
//! A rule is counted period by period: a year, a month, a week, a day, an hour, … whatever it repeats by. In each
//! one the days are found that every part of the rule allows, and the times of day beside them; together they
//! are never written out, however many they are (a hostile rule can have 31 million in a year), but looked up
//! one at a time by their number. That number is also what `BYSETPOS` counts.
//!
//! Everything is counted on the clock (`DateTime`), as RFC 5545 means it, and made a moment afterwards. A time the
//! clocks skip is therefore moved by what they skip, not left out as RFC 5545 3.3.10 has it: a meeting at 2:30 that is
//! gone on one Sunday in spring would be missed, and all calendars people use show it.

use jiff::Timestamp;
use jiff::civil::{Date, DateTime};
use jiff::tz::{Offset, TimeZone};

use super::rule::{Frequency, Rule, Skip, WeekdayOf};
use crate::time::CalendarTime;

/// How much may still be counted. A step is a period looked at or a time found: some hundred nanoseconds.
#[derive(Debug)]
pub(crate) struct Steps(u32);

impl Steps {
    pub(crate) const fn new(most: u32) -> Self {
        Self(most)
    }

    /// Whether something was left uncounted.
    pub(crate) const fn are_used_up(&self) -> bool {
        self.0 == 0
    }

    pub(crate) const fn left(&self) -> u32 {
        self.0
    }

    /// Gives back what was taken.
    pub(crate) const fn give(&mut self, steps: u32) {
        self.0 = self.0.saturating_add(steps);
    }

    pub(crate) fn take(&mut self, steps: u32) -> bool {
        self.0 = self.0.saturating_sub(steps);
        self.0 > 0
    }
}

const DAY: i64 = 86_400;

/// Seconds since 1970 as if the clock were in UTC.
fn seconds(at: DateTime) -> i64 {
    // jiff has no moment for the last day of the year 9999, but it can still be counted.
    Offset::UTC.to_timestamp(at).map_or_else(
        |_| {
            at.duration_since(DateTime::constant(1970, 1, 1, 0, 0, 0, 0))
                .as_secs()
        },
        Timestamp::as_second,
    )
}

fn clock(seconds: i64) -> Option<DateTime> {
    let at = Timestamp::from_second(seconds).ok()?;
    Some(Offset::UTC.to_datetime(at)).filter(|at| at.year() <= 9999)
}

/// Days since 1970.
fn day_number(date: Date) -> i64 {
    seconds(date.at(0, 0, 0, 0)).div_euclid(DAY)
}

fn date_of(day: i64) -> Option<Date> {
    clock(day.checked_mul(DAY)?).map(DateTime::date)
}

/// 0 for Monday: 1970 began on a Thursday.
fn weekday_index(day: i64) -> i64 {
    (day + 3).rem_euclid(7)
}

/// How many of what `rule` repeats by lie between two times: the years, the months, the weeks as it counts them, …
fn periods(rule: &Rule, from: DateTime, to: DateTime) -> i64 {
    let years = i64::from(to.year()) - i64::from(from.year());
    let begins = i64::from(rule.week_start.to_monday_zero_offset());
    let week = |at: DateTime| {
        let day = day_number(at.date());
        (day - (weekday_index(day) - begins).rem_euclid(7)).div_euclid(7)
    };
    let each = |length: i64| seconds(to).div_euclid(length) - seconds(from).div_euclid(length);
    match rule.frequency {
        Frequency::Yearly => years,
        Frequency::Monthly => years * 12 + i64::from(to.month()) - i64::from(from.month()),
        Frequency::Weekly => week(to) - week(from),
        Frequency::Daily => each(DAY),
        Frequency::Hourly => each(3600),
        Frequency::Minutely => each(60),
        Frequency::Secondly => each(1),
    }
}

/// Whether a rule that began at `from` finds the same when it begins at `to`, as far as its interval goes: every second week
/// has to stay the same weeks.
pub(crate) fn is_in_step(rule: &Rule, from: DateTime, to: DateTime) -> bool {
    periods(rule, from, to).rem_euclid(i64::from(rule.interval)) == 0
}

/// The times of day a period has: every hour with every minute with every second.
#[derive(Debug, Clone, Default)]
struct Clocks {
    hours: Vec<i8>,
    minutes: Vec<i8>,
    seconds: Vec<i8>,
}

impl Clocks {
    const fn len(&self) -> usize {
        self.hours.len() * self.minutes.len() * self.seconds.len()
    }

    /// The seconds since midnight of the time with this number.
    fn get(&self, at: usize) -> i64 {
        let (at, second) = (at / self.seconds.len(), at % self.seconds.len());
        let (hour, minute) = (at / self.minutes.len(), at % self.minutes.len());
        i64::from(self.hours[hour]) * 3600
            + i64::from(self.minutes[minute]) * 60
            + i64::from(self.seconds[second])
    }
}

/// The times of a rule on the clock, from its start on, in order.
struct Times<'a> {
    rule: &'a Rule,
    start: i64,
    start_day: i64,
    start_date: Date,
    /// What the rule leaves to its start.
    months: Vec<u8>,
    month_days: Vec<i8>,
    weekdays: Vec<WeekdayOf>,
    /// The same for each day of the week, Monday first: a bit for each `which`, that of 0 in the middle. A rule can name hundreds, and
    /// they are asked about for every day.
    marks: [u128; 7],
    /// The number of the next period to look at.
    next_period: i64,
    days: Vec<i64>,
    clocks: Clocks,
    /// Which numbers of this period count, when not all of them do.
    positions: Option<Vec<usize>>,
    /// The next in `positions`, or the next number.
    next: usize,
    /// Nothing before this, nor twice.
    after: i64,
    /// Nothing after this is looked for. A rule can go on for ever without being met once.
    stop: i64,
}

/// The bit of "the first" (1), "the last" (-1) and every such day (0), up to 63.
const fn mark(which: i16) -> u128 {
    if which < -63 || which > 63 {
        return 0;
    }
    1 << (which + 63)
}

impl<'a> Times<'a> {
    /// `is_after`: leaves out the start itself.
    fn new(rule: &'a Rule, start: DateTime, is_after: bool) -> Self {
        let date = start.date();
        let seconds_of_start = seconds(start);
        let mut times = Self {
            rule,
            start: seconds_of_start,
            start_day: day_number(date),
            start_date: date,
            months: rule.months.clone(),
            month_days: rule.month_days.clone(),
            weekdays: rule.weekdays.clone(),
            marks: [0; 7],
            next_period: 0,
            days: Vec::new(),
            clocks: Clocks::default(),
            positions: None,
            next: 0,
            after: seconds_of_start - i64::from(!is_after),
            stop: i64::MAX,
        };
        times.fill_in();
        for weekday in &times.weekdays {
            let marks = usize::try_from(weekday.index()).ok();
            if let Some(marks) = marks.and_then(|index| times.marks.get_mut(index)) {
                *marks |= mark(weekday.which.into());
            }
        }
        let or = |list: &[i8], own: i8| {
            if list.is_empty() {
                vec![own]
            } else {
                list.to_vec()
            }
        };
        times.clocks = Clocks {
            hours: or(&rule.hours, start.hour()),
            minutes: or(&rule.minutes, start.minute()),
            seconds: or(&rule.seconds, start.second()),
        };
        times.clocks.seconds.retain(|second| *second < 60);
        times
    }

    /// What a rule does not say comes from the start (RFC 5545 3.3.10, "Information, not contained in the rule").
    fn fill_in(&mut self) {
        let rule = self.rule;
        let day = self.start_date.day();
        let weekday = WeekdayOf::every(self.start_date.weekday());
        let says_no_day = rule.weeks.is_empty()
            && rule.year_days.is_empty()
            && rule.month_days.is_empty()
            && rule.weekdays.is_empty();
        match rule.frequency {
            Frequency::Yearly if says_no_day => {
                self.month_days = vec![day];
                if self.months.is_empty() {
                    self.months = vec![self.start_date.month().unsigned_abs()];
                }
            }
            Frequency::Yearly
                if !rule.weeks.is_empty()
                    && rule.weekdays.is_empty()
                    && rule.month_days.is_empty()
                    && rule.year_days.is_empty() =>
            {
                self.weekdays = vec![weekday];
            }
            Frequency::Monthly if says_no_day => self.month_days = vec![day],
            Frequency::Weekly if rule.weekdays.is_empty() => self.weekdays = vec![weekday],
            _ => {}
        }
    }

    /// Goes on at the period in which `at` is, or the one before.
    fn skip_to(&mut self, at: DateTime) {
        let seconds = seconds(at);
        if seconds <= self.start {
            return;
        }
        let there = at.date();
        let years = i64::from(there.year()) - i64::from(self.start_date.year());
        let months = years * 12 + i64::from(there.month()) - i64::from(self.start_date.month());
        let units = match self.rule.frequency {
            Frequency::Yearly => years,
            Frequency::Monthly => months,
            Frequency::Weekly => (seconds - self.start) / (7 * DAY),
            Frequency::Daily => (seconds - self.start) / DAY,
            Frequency::Hourly => (seconds - self.start) / 3600,
            Frequency::Minutely => (seconds - self.start) / 60,
            Frequency::Secondly => seconds - self.start,
        };
        let period = units / i64::from(self.rule.interval) - 1;
        self.next_period = self.next_period.max(period);
        self.after = self.after.max(seconds - 1);
    }

    /// Whether a period that begins on this day is after everything that is looked for. The weeks and moved days
    /// of a period can begin up to a week before it.
    const fn is_past(&self, day: i64) -> bool {
        day > self.stop.div_euclid(DAY) + 7
    }

    /// The next time, in seconds; `None` at the end, or when there are no steps left.
    fn next(&mut self, steps: &mut Steps) -> Option<i64> {
        // Only at a leap second, which no clock here shows.
        if !self.rule.seconds.is_empty() && self.rule.seconds.iter().all(|second| *second >= 60) {
            return None;
        }
        loop {
            while let Some(at) = self.take() {
                if at > self.stop {
                    return None;
                }
                if at > self.after {
                    self.after = at;
                    return steps.take(1).then_some(at);
                }
            }
            if !steps.take(1) {
                return None;
            }
            self.fill_period(steps)?;
        }
    }

    const fn count(&self) -> usize {
        match &self.positions {
            Some(positions) => positions.len(),
            None => self.days.len() * self.clocks.len(),
        }
    }

    fn get(&self, index: usize) -> i64 {
        let number = match &self.positions {
            Some(positions) => positions[index],
            None => index,
        };
        let clocks = self.clocks.len();
        self.days[number / clocks] * DAY + self.clocks.get(number % clocks)
    }

    fn take(&mut self) -> Option<i64> {
        (self.next < self.count()).then(|| {
            self.next += 1;
            self.get(self.next - 1)
        })
    }

    /// Finds the days and times of the next period, which may be none. `None` when there are no more periods.
    fn fill_period(&mut self, steps: &mut Steps) -> Option<()> {
        self.days.clear();
        self.positions = None;
        self.next = 0;
        let number = self.next_period;
        self.next_period += 1;
        let by = number.checked_mul(i64::from(self.rule.interval))?;
        match self.rule.frequency {
            Frequency::Yearly => {
                let year = i16::try_from(i64::from(self.start_date.year()) + by).ok()?;
                if self.is_past(day_number(Date::new(year, 1, 1).ok()?)) {
                    return None;
                }
                steps.take(12);
                self.fill_year(year)?;
            }
            Frequency::Monthly => {
                let month =
                    i64::from(self.start_date.year()) * 12 + i64::from(self.start_date.month() - 1);
                let month = month + by;
                let year = i16::try_from(month.div_euclid(12)).ok()?;
                let month = i8::try_from(month.rem_euclid(12)).ok()? + 1;
                if self.is_past(day_number(Date::new(year, month, 1).ok()?)) {
                    return None;
                }
                self.fill_month(year, month)?;
            }
            Frequency::Weekly => {
                let begins = i64::from(self.rule.week_start.to_monday_zero_offset());
                let week = self.start_day - (weekday_index(self.start_day) - begins).rem_euclid(7);
                let first = week.checked_add(by.checked_mul(7)?)?;
                if self.is_past(first) {
                    return None;
                }
                self.fill_days(first, first + 6)?;
            }
            Frequency::Daily => {
                let day = self.start_day.checked_add(by)?;
                if self.is_past(day) {
                    return None;
                }
                self.fill_days(day, day)?;
            }
            Frequency::Hourly => self.fill_time(number, 3600)?,
            Frequency::Minutely => self.fill_time(number, 60)?,
            Frequency::Secondly => self.fill_time(number, 1)?,
        }
        self.choose_positions();
        // Not one after the other: a day has up to 86,400 times.
        let (mut from, mut to) = (0, self.count());
        while from < to {
            let middle = usize::midpoint(from, to);
            if self.get(middle) <= self.after {
                from = middle + 1;
            } else {
                to = middle;
            }
        }
        self.next = from;
        Some(())
    }

    fn choose_positions(&mut self) {
        if self.rule.positions.is_empty() {
            return;
        }
        let count = self.days.len() * self.clocks.len();
        let mut chosen: Vec<usize> = self
            .rule
            .positions
            .iter()
            .filter_map(|position| {
                let size = usize::from(position.unsigned_abs());
                if *position > 0 {
                    Some(size - 1).filter(|at| *at < count)
                } else {
                    count.checked_sub(size)
                }
            })
            .collect();
        chosen.sort_unstable();
        chosen.dedup();
        self.positions = Some(chosen);
    }

    fn fill_year(&mut self, year: i16) -> Option<()> {
        if !self.rule.weeks.is_empty() {
            return self.fill_weeks(year);
        }
        if self.moves_days() {
            for month in 1..=12 {
                self.fill_month(year, month)?;
            }
            self.days.dedup();
            return Some(());
        }
        // A whole year only where the rule does not say which months.
        if self.months.is_empty() {
            let first = Date::new(year, 1, 1).ok()?;
            let from = day_number(first);
            return self.fill_days(from, from + i64::from(first.days_in_year()) - 1);
        }
        for month in self.months.clone() {
            self.fill_month(year, i8::try_from(month).ok()?)?;
        }
        Some(())
    }

    /// Whether days a month does not have are moved.
    fn moves_days(&self) -> bool {
        self.rule.skip != Skip::Omit
            && !self.month_days.is_empty()
            && self.rule.frequency >= Frequency::Monthly
    }

    fn fill_month(&mut self, year: i16, month: i8) -> Option<()> {
        let first = Date::new(year, month, 1).ok()?;
        let from = day_number(first);
        let length = i64::from(first.days_in_month());
        if !self.moves_days() {
            return self.fill_days(from, from + length - 1);
        }
        if !self.is_month(month) {
            return Some(());
        }
        let mut days: Vec<i64> = self
            .month_days
            .iter()
            .map(|day| {
                let day = i64::from(*day);
                let day = if day > 0 { day } else { length + 1 + day };
                // The first of the next month, or the last of the one before, can be meant too.
                let day = match (self.rule.skip, day) {
                    (Skip::Forward, day) if day > length => length + 1,
                    (_, day) if day > length => length,
                    (Skip::Forward, day) if day < 1 => 1,
                    (_, day) if day < 1 => 0,
                    (_, day) => day,
                };
                from + day - 1
            })
            .collect();
        days.sort_unstable();
        days.dedup();
        for day in days {
            let date = date_of(day)?;
            if self.is_weekday(day, date) && self.is_year_day(date) {
                self.days.push(day);
            }
        }
        Some(())
    }

    /// The weeks of a year as ISO 8601 has them: they can reach into the years beside it.
    fn fill_weeks(&mut self, year: i16) -> Option<()> {
        let begins = i64::from(self.rule.week_start.to_monday_zero_offset());
        // Week 1 is the one with the 4th of January.
        let first_week = |year: i16| {
            let fourth = day_number(Date::new(year, 1, 4).ok()?);
            Some(fourth - (weekday_index(fourth) - begins).rem_euclid(7))
        };
        let first = first_week(year)?;
        let weeks = (first_week(year.checked_add(1)?)? - first) / 7;
        let mut chosen: Vec<i64> = self
            .rule
            .weeks
            .iter()
            .map(|week| {
                let week = i64::from(*week);
                if week > 0 { week } else { weeks + 1 + week }
            })
            .filter(|week| (1..=weeks).contains(week))
            .collect();
        chosen.sort_unstable();
        chosen.dedup();
        for week in chosen {
            let from = first + (week - 1) * 7;
            self.fill_days(from, from + 6)?;
        }
        Some(())
    }

    /// Takes the days from one to another that every part of the rule allows.
    fn fill_days(&mut self, from: i64, to: i64) -> Option<()> {
        let mut date = date_of(from)?;
        for day in from..=to {
            if day > from {
                match date.tomorrow() {
                    Ok(next) => date = next,
                    Err(_) => break,
                }
            }
            if self.is_day(day, date) {
                self.days.push(day);
            }
        }
        Some(())
    }

    fn is_day(&self, day: i64, date: Date) -> bool {
        self.is_month(date.month())
            && (self.month_days.is_empty()
                || is_in(&self.month_days, date.day(), date.days_in_month()))
            && self.is_year_day(date)
            && self.is_weekday(day, date)
    }

    fn is_month(&self, month: i8) -> bool {
        self.months.is_empty() || self.months.contains(&month.unsigned_abs())
    }

    fn is_year_day(&self, date: Date) -> bool {
        self.rule.year_days.is_empty()
            || is_in(
                &self.rule.year_days,
                date.day_of_year(),
                date.days_in_year(),
            )
    }

    fn is_weekday(&self, day: i64, date: Date) -> bool {
        if self.weekdays.is_empty() {
            return true;
        }
        let index = weekday_index(day);
        // "The first Monday" is one of a month, or of a year when no month is said.
        let (place, length) = match self.rule.frequency {
            Frequency::Yearly if !self.rule.weeks.is_empty() => (0, 0),
            Frequency::Yearly if self.rule.months.is_empty() => {
                (date.day_of_year(), date.days_in_year())
            }
            Frequency::Yearly | Frequency::Monthly => {
                (i16::from(date.day()), i16::from(date.days_in_month()))
            }
            _ => (0, 0),
        };
        let from_start = (place - 1).div_euclid(7) + 1;
        let from_end = -((length - place).div_euclid(7) + 1);
        let marks = usize::try_from(index).ok();
        let marks = marks.and_then(|index| self.marks.get(index).copied());
        let counts = if length == 0 {
            u128::MAX
        } else {
            mark(0) | mark(from_start) | mark(from_end)
        };
        marks.is_some_and(|marks| marks & counts != 0)
    }

    /// Goes on with the first period at or after `to`.
    fn pass_to(&mut self, to: i64, begins: i64, step: i64) {
        let periods = (to - begins + step - 1).div_euclid(step);
        self.next_period = self.next_period.max(periods);
    }

    /// One hour, minute or second. Where the rule has no day, hour or minute for it, the periods up to the
    /// next one are passed over at once.
    fn fill_time(&mut self, number: i64, unit: i64) -> Option<()> {
        let step = unit * i64::from(self.rule.interval);
        let begins = self.start.div_euclid(unit) * unit;
        let at = begins.checked_add(number.checked_mul(step)?)?;
        if at > self.stop {
            return None;
        }
        let there = clock(at)?;
        let day = at.div_euclid(DAY);
        let has = |list: &[i8], value: i8| list.is_empty() || list.contains(&value);
        if !self.is_day(day, there.date()) {
            self.pass_to((day + 1) * DAY, begins, step);
            return Some(());
        }
        if !has(&self.rule.hours, there.hour()) {
            self.pass_to((at.div_euclid(3600) + 1) * 3600, begins, step);
            return Some(());
        }
        if unit < 3600 && !has(&self.rule.minutes, there.minute()) {
            self.pass_to((at.div_euclid(60) + 1) * 60, begins, step);
            return Some(());
        }
        if unit == 1 && !has(&self.rule.seconds, there.second()) {
            return Some(());
        }
        self.days.push(day);
        self.clocks.hours = vec![there.hour()];
        if unit < 3600 {
            self.clocks.minutes = vec![there.minute()];
        }
        if unit == 1 {
            self.clocks.seconds = vec![there.second()];
        }
        Some(())
    }
}

/// Whether `list` has `at`, counted from the start (1) or from the end (-1) of `length`.
fn is_in<T>(list: &[T], at: T, length: T) -> bool
where
    T: Ord + Copy + Into<i16> + TryFrom<i16>,
{
    let from_end = T::try_from(at.into() - length.into() - 1);
    list.binary_search(&at).is_ok()
        || from_end.is_ok_and(|from_end| list.binary_search(&from_end).is_ok())
}

/// The times of a rule with their moments, up to its end.
pub(crate) struct RuleRun<'a> {
    times: Times<'a>,
    zone: &'a TimeZone,
    left: Option<u32>,
    until: Option<End>,
}

/// The end of a rule.
enum End {
    /// The last moment.
    At(Timestamp),
    /// The last time on the clock.
    Clock(i64),
}

impl<'a> RuleRun<'a> {
    /// All times of a rule from `start` on, the start itself only where the rule has it.
    pub(crate) fn from(rule: &'a Rule, start: DateTime, zone: &'a TimeZone) -> Self {
        Self::new(rule, start, zone, false)
    }

    /// The times of a rule after `start`, which is always the first time, whether the rule has it or not, and is
    /// not given again.
    pub(crate) fn after(rule: &'a Rule, start: DateTime, zone: &'a TimeZone) -> Self {
        Self::new(rule, start, zone, true)
    }

    fn new(rule: &'a Rule, start: DateTime, zone: &'a TimeZone, is_after: bool) -> Self {
        let until = rule.until.as_ref().map(|until| match until {
            // All of that day.
            CalendarTime::Day(day) => End::Clock(day_number(*day) * DAY + DAY - 1),
            CalendarTime::Utc(at) => match Offset::UTC.to_timestamp(*at) {
                Ok(at) => End::At(at),
                Err(_) => End::Clock(i64::MAX),
            },
            CalendarTime::Floating(at) | CalendarTime::Zoned(at, _) => End::Clock(seconds(*at)),
        });
        Self {
            times: Times::new(rule, start, is_after),
            zone,
            left: rule
                .count
                .map(|count| count.saturating_sub(u32::from(is_after))),
            until,
        }
    }

    /// Leaves out what is before `at`, as far as that can be told: what is counted has to be counted from the start.
    pub(crate) fn skip_to(&mut self, at: DateTime) {
        if self.left.is_none() {
            self.times.skip_to(at);
        }
    }

    /// Looks for nothing after `at`.
    pub(crate) fn stop_at(&mut self, at: DateTime) {
        self.times.stop = seconds(at);
    }

    pub(crate) fn next(&mut self, steps: &mut Steps) -> Option<(DateTime, Timestamp)> {
        if self.left == Some(0) {
            return None;
        }
        let at = self.times.next(steps)?;
        let there = clock(at)?;
        let moment = self.zone.to_timestamp(there).ok()?;
        let is_over = match self.until {
            Some(End::At(end)) => moment > end,
            Some(End::Clock(end)) => at > end,
            None => false,
        };
        if is_over {
            self.left = Some(0);
            return None;
        }
        if let Some(left) = &mut self.left {
            *left -= 1;
        }
        Some((there, moment))
    }
}
