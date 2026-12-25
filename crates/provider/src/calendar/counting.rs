//! When events take place while changes to them still wait: a series that was dragged, was given another rule or was cut is on
//! the screen as it will be, before any server knows of it.
//!
//! What the server has is counted first; then each waiting change is laid over it, in the order the user made them. An
//! occurrence keeps the name the server knows it by.

use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use my_mail_ical::{Calendar, CalendarTime, Series, Skip};
use my_mail_model::{
    Counting, Day, EventKind, EventTime, EventWish, EventWork, OccurrenceKey, OccurrenceRow,
    OccurrenceTime, RepeatOn, RepeatRule, Repeats, ShortMonths, StoredEvent, Timestamp,
    WaitingWork,
};

use super::error::Refusal;
use super::occurrences::{self, Occurrences};
use super::{Calendars, Span, rules, times};

const DAY: i64 = 86_400_000;

/// A series made of its first occurrence and the lines that say how it repeats.
pub(super) fn series_of<'l>(
    start: &CalendarTime,
    end: &CalendarTime,
    lines: impl IntoIterator<Item = &'l str>,
) -> Option<Series> {
    let made = my_mail_ical::Event::new("series", start, end, jiff::Timestamp::UNIX_EPOCH);
    let text = made.component().to_text();
    let (head, _) = text.rsplit_once("END:VEVENT")?;
    let mut file = format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{head}");
    for line in lines {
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

/// The clock of `zone` at a moment.
fn local(at: Timestamp, zone: &TimeZone) -> Option<DateTime> {
    Some(zone.to_datetime(times::from_model(at)?))
}

fn zone(time: &CalendarTime, own: &TimeZone) -> TimeZone {
    match time {
        CalendarTime::Utc(_) => TimeZone::UTC,
        CalendarTime::Zoned(_, name) => {
            my_mail_ical::zone_named(name).unwrap_or_else(|| own.clone())
        }
        CalendarTime::Day(_) | CalendarTime::Floating(_) => own.clone(),
    }
}

fn moment(at: DateTime, zone: &TimeZone) -> Option<Timestamp> {
    zone.to_timestamp(at).ok().map(times::to_model)
}

/// An occurrence of a series at `from`, once the series is at `to`: as far from the new time as it was from the old, on the
/// clock, and as long as the new one.
fn placed(
    time: OccurrenceTime,
    from: &EventTime,
    to: &EventTime,
    own: &TimeZone,
) -> Option<OccurrenceTime> {
    let (before, _) = times::calendar_times(from).ok()?;
    let (start, end) = times::calendar_times(to).ok()?;
    let was = match time {
        OccurrenceTime::Timed(at, _) => local(at, &zone(&before, own))?,
        OccurrenceTime::AllDay(first, _) => times::date(first)?.at(0, 0, 0, 0),
    };
    let by = start.clock().duration_since(before.clock());
    let begins = was.checked_add(by).ok()?;
    let length = end.clock().duration_since(start.clock());
    let ends = begins.checked_add(length).ok()?;
    Some(if start.is_day() {
        OccurrenceTime::AllDay(times::day(begins.date())?, times::day(ends.date())?)
    } else {
        let from = moment(begins, &zone(&start, own))?;
        let until = moment(ends, &zone(&end, own))?;
        OccurrenceTime::Timed(from, until.max(from))
    })
}

/// How far the start of an event moves, in milliseconds, whichever way.
fn distance(from: &EventTime, to: &EventTime, own: &TimeZone) -> i64 {
    let at = |time| times::span(time, own).map(|(start, _)| start.as_millisecond());
    at(from)
        .zip(at(to))
        .map_or(0, |(from, to)| from.abs_diff(to))
        .try_into()
        .unwrap_or(0)
}

/// A series while the changes are laid over it.
struct Shown<'a> {
    own: &'a TimeZone,
    span: Span,
    short_months: ShortMonths,
    /// When the first one is by now.
    time: EventTime,
    rows: Vec<OccurrenceRow>,
    is_cut: bool,
}

impl Shown<'_> {
    fn repeat(&mut self, rule: RepeatRule) -> Result<(), Refusal> {
        rule.check(times::first_day(&self.time))?;
        let found = by_rule(&self.time, &rule, self.short_months, self.span, self.own)?;
        (self.rows, self.is_cut) = (found.rows, found.is_cut);
        Ok(())
    }

    fn once(&mut self) -> Result<(), Refusal> {
        self.rows = occurrences::once(&self.time, None, self.own)
            .map(|row| vec![row])
            .ok_or(times::NO_TIME)?;
        self.is_cut = false;
        Ok(())
    }

    /// Moves everything that the series says from its time now to another one.
    fn place(&mut self, to: &EventTime) {
        if *to != self.time {
            for row in &mut self.rows {
                // One that differs has a time of its own.
                if row.said_by.is_none()
                    && let Some(time) = placed(row.time, &self.time, to, self.own)
                {
                    row.time = time;
                }
            }
            self.time = to.clone();
        }
    }

    fn wish(&mut self, wish: &EventWish) -> Result<(), Refusal> {
        if let Some(time) = &wish.time {
            self.place(time);
        }
        match wish.repeats {
            Some(Some(rule)) => self.repeat(rule),
            Some(None) => self.once(),
            None => Ok(()),
        }
    }

    /// Keeps those before an occurrence, or those from it on.
    fn cut(&mut self, at: OccurrenceKey, keeps_later: bool) -> Result<(), Refusal> {
        let own = self.own;
        let cut = times::begins(at, own).ok_or(times::NO_TIME)?;
        self.rows.retain(|row| {
            times::begins(row.key, own).is_some_and(|begins| (begins >= cut) == keeps_later)
        });
        Ok(())
    }
}

/// Counts by a rule that was checked: by us for a wish, by its server for what it has.
fn by_rule(
    time: &EventTime,
    rule: &RepeatRule,
    short_months: ShortMonths,
    span: Span,
    own: &TimeZone,
) -> Result<Occurrences, Refusal> {
    let (start, end) = times::calendar_times(time)?;
    let mut rule_there = rules::to_ical(rule, &start, own)?;
    let is_late = matches!(rule.on, RepeatOn::MonthDay(29..) | RepeatOn::YearDay(2, 29));
    if is_late && short_months == ShortMonths::LastDay {
        rule_there.skip = Skip::Backward;
    }
    let line = format!("RRULE:{rule_there}");
    let series = series_of(&start, &end, [line.as_str()]).ok_or(times::NO_TIME)?;
    Ok(occurrences::count(&series, span, own))
}

pub(super) fn of<M, G>(
    calendars: &Calendars<M, G>,
    counting: &Counting,
    span: Span,
) -> Result<Occurrences, Refusal> {
    let own = calendars.zone();
    let (first, waiting) = match counting {
        Counting::Once(time) => {
            let row = occurrences::once(time, None, own).ok_or(times::NO_TIME)?;
            return Ok(Occurrences {
                rows: vec![row],
                is_cut: false,
            });
        }
        Counting::New { time, waiting, .. } => (time, waiting),
        Counting::Series { event, waiting } => (&event.event.time, waiting),
    };
    let far = reach(first, waiting, own);
    let wide = Span {
        from: Timestamp::from_unix_millis(span.from.unix_millis().saturating_sub(far)),
        until: Timestamp::from_unix_millis(span.until.unix_millis().saturating_add(far)),
    };
    let mut shown = Shown {
        own,
        span,
        short_months: calendars.habits().short_months,
        time: first.clone(),
        rows: Vec::new(),
        is_cut: false,
    };
    match counting {
        Counting::Series { event, .. } => {
            let found = as_it_is(calendars, event, wide)?;
            (shown.rows, shown.is_cut) = (found.rows, found.is_cut);
        }
        Counting::New {
            rule: Some(rule), ..
        } => {
            shown.span = wide;
            shown.repeat(*rule)?;
            shown.span = span;
        }
        Counting::New { .. } | Counting::Once(_) => shown.once()?,
    }
    lay_over(&mut shown, waiting)?;
    shown.rows.retain(|row| is_in(row.time, span, own));
    Ok(Occurrences {
        rows: shown.rows,
        is_cut: shown.is_cut,
    })
}

/// How far any occurrence can move by what waits.
fn reach(first: &EventTime, waiting: &[WaitingWork], own: &TimeZone) -> i64 {
    let mut far: i64 = 0;
    let mut now = first.clone();
    let mut is_about = times::first_day(first);
    for one in waiting {
        let wish = match &one.work {
            EventWork::Change { wish, .. } => wish,
            EventWork::Cut { seen, wish, .. } if one.is_followed => {
                if let Some(day) = seen.occurrence.and_then(|key| day_of(key, first, own)) {
                    now = later(&now, is_about, day).unwrap_or(now);
                    is_about = day;
                }
                wish
            }
            _ => continue,
        };
        if let Some(to) = &wish.time {
            far = far.saturating_add(distance(&now, to, own));
            now = to.clone();
        }
    }
    if far == 0 {
        0
    } else {
        far.saturating_add(2 * DAY)
    }
}

/// The day the occurrence `key` was planned for, on the clock of its series, which was at `first` when it got that name.
fn day_of(key: OccurrenceKey, first: &EventTime, own: &TimeZone) -> Option<Day> {
    let (start, _) = times::calendar_times(first).ok()?;
    let there = zone(&start, own).to_datetime(times::begins(key, own)?);
    times::day(there.date())
}

/// What is at `time` for the occurrence of the day `from`, for that of the day `to`.
fn later(time: &EventTime, from: Day, to: Day) -> Option<EventTime> {
    times::moved(
        time,
        i64::from(to.epoch_days()) - i64::from(from.epoch_days()),
    )
}

fn lay_over(shown: &mut Shown<'_>, waiting: &[WaitingWork]) -> Result<(), Refusal> {
    // What the occurrences are called goes by where the series was before any of this.
    let first = shown.time.clone();
    let mut is_about = times::first_day(&first);
    for one in waiting {
        match &one.work {
            EventWork::Change { wish, .. } => shown.wish(wish)?,
            EventWork::Cut { seen, wish, .. } if one.is_followed => {
                let key = seen.occurrence.ok_or(Refusal::Kept)?;
                shown.cut(key, true)?;
                let day = day_of(key, &first, shown.own).ok_or(times::NO_TIME)?;
                shown.time = later(&shown.time, is_about, day).ok_or(times::NO_TIME)?;
                is_about = day;
                shown.wish(wish)?;
            }
            EventWork::Cut { seen, .. } | EventWork::End { seen } => {
                shown.cut(seen.occurrence.ok_or(Refusal::Kept)?, false)?;
            }
            EventWork::Create { .. }
            | EventWork::Answer { .. }
            | EventWork::Delete { .. }
            | EventWork::Take { .. } => {}
        }
    }
    Ok(())
}

/// A series as its server has it. Microsoft counts its own for a round; what waits is counted here from its rule.
fn as_it_is<M, G>(
    calendars: &Calendars<M, G>,
    event: &StoredEvent,
    span: Span,
) -> Result<Occurrences, Refusal> {
    let own = calendars.zone();
    let (Calendars::Microsoft(_), EventKind::Series(repeats)) = (calendars, &event.event.kind)
    else {
        return occurrences::of(calendars, event, span);
    };
    match repeats {
        Repeats::By(rule) => {
            let short_months = calendars.habits().short_months;
            by_rule(&event.event.time, rule, short_months, span, own)
        }
        Repeats::OwnWay(lines) => {
            let (start, end) = times::calendar_times(&event.event.time)?;
            let series = series_of(&start, &end, lines.iter().map(String::as_str));
            Ok(occurrences::count(&series.ok_or(Refusal::Kept)?, span, own))
        }
    }
}

fn is_in(time: OccurrenceTime, span: Span, own: &TimeZone) -> bool {
    let (from, until) = match time {
        OccurrenceTime::Timed(from, until) => (from, until),
        OccurrenceTime::AllDay(first, until) => {
            let at = |day| {
                times::date(day)
                    .and_then(|date| moment(date.at(0, 0, 0, 0), own))
                    .unwrap_or(span.from)
            };
            (at(first), at(until))
        }
    };
    from < span.until && (until > span.from || (from == until && from >= span.from))
}
