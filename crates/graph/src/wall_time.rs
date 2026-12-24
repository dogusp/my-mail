//! A time on somebody's wall: Graph's `dateTimeTimeZone`
//! (<https://learn.microsoft.com/graph/api/resources/datetimetimezone>).
//!
//! A flag that is due "on Friday" and an absence that ends "on Monday at 9" are days and hours
//! where the user is, not moments: they are sent as the clock reads there, with the zone's name.

use my_mail_model::Timestamp;
use serde_json::{Value, json};

use crate::text;

/// The longest name of a time zone kept.
const MAX_ZONE_LEN: usize = 128;

/// A date and a time of day in a time zone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WallTime {
    /// `2026-12-24T09:30:00`, checked.
    local: String,
    zone: String,
}

impl WallTime {
    /// A date and time of day (to the second) in the zone called `zone`: an IANA name
    /// (`Europe/Istanbul`), a Windows one, or `UTC`. `None` when there is no such day or time, or
    /// the name is empty or cannot be one.
    #[must_use]
    pub fn new(date: (u16, u8, u8), time: (u8, u8, u8), zone: &str) -> Option<Self> {
        let ((year, month, day), (hour, minute, second)) = (date, time);
        Self::parse(
            &format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}"),
            zone,
        )
    }

    /// The start of a day in the zone called `zone`.
    #[must_use]
    pub fn midnight(date: (u16, u8, u8), zone: &str) -> Option<Self> {
        Self::new(date, (0, 0, 0), zone)
    }

    /// A moment, on the clock of UTC.
    #[must_use]
    pub fn utc(moment: Timestamp) -> Self {
        let mut local = text::format_timestamp(moment);
        local.pop();
        Self {
            local,
            zone: "UTC".to_owned(),
        }
    }

    /// The date and time of day: `2026-12-24T09:30:00`.
    #[must_use]
    pub fn local(&self) -> &str {
        &self.local
    }

    /// The zone's name, as it was given or as the mailbox keeps it (Windows and IANA names both
    /// occur).
    #[must_use]
    pub fn zone(&self) -> &str {
        &self.zone
    }

    /// The moment, when the zone is UTC; other zones need a time zone database, which this crate
    /// does not have.
    #[must_use]
    pub fn moment(&self) -> Option<Timestamp> {
        matches!(
            self.zone.as_str(),
            "UTC" | "Etc/GMT" | "tzone://Microsoft/Utc"
        )
        .then(|| text::parse_timestamp(&format!("{}Z", self.local)))
        .flatten()
    }

    pub(crate) fn parse(local: &str, zone: &str) -> Option<Self> {
        // The date is checked by the reader of Graph's other times, which end in their offset.
        text::parse_timestamp(&format!("{local}Z"))?;
        let zone = zone.trim();
        let usable = !zone.is_empty()
            && zone.len() <= MAX_ZONE_LEN
            && zone.bytes().all(|byte| (b' '..=b'~').contains(&byte));
        usable.then(|| Self {
            // Without the fraction of a second.
            local: local[..19].to_owned(),
            zone: zone.to_owned(),
        })
    }

    pub(crate) fn from_json(value: &Value) -> Option<Self> {
        Self::parse(
            value.get("dateTime")?.as_str()?,
            value.get("timeZone")?.as_str()?,
        )
    }

    pub(crate) fn to_json(&self) -> Value {
        json!({ "dateTime": self.local, "timeZone": self.zone })
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn days_and_times_are_checked() {
        let time = WallTime::new((2028, 2, 29), (23, 59, 58), " Europe/Istanbul ").unwrap();
        assert_eq!(time.local(), "2028-02-29T23:59:58");
        assert_eq!(time.zone(), "Europe/Istanbul");
        assert_eq!(time.moment(), None);
        assert_eq!(
            WallTime::midnight((2026, 12, 24), "UTC").unwrap().local(),
            "2026-12-24T00:00:00"
        );
        for (date, clock, zone) in [
            ((2026, 2, 29), (0, 0, 0), "UTC"),
            ((2026, 13, 1), (0, 0, 0), "UTC"),
            ((2026, 1, 1), (24, 0, 0), "UTC"),
            ((2026, 1, 1), (0, 60, 0), "UTC"),
            ((2026, 1, 1), (0, 0, 60), "UTC"),
            ((12026, 1, 1), (0, 0, 0), "UTC"),
            ((2026, 1, 1), (0, 0, 0), " "),
            ((2026, 1, 1), (0, 0, 0), "a\nb"),
            ((2026, 1, 1), (0, 0, 0), "\u{202e}"),
        ] {
            assert_eq!(
                WallTime::new(date, clock, zone),
                None,
                "{date:?} {clock:?} {zone:?}"
            );
        }
        assert_eq!(WallTime::midnight((2026, 1, 1), &"x".repeat(129)), None);
    }

    #[test]
    fn graphs_form_is_read_and_written() {
        let read = WallTime::from_json(
            &json!({"dateTime": "2016-03-20T18:00:00.0000000", "timeZone": "UTC"}),
        )
        .unwrap();
        assert_eq!(
            read.to_json(),
            json!({"dateTime": "2016-03-20T18:00:00", "timeZone": "UTC"})
        );
        assert_eq!(WallTime::utc(read.moment().unwrap()), read);
        for bad in [
            json!(null),
            json!({"dateTime": "2016-03-20T18:00:00"}),
            json!({"dateTime": "2016-03-20", "timeZone": "UTC"}),
            json!({"dateTime": 3, "timeZone": "UTC"}),
            json!({"dateTime": "2016-03-20T18:00:00+01:00", "timeZone": "UTC"}),
        ] {
            assert_eq!(WallTime::from_json(&bad), None, "{bad}");
        }
    }

    proptest! {
        #[test]
        fn any_text_is_read_or_refused(local in "\\PC{0,45}", zone in "\\PC{0,20}") {
            if let Some(time) = WallTime::from_json(&json!({"dateTime": local, "timeZone": zone})) {
                prop_assert_eq!(time.local().len(), 19);
                prop_assert_eq!(WallTime::from_json(&time.to_json()), Some(time));
            }
        }
    }
}
