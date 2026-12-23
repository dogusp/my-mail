//! When people are free (`VFREEBUSY`): asked of a `CalDAV` server for others (RFC 6638), and read from its answer.

use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::calendar::Calendar;
use crate::content::{Component, Property};
use crate::itip::Method;
use crate::person::{Address, Attendee, Organizer};
use crate::time::{CalendarTime, PeriodEnd, parse_period};

/// The most spans of one answer.
const MAX_SPANS: usize = 20_000;

/// What somebody does in a span of time (`FBTYPE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[allow(missing_docs, reason = "the names say it")]
pub enum Busy {
    Busy,
    Tentative,
    /// Out of the office, or outside work hours.
    Away,
    Free,
}

/// When somebody is free or not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FreeBusy {
    /// Whose times these are; `None` where it is not said.
    pub who: Option<Address>,
    /// The spans that are known, in order. What is in none is free.
    pub spans: Vec<(Timestamp, Timestamp, Busy)>,
}

/// Reads the answers in a file.
#[must_use]
pub fn free_busy(calendar: &Calendar) -> Vec<FreeBusy> {
    calendar
        .others
        .iter()
        .filter(|component| component.is("VFREEBUSY"))
        .map(|component| read(component, calendar))
        .collect()
}

fn read(component: &Component, calendar: &Calendar) -> FreeBusy {
    let mut spans: Vec<_> = component
        .all("FREEBUSY")
        .flat_map(|property| {
            let kind = match property.parameter("FBTYPE") {
                Some(kind) if kind.eq_ignore_ascii_case("FREE") => Busy::Free,
                Some(kind) if kind.eq_ignore_ascii_case("BUSY-TENTATIVE") => Busy::Tentative,
                Some(kind) if kind.eq_ignore_ascii_case("BUSY-UNAVAILABLE") => Busy::Away,
                // What nobody knows is busy (RFC 5545 3.2.9).
                _ => Busy::Busy,
            };
            property.value().split(',').filter_map(move |value| {
                let (start, end) = parse_period(value, None)?;
                let moment = |time: &CalendarTime| calendar.zones().moment(time, &TimeZone::UTC);
                let start = moment(&start)?;
                let end = match end {
                    PeriodEnd::At(end) => moment(&end)?,
                    PeriodEnd::After(length) => start.checked_add(length.exact()).ok()?,
                };
                (end > start).then_some((start, end, kind))
            })
        })
        .take(MAX_SPANS)
        .collect();
    spans.sort_by_key(|(start, end, _)| (*start, *end));
    FreeBusy {
        who: component
            .property("ATTENDEE")
            .map(|property| Attendee::read(property).address),
        spans,
    }
}

/// The question when `people` are free between `from` and `until`. `uid` as in [`Event::new`](crate::Event::new).
#[must_use]
pub fn free_busy_request(
    uid: &str,
    organizer: &Organizer,
    people: &[Address],
    from: Timestamp,
    until: Timestamp,
    now: Timestamp,
) -> Calendar {
    let mut question = Component::new("VFREEBUSY");
    question.push(Property::text("UID", uid));
    for (name, at) in [("DTSTAMP", now), ("DTSTART", from), ("DTEND", until)] {
        question.push(CalendarTime::from_moment(at).to_property(name));
    }
    question.push(organizer.to_property());
    for person in people {
        question.push(Property::raw("ATTENDEE", person.as_str()));
    }
    let mut calendar = Calendar::new();
    calendar.others.push(question);
    calendar.set_method(Some(Method::Request.name()));
    calendar
}
