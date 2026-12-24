//! Where a message says something else than the calendar has, whatever their numbers say.
//!
//! `SEQUENCE` and `DTSTAMP` are a stranger's words: whoever has seen an invitation can write them once more over another time. So
//! what [`Message::judge`] calls known is the same meeting only if it reads the same too ([`Message::unlike`]).

use std::collections::HashSet;

use jiff::tz::TimeZone;

use super::{Known, SentBy};
use super::{MAX_COMPARED, MAX_SINGLE, MAX_STEPS, Message, Method, Parties, organizer_of};
use crate::calendar::Calendar;
use crate::event::{Event, Repeats, Status};
use crate::recur::Steps;
use crate::series::{InstanceTime, Series};
use crate::time::CalendarTime;

/// How far from the start of a series the clocks of two zones are compared, in half months: ten years.
const HALF_MONTHS: i32 = 240;

/// What a message says differently from the calendar, of what a card shows and an answer is about. `true` is "another one".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools, reason = "each is said by itself")]
pub struct Unlike {
    /// When it is, by the moments and not by how they are written.
    pub time: bool,
    /// How it repeats, or by which clock.
    pub repetition: bool,
    /// Where it is.
    pub place: bool,
    /// What it is called.
    pub summary: bool,
    /// It takes place, or does not.
    pub status: bool,
    /// The calendar does not have one that it is about, or nobody can count that far.
    pub is_missing: bool,
}

impl Unlike {
    /// Whether there is any.
    #[must_use]
    pub fn is_any(self) -> bool {
        self != Self::default()
    }

    const fn or(self, other: Self) -> Self {
        Self {
            time: self.time || other.time,
            repetition: self.repetition || other.repetition,
            place: self.place || other.place,
            summary: self.summary || other.summary,
            status: self.status || other.status,
            is_missing: self.is_missing || other.is_missing,
        }
    }
}

impl Message {
    /// What the first meeting of the message says differently from `held`, which the calendar has of it.
    ///
    /// For a message of the organiser. Dates that were taken out of the series or added to it in the calendar are no
    /// difference, as other messages did that.
    #[must_use]
    pub fn unlike(&self, held: &Series, zone: &TimeZone) -> Unlike {
        let missing = Unlike {
            is_missing: true,
            ..Unlike::default()
        };
        let Some(came) = self.calendar.series.first() else {
            return missing;
        };
        let singles = came.changed.len();
        if singles > MAX_SINGLE || singles.saturating_mul(held.changed.len()) > MAX_COMPARED {
            return missing;
        }
        let mut steps = Steps::new(MAX_STEPS);
        let mut unlike = Unlike::default();
        for event in came.events() {
            unlike = unlike.or(self
                .unlike_one((came, event), held, zone, &mut steps)
                .unwrap_or(missing));
        }
        unlike
    }

    /// Who a message about the organiser's meeting `held` is from.
    #[must_use]
    pub fn sent_by(&self, held: &Known, parties: &Parties<'_>) -> SentBy {
        let Calendar { series, .. } = &self.calendar;
        let by = series
            .first()
            .and_then(|came| organizer_of(came, Some(held), parties).ok());
        by.unwrap_or(SentBy::SomebodyElse)
    }

    /// `None` when the calendar has nothing to compare it with.
    fn unlike_one(
        &self,
        (came, event): (&Series, &Event),
        held: &Series,
        zone: &TimeZone,
        steps: &mut Steps,
    ) -> Option<Unlike> {
        let is_cancelled = self.method == Method::Cancel || event.status() == Status::Cancelled;
        // One more date of a series is named by when it is.
        let original = match event.occurrence() {
            Some(which) => Some(which.original),
            None if self.method == Method::Add => Some(event.start()?),
            None => None,
        };
        let (there, time_there) = if let Some(original) = original {
            let id = held.ids(zone).of(&original, came.zones())?;
            let found = held.instance_within(id, zone, steps);
            let Some(found) = found else {
                // What is not there any more was called off.
                return (is_cancelled && !steps.are_used_up()).then(Unlike::default);
            };
            (held.event_of(found.source)?, Some(found.time))
        } else {
            let there = held.master()?;
            (there, time_of(held, there, zone))
        };
        // A cancellation need not say what the meeting was.
        let is_left_out = |said: &str| is_cancelled && said.is_empty();
        let differs = |said: &str, there: &str| !is_left_out(said) && words(said) != words(there);
        let is_untimed = is_cancelled && event.start().is_none();
        // Nor how it repeated.
        let says_repetition = !is_cancelled || event.repeats().is_series();
        Some(Unlike {
            time: !is_untimed && time_of(came, event, zone) != time_there,
            repetition: event.occurrence().is_none()
                && self.method != Method::Add
                && says_repetition
                && repeats_otherwise((came, event), (held, there), zone),
            place: differs(&event.location(), &there.location()),
            summary: differs(&event.summary(), &there.summary()),
            status: is_cancelled != (there.status() == Status::Cancelled),
            is_missing: false,
        })
    }
}

/// A text as it reads in one line.
fn words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn time_of(series: &Series, event: &Event, zone: &TimeZone) -> Option<InstanceTime> {
    let (start, end) = event.start().zip(event.end())?;
    if start.is_day() {
        return Some(InstanceTime::AllDay {
            first: start.date(),
            until: end.date(),
        });
    }
    Some(InstanceTime::Timed {
        start: series.zones().moment(&start, zone)?,
        end: series.zones().moment(&end, zone)?,
    })
}

/// Whether two masters repeat differently. Dates that only the calendar has, or only it leaves out, are none.
fn repeats_otherwise(
    (came, event): (&Series, &Event),
    (held, there): (&Series, &Event),
    zone: &TimeZone,
) -> bool {
    let (said, known) = (event.repeats(), there.repeats());
    let moment =
        |series: &Series, time: &CalendarTime| (time.is_day(), series.zones().moment(time, zone));
    let left_out = |series: &Series, of: &Repeats| -> HashSet<_> {
        of.except.iter().map(|time| moment(series, time)).collect()
    };
    let added = |series: &Series, of: &Repeats| -> HashSet<_> {
        let extra = of.extra.iter();
        extra
            .map(|(time, end)| (moment(series, time), format!("{end:?}")))
            .collect()
    };
    said.rules != known.rules
        || said.except_rules != known.except_rules
        || said.problem != known.problem
        || !left_out(came, &said).is_subset(&left_out(held, &known))
        || !added(came, &said).is_subset(&added(held, &known))
        || (said.is_series() && goes_by_another_clock((came, event), (held, there), zone))
}

/// Whether the zones of two series say another moment for the same clock somewhere in the years after they begin.
fn goes_by_another_clock(
    (came, event): (&Series, &Event),
    (held, there): (&Series, &Event),
    zone: &TimeZone,
) -> bool {
    let (Some(said), Some(known)) = (event.start(), there.start()) else {
        return false;
    };
    let first = said.clock();
    let (said, known) = (
        came.zones().zone_of(&said, zone),
        held.zones().zone_of(&known, zone),
    );
    said != known
        && (0..HALF_MONTHS)
            .filter_map(|half| first.checked_add(jiff::Span::new().days(half * 15)).ok())
            .any(|at| said.to_timestamp(at).ok() != known.to_timestamp(at).ok())
}
