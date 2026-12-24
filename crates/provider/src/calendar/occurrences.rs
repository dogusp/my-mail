//! When events take place, counted out for the views of the calendar.

use jiff::tz::TimeZone;
use my_mail_google::EventRecord;
use my_mail_ical::{Calendar, InstanceTime, Series, Source, Window};
use my_mail_model::{EventKind, OccurrenceRow, OccurrenceTime, StoredEvent};

use super::error::Refusal;
use super::{Calendars, Span, dav, times};

/// The most of one series in one span: thirteen years of days.
const MOST: usize = 5_000;

/// The occurrences of an event in a span.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Occurrences {
    /// By their start.
    pub rows: Vec<OccurrenceRow>,
    /// There are more than could be counted. No real calendar has that.
    pub is_cut: bool,
}

pub(super) fn of<M, G>(
    calendars: &Calendars<M, G>,
    event: &StoredEvent,
    span: Span,
) -> Result<Occurrences, Refusal> {
    let own = calendars.zone();
    let kept = match (&event.event.kind, &event.kept) {
        // Its series says when it is; in a file without the series, it does itself.
        (EventKind::Occurrence { series, .. }, None)
            if event.kept_with.is_none() || event.kept_with.as_ref() == Some(series) =>
        {
            return Ok(Occurrences::default());
        }
        (EventKind::Occurrence { .. } | EventKind::Single, _) => return Ok(one(event, span, own)),
        (EventKind::Series(_), kept) => kept.as_ref().ok_or(Refusal::Kept)?,
    };
    match calendars {
        Calendars::Microsoft(_) => Ok(Occurrences::default()),
        Calendars::Google(_) => {
            let record = EventRecord::from_stored(kept.as_str()).ok_or(Refusal::Kept)?;
            let series = google_series(&record).ok_or(Refusal::Kept)?;
            Ok(count(&series, span, own))
        }
        Calendars::Dav(_) => {
            let item = dav::read_item(kept)?;
            let series = item.file.series.first().ok_or(Refusal::Kept)?;
            Ok(count(series, span, own))
        }
    }
}

/// An event with one time.
fn one(event: &StoredEvent, span: Span, own: &TimeZone) -> Occurrences {
    let event = &event.event;
    let row = || {
        let (start, end) = times::calendar_times(&event.time).ok()?;
        let (from, until) = times::span(&event.time, own)?;
        let is_in = times::to_model(from) < span.until
            && (times::to_model(until) > span.from
                || (from == until && times::to_model(from) >= span.from));
        let time = if start.is_day() {
            OccurrenceTime::AllDay(times::day(start.date())?, times::day(end.date())?)
        } else {
            // The moments the server said, where it did: a clock alone does not tell the two hours of one night.
            let (from, until) = event
                .moments
                .unwrap_or((times::to_model(from), times::to_model(until)));
            OccurrenceTime::Timed(from, until)
        };
        let key = event.key();
        is_in.then_some(OccurrenceRow {
            key: key.or_else(|| times::key_at(&start, own))?,
            time,
            said_by: key,
        })
    };
    Occurrences {
        rows: row().into_iter().collect(),
        is_cut: false,
    }
}

/// Google's series, made countable: its own lines after the first meeting.
pub(super) fn google_series(record: &EventRecord) -> Option<Series> {
    let made = my_mail_ical::Event::new(
        "series",
        &record.start,
        &record.end,
        jiff::Timestamp::UNIX_EPOCH,
    );
    let text = made.component().to_text();
    let (head, _) = text.rsplit_once("END:VEVENT")?;
    let mut file = format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{head}");
    for line in record.repeats.as_ref()?.lines() {
        file.push_str(line);
        file.push_str("\r\n");
    }
    file.push_str("END:VEVENT\r\nEND:VCALENDAR\r\n");
    Calendar::read(file.as_bytes())
        .ok()?
        .series
        .into_iter()
        .next()
}

fn count(series: &Series, span: Span, own: &TimeZone) -> Occurrences {
    let window = Window {
        from: times::from_model(span.from).unwrap_or(jiff::Timestamp::MIN),
        until: times::from_model(span.until).unwrap_or(jiff::Timestamp::MAX),
        zone: own.clone(),
        most: MOST,
    };
    let expansion = series.expand(&window);
    let rows = expansion.instances.iter().filter_map(|instance| {
        let time = match instance.time {
            InstanceTime::AllDay { first, until } => {
                OccurrenceTime::AllDay(times::day(first)?, times::day(until)?)
            }
            InstanceTime::Timed { start, end } => {
                OccurrenceTime::Timed(times::to_model(start), times::to_model(end))
            }
        };
        let said_by = match instance.source {
            Source::Master => None,
            // The changed one can speak for all later ones.
            Source::Changed(at) => series
                .changed()
                .get(at)
                .and_then(my_mail_ical::Event::occurrence)
                .and_then(|occurrence| series.id_of(&occurrence.original, own))
                .and_then(times::key),
        };
        Some(OccurrenceRow {
            key: times::key(instance.id)?,
            time,
            said_by,
        })
    });
    Occurrences {
        rows: rows.collect(),
        is_cut: expansion.is_cut,
    }
}
