//! When a meeting is, for people who may be anywhere: "Thursday 17 December 2026, 14:00–15:00 (Berlin time, UTC+1)".

use jiff::civil::{Date, Weekday};
use jiff::tz::TimeZone;
use jiff::{ToSpan, ZonedDateTime};
use my_mail_ical::{CalendarTime, Event, Frequency, Repeats, Rule, Zones};

use crate::words::repeats as words;

/// A time in words.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct When {
    time: String,
    /// The clock it is read on; empty for whole days.
    clock: String,
    /// `None` for what doesn't repeat.
    repeats: Option<String>,
}

impl When {
    /// When `event` is. `own` is the user's zone, for times that name none. `None` without a time.
    pub(crate) fn of(event: &Event, zones: &Zones, own: &TimeZone) -> Option<Self> {
        let start = event.start()?;
        let end = event.end().unwrap_or_else(|| start.clone());
        let mut when = Self::between(&start, &end, zones, own)?;
        when.repeats = repetition(&event.repeats(), start.date(), zones, own);
        Some(when)
    }

    pub(crate) fn between(
        start: &CalendarTime,
        end: &CalendarTime,
        zones: &Zones,
        own: &TimeZone,
    ) -> Option<Self> {
        if let (CalendarTime::Day(first), CalendarTime::Day(until)) = (start, end) {
            let last = until.checked_sub(1.day()).ok()?.max(*first);
            let time = if last == *first {
                day(*first)
            } else {
                format!("{} – {}", day(*first), day(last))
            };
            return Some(Self {
                time,
                clock: String::new(),
                repeats: None,
            });
        }
        // UTC is how a program writes a moment, and no clock on a wall.
        let zone = match start {
            CalendarTime::Utc(_) => own.clone(),
            start => zones.zone_of(start, own),
        };
        let at =
            |time: &CalendarTime| Some(zones.moment(time, own)?.to_zoned_datetime(zone.clone()));
        let (start, end) = (at(start)?, at(end)?);
        let from = format!("{}, {}", day(start.date()), start.strftime("%H:%M"));
        let time = if end <= start {
            from
        } else if end.date() == start.date() {
            format!("{from}–{}", end.strftime("%H:%M"))
        } else {
            format!("{from} – {}, {}", day(end.date()), end.strftime("%H:%M"))
        };
        Some(Self {
            time,
            clock: clock(&start),
            repeats: None,
        })
    }

    /// All of it.
    pub(crate) fn whole(&self) -> String {
        self.with(true, self.repeats.as_deref())
    }

    /// The same beside `other`, which is said whole: the clock and the repetition only where they are different.
    pub(crate) fn beside(&self, other: &Self) -> String {
        let repeats = self.repeats.as_deref().unwrap_or(words::NOT);
        let is_same = self.repeats == other.repeats;
        self.with(self.clock != other.clock, (!is_same).then_some(repeats))
    }

    fn with(&self, has_clock: bool, repeats: Option<&str>) -> String {
        let mut text = self.time.clone();
        if has_clock && !self.clock.is_empty() {
            text = format!("{text} ({})", self.clock);
        }
        if let Some(repeats) = repeats {
            text = format!("{text} · {repeats}");
        }
        text
    }

    /// The same as a time that is proposed for one meeting.
    pub(crate) fn once(mut self) -> Self {
        self.repeats = None;
        self
    }
}

fn day(day: Date) -> String {
    day.strftime("%A %-d %B %Y").to_string()
}

/// "Berlin time, UTC+1", with the distance of that day.
fn clock(at: &ZonedDateTime) -> String {
    let minutes = at.offset().seconds() / 60;
    let sign = if minutes < 0 { '-' } else { '+' };
    let (hours, rest) = (minutes.abs() / 60, minutes.abs() % 60);
    let distance = match (hours, rest) {
        (0, 0) => "UTC".to_owned(),
        (_, 0) => format!("UTC{sign}{hours}"),
        _ => format!("UTC{sign}{hours}:{rest:02}"),
    };
    let name = at.time_zone().iana_name().unwrap_or_default();
    match name.rsplit_once('/') {
        // `Etc/GMT-1` is one hour ahead: its name says the opposite.
        Some((region, city)) if region != "Etc" => {
            format!("{} time, {distance}", city.replace('_', " "))
        }
        _ => distance,
    }
}

/// How it repeats. Only what is said whole is said: anything else is just [`words::SOMEHOW`].
fn repetition(repeats: &Repeats, first: Date, zones: &Zones, own: &TimeZone) -> Option<String> {
    let is_once = |rule: &Rule| rule.count == Some(1);
    let is_plain = !repeats.has_more_than_rules() && repeats.problem.is_none();
    if is_plain && repeats.rules.iter().all(is_once) {
        return None;
    }
    let of_one = |rule: &Rule| {
        // The same rule with nothing that is not looked at below.
        let mut plain = Rule::every(rule.frequency);
        plain.count = rule.count;
        plain.until.clone_from(&rule.until);
        plain.week_start = rule.week_start;
        plain.weekdays.clone_from(&rule.weekdays);
        plain.month_days.clone_from(&rule.month_days);
        plain.months.clone_from(&rule.months);
        if plain != *rule {
            return None;
        }
        let days: Vec<Weekday> = rule.weekdays.iter().map(|day| day.day()).collect();
        let is_every = rule.weekdays.iter().all(|day| day.which == 0);
        let is_first = days.is_empty() || days == [first.weekday()];
        let on_day = rule.month_days.is_empty() || rule.month_days == [first.day()];
        let in_month = rule.months.is_empty()
            || rule
                .months
                .iter()
                .map(|month| i16::from(*month))
                .eq([i16::from(first.month())]);
        let text = match rule.frequency {
            _ if !is_every => return None,
            Frequency::Daily | Frequency::Weekly
                if is_working_week(&days)
                    && rule.month_days.is_empty()
                    && rule.months.is_empty() =>
            {
                words::ON_WEEKDAYS.to_owned()
            }
            Frequency::Daily
                if days.is_empty() && rule.month_days.is_empty() && rule.months.is_empty() =>
            {
                words::DAILY.to_owned()
            }
            Frequency::Weekly
                if is_first && rule.month_days.is_empty() && rule.months.is_empty() =>
            {
                words::weekly(first.weekday())
            }
            Frequency::Monthly if days.is_empty() && on_day && rule.months.is_empty() => {
                words::monthly(first.day())
            }
            Frequency::Yearly if days.is_empty() && on_day && in_month => {
                words::yearly(&first.strftime("%-d %B").to_string())
            }
            _ => return None,
        };
        match (rule.count, &rule.until) {
            (Some(count), _) => Some(words::times(&text, count)),
            (None, Some(until)) => {
                let last = match until {
                    CalendarTime::Utc(_) => zones
                        .moment(until, own)?
                        .to_zoned_datetime(own.clone())
                        .date(),
                    until => until.date(),
                };
                let last = last.strftime("%-d %B %Y").to_string();
                Some(words::until(&text, &last))
            }
            (None, None) => Some(text),
        }
    };
    let said = match repeats.rules.as_slice() {
        // Single days that were called off or have a mail of their own are not said here.
        [rule] if is_plain => of_one(rule),
        _ => None,
    };
    Some(said.unwrap_or_else(|| words::SOMEHOW.to_owned()))
}

fn is_working_week(days: &[Weekday]) -> bool {
    days.len() == 5 && !days.contains(&Weekday::Saturday) && !days.contains(&Weekday::Sunday)
}
