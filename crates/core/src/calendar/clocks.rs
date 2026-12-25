//! The days on which the clocks change: which hour is missing or comes twice, and the names that tell its two halves apart.

use jiff::tz::TimeZone;
use my_mail_model::{Day, Timestamp};

use super::days::{DAY_MINUTES, MINUTE, Wall, WallTime};

/// Clocks change at a quarter of an hour, everywhere and since long.
const STEP: usize = 15;

/// What happens to the clocks on a day, in minutes since midnight on the wall.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockChange {
    /// They go forward: this time is missing.
    Forward {
        /// Where the gap begins.
        from: u16,
        /// Where it ends.
        until: u16,
    },
    /// They go back: this time comes twice.
    Back {
        /// Where it begins.
        from: u16,
        /// Where it ends, when the clocks go back.
        until: u16,
    },
}

impl Wall {
    /// The clock of this computer.
    #[must_use]
    pub fn system() -> Self {
        Self::new(TimeZone::system())
    }

    /// What happens to the clocks on `day`; `None` on nearly every day.
    #[must_use]
    pub fn change_on(&self, day: Day) -> Option<ClockChange> {
        let usual = self.length_of(day);
        if usual == DAY_MINUTES {
            return None;
        }
        let steps = || (0..DAY_MINUTES).step_by(STEP);
        let bounds = |is_in: &dyn Fn(u16) -> bool| {
            let first = steps().find(|minute| is_in(*minute))?;
            let last = steps().filter(|minute| is_in(*minute)).last()?;
            let step = u16::try_from(STEP).ok()?;
            Some((first, last + step))
        };
        if usual < DAY_MINUTES {
            let is_missing = |minute| {
                let there = self.at(self.moment(WallTime { day, minute }));
                there != WallTime { day, minute }
            };
            let (from, until) = bounds(&is_missing)?;
            return Some(ClockChange::Forward { from, until });
        }
        let back = i64::from(usual - DAY_MINUTES) * MINUTE;
        let is_twice = |minute| {
            let time = WallTime { day, minute };
            let first = self.moment(time).unix_millis();
            self.at(Timestamp::from_unix_millis(first.saturating_add(back))) == time
        };
        let (from, until) = bounds(&is_twice)?;
        Some(ClockChange::Back { from, until })
    }

    /// The short name of the zone at `at`, when the clock shows that time twice on its day: "CEST" and "CET".
    #[must_use]
    pub fn told_apart(&self, at: Timestamp) -> Option<String> {
        let WallTime { day, minute } = self.at(at);
        match self.change_on(day)? {
            ClockChange::Back { from, until } if (from..until).contains(&minute) => {
                let moment = jiff::Timestamp::from_millisecond(at.unix_millis()).ok()?;
                Some(self.zone.to_offset_info(moment).abbreviation().to_owned())
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::days::tests::{day, time, wall};
    use super::*;

    #[test]
    fn nearly_every_day_is_as_long_as_the_others() {
        let berlin = wall("Europe/Berlin");
        assert_eq!(berlin.change_on(day(2026, 12, 15)), None);
        assert_eq!(wall("UTC").change_on(day(2027, 3, 28)), None);
        let noon = berlin.moment(time(day(2026, 12, 15), 12, 0));
        assert_eq!(berlin.told_apart(noon), None);
    }

    #[test]
    fn an_hour_is_missing_in_spring() {
        let forward = |zone: &str, day| wall(zone).change_on(day);
        let missing = |from, until| Some(ClockChange::Forward { from, until });
        assert_eq!(
            forward("Europe/Berlin", day(2027, 3, 28)),
            missing(120, 180)
        );
        // At midnight, and by half an hour.
        assert_eq!(forward("Africa/Cairo", day(2026, 4, 24)), missing(0, 60));
        assert_eq!(
            forward("Australia/Lord_Howe", day(2026, 10, 4)),
            missing(120, 150)
        );
    }

    #[test]
    fn an_hour_comes_twice_in_autumn() {
        let berlin = wall("Europe/Berlin");
        let sunday = day(2027, 10, 31);
        assert_eq!(
            berlin.change_on(sunday),
            Some(ClockChange::Back {
                from: 120,
                until: 180
            })
        );
        let first = berlin.moment(time(sunday, 2, 30));
        let second = Timestamp::from_unix_millis(first.unix_millis() + 60 * MINUTE);
        assert_eq!(berlin.told_apart(first).as_deref(), Some("CEST"));
        assert_eq!(berlin.told_apart(second).as_deref(), Some("CET"));
        let after = berlin.moment(time(sunday, 3, 0));
        assert_eq!(berlin.told_apart(after), None);
        assert_eq!(
            wall("Australia/Lord_Howe").change_on(day(2026, 4, 5)),
            Some(ClockChange::Back {
                from: 90,
                until: 120
            })
        );
    }
}
