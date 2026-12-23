//! How a series repeats: Google's `recurrence`, which is the lines of iCalendar without the start. All
//! counting and cutting is `crates/ical`'s.
//!
//! <https://developers.google.com/workspace/calendar/api/concepts/events-calendars#recurrence_rule>
//! (read 2026-12-23): "RRULE, EXRULE, RDATE, EXDATE lines"; "`DTSTART` and `DTEND` lines are not allowed".

use jiff::Timestamp;
use jiff::civil::Time;
use my_mail_ical::{Calendar, CalendarTime, Event, InstanceId, Property, Rule, Series, Window};
use serde_json::{Value, json};

use super::time::{moment_of, zone_of};

/// The most lines of one series read, and the longest of them.
const MAX_LINES: usize = 500;
const MAX_LINE_BYTES: usize = 64 * 1_024;
const NAMES: [&str; 4] = ["RRULE", "EXRULE", "RDATE", "EXDATE"];

/// How a series repeats, as Google keeps it. What cannot be said by one [`Rule`] is kept, shown and not
/// edited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repeats {
    lines: Vec<String>,
    /// Not every line could be read.
    is_whole: bool,
}

impl Repeats {
    /// By this rule.
    #[must_use]
    pub fn by(rule: &Rule) -> Self {
        Self {
            lines: vec![format!("RRULE:{rule}")],
            is_whole: true,
        }
    }

    /// Reads `recurrence`; `None` for an event that does not repeat.
    pub(crate) fn read(value: Option<&Value>) -> Option<Self> {
        let raw = value?.as_array().filter(|lines| !lines.is_empty())?;
        let lines: Vec<String> = raw
            .iter()
            .take(MAX_LINES)
            .filter_map(Value::as_str)
            .filter(|line| {
                let name = line.split([':', ';']).next().unwrap_or_default().trim();
                line.len() <= MAX_LINE_BYTES
                    && !line.contains(['\r', '\n'])
                    && NAMES.iter().any(|known| known.eq_ignore_ascii_case(name))
            })
            .map(str::to_owned)
            .collect();
        Some(Self {
            is_whole: lines.len() == raw.len(),
            lines,
        })
    }

    pub(crate) fn from_lines(lines: Vec<String>) -> Option<Self> {
        (!lines.is_empty()).then_some(Self {
            lines,
            is_whole: true,
        })
    }

    pub(crate) fn to_json(&self) -> Value {
        json!(self.lines)
    }

    /// The lines, as Google wrote them.
    #[must_use]
    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    fn named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a String> {
        self.lines.iter().filter(move |line| {
            let found = line.split([':', ';']).next().unwrap_or_default();
            found.trim().eq_ignore_ascii_case(name)
        })
    }

    /// The rule, when one says it all but for days left out: only then can it be edited.
    #[must_use]
    pub fn rule(&self) -> Option<Rule> {
        let mut rules = self.named("RRULE");
        let (Some(line), None) = (rules.next(), rules.next()) else {
            return None;
        };
        let has_more = self
            .named("RDATE")
            .chain(self.named("EXRULE"))
            .next()
            .is_some();
        if has_more || !self.is_whole {
            return None;
        }
        Rule::parse(line.split_once(':')?.1).ok()
    }

    /// Whether both mean the same, however the rule is written.
    pub(crate) fn is_same(&self, other: &Self) -> bool {
        let days = |repeats: &Self| {
            let mut days: Vec<String> = repeats.named("EXDATE").cloned().collect();
            days.sort_unstable();
            days
        };
        match (self.rule(), other.rule()) {
            (Some(rule), Some(there)) => rule == there && days(self) == days(other),
            _ => self == other,
        }
    }

    /// The same with another rule; the days left out stay left out. `None` when there is more than one rule and
    /// days left out: it would be lost.
    pub(crate) fn with_rule(&self, rule: &Rule) -> Option<Self> {
        self.rule()?;
        let mut lines = Self::by(rule).lines;
        lines.extend(self.named("EXDATE").cloned());
        Some(Self {
            lines,
            is_whole: true,
        })
    }

    /// With a rule's end as Google takes it: for whole days a day, otherwise a moment in UTC ("UNTIL …
    /// the value … must be in UTC"). A day means until the end of it.
    #[must_use]
    pub(crate) fn fitted(rule: &Rule, start: &CalendarTime) -> Rule {
        let mut rule = rule.clone();
        rule.until = rule.until.map(|until| match (start.is_day(), &until) {
            (true, _) => CalendarTime::Day(until.date()),
            (false, CalendarTime::Utc(_)) => until,
            (false, _) => {
                let clock = if until.is_day() {
                    until.date().to_datetime(Time::constant(23, 59, 59, 0))
                } else {
                    until.clock()
                };
                let zone = until
                    .zone()
                    .and_then(my_mail_ical::zone_named)
                    .unwrap_or_else(|| zone_of(start));
                zone.to_timestamp(clock)
                    .map_or(until, CalendarTime::from_moment)
            }
        });
        rule
    }

    /// The same without these meetings too. `None` when it cannot be counted.
    pub(crate) fn without(
        &self,
        start: &CalendarTime,
        end: &CalendarTime,
        left_out: &[CalendarTime],
    ) -> Option<Series> {
        let own = zone_of(start);
        let mut series = self.series(start, end)?;
        for time in left_out {
            if let Some(id) = series.id_of(time, &own) {
                series.leave_out(id, &own);
            }
        }
        Some(series)
    }

    /// The series they make with a first meeting from `start` to `end`, to be counted and cut.
    pub(crate) fn series(&self, start: &CalendarTime, end: &CalendarTime) -> Option<Series> {
        if !self.is_whole {
            return None;
        }
        let event = Event::new("series", start, end, Timestamp::UNIX_EPOCH);
        let text = event.component().to_text();
        let (head, _) = text.rsplit_once("END:VEVENT")?;
        let mut file = format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{head}");
        for line in &self.lines {
            file.push_str(line);
            file.push_str("\r\n");
        }
        file.push_str("END:VEVENT\r\nEND:VCALENDAR\r\n");
        let calendar = Calendar::read(file.as_bytes()).ok()?;
        let series = calendar.series.into_iter().next()?;
        let repeats = series.master()?.repeats();
        (repeats.is_series() && repeats.problem.is_none()).then_some(series)
    }

    /// What a series says about its repeating.
    pub(crate) fn of(series: &Series) -> Option<Self> {
        let component = series.master()?.component();
        let lines = NAMES
            .iter()
            .flat_map(|name| component.all(name))
            .map(line_of)
            .collect();
        Self::from_lines(lines)
    }

    /// The same for a series whose first meeting moves: what was left out and the end move with it.
    /// `None` when it cannot be counted.
    pub(crate) fn moved(
        &self,
        from: (&CalendarTime, &CalendarTime),
        to: (&CalendarTime, &CalendarTime),
    ) -> Option<Self> {
        let mut series = self.series(from.0, from.1)?;
        series.move_to(to.0, to.1, &zone_of(from.0));
        Self::of(&series)
    }

    /// The same, ended before the meeting that was to begin at `at`. `None` when there is no such meeting,
    /// nothing would be left, or it cannot be counted.
    pub(crate) fn before(
        &self,
        start: &CalendarTime,
        end: &CalendarTime,
        at: &CalendarTime,
    ) -> Option<Self> {
        let mut series = self.series(start, end)?;
        let own = zone_of(start);
        let id = series.id_of(at, &own)?;
        series.end_before(id, &own).then(|| Self::of(&series))?
    }

    /// Whether `other`, or a single event for `None`, has the same meetings, however it is written. For a series that
    /// ends: of one that cannot be counted to its end nothing is known, and it is not the same.
    pub(crate) fn has_same_meetings(
        &self,
        other: Option<&Self>,
        start: &CalendarTime,
        end: &CalendarTime,
    ) -> bool {
        /// More than thirteen years of days.
        const MOST: usize = 5_000;
        if other.is_some_and(|other| self.is_same(other)) {
            return true;
        }
        let ids = |repeats: &Self| {
            let expansion = repeats.series(start, end)?.expand(&Window {
                from: Timestamp::MIN,
                until: Timestamp::MAX,
                zone: zone_of(start),
                most: MOST,
            });
            let instances = expansion.instances.iter();
            (!expansion.is_cut).then(|| instances.map(|one| one.id).collect::<Vec<_>>())
        };
        match other {
            Some(other) => ids(self).is_some_and(|own| Some(own) == ids(other)),
            None => ids(self).is_some_and(|own| own.len() == 1),
        }
    }

    /// Whether any meeting was to begin at `at` or later. A series that cannot be counted may have one.
    pub(crate) fn goes_on_from(
        &self,
        start: &CalendarTime,
        end: &CalendarTime,
        at: &CalendarTime,
    ) -> bool {
        let Some(series) = self.series(start, end) else {
            return true;
        };
        let own = zone_of(start);
        let (Some(id), Some(from)) = (series.id_of(at, &own), moment_of(at)) else {
            return true;
        };
        let expansion = series.expand(&Window {
            from,
            until: Timestamp::MAX,
            zone: own,
            // One that began before and is not over yet is in the window too.
            most: 100,
        });
        expansion
            .instances
            .iter()
            .any(|instance| is_from(instance.id, id))
            || (expansion.is_cut && !expansion.instances.is_empty())
    }
}

fn is_from(id: InstanceId, from: InstanceId) -> bool {
    id >= from
}

/// A property as one line.
fn line_of(property: &Property) -> String {
    let mut line = property.name().to_ascii_uppercase();
    for parameter in property.parameters() {
        let values: Vec<String> = parameter
            .values()
            .map(|value| {
                if value.contains([':', ';', ',']) {
                    format!("\"{value}\"")
                } else {
                    value
                }
            })
            .collect();
        line.push(';');
        line.push_str(parameter.name());
        line.push('=');
        line.push_str(&values.join(","));
    }
    line.push(':');
    line.push_str(property.value());
    line
}

#[cfg(test)]
mod tests {
    use my_mail_ical::Frequency;
    use proptest::prelude::*;

    use super::*;

    fn berlin(text: &str) -> CalendarTime {
        CalendarTime::parse(text, Some("Europe/Berlin")).unwrap()
    }

    fn repeats(lines: &[&str]) -> Repeats {
        Repeats::read(Some(&json!(lines))).unwrap()
    }

    #[test]
    fn one_rule_can_be_edited_and_more_are_kept() {
        let one = repeats(&[
            "RRULE:FREQ=WEEKLY;BYDAY=TU",
            "EXDATE;TZID=Europe/Berlin:20261222T100000",
        ]);
        assert_eq!(one.rule().unwrap().frequency, Frequency::Weekly);
        let daily = one.with_rule(&Rule::every(Frequency::Daily)).unwrap();
        assert_eq!(
            daily.lines(),
            [
                "RRULE:FREQ=DAILY",
                "EXDATE;TZID=Europe/Berlin:20261222T100000"
            ]
        );
        for lines in [
            &["RRULE:FREQ=DAILY", "RRULE:FREQ=YEARLY"][..],
            &["RRULE:FREQ=DAILY", "RDATE;VALUE=DATE:20261222"],
            &["RRULE:FREQ=SOMETIMES"],
            &["RRULE:FREQ=DAILY", "X-NEW:1"],
            &["RDATE;VALUE=DATE:20261222"],
        ] {
            assert_eq!(repeats(lines).rule(), None, "{lines:?}");
            let daily = Rule::every(Frequency::Daily);
            assert_eq!(repeats(lines).with_rule(&daily), None, "{lines:?}");
        }
        assert_eq!(Repeats::read(Some(&json!([]))), None);
        assert_eq!(Repeats::read(None), None);
        // A line that would be a second event.
        let hostile = repeats(&["RRULE:FREQ=DAILY\r\nEND:VEVENT", "RRULE:FREQ=DAILY"]);
        assert_eq!(hostile.lines().len(), 1);
        assert!(!hostile.is_whole && hostile.rule().is_none());
        assert_eq!(
            hostile.series(&berlin("20261215T100000"), &berlin("20261215T110000")),
            None
        );
    }

    #[test]
    fn the_end_of_a_rule_is_written_as_google_takes_it() {
        let mut rule = Rule::every(Frequency::Daily);
        rule.until = CalendarTime::parse("20261231", None);
        let fitted = |start| Repeats::fitted(&rule, &start).to_string();
        assert_eq!(
            fitted(berlin("20261215T100000")),
            "FREQ=DAILY;UNTIL=20261231T225959Z"
        );
        assert_eq!(
            fitted(CalendarTime::parse("20261215", None).unwrap()),
            "FREQ=DAILY;UNTIL=20261231"
        );
    }

    #[test]
    fn a_series_is_ended_and_moved_with_what_was_left_out() {
        let (start, end) = (berlin("20261201T100000"), berlin("20261201T110000"));
        let weekly = repeats(&[
            "RRULE:FREQ=WEEKLY;COUNT=10",
            "EXDATE;TZID=Europe/Berlin:20261208T100000",
        ]);
        let at = berlin("20261222T100000");
        let before = weekly.before(&start, &end, &at).unwrap();
        assert!(weekly.goes_on_from(&start, &end, &at));
        assert!(!before.goes_on_from(&start, &end, &at));
        assert!(before.goes_on_from(&start, &end, &berlin("20261215T100000")));
        assert_eq!(
            weekly.before(&start, &end, &start),
            None,
            "nothing would be left"
        );
        assert_eq!(
            weekly.before(&start, &end, &berlin("20261223T100000")),
            None,
            "no such meeting"
        );
        let to = (berlin("20261202T140000"), berlin("20261202T150000"));
        let moved = weekly.moved((&start, &end), (&to.0, &to.1)).unwrap();
        assert!(
            moved
                .lines()
                .iter()
                .any(|line| line.contains("20261209T140000")),
            "{moved:?}"
        );
    }

    proptest! {
        /// Whatever stands in the lines: no panic, and what is ended is over.
        #[test]
        fn any_lines_are_borne(
            lines in prop::collection::vec("(RRULE|EXDATE|RDATE|exrule)[:;][A-Z=;0-9,TZ:]{0,40}", 0..4),
            interval in 1_u32..5, count in 2_usize..20, at in 1_usize..19,
        ) {
            let (start, end) = (berlin("20261020T100000"), berlin("20261020T113000"));
            if let Some(repeats) = Repeats::read(Some(&json!(lines))) {
                let _ = (repeats.rule(), repeats.before(&start, &end, &end));
                let _ = repeats.moved((&start, &end), (&end, &end));
            }
            let repeats = repeats(&[&format!("RRULE:FREQ=DAILY;INTERVAL={interval};COUNT={count}")]);
            let days = i64::from(interval) * i64::try_from(at).unwrap();
            let clock = start.clock().checked_add(jiff::SignedDuration::from_hours(24 * days)).unwrap();
            let at_time = start.at(clock);
            let before = repeats.before(&start, &end, &at_time);
            prop_assert_eq!(before.is_some(), at < count);
            if let Some(before) = before {
                prop_assert!(!before.goes_on_from(&start, &end, &at_time));
            }
        }
    }
}
