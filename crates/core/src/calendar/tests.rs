//! The calendar's hub over a real store, with made-up servers and a clock moved by hand ([`hub`]); what a view shows and what is
//! chosen in it ([`shown`]); the next meeting and the reminders ([`ahead`]); when people are free ([`free`]).

mod ahead;
mod free;
mod hub;
pub(super) mod shown;

use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use my_mail_model::Timestamp;

pub(super) fn zone(name: &str) -> TimeZone {
    TimeZone::get(name).unwrap()
}

/// A time such as `2026-12-22T09:30` in Berlin.
pub(super) fn local(time: &str) -> Timestamp {
    let time: DateTime = time.parse().unwrap();
    let time = time.to_zoned_datetime(zone("Europe/Berlin")).unwrap();
    Timestamp::from_unix_millis(time.timestamp().as_millisecond())
}
