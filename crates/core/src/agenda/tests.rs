//! The agenda: its pure parts ([`pure`]) and the hub over a real store, with a clock moved by hand
//! and a fake Microsoft Graph ([`hub`]).

pub(crate) mod hub;
mod pure;

use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use my_mail_model::Timestamp;

/// Central European time, from its rule: no test depends on the system's time zones.
fn berlin() -> TimeZone {
    TimeZone::posix("CET-1CEST,M3.5.0,M10.5.0/3").unwrap()
}

fn tokyo() -> TimeZone {
    TimeZone::posix("JST-9").unwrap()
}

/// A local time such as `2026-12-22T09:30`.
fn local(zone: &TimeZone, time: &str) -> Timestamp {
    let time: DateTime = time.parse().unwrap();
    let time = time.to_zoned_datetime(zone.clone()).unwrap();
    Timestamp::from_unix_millis(time.timestamp().as_millisecond())
}
