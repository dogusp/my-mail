//! Times between the model, which knows a day, a clock and its zone, and the forms the clients have for them.

use jiff::civil::{Date, DateTime, Time};
use jiff::tz::TimeZone;
use my_mail_graph::{CalendarDate, WallTime, Zone};
use my_mail_ical::{CalendarTime, InstanceId, ZoneSource, Zones, zone_named};
use my_mail_model::{Clock, Day, EventTime, LocalTime, OccurrenceKey, Timestamp};

use super::error::Refusal;

pub(super) const NO_TIME: Refusal = Refusal::Invalid("a time that is none");

/// A time as the model has it. The flag says that the user's own zone stands in the place of one nobody knows.
type Read = (LocalTime, Clock, bool);

pub(super) fn day(date: Date) -> Option<Day> {
    let part = |value: i8| u8::try_from(value).ok();
    Day::new(
        u16::try_from(date.year()).ok()?,
        part(date.month())?,
        part(date.day())?,
    )
}

pub(super) fn date(day: Day) -> Option<Date> {
    let (year, month, day) = day.date();
    Date::new(
        i16::try_from(year).ok()?,
        i8::try_from(month).ok()?,
        i8::try_from(day).ok()?,
    )
    .ok()
}

pub(super) fn from_model(at: Timestamp) -> Option<jiff::Timestamp> {
    jiff::Timestamp::from_millisecond(at.unix_millis()).ok()
}

pub(super) fn to_model(at: jiff::Timestamp) -> Timestamp {
    Timestamp::from_unix_millis(at.as_millisecond())
}

fn local(clock: DateTime) -> Option<LocalTime> {
    let part = |value: i8| u8::try_from(value).ok();
    LocalTime::new(
        day(clock.date())?,
        part(clock.hour())?,
        part(clock.minute())?,
        part(clock.second())?,
    )
}

fn civil(at: LocalTime) -> Option<DateTime> {
    let second = i32::try_from(at.second_of_day()).ok()?;
    let part = |value: i32| i8::try_from(value).ok();
    let time = Time::new(
        part(second / 3600)?,
        part(second / 60 % 60)?,
        part(second % 60)?,
        0,
    );
    Some(date(at.day())?.to_datetime(time.ok()?))
}

/// What the clock of `zone` shows at a moment, or that of UTC when the zone has no name to call it by.
fn shown(at: jiff::Timestamp, zone: &TimeZone) -> Option<(LocalTime, Clock)> {
    match zone.iana_name() {
        Some("UTC") | None => Some((local(TimeZone::UTC.to_datetime(at))?, Clock::Utc)),
        Some(name) => Some((local(zone.to_datetime(at))?, Clock::Zone(name.to_owned()))),
    }
}

fn read(time: &CalendarTime, zones: Option<&Zones>, own: &TimeZone) -> Option<Read> {
    let clock = time.clock();
    match time {
        CalendarTime::Day(_) | CalendarTime::Floating(_) => {
            Some((local(clock)?, Clock::Floating, false))
        }
        CalendarTime::Utc(_) => Some((local(clock)?, Clock::Utc, false)),
        CalendarTime::Zoned(_, name) => {
            let (zone, source) = match zones {
                Some(zones) => zones.find(name, own),
                None => zone_named(name).map_or_else(
                    || (own.clone(), ZoneSource::Unknown),
                    |zone| (zone, ZoneSource::Name),
                ),
            };
            let named = zone.iana_name().filter(|name| *name != "UTC");
            Some(match (source, named) {
                (ZoneSource::Name, Some(name)) => {
                    (local(clock)?, Clock::Zone(name.to_owned()), false)
                }
                // An offset by itself, or UTC by another name.
                (ZoneSource::Name, None) => {
                    let (at, clock) = shown(zone.to_timestamp(clock).ok()?, &zone)?;
                    (at, clock, false)
                }
                // The file says what the clock does there, and nothing the zone could be called by.
                (ZoneSource::File, _) => {
                    let (at, clock) = shown(zone.to_timestamp(clock).ok()?, own)?;
                    (at, clock, true)
                }
                (ZoneSource::Unknown, _) => {
                    let (at, clock) = shown(own.to_timestamp(clock).ok()?, own)?;
                    (at, clock, true)
                }
            })
        }
    }
}

/// When an event is, and whether the zone is a guess. `zones` are those of the file it is in.
pub(super) fn event_time(
    start: &CalendarTime,
    end: &CalendarTime,
    zones: Option<&Zones>,
    own: &TimeZone,
) -> Option<(EventTime, bool)> {
    if start.is_day() {
        let (first, until) = (day(start.date())?, day(end.date())?);
        return Some((EventTime::AllDay { first, until }, false));
    }
    let (from, from_clock, from_guessed) = read(start, zones, own)?;
    let (to, to_clock, to_guessed) = read(end, zones, own)?;
    let time = EventTime::Timed {
        start: (from, from_clock),
        end: (to, to_clock),
    };
    Some((time, from_guessed || to_guessed))
}

fn written(at: LocalTime, clock: &Clock) -> Option<CalendarTime> {
    let shown = civil(at)?;
    Some(match clock {
        Clock::Utc => CalendarTime::Utc(shown),
        Clock::Floating => CalendarTime::Floating(shown),
        Clock::Zone(name) => {
            zone_named(name)?;
            CalendarTime::Zoned(shown, name.clone())
        }
    })
}

/// The start and end as Google and `CalDAV` have them.
pub(super) fn calendar_times(time: &EventTime) -> Result<(CalendarTime, CalendarTime), Refusal> {
    let times = match time {
        EventTime::Timed { start, end } => written(start.0, &start.1).zip(written(end.0, &end.1)),
        EventTime::AllDay { first, until } => date(*first)
            .map(CalendarTime::Day)
            .zip(date(*until).map(CalendarTime::Day)),
    };
    times.ok_or(NO_TIME)
}

fn moment(time: &CalendarTime, own: &TimeZone) -> Option<jiff::Timestamp> {
    let zone = match time {
        CalendarTime::Utc(_) => TimeZone::UTC,
        CalendarTime::Zoned(_, name) => zone_named(name)?,
        CalendarTime::Day(_) | CalendarTime::Floating(_) => own.clone(),
    };
    zone.to_timestamp(time.clock()).ok()
}

/// When it begins and ends for somebody in the zone `own`: whole days from midnight there.
pub(super) fn span(time: &EventTime, own: &TimeZone) -> Option<(jiff::Timestamp, jiff::Timestamp)> {
    let (start, end) = calendar_times(time).ok()?;
    moment(&start, own).zip(moment(&end, own))
}

/// Whether an event can be then.
pub(super) fn check(time: &EventTime, is_new: bool, own: &TimeZone) -> Result<(), Refusal> {
    let (start, end) = calendar_times(time)?;
    if is_new
        && (matches!(start, CalendarTime::Floating(_)) || matches!(end, CalendarTime::Floating(_)))
    {
        return Err(Refusal::Invalid("a new event on a clock nobody named"));
    }
    let (from, to) = span(time, own).ok_or(NO_TIME)?;
    // In the hour the clocks go back an end can look earlier than its start.
    let is_backwards = to < from && end.clock() <= start.clock();
    if is_backwards || (start.is_day() && start == end) {
        return Err(Refusal::Invalid("an event that ends before it begins"));
    }
    Ok(())
}

/// The day an event begins on, on its own clock.
pub(super) fn first_day(time: &EventTime) -> Day {
    match time {
        EventTime::Timed { start, .. } => start.0.day(),
        EventTime::AllDay { first, .. } => *first,
    }
}

/// The same hours so many days later.
pub(super) fn moved(time: &EventTime, by: i64) -> Option<EventTime> {
    let later = |day: Day| Day::from_epoch_days(i64::from(day.epoch_days()) + by);
    let clock = |(at, clock): &(LocalTime, Clock)| {
        let second = at.second_of_day();
        let part = |of: u32| u8::try_from(of).ok();
        let (hour, minute) = (part(second / 3_600)?, part(second / 60 % 60)?);
        let at = LocalTime::new(later(at.day())?, hour, minute, part(second % 60)?)?;
        Some((at, clock.clone()))
    };
    Some(match time {
        EventTime::Timed { start, end } => EventTime::Timed {
            start: clock(start)?,
            end: clock(end)?,
        },
        EventTime::AllDay { first, until } => EventTime::AllDay {
            first: later(*first)?,
            until: later(*until)?,
        },
    })
}

/// When an occurrence was to begin.
pub(super) fn begins(key: OccurrenceKey, own: &TimeZone) -> Option<jiff::Timestamp> {
    let local = match key {
        OccurrenceKey::Utc(at) => return from_model(at.as_utc()),
        OccurrenceKey::Floating(at) => {
            let at = from_model(at.as_utc())?;
            TimeZone::UTC.to_datetime(at)
        }
        OccurrenceKey::Day(day) => date(day)?.at(0, 0, 0, 0),
    };
    own.to_ambiguous_timestamp(local).compatible().ok()
}

/// Which occurrence is meant, as the clients of files say it.
pub(super) fn instance(key: OccurrenceKey) -> Option<InstanceId> {
    key.to_string().parse().ok()
}

/// And back.
pub(super) fn key(id: InstanceId) -> Option<OccurrenceKey> {
    id.to_string().parse().ok()
}

/// Which occurrence was to begin at `time`.
pub(super) fn key_at(time: &CalendarTime, own: &TimeZone) -> Option<OccurrenceKey> {
    Some(match time {
        CalendarTime::Day(date) => OccurrenceKey::Day(day(*date)?),
        CalendarTime::Floating(clock) => OccurrenceKey::Floating(local(*clock)?),
        CalendarTime::Utc(_) | CalendarTime::Zoned(..) => {
            let at = moment(time, own)?;
            OccurrenceKey::at(to_model(at))?
        }
    })
}

pub(super) fn graph_date(day: Day) -> Option<CalendarDate> {
    let (year, month, day) = day.date();
    CalendarDate::new(year, month, day)
}

pub(super) fn from_graph_date(date: CalendarDate) -> Option<Day> {
    let (year, month, day) = date.year_month_day();
    Day::new(
        u16::try_from(year).ok()?,
        u8::try_from(month).ok()?,
        u8::try_from(day).ok()?,
    )
}

/// A time on a clock Microsoft knows.
fn wall_time(at: LocalTime, clock: &Clock) -> Option<WallTime> {
    let zone = match clock {
        Clock::Utc => Zone::utc(),
        Clock::Zone(name) => Zone::named(name)?,
        Clock::Floating => return None,
    };
    let second = at.second_of_day();
    let part = |value: u32| u8::try_from(value).ok();
    let time = (
        part(second / 3600)?,
        part(second / 60 % 60)?,
        part(second % 60)?,
    );
    WallTime::new(at.day().date(), time, zone.microsoft()?)
}

/// The time as Microsoft has it. Whole days belong to a zone there: `days_of` is its name.
pub(super) fn graph_time(
    time: &EventTime,
    days_of: &str,
) -> Result<my_mail_graph::EventTime, Refusal> {
    let time = match time {
        EventTime::Timed { start, end } => wall_time(start.0, &start.1)
            .zip(wall_time(end.0, &end.1))
            .map(|(start, end)| my_mail_graph::EventTime::Timed { start, end }),
        EventTime::AllDay { first, until } => {
            graph_date(*first)
                .zip(graph_date(*until))
                .map(|(first, until)| my_mail_graph::EventTime::AllDay {
                    first,
                    until,
                    zone: days_of.to_owned(),
                })
        }
    };
    time.ok_or(NO_TIME)
}

/// Reads what Microsoft says of a moment and the zone it is said in; a zone nobody knows becomes the user's.
pub(super) fn from_graph_moment(at: Timestamp, zone: &str, own: &TimeZone) -> Option<Read> {
    let named = Zone::named(zone);
    let rules = named.as_ref().and_then(Zone::iana).and_then(zone_named);
    let is_guessed = rules.is_none();
    let (time, clock) = shown(from_model(at)?, rules.as_ref().unwrap_or(own))?;
    Some((time, clock, is_guessed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn berlin() -> TimeZone {
        zone_named("Europe/Berlin").unwrap()
    }

    fn at(text: &str, zone: Option<&str>) -> CalendarTime {
        CalendarTime::parse(text, zone).unwrap()
    }

    fn both(text: &str, zone: Option<&str>) -> (EventTime, bool) {
        let time = at(text, zone);
        event_time(&time, &time, None, &berlin()).unwrap()
    }

    fn start(time: &EventTime) -> (String, Clock) {
        match time {
            EventTime::Timed { start, .. } => (start.0.to_string(), start.1.clone()),
            EventTime::AllDay { first, .. } => (format!("{:?}", first.date()), Clock::Floating),
        }
    }

    #[test]
    fn a_time_keeps_its_clock_and_a_zone_gets_the_name_everybody_knows() {
        let zone = |name: &str| Clock::Zone(name.to_owned());
        for (text, named, expected, clock, is_guessed) in [
            (
                "20261215T094800Z",
                None,
                "20261215T094800",
                Clock::Utc,
                false,
            ),
            (
                "20261215T094800",
                None,
                "20261215T094800",
                Clock::Floating,
                false,
            ),
            (
                "20261215T094800",
                Some("Asia/Tokyo"),
                "20261215T094800",
                zone("Asia/Tokyo"),
                false,
            ),
            (
                "20261215T094800",
                Some("Tokyo Standard Time"),
                "20261215T094800",
                zone("Asia/Tokyo"),
                false,
            ),
            (
                "20261215T094800",
                Some("UTC"),
                "20261215T094800",
                Clock::Utc,
                false,
            ),
            (
                "20261215T094800",
                Some("Nowhere"),
                "20261215T094800",
                zone("Europe/Berlin"),
                true,
            ),
        ] {
            let (time, guessed) = both(text, named);
            assert_eq!(
                start(&time),
                (expected.to_owned(), clock),
                "{text} {named:?}"
            );
            assert_eq!(guessed, is_guessed, "{text} {named:?}");
        }
    }

    #[test]
    fn a_time_is_written_as_it_was_read() {
        for (text, zone) in [
            ("20261215T094800Z", None),
            ("20261215T094801", None),
            ("20261215T094800", Some("America/New_York")),
            ("20261215", None),
        ] {
            let (time, _) = both(text, zone);
            assert_eq!(calendar_times(&time).unwrap().0, at(text, zone));
        }
        let (days, _) = both("20261215", None);
        assert_eq!(first_day(&days), Day::new(2026, 12, 15).unwrap());
        assert!(calendar_times(&unknown_zone()).is_err());
    }

    fn unknown_zone() -> EventTime {
        let noon = LocalTime::new(Day::new(2026, 12, 15).unwrap(), 12, 0, 0).unwrap();
        let clock = Clock::Zone("Nowhere/Land".to_owned());
        EventTime::Timed {
            start: (noon, clock.clone()),
            end: (noon, clock),
        }
    }

    #[test]
    fn an_event_goes_forward() {
        let time = |start: &str, end: &str, zone| {
            event_time(&at(start, zone), &at(end, zone), None, &berlin())
                .unwrap()
                .0
        };
        let own = berlin();
        let zone = Some("Europe/Berlin");
        assert_eq!(
            check(
                &time("20261215T090000", "20261215T090000", zone),
                true,
                &own
            ),
            Ok(())
        );
        assert!(
            check(
                &time("20261215T090000", "20261215T085959", zone),
                true,
                &own
            )
            .is_err()
        );
        assert_eq!(
            check(&time("20261215", "20261216", None), true, &own),
            Ok(())
        );
        assert!(check(&time("20261215", "20261215", None), true, &own).is_err());
        let floating = time("20261215T090000", "20261215T100000", None);
        assert!(check(&floating, true, &own).is_err());
        assert_eq!(check(&floating, false, &own), Ok(()));
        assert!(check(&unknown_zone(), true, &own).is_err());
        // Across the date line the end's clock is behind the start's.
        let flight = event_time(
            &at("20261215T230000", Some("Asia/Tokyo")),
            &at("20261215T170000", Some("America/Los_Angeles")),
            None,
            &own,
        );
        assert_eq!(check(&flight.unwrap().0, true, &own), Ok(()));
    }

    #[test]
    fn an_occurrence_has_one_name_everywhere() {
        let own = berlin();
        for (time, text) in [
            (
                at("20261215T094800", Some("Europe/Berlin")),
                "20261215T084800Z",
            ),
            (at("20261215T084800Z", None), "20261215T084800Z"),
            (at("20261215T094800", None), "20261215T094800"),
            (at("20261215", None), "20261215"),
        ] {
            let found = key_at(&time, &own).unwrap();
            assert_eq!(found.to_string(), text);
            assert_eq!(key(instance(found).unwrap()), Some(found));
        }
    }

    #[test]
    fn microsoft_gets_the_names_it_knows() {
        let (time, _) = both("20261215T094800", Some("Europe/Berlin"));
        let my_mail_graph::EventTime::Timed { start, .. } = graph_time(&time, "UTC").unwrap()
        else {
            panic!("a timed event");
        };
        assert_eq!(
            (start.local(), start.zone()),
            ("2026-12-15T09:48:00", "W. Europe Standard Time")
        );
        let there = Zone::named(start.zone()).unwrap();
        let at = there.moment(&start).unwrap();
        let (read, clock, guessed) = from_graph_moment(at, start.zone(), &TimeZone::UTC).unwrap();
        assert_eq!(
            (read.to_string().as_str(), clock, guessed),
            (
                "20261215T094800",
                Clock::Zone("Europe/Berlin".to_owned()),
                false
            )
        );
        let (read, clock, guessed) =
            from_graph_moment(at, "tzone://Microsoft/Custom", &berlin()).unwrap();
        assert_eq!(
            (read.to_string().as_str(), clock, guessed),
            (
                "20261215T094800",
                Clock::Zone("Europe/Berlin".to_owned()),
                true
            )
        );
        let (floating, _) = both("20261215T094800", None);
        assert!(graph_time(&floating, "UTC").is_err());
        let days = graph_time(&both("20261215", None).0, "UTC").unwrap();
        assert_eq!(days.day(), CalendarDate::new(2026, 12, 15));
        assert_eq!(from_graph_date(days.day().unwrap()), Day::new(2026, 12, 15));
    }
}
