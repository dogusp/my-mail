//! When an event is, as Google writes it and takes it.
//!
//! `start` and `end` hold a `date` ("in the format yyyy-mm-dd, if this is an all-day event") or a
//! `dateTime` ("a time zone offset is required unless a time zone is explicitly specified in timeZone")
//! with the `timeZone` it was made in
//! (<https://developers.google.com/workspace/calendar/api/v3/reference/events>).

use jiff::Timestamp;
use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;
use my_mail_ical::{CalendarTime, zone_named};
use serde_json::{Value, json};

use crate::error::GoogleError;
use crate::text;

/// A time as it was read: on its clock, and for a time of day the moment itself, which a clock says twice
/// on one night of the year.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReadTime {
    pub(crate) clock: CalendarTime,
    pub(crate) at: Option<Timestamp>,
}

/// Reads `start`, `end` or `originalStartTime`. `usual` is the zone of the calendar, for one that names
/// none.
pub(crate) fn read(value: &Value, usual: &str) -> Option<ReadTime> {
    if let Some(day) = value["date"].as_str() {
        return Some(ReadTime {
            clock: CalendarTime::Day(day.parse::<Date>().ok()?),
            at: None,
        });
    }
    let written = value["dateTime"].as_str()?;
    let name = value["timeZone"].as_str().unwrap_or(usual);
    let zone = zone_named(name);
    let at = match text::moment(written) {
        Some(at) => at,
        // Without an offset it is a time on the clock of its zone.
        None if written.len() <= 64 => {
            let clock: DateTime = written.parse().ok()?;
            zone.as_ref()?.to_timestamp(clock).ok()?
        }
        None => return None,
    };
    let clock = match (zone, text::iana_name(name)) {
        (Some(zone), Some(name)) if name != "UTC" => {
            CalendarTime::Zoned(whole_second(zone.to_datetime(at)), name)
        }
        _ => CalendarTime::from_moment(at),
    };
    Some(ReadTime {
        clock,
        at: Some(at),
    })
}

fn whole_second(clock: DateTime) -> DateTime {
    clock.with().subsec_nanosecond(0).build().unwrap_or(clock)
}

/// A time as Google takes it. For a change the other form is emptied, or an event would keep its hours
/// when it becomes one of whole days.
pub(crate) fn write(time: &CalendarTime, is_change: bool) -> Result<Value, GoogleError> {
    let clock = |at: &DateTime| at.strftime("%Y-%m-%dT%H:%M:%S").to_string();
    let mut value = match time {
        CalendarTime::Day(day) => json!({"date": day.to_string()}),
        CalendarTime::Utc(at) => json!({"dateTime": clock(at) + "Z", "timeZone": "UTC"}),
        CalendarTime::Zoned(at, zone) => {
            let zone = text::iana_name(zone)
                .ok_or(GoogleError::InvalidInput("a time in a zone nobody knows"))?;
            json!({"dateTime": clock(at), "timeZone": zone})
        }
        CalendarTime::Floating(_) => {
            return Err(GoogleError::InvalidInput(
                "Google has no times without a zone",
            ));
        }
    };
    if is_change {
        for name in ["date", "dateTime", "timeZone"] {
            if value.get(name).is_none() {
                value[name] = Value::Null;
            }
        }
    }
    Ok(value)
}

/// The zone a time is in; for whole days it does not matter.
pub(crate) fn zone_of(time: &CalendarTime) -> TimeZone {
    time.zone().and_then(zone_named).unwrap_or(TimeZone::UTC)
}

/// The moment a time is, or the start of the day in UTC: only for telling what is before what.
pub(crate) fn moment_of(time: &CalendarTime) -> Option<Timestamp> {
    zone_of(time).to_timestamp(time.clock()).ok()
}

/// The moment an event ends that begins at `from`. In the hour the clocks go back a time comes twice; it is the
/// second one when the first is before the start.
fn end_after(from: Timestamp, end: &CalendarTime) -> Option<Timestamp> {
    let first = moment_of(end)?;
    if first >= from {
        return Some(first);
    }
    let second = zone_of(end).to_ambiguous_timestamp(end.clock());
    let second = second.is_ambiguous().then(|| second.later().ok())??;
    (second >= from && zone_of(end).to_datetime(second) == end.clock()).then_some(second)
}

fn with_offset(at: Timestamp, zone: &TimeZone) -> String {
    let at = at.to_zoned_datetime(zone.clone());
    at.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string()
}

/// The time of an event as Google gave it. A clock alone does not say which of two hours of the same name is
/// meant; as long as the clock stays, neither does the moment change.
#[derive(Clone, PartialEq)]
pub(crate) struct Given {
    pub(crate) start: CalendarTime,
    pub(crate) end: CalendarTime,
    pub(crate) moments: Option<(Timestamp, Timestamp)>,
}

/// The start and end of an event as Google takes them, checked. `given` is what it was so far.
pub(crate) fn write_span(
    start: &CalendarTime,
    end: &CalendarTime,
    given: Option<&Given>,
    is_change: bool,
) -> Result<(Value, Value), GoogleError> {
    let known = |is_start: bool, time: &CalendarTime| {
        let given = given?;
        let (from, to) = given.moments?;
        if is_start {
            (given.start == *time).then_some(from)
        } else {
            (given.end == *time).then_some(to)
        }
    };
    let from = known(true, start).or_else(|| moment_of(start));
    check(start, end, from)?;
    let to = known(false, end)
        .filter(|to| from.is_some_and(|from| *to >= from))
        .or_else(|| end_after(from?, end));
    let one = |time: &CalendarTime, at: Option<Timestamp>| {
        let mut value = write(time, is_change)?;
        if let (CalendarTime::Zoned(..), Some(at), Some(first)) = (time, at, moment_of(time))
            && at.as_second() != first.as_second()
        {
            value["dateTime"] = json!(with_offset(at, &zone_of(time)));
        }
        Ok::<Value, GoogleError>(value)
    };
    Ok((one(start, from)?, one(end, to)?))
}

/// Whether an event can go from `start` to `end`. `from` is the moment it begins, where that is known better
/// than its clock says.
pub(crate) fn check(
    start: &CalendarTime,
    end: &CalendarTime,
    from: Option<Timestamp>,
) -> Result<(), GoogleError> {
    if start.is_day() != end.is_day() {
        return Err(GoogleError::InvalidInput(
            "an event is on whole days or from one time to another, not both",
        ));
    }
    let (Some(from), Some(first)) = (from.or_else(|| moment_of(start)), moment_of(end)) else {
        return Err(GoogleError::InvalidInput("a time that is none"));
    };
    let to = end_after(from, end).unwrap_or(first);
    if to < from || (start.is_day() && to == from) {
        return Err(GoogleError::InvalidInput("the end is before the start"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn value(time: &Value, usual: &str) -> Option<String> {
        let read = read(time, usual)?;
        let zone = read.clock.zone().unwrap_or("-").to_owned();
        Some(format!("{} {zone}", read.clock.value()))
    }

    #[test]
    fn times_are_read_on_the_clock_of_their_zone() {
        for (time, expected) in [
            (json!({"date": "2026-12-15"}), Some("20261215 -")),
            (
                json!({"dateTime": "2026-12-15T10:00:00+01:00", "timeZone": "Europe/Berlin"}),
                Some("20261215T100000 Europe/Berlin"),
            ),
            // Written in one zone, meant in another.
            (
                json!({"dateTime": "2026-12-15T09:00:00Z", "timeZone": "America/New_York"}),
                Some("20261215T040000 America/New_York"),
            ),
            (
                json!({"dateTime": "2026-12-15T09:00:00.250Z"}),
                Some("20261215T100000 Europe/Berlin"),
            ),
            (
                json!({"dateTime": "2026-12-15T09:00:00", "timeZone": "Europe/Berlin"}),
                Some("20261215T090000 Europe/Berlin"),
            ),
            // A zone nobody knows: the moment still counts.
            (
                json!({"dateTime": "2026-12-15T10:00:00+01:00", "timeZone": "Nowhere/Land"}),
                Some("20261215T090000Z -"),
            ),
            (
                json!({"dateTime": "2026-12-15T10:00:00", "timeZone": "Nowhere/Land"}),
                None,
            ),
            (json!({"date": "2026-02-30"}), None),
            (json!({"dateTime": "noon"}), None),
            (json!({}), None),
            (Value::Null, None),
            (json!([1]), None),
        ] {
            assert_eq!(value(&time, "Europe/Berlin").as_deref(), expected, "{time}");
        }
    }

    #[test]
    fn what_cannot_be_is_refused() {
        let day = |text: &str| CalendarTime::parse(text, None).unwrap();
        let berlin = |text: &str| CalendarTime::parse(text, Some("Europe/Berlin")).unwrap();
        assert!(check(&day("20261215"), &day("20261216"), None).is_ok());
        assert!(check(&day("20261215"), &day("20261215"), None).is_err());
        assert!(check(&day("20261215"), &berlin("20261216T100000"), None).is_err());
        assert!(check(&berlin("20261215T100000"), &berlin("20261215T100000"), None).is_ok());
        assert!(check(&berlin("20261215T100000"), &berlin("20261215T095900"), None).is_err());
        // An hour of flight to the west arrives before it left, by the clocks.
        let london = CalendarTime::parse("20261215T093000", Some("Europe/London")).unwrap();
        assert!(check(&berlin("20261215T100000"), &london, None).is_ok());
        assert!(write(&day("20261215T100000"), false).is_err(), "no zone");
        let nowhere = CalendarTime::parse("20261215T100000", Some("Nowhere/Land")).unwrap();
        assert!(write(&nowhere, false).is_err());
        assert_eq!(
            write(&day("20261215"), true).unwrap(),
            json!({"date": "2026-12-15", "dateTime": null, "timeZone": null})
        );
    }

    proptest! {
        #[test]
        fn what_is_written_is_read_again(
            seconds in 0_i64..4_000_000_000, is_day: bool,
            zone in prop::sample::select(vec!["UTC", "Europe/Berlin", "America/New_York", "Asia/Kolkata"]),
        ) {
            let at = Timestamp::from_second(seconds).unwrap();
            let clock = zone_named(zone).unwrap().to_datetime(at);
            let time = if is_day {
                CalendarTime::Day(clock.date())
            } else if zone == "UTC" {
                CalendarTime::Utc(clock)
            } else {
                CalendarTime::Zoned(clock, zone.to_owned())
            };
            let again = read(&write(&time, false).unwrap(), "Asia/Tokyo").unwrap();
            prop_assert_eq!(again.clock, time);
        }
    }
}
