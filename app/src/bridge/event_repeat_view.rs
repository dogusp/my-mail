//! "Something else…" of the repeat menu (DESIGN §3.29): how often an event repeats, on which days and until when. Plain Rust, tested without
//! Qt; whether a day belongs to a rule is the core's to say.

use my_mail_core::Day;
use my_mail_core::calendar::{RepeatDay, RepeatEnd, RepeatOn, RepeatProblem, RepeatRule, Repeats};

use super::calendar_change_text::{repeats, repeats_until, short_day};
use super::event_form_text::{Choice, Choices};
use super::when::Calendar;

pub(crate) const MOST_TIMES: i32 = 999;
const USUAL_TIMES: u32 = 10;
/// So far the meetings are counted, in days.
const COUNTED: i32 = 20 * 366;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unit {
    Days,
    Weeks,
    Months,
    Years,
}

const UNITS: [(Unit, &str, &str); 4] = [
    (Unit::Days, "day", "days"),
    (Unit::Weeks, "week", "weeks"),
    (Unit::Months, "month", "months"),
    (Unit::Years, "year", "years"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ends {
    Never,
    On,
    After,
}

/// One of the seven days.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DayFace {
    pub(crate) letter: &'static str,
    pub(crate) name: &'static str,
    pub(crate) on: bool,
}

/// All seven, from the first one of the user's week.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Days(pub(crate) Vec<DayFace>);

/// What the panel shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Face {
    pub(crate) every_text: String,
    pub(crate) everies: Choices,
    pub(crate) unit_text: &'static str,
    pub(crate) units: Choices,
    pub(crate) days_shown: bool,
    pub(crate) days: Days,
    pub(crate) ends: &'static str,
    pub(crate) times: i32,
    pub(crate) most_times: i32,
    pub(crate) until_text: String,
    pub(crate) untils: Choices,
    pub(crate) summary: String,
    pub(crate) problem: &'static str,
}

/// The rule as it is put together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RepeatView {
    first: Day,
    /// The first day of the user's week.
    starts: RepeatDay,
    every: u32,
    unit: Unit,
    days: Vec<RepeatDay>,
    /// Which day of its month or year it is on, for a rule that says that in another way than by the date.
    on: Option<RepeatOn>,
    ends: Ends,
    until: Day,
    times: u32,
}

const fn unit_of(on: RepeatOn) -> Unit {
    match on {
        RepeatOn::Days => Unit::Days,
        RepeatOn::Weeks { .. } => Unit::Weeks,
        RepeatOn::MonthDay(_) | RepeatOn::MonthWeekday(..) => Unit::Months,
        RepeatOn::YearDay(..) | RepeatOn::YearWeekday(..) => Unit::Years,
    }
}

impl RepeatView {
    /// Begins with the rule the event has, or with every week on its day.
    pub(crate) fn new(rule: Option<&RepeatRule>, first: Day, starts: RepeatDay) -> Self {
        let mut view = Self {
            first,
            starts,
            every: 1,
            unit: Unit::Weeks,
            days: vec![RepeatDay::of(first)],
            on: None,
            ends: Ends::Never,
            until: my_mail_core::times::plus_months(first, 3),
            times: USUAL_TIMES,
        };
        let Some(rule) = rule else {
            return view;
        };
        view.every = rule.every.max(1);
        view.unit = unit_of(rule.on);
        match rule.on {
            // The week it was made with, as which weeks are left out depends on it.
            RepeatOn::Weeks { days, starts } => {
                view.days = days.iter().collect();
                view.starts = starts;
            }
            RepeatOn::Days => {}
            on => view.on = Some(on),
        }
        match rule.ends {
            RepeatEnd::Never => {}
            RepeatEnd::On(day) => (view.ends, view.until) = (Ends::On, day.max(first)),
            RepeatEnd::After(times) => (view.ends, view.times) = (Ends::After, times.max(1)),
        }
        view
    }

    /// The day it ends on, for the month it is chosen in.
    pub(crate) const fn until(&self) -> Day {
        self.until
    }

    pub(crate) fn set_every(&mut self, index: usize) {
        if let Some((every, _)) = self.everies().get(index) {
            self.every = *every;
        }
    }

    pub(crate) fn set_unit(&mut self, index: usize) {
        if let Some((unit, ..)) = UNITS.get(index) {
            self.unit = *unit;
        }
    }

    pub(crate) fn toggle_day(&mut self, index: usize) {
        let Some(day) = self.week().get(index).copied() else {
            return;
        };
        if self.days.contains(&day) {
            self.days.retain(|one| *one != day);
        } else {
            self.days.push(day);
        }
    }

    pub(crate) fn set_ends(&mut self, id: &str) {
        self.ends = match id {
            "on" => Ends::On,
            "after" => Ends::After,
            _ => Ends::Never,
        };
    }

    pub(crate) fn set_times(&mut self, times: i32) {
        self.times = u32::try_from(times.clamp(1, MOST_TIMES)).unwrap_or(1);
    }

    /// The last day was chosen in the month.
    pub(crate) fn set_until(&mut self, day: Day) {
        (self.ends, self.until) = (Ends::On, day.max(self.first));
    }

    /// The seven days, from the first one of the user's week.
    fn week(&self) -> Vec<RepeatDay> {
        let from = RepeatDay::ALL.iter().position(|day| *day == self.starts);
        let days = RepeatDay::ALL.iter().cycle().skip(from.unwrap_or(0));
        days.take(7).copied().collect()
    }

    /// The numbers of the menu; one that the rule has already stands there too.
    fn everies(&self) -> Vec<(u32, String)> {
        let mut all: Vec<u32> = (1..=12).chain([self.every]).collect();
        all.sort_unstable();
        all.dedup();
        all.into_iter().map(|one| (one, one.to_string())).collect()
    }

    pub(crate) fn rule(&self) -> RepeatRule {
        let (_, month, date) = self.first.date();
        let kept = self.on.filter(|on| unit_of(*on) == self.unit);
        let on = match self.unit {
            Unit::Days => RepeatOn::Days,
            Unit::Weeks => RepeatOn::Weeks {
                days: self.days.iter().copied().collect(),
                starts: self.starts,
            },
            Unit::Months => kept.unwrap_or(RepeatOn::MonthDay(date)),
            Unit::Years => kept.unwrap_or(RepeatOn::YearDay(month, date)),
        };
        RepeatRule {
            every: self.every,
            on,
            ends: match self.ends {
                Ends::Never => RepeatEnd::Never,
                Ends::On => RepeatEnd::On(self.until),
                Ends::After => RepeatEnd::After(self.times),
            },
        }
    }

    fn has_no_day(&self) -> bool {
        self.rule().check(self.first) == Err(RepeatProblem::NoDay)
    }

    /// The rule, once "Done" is pressed; `None` while something is missing.
    pub(crate) fn take(&self) -> Option<RepeatRule> {
        (!self.has_no_day()).then(|| self.rule())
    }

    pub(crate) fn face(&self, calendar: &Calendar) -> Face {
        let has_no_day = self.has_no_day();
        let choice = |text: String, chosen| Choice {
            text,
            chosen,
            ..Choice::default()
        };
        let until = match self.ends {
            Ends::Never => "Never ends".to_owned(),
            Ends::On => short_day(self.until, calendar),
            Ends::After if self.times == 1 => "After 1 time".to_owned(),
            Ends::After => format!("After {} times", self.times),
        };
        let ends = |ends| match ends {
            Ends::Never => "never",
            Ends::On => "on",
            Ends::After => "after",
        };
        let word = |one: &'static str, many: &'static str| if self.every == 1 { one } else { many };
        Face {
            every_text: self.every.to_string(),
            everies: Choices(
                self.everies()
                    .into_iter()
                    .map(|(every, text)| choice(text, every == self.every))
                    .collect(),
            ),
            unit_text: UNITS
                .iter()
                .find(|(unit, ..)| *unit == self.unit)
                .map_or("", |(_, one, many)| word(one, many)),
            units: Choices(
                UNITS
                    .iter()
                    .map(|(unit, one, many)| choice(word(one, many).to_owned(), *unit == self.unit))
                    .collect(),
            ),
            days_shown: self.unit == Unit::Weeks,
            days: Days(
                self.week()
                    .into_iter()
                    .map(|day| {
                        let number = RepeatDay::ALL.iter().position(|one| *one == day);
                        let number = number.and_then(|number| u8::try_from(number).ok());
                        let name = Calendar::day_of_the_week(number.unwrap_or(0));
                        DayFace {
                            letter: name.get(..1).unwrap_or(""),
                            name,
                            on: self.days.contains(&day),
                        }
                    })
                    .collect(),
            ),
            ends: ends(self.ends),
            times: i32::try_from(self.times).unwrap_or(MOST_TIMES),
            most_times: MOST_TIMES.max(i32::try_from(self.times).unwrap_or(MOST_TIMES)),
            until_text: until,
            untils: Choices(
                [
                    (Ends::Never, "Never ends"),
                    (Ends::On, "On a day…"),
                    (Ends::After, "After some times"),
                ]
                .into_iter()
                .map(|(one, text)| Choice {
                    id: ends(one),
                    ..choice(text.to_owned(), one == self.ends)
                })
                .collect(),
            ),
            summary: if has_no_day {
                String::new()
            } else {
                self.summary(calendar)
            },
            problem: if has_no_day { "Choose a day." } else { "" },
        }
    }

    /// "Every second Wednesday, 8 times, until 31 March 2027".
    fn summary(&self, calendar: &Calendar) -> String {
        let rule = self.rule();
        let words = Repeats::By(rule);
        let RepeatEnd::On(until) = rule.ends else {
            return repeats_until(&words, calendar);
        };
        match self.count(&rule, until) {
            Some(count) => {
                let times = if count == 1 { "time" } else { "times" };
                format!(
                    "{}, {count} {times}, until {}",
                    repeats(&words, calendar),
                    calendar.plain(until)
                )
            }
            None => repeats_until(&words, calendar),
        }
    }

    /// How often it takes place until then. `None` when that is very often, never, or up to the server: what it makes of the 31st of a
    /// shorter month.
    fn count(&self, rule: &RepeatRule, until: Day) -> Option<i32> {
        let is_short = match rule.on {
            RepeatOn::MonthDay(day) => day > 28,
            RepeatOn::YearDay(2, 29) => true,
            _ => false,
        };
        if is_short {
            return None;
        }
        let days = until.epoch_days() - self.first.epoch_days();
        if days > COUNTED {
            return None;
        }
        // It begins on the first of its days, and its weeks and months count from there.
        let begins = (0..=days)
            .map(|day| self.first.plus(day))
            .find(|day| is_like(rule, *day))?;
        let mut count = 0;
        for day in 0..=until.epoch_days() - begins.epoch_days() {
            if is_on(rule, begins, begins.plus(day)) {
                count += 1;
                if count > MOST_TIMES {
                    return None;
                }
            }
        }
        (count > 0).then_some(count)
    }
}

/// Whether `day` is like the days of the rule, whatever it counts from.
fn is_like(rule: &RepeatRule, day: Day) -> bool {
    let endless = RepeatRule {
        ends: RepeatEnd::Never,
        ..*rule
    };
    endless.check(day).is_ok()
}

/// Whether the series that began on `first` takes place on `day`.
fn is_on(rule: &RepeatRule, first: Day, day: Day) -> bool {
    if !is_like(rule, day) {
        return false;
    }
    let months = |day: Day| {
        let (year, month, _) = day.date();
        i64::from(year) * 12 + i64::from(month)
    };
    let past = match rule.on {
        RepeatOn::Days => i64::from(day.epoch_days() - first.epoch_days()),
        RepeatOn::Weeks { starts, .. } => {
            let week = |day: Day| {
                let from = RepeatDay::ALL.iter().position(|one| *one == starts);
                let from = i32::try_from(from.unwrap_or(0)).unwrap_or(0);
                let into = (i32::from(day.weekday()) - from).rem_euclid(7);
                i64::from(day.epoch_days() - into)
            };
            (week(day) - week(first)) / 7
        }
        RepeatOn::MonthDay(_) | RepeatOn::MonthWeekday(..) => months(day) - months(first),
        RepeatOn::YearDay(..) | RepeatOn::YearWeekday(..) => (months(day) - months(first)) / 12,
    };
    past % i64::from(rule.every.max(1)) == 0
}

#[cfg(test)]
#[path = "event_repeat_view_tests.rs"]
mod tests;
