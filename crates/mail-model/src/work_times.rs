//! When somebody works, as their mailbox says it.

use crate::Weekdays;

/// The days and hours somebody works, on the clock of their own zone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkTimes {
    /// The days.
    pub days: Weekdays,
    /// When the day's work begins, in minutes since midnight.
    pub from: u16,
    /// When it ends; always after [`Self::from`].
    pub until: u16,
    /// The mailbox's time zone, by its IANA name.
    pub zone: Option<String>,
}

impl WorkTimes {
    /// `None` for days or hours no working day has here: none at all, and those that go on past midnight.
    #[must_use]
    pub fn new(days: Weekdays, from: u16, until: u16, zone: Option<String>) -> Option<Self> {
        let is_one = !days.is_empty() && from < until && until <= 24 * 60;
        is_one.then_some(Self {
            days,
            from,
            until,
            zone,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Weekday;

    #[test]
    fn only_hours_within_a_day_are_some() {
        let monday = Weekdays::from_iter([Weekday::Monday]);
        assert!(WorkTimes::new(monday, 480, 1_020, None).is_some());
        assert!(WorkTimes::new(monday, 0, 1_440, None).is_some());
        for (days, from, until) in [
            (Weekdays::default(), 480, 1_020),
            (monday, 480, 480),
            (monday, 1_320, 360),
            (monday, 480, 1_441),
        ] {
            assert_eq!(WorkTimes::new(days, from, until, None), None);
        }
    }
}
