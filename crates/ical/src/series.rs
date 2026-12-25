//! Everything a file says about one event: the event or series itself, and what is different about single ones of
//! it. When they take place, and how a series is changed, moved and cut in two.
//!
//! **An occurrence is known by when it was to be** ([`InstanceId`]), wherever it was moved to since.
//!
//! What each part of the standard means here:
//! - The start is always the first occurrence, whether the rule has it or not (RFC 5545 3.8.5.3).
//! - One that is changed counts even when a date beside it leaves it out: what somebody wrote down is shown.
//! - "This and all later ones" (`RANGE=THISANDFUTURE`) moves the later ones by as much and gives them the same
//!   text; one that was changed by itself keeps its own.
//! - Dates that are left out may be written as another kind than the start (a day for a time): then every
//!   occurrence on that day is meant. An extra day, or a changed one, is that at the time the series begins; where there is
//!   none then, the changed one is the first of the day.

mod cut;

pub use cut::CannotCut;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::ops::Range;
use std::str::FromStr;
use std::sync::Arc;

use jiff::civil::{Date, DateTime};
use jiff::tz::{Offset, TimeZone};
use jiff::{SignedDuration, Timestamp};

use crate::calendar::{Calendar, Shell};
use crate::content::Property;
use crate::event::Event;
use crate::recur::{Frequency, Rule, RuleRun, Steps};
use crate::time::{CalendarTime, Length, PeriodEnd, whole_second};
use crate::zone::{ZoneSource, day_start};

/// How many of the changed ones that are written as a day are looked for on that day, and how much is counted for each. No
/// calendar writes them so in a series with several times a day; a file can.
const MAX_DAYS_LOOKED_AT: usize = 50;
const STEPS_FOR_A_DAY: u32 = 100;
/// How much one series may be counted (see [`Expansion::is_cut`]). A daily meeting takes two steps for each day.
const MAX_STEPS: u32 = 200_000;
/// For the next occurrence, which is looked for in four parts, each wider than the one before.
const MAX_STEPS_TO_NEXT: u32 = 4 * MAX_STEPS;
/// How much all series of one [`Budget`] may be counted together.
const MAX_STEPS_TOGETHER: u32 = 400_000;
/// What every series still gets when that is used up: enough for any without a `COUNT`, and for a year of days with one.
const LEAST_STEPS: u32 = 500;
/// No event is longer, in seconds: a hundred years, and a day for the hours the clocks are changed by.
const MAX_SECONDS: i64 = 36_601 * 86_400;

/// Which occurrence of a series: when it was to begin. As text it is what `RECURRENCE-ID` holds:
/// `20261215`, `20261215T084800Z`, or `20261215T094800` for a series without a zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum InstanceId {
    /// One of whole days.
    Day(Date),
    /// One of a series without a zone.
    Floating(DateTime),
    /// Any other.
    Moment(Timestamp),
}

impl fmt::Display for InstanceId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let time = match self {
            Self::Day(day) => CalendarTime::Day(*day),
            Self::Floating(at) => CalendarTime::Floating(*at),
            Self::Moment(at) => CalendarTime::from_moment(*at),
        };
        formatter.write_str(&time.value())
    }
}

/// A text that names no occurrence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("this names no occurrence")]
pub struct ParseInstanceIdError;

impl FromStr for InstanceId {
    type Err = ParseInstanceIdError;

    fn from_str(text: &str) -> Result<Self, ParseInstanceIdError> {
        match CalendarTime::parse(text, None).ok_or(ParseInstanceIdError)? {
            CalendarTime::Day(day) => Ok(Self::Day(day)),
            CalendarTime::Utc(at) => Offset::UTC
                .to_timestamp(at)
                .map(Self::Moment)
                .map_err(|_| ParseInstanceIdError),
            CalendarTime::Floating(at) | CalendarTime::Zoned(at, _) => Ok(Self::Floating(at)),
        }
    }
}

/// When an occurrence is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstanceTime {
    /// On whole days.
    AllDay {
        /// The first day.
        first: Date,
        /// The day after the last.
        until: Date,
    },
    /// From one moment to another, or at one.
    Timed {
        /// The start.
        start: Timestamp,
        /// The end; the start for something without a length.
        end: Timestamp,
    },
}

impl InstanceTime {
    /// When it begins and ends; whole days where the user is.
    #[must_use]
    pub fn moments(&self, own: &TimeZone) -> Option<(Timestamp, Timestamp)> {
        match self {
            Self::AllDay { first, until } => {
                Some((day_start(*first, own)?, day_start(*until, own)?))
            }
            Self::Timed { start, end } => Some((*start, *end)),
        }
    }
}

/// Which of the events of a series says what an occurrence is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The series itself.
    Master,
    /// The changed one with this number in [`Series::changed`]: this one, or all from an earlier one on.
    Changed(usize),
}

/// One time an event takes place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instance {
    /// Which one it is.
    pub id: InstanceId,
    /// What says everything else about it.
    pub source: Source,
    /// When it is.
    pub time: InstanceTime,
    /// When it begins, on the clock it is written in.
    pub start: CalendarTime,
}

/// A span of time that is looked at.
#[derive(Debug, Clone)]
pub struct Window {
    /// From here on; what is not over by then is in it.
    pub from: Timestamp,
    /// Up to here; what begins then is not in it.
    pub until: Timestamp,
    /// Where the user is: for whole days, and for times without a zone.
    pub zone: TimeZone,
    /// The most occurrences of one series.
    pub most: usize,
}

/// How much many series may be counted together. One alone is bounded by itself; a file or a calendar with thousands is not,
/// so whoever goes through many gives them one budget ([`Series::expand_within`]). When it is used up, what is
/// simple is still counted, and [`Expansion::is_cut`] says where something is missing.
#[derive(Debug)]
pub struct Budget(u32);

impl Default for Budget {
    fn default() -> Self {
        Self::new()
    }
}

impl Budget {
    /// A full one: some hundredths of a second, and more than a real calendar needs.
    #[must_use]
    pub const fn new() -> Self {
        Self(MAX_STEPS_TOGETHER)
    }

    fn steps(&self) -> Steps {
        Steps::new(self.0.clamp(LEAST_STEPS, MAX_STEPS))
    }

    fn pay(&mut self, given: u32, steps: &Steps) {
        self.0 = self.0.saturating_sub(given - steps.left());
    }
}

/// The occurrences in a window.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Expansion {
    /// By their start.
    pub instances: Vec<Instance>,
    /// There are more than were asked for, or the rule was too long to count out. No real calendar has that.
    pub is_cut: bool,
}

/// An event or a series, with everything that is said about single ones of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub(crate) shell: Arc<Shell>,
    pub(crate) master: Option<Event>,
    pub(crate) changed: Vec<Event>,
}

/// How long something is, whenever it begins.
#[derive(Clone, Copy)]
enum Long {
    Days(i64),
    /// RFC 5545 3.8.5.3: with an end, each one is exactly as long,
    Exact(SignedDuration),
    /// with a length, days count as the calendar counts them.
    Nominal(Length),
}

impl Long {
    const fn most(self) -> SignedDuration {
        match self {
            Self::Days(days) => SignedDuration::from_secs(days * 86_400),
            Self::Exact(length) => length,
            Self::Nominal(length) => length.exact(),
        }
    }
}

/// What an event says about times.
struct Content {
    source: Source,
    start: CalendarTime,
    zone: TimeZone,
    long: Long,
}

impl Content {
    fn read(series: &Series, source: Source, own: &TimeZone) -> Option<Self> {
        let event = series.event_of(source)?;
        let start = event.start()?;
        let zones = &series.shell.zones;
        let end = event.end()?;
        let long = match (&start, event.length()) {
            (CalendarTime::Day(first), _) => {
                Long::Days(days_between(*first, end.date()).clamp(1, 36_600))
            }
            (_, Some(length)) if length.exact() > SignedDuration::ZERO => Long::Nominal(length),
            (_, Some(_)) => Long::Exact(SignedDuration::ZERO),
            _ => {
                let length = zones
                    .moment(&start, own)
                    .zip(zones.moment(&end, own))
                    .map_or(0, |(start, end)| end.duration_since(start).as_secs());
                Long::Exact(SignedDuration::from_secs(length.clamp(0, MAX_SECONDS)))
            }
        };
        Some(Self {
            source,
            zone: zones.zone_of(&start, own),
            start,
            long,
        })
    }

    fn time(&self, clock: DateTime, long: Option<Long>) -> Option<InstanceTime> {
        let long = long.unwrap_or(self.long);
        if let CalendarTime::Day(_) = self.start {
            let days = match long {
                Long::Days(days) => days,
                other => (other.most().as_secs() / 86_400).max(1),
            };
            let first = clock.date();
            return Some(InstanceTime::AllDay {
                first,
                until: plus_days(first, days)?,
            });
        }
        let start = self.zone.to_timestamp(clock).ok()?;
        let end = match long {
            Long::Days(days) => self.end_after(clock, Length { days, seconds: 0 })?,
            Long::Exact(length) => start.checked_add(length).ok()?,
            Long::Nominal(length) => self.end_after(clock, length)?,
        };
        Some(InstanceTime::Timed {
            start,
            end: end.max(start),
        })
    }

    fn end_after(&self, clock: DateTime, length: Length) -> Option<Timestamp> {
        let day = Length {
            days: length.days,
            seconds: 0,
        };
        let there = self.zone.to_timestamp(day.after(clock)?).ok()?;
        there
            .checked_add(SignedDuration::from_secs(length.seconds))
            .ok()
    }

    fn instance(&self, id: InstanceId, clock: DateTime, long: Option<Long>) -> Option<Instance> {
        Some(Instance {
            id,
            source: self.source,
            time: self.time(clock, long)?,
            start: self.start.at(clock),
        })
    }
}

fn days_between(from: Date, to: Date) -> i64 {
    to.duration_since(from).as_hours() / 24
}

fn plus_days(day: Date, days: i64) -> Option<Date> {
    day.checked_add(jiff::Span::new().try_days(days).ok()?).ok()
}

/// What the clock of a series is, and so what its occurrences are known by.
enum Frame {
    Days,
    Floating,
    Zone(TimeZone),
}

impl Frame {
    /// The zone its times are counted in.
    const fn zone(&self) -> &TimeZone {
        const UTC: &TimeZone = &TimeZone::UTC;
        match self {
            Self::Zone(zone) => zone,
            Self::Days | Self::Floating => UTC,
        }
    }

    fn id(&self, clock: DateTime) -> Option<InstanceId> {
        Some(match self {
            Self::Days => InstanceId::Day(clock.date()),
            Self::Floating => InstanceId::Floating(clock),
            Self::Zone(zone) => InstanceId::Moment(zone.to_timestamp(clock).ok()?),
        })
    }
}

/// Another version of single occurrences.
struct Change {
    id: InstanceId,
    /// When it was planned, on the clock of the series.
    clock: DateTime,
    /// It was written as a day, but the series is not of days.
    is_whole_day: bool,
    and_later: bool,
    content: Content,
    /// How much later than planned, on its own clock.
    shift: SignedDuration,
}

/// The times of a series as they were planned: the clock, and a length of its own where it has one.
type Originals = BTreeMap<InstanceId, (DateTime, Option<Long>)>;

/// What comes after an occurrence cannot be counted or written.
pub(crate) struct Unknown;

/// Everything about the times of a series.
struct Plan<'a> {
    series: &'a Series,
    own: &'a TimeZone,
    frame: Frame,
    master: Option<Content>,
    /// By their ids.
    changes: Vec<Change>,
    /// Which of them are about all later ones too.
    later: Vec<usize>,
}

impl<'a> Plan<'a> {
    /// Without what was changed: enough to say which occurrence a time means.
    fn unchanged(series: &'a Series, own: &'a TimeZone) -> Self {
        let master = Content::read(series, Source::Master, own);
        let frame = master
            .as_ref()
            .map_or(Frame::Zone(TimeZone::UTC), |master| {
                frame(&master.start, &series.shell.zones, own)
            });
        Self {
            series,
            own,
            frame,
            master,
            changes: Vec::new(),
            later: Vec::new(),
        }
    }

    fn new(series: &'a Series, own: &'a TimeZone) -> Self {
        let mut plan = Self::unchanged(series, own);
        plan.changes = plan.all_changes();
        // A file can have the same one twice; the newer version counts. One can be changed by itself and be the first of
        // those that are changed together, too: then it is what is said of it alone, which is first here.
        plan.changes.sort_by_key(|change| {
            let event = series.event_of(change.content.source);
            let version = event.map(|event| (event.sequence(), event.stamp()));
            (change.id, change.and_later, std::cmp::Reverse(version))
        });
        plan.changes
            .dedup_by_key(|change| (change.id, change.and_later));
        plan.later = (0..plan.changes.len())
            .filter(|at| plan.changes[*at].and_later)
            .collect();
        plan
    }

    /// What was changed, as often as it is there.
    fn all_changes(&self) -> Vec<Change> {
        let all = 0..self.series.changed.len();
        let mut changes: Vec<Change> = all.filter_map(|at| self.change(at, None)).collect();
        let is_a_day = |change: &Change| change.is_whole_day;
        if !changes.iter().any(is_a_day) || !self.has_other_times() {
            return changes;
        }
        // Where there is none at the time of the start, the first of that day is meant.
        let mut taken: HashSet<InstanceId> = changes
            .iter()
            .filter(|change| !change.is_whole_day)
            .map(|change| change.id)
            .collect();
        for change in changes
            .iter_mut()
            .filter(|change| change.is_whole_day)
            .take(MAX_DAYS_LOOKED_AT)
        {
            let day = change.clock.date();
            let (from, to) = (day.at(0, 0, 0, 0), day.at(23, 59, 59, 0));
            let (there, _) = self.originals(from, to, None, &mut Steps::new(STEPS_FOR_A_DAY));
            let there: Vec<_> = there
                .into_iter()
                .filter(|(_, (clock, _))| clock.date() == day)
                .collect();
            if !there.iter().any(|(id, _)| *id == change.id) {
                let first = there.into_iter().find(|(id, _)| !taken.contains(id));
                if let (Some((_, (clock, _))), Source::Changed(at)) = (first, change.content.source)
                    && let Some(known) = self.change(at, Some(clock))
                {
                    *change = known;
                }
            }
            taken.insert(change.id);
        }
        changes
    }

    /// The dates that are left out, with every time of a day instead of that day. `None` when there are no such days, or
    /// they cannot be counted: then they stay days.
    fn named_exceptions(&self) -> Option<Vec<Property>> {
        let master = self.master.as_ref()?;
        let except = self.series.master.as_ref()?.repeats().except;
        let days = except.iter().filter(|time| time.is_day());
        let days: Vec<Date> = days.map(CalendarTime::date).collect();
        let (from, to) = (days.iter().min()?, days.iter().max()?);
        let mut steps = Steps::new(MAX_STEPS);
        let (originals, _) = self.originals_with(
            from.at(0, 0, 0, 0),
            to.at(23, 59, 59, 0),
            None,
            &mut steps,
            &except_times(&except),
        );
        if steps.are_used_up() {
            return None;
        }
        let mut by_day: HashMap<Date, Vec<DateTime>> = HashMap::new();
        for (clock, _) in originals.values() {
            by_day.entry(clock.date()).or_default().push(*clock);
        }
        let mut times = Vec::new();
        for time in except {
            let there = if time.is_day() {
                by_day.remove(&time.date())
            } else {
                None
            };
            match there {
                Some(there) => times.extend(there.into_iter().map(|clock| master.start.at(clock))),
                None => times.push(time),
            }
        }
        Some(
            times
                .iter()
                .map(|time| time.to_property("EXDATE"))
                .collect(),
        )
    }

    /// Whether some occurrences can be at another time of day than the start.
    fn has_other_times(&self) -> bool {
        let is_timed = self
            .master
            .as_ref()
            .is_some_and(|master| !master.start.is_day());
        let repeats = self.series.master.as_ref().filter(|_| is_timed);
        repeats.map(Event::repeats).is_some_and(|repeats| {
            repeats.extra.iter().any(|(time, _)| !time.is_day())
                || repeats.rules.iter().any(|rule| {
                    rule.frequency < Frequency::Daily
                        || !(rule.hours.is_empty()
                            && rule.minutes.is_empty()
                            && rule.seconds.is_empty())
                })
        })
    }

    /// `planned` is what it is about, where that is known better than the file says.
    fn change(&self, at: usize, planned: Option<DateTime>) -> Option<Change> {
        let content = Content::read(self.series, Source::Changed(at), self.own)?;
        let occurrence = self.series.changed.get(at)?.occurrence()?;
        let original = &occurrence.original;
        let alone;
        let frame = if self.master.is_some() {
            &self.frame
        } else {
            alone = frame(original, &self.series.shell.zones, self.own);
            &alone
        };
        let clock = planned.unwrap_or_else(|| match &self.master {
            Some(_) => self.planned(original),
            None => self.clock_in(original, frame),
        });
        let id = frame.id(clock)?;
        let planned = on_clock_of(&content, clock, frame);
        let shift = content.start.clock().duration_since(planned);
        Some(Change {
            id,
            clock,
            is_whole_day: original.is_day() && !matches!(frame, Frame::Days),
            and_later: occurrence.and_later,
            content,
            shift,
        })
    }

    /// What the clock of the series shows at `time`.
    fn clock_in(&self, time: &CalendarTime, frame: &Frame) -> DateTime {
        Self::clock_of_time(time, &self.series.shell.zones, frame)
    }

    /// The same for a time from a file with these `zones`.
    fn clock_of_time(time: &CalendarTime, zones: &crate::Zones, frame: &Frame) -> DateTime {
        let moment = |zone: &TimeZone| {
            let at = zones.moment(time, zone)?;
            Some(zone.to_datetime(at))
        };
        match (frame, time) {
            (Frame::Zone(zone), CalendarTime::Utc(_) | CalendarTime::Zoned(..)) => {
                moment(zone).unwrap_or_else(|| time.clock())
            }
            _ => time.clock(),
        }
    }

    /// The change that covers all from an earlier occurrence on, for `id`.
    fn later_change(&self, id: InstanceId) -> Option<&Change> {
        let after = self.later.partition_point(|at| self.changes[*at].id <= id);
        self.changes.get(*self.later.get(after.checked_sub(1)?)?)
    }

    /// The times as they were planned, from one to another on the clock of the series.
    ///
    /// `enough`: no more than so many of one rule in that time. `true` with them when one had more.
    fn originals(
        &self,
        from: DateTime,
        to: DateTime,
        enough: Option<(Range<DateTime>, usize)>,
        steps: &mut Steps,
    ) -> (Originals, bool) {
        let except = self.series.master.as_ref().map(Event::repeats);
        let except = except.map(|repeats| repeats.except).unwrap_or_default();
        self.originals_with(from, to, enough, steps, &except)
    }

    /// The same, leaving out `except` and not what the file leaves out.
    fn originals_with(
        &self,
        from: DateTime,
        to: DateTime,
        enough: Option<(Range<DateTime>, usize)>,
        steps: &mut Steps,
        except: &[CalendarTime],
    ) -> (Originals, bool) {
        let mut has_more = false;
        let mut found = Originals::new();
        let Some(master) = &self.master else {
            return (found, false);
        };
        let Some(event) = self.series.event_of(Source::Master) else {
            return (found, false);
        };
        let start = master.start.clock();
        let zone = self.frame.zone();
        if let Some(id) = self.frame.id(start) {
            found.insert(id, (start, None));
        }
        let repeats = event.repeats();
        // As many as could still be taken out of them.
        let enough = enough
            .filter(|_| repeats.except_rules.is_empty())
            .map(|(time, most)| {
                let taken_out = except.len() + self.changes.len();
                (time, most.saturating_add(taken_out))
            });
        // What a rule takes out has to be counted too, or what was called off would be shown.
        let kept_back = if repeats.except_rules.is_empty() {
            0
        } else {
            steps.left() / 2
        };
        steps.take(kept_back);
        for rule in &repeats.rules {
            let rule = self.for_frame(rule);
            let mut run = RuleRun::after(&rule, start, zone);
            run.skip_to(from);
            run.stop_at(to);
            let mut count = 0;
            while let Some((clock, _)) = run.next(steps) {
                if let Some((time, most)) = &enough
                    && time.contains(&clock)
                {
                    count += 1;
                    if count > *most {
                        has_more = true;
                        break;
                    }
                }
                if let Some(id) = self.frame.id(clock) {
                    found.entry(id).or_insert((clock, None));
                }
            }
        }
        for (time, end) in &repeats.extra {
            let clock = self.planned(time);
            if let Some(id) = self.frame.id(clock) {
                let long = end.as_ref().and_then(|end| self.long(time, end));
                let one = found.entry(id).or_insert((clock, None));
                // The same date can stand there twice, once with a length.
                *one = (clock, long.or(one.1));
            }
        }
        let is_counted = !steps.are_used_up();
        steps.give(kept_back);
        for rule in &repeats.except_rules {
            let rule = self.for_frame(rule);
            let mut run = RuleRun::from(&rule, start, zone);
            run.skip_to(from);
            run.stop_at(to);
            let mut last = from;
            while let Some((clock, _)) = run.next(steps) {
                last = clock;
                if let Some(id) = self.frame.id(clock) {
                    found.remove(&id);
                }
            }
            if steps.are_used_up() {
                // Of those that come later nobody knows whether they take place.
                found.retain(|_, (clock, _)| *clock <= last);
            }
        }
        if !is_counted {
            steps.take(steps.left());
        }
        let mut days = HashSet::new();
        for time in except {
            if time.is_day() && !matches!(self.frame, Frame::Days) {
                days.insert(time.date());
            } else if let Some(id) = self.frame.id(self.clock_in(time, &self.frame)) {
                found.remove(&id);
            }
        }
        if !days.is_empty() {
            found.retain(|_, (clock, _)| !days.contains(&clock.date()));
        }
        (found, has_more)
    }

    /// A rule for days ends on a day, however its end is written; one on the user's own clock at a time on that.
    fn for_frame(&self, rule: &Rule) -> Rule {
        let mut rule = rule.clone();
        match (&self.frame, &rule.until) {
            (Frame::Days, Some(until)) => rule.until = Some(CalendarTime::Day(until.date())),
            (Frame::Floating, Some(CalendarTime::Utc(at))) => {
                if let Ok(at) = Offset::UTC.to_timestamp(*at) {
                    rule.until = Some(CalendarTime::Floating(self.own.to_datetime(at)));
                }
            }
            _ => {}
        }
        rule
    }

    /// What the clock of the series shows at a date of its own. A day in a series of times is at the time of its start.
    fn planned(&self, time: &CalendarTime) -> DateTime {
        let clock = self.clock_in(time, &self.frame);
        match &self.master {
            Some(master) if time.is_day() && !master.start.is_day() => {
                clock.date().to_datetime(master.start.clock().time())
            }
            _ => clock,
        }
    }

    fn long(&self, start: &CalendarTime, end: &PeriodEnd) -> Option<Long> {
        match end {
            PeriodEnd::After(length) if length.exact() >= SignedDuration::ZERO => {
                Some(Long::Nominal(*length))
            }
            PeriodEnd::After(_) => None,
            PeriodEnd::At(end) => {
                let zones = &self.series.shell.zones;
                let from = zones.moment(start, self.own)?;
                let to = zones.moment(end, self.own)?;
                let seconds = to.duration_since(from).as_secs().clamp(0, MAX_SECONDS);
                Some(Long::Exact(SignedDuration::from_secs(seconds)))
            }
        }
    }

    /// Takes out what was changed by itself.
    fn take_changed(&self, originals: &mut Originals) {
        for change in &self.changes {
            originals.remove(&change.id);
        }
    }

    fn clock_of(&self, id: InstanceId) -> DateTime {
        match id {
            InstanceId::Day(day) => day.at(0, 0, 0, 0),
            InstanceId::Floating(at) => at,
            InstanceId::Moment(at) => self.frame.zone().to_datetime(at),
        }
    }

    /// Before anything on the clock of the series that `id` can be.
    fn earlier(&self, id: InstanceId) -> DateTime {
        earlier(match (id, &self.frame) {
            (InstanceId::Moment(at), Frame::Zone(zone)) => clocks_at(zone, at).0,
            _ => self.clock_of(id),
        })
    }

    /// One that was planned, as it is after all changes to it and all later ones.
    fn instance(&self, id: InstanceId, clock: DateTime, long: Option<Long>) -> Option<Instance> {
        self.instance_after(self.later_change(id), id, clock, long)
    }

    /// The same as if `change` were what was said of it.
    fn instance_after(
        &self,
        change: Option<&Change>,
        id: InstanceId,
        clock: DateTime,
        long: Option<Long>,
    ) -> Option<Instance> {
        match change {
            Some(change) => {
                let clock = on_clock_of(&change.content, clock, &self.frame);
                let clock = clock.checked_add(change.shift).ok()?;
                change.content.instance(id, clock, long)
            }
            None => self.master.as_ref()?.instance(id, clock, long),
        }
    }

    fn expand(&self, window: &Window, steps: &mut Steps) -> Expansion {
        // What is long, or was moved from far away, may begin outside the window.
        let mut longest = SignedDuration::ZERO;
        let (mut most_later, mut most_earlier) = (SignedDuration::ZERO, SignedDuration::ZERO);
        let later = self.changes.iter().filter(|change| change.and_later);
        for change in later.clone() {
            most_later = most_later.max(change.shift);
            most_earlier = most_earlier.min(change.shift);
        }
        for content in self
            .master
            .iter()
            .chain(later.map(|change| &change.content))
        {
            longest = longest.max(content.long.most());
        }
        // The clock can be put back by some hours at either end.
        let margin = SignedDuration::from_hours(3);
        let zone = match &self.frame {
            Frame::Zone(zone) => zone,
            Frame::Days | Frame::Floating => &window.zone,
        };
        let from = window
            .from
            .checked_sub(longest.saturating_add(most_later).saturating_add(margin))
            .unwrap_or(Timestamp::MIN);
        let to = window
            .until
            .checked_add(margin.saturating_sub(most_earlier))
            .unwrap_or(Timestamp::MAX);
        // From one to the other every one is in the window, so that no more than are asked for have to be counted.
        let shortest = self
            .master
            .as_ref()
            .map_or(longest, |master| master.long.most().min(longest));
        let sure = window
            .from
            .checked_add(margin.saturating_sub(shortest).saturating_sub(most_earlier))
            .unwrap_or(Timestamp::MAX);
        let sure_until = window
            .until
            .checked_sub(most_later.saturating_add(margin))
            .unwrap_or(Timestamp::MIN);
        let (mut originals, has_more) = self.originals(
            clocks_at(zone, from).0,
            clocks_at(zone, to).1,
            Some((
                clocks_at(zone, sure).1..clocks_at(zone, sure_until).0,
                window.most,
            )),
            steps,
        );
        self.take_changed(&mut originals);

        // The first of those changed together can be changed by itself as well.
        let mut last = None;
        let changed = self.changes.iter().filter_map(|change| {
            if last.replace(change.id) == Some(change.id) {
                return None;
            }
            change
                .content
                .instance(change.id, change.content.start.clock(), None)
        });
        let planned = originals
            .into_iter()
            .filter_map(|(id, (clock, long))| self.instance(id, clock, long));
        let mut found: Vec<(Timestamp, Instance)> = changed
            .chain(planned)
            .filter_map(|instance| {
                let (start, end) = instance.time.moments(&window.zone)?;
                let is_in = start < window.until
                    && (end > window.from || (start == end && start >= window.from));
                is_in.then_some((start, instance))
            })
            .collect();
        found.sort_by_key(|(start, instance)| (*start, instance.id));
        let is_cut = has_more || steps.are_used_up() || found.len() > window.most;
        found.truncate(window.most);
        Expansion {
            instances: found.into_iter().map(|(_, instance)| instance).collect(),
            is_cut,
        }
    }
}

impl Series {
    /// A series of one event: a new one, or one from elsewhere.
    #[must_use]
    pub fn new(event: Event) -> Self {
        Self {
            shell: Arc::default(),
            master: Some(event),
            changed: Vec::new(),
        }
    }

    /// The name it has everywhere; empty when the file gives it none.
    #[must_use]
    pub fn uid(&self) -> String {
        self.any().map(Event::uid).unwrap_or_default()
    }

    /// The event or series itself. `None` where only single ones of a series are known: one can be invited to one
    /// meeting of many.
    #[must_use]
    pub const fn master(&self) -> Option<&Event> {
        self.master.as_ref()
    }

    /// The same, to change what it says. Its times are changed by [`Series::move_to`].
    pub const fn master_mut(&mut self) -> Option<&mut Event> {
        self.master.as_mut()
    }

    /// What is different about single ones.
    #[must_use]
    pub fn changed(&self) -> &[Event] {
        &self.changed
    }

    /// The master, or the first changed one where there is none.
    #[must_use]
    pub fn any(&self) -> Option<&Event> {
        self.master.as_ref().or_else(|| self.changed.first())
    }

    /// All its events.
    pub fn events(&self) -> impl Iterator<Item = &Event> {
        self.master.iter().chain(&self.changed)
    }

    /// The same, to say something of all of them, an answer for instance. Their times are not changed here.
    pub fn events_mut(&mut self) -> impl Iterator<Item = &mut Event> {
        self.master.iter_mut().chain(&mut self.changed)
    }

    /// Makes a series a single event, which is when its first one was planned: the rules go, the dates beside them, and what
    /// was said about single ones. `false` when nothing is known of the series itself.
    pub fn stop_repeating(&mut self) -> bool {
        let Some(master) = &mut self.master else {
            return false;
        };
        for name in ["RRULE", "EXRULE", "RDATE", "EXDATE"] {
            master.component.remove(name);
        }
        self.changed.clear();
        true
    }

    /// The time zones of its file.
    #[must_use]
    pub fn zones(&self) -> &crate::Zones {
        &self.shell.zones
    }

    /// The event that says what an occurrence is.
    #[must_use]
    pub fn event_of(&self, source: Source) -> Option<&Event> {
        match source {
            Source::Master => self.master.as_ref(),
            Source::Changed(at) => self.changed.get(at),
        }
    }

    /// Whether it takes place more than once.
    #[must_use]
    pub fn repeats(&self) -> bool {
        self.master
            .as_ref()
            .is_none_or(|master| master.repeats().is_series())
            || !self.changed.is_empty()
    }

    /// Its occurrences in `window`, by their start. Cancelled ones are among them
    /// ([`Event::status`](crate::Event::status)).
    ///
    /// For one series. Many are given one [`Budget`]: [`Series::expand_within`], or [`Calendar::expand`].
    #[must_use]
    pub fn expand(&self, window: &Window) -> Expansion {
        Plan::new(self, &window.zone).expand(window, &mut Steps::new(MAX_STEPS))
    }

    /// The same, as one of many: what it takes is taken from `budget`.
    #[must_use]
    pub fn expand_within(&self, window: &Window, budget: &mut Budget) -> Expansion {
        let mut steps = budget.steps();
        let given = steps.left();
        let expansion = Plan::new(self, &window.zone).expand(window, &mut steps);
        budget.pay(given, &steps);
        expansion
    }

    /// Whether the file's own description of a time zone gives one of its events another time than the zone of that name
    /// has ([`Zones::is_disputed`](crate::Zones::is_disputed)): to be said where it is shown.
    #[must_use]
    pub fn is_time_disputed(&self) -> bool {
        self.events()
            .flat_map(|event| [event.start(), event.end()])
            .flatten()
            .any(|time| self.shell.zones.is_disputed(&time))
    }

    /// One occurrence by its id. `None` when there is none, or it was left out.
    #[must_use]
    pub fn instance(&self, id: InstanceId, own: &TimeZone) -> Option<Instance> {
        self.instance_within(id, own, &mut Steps::new(MAX_STEPS))
    }

    pub(crate) fn instance_within(
        &self,
        id: InstanceId,
        own: &TimeZone,
        steps: &mut Steps,
    ) -> Option<Instance> {
        Some(Plan::new(self, own).find(id, steps)?.0)
    }

    /// What an occurrence is known by that was to begin at `time`, however that is written. It need not exist.
    #[must_use]
    pub fn id_of(&self, time: &CalendarTime, own: &TimeZone) -> Option<InstanceId> {
        self.ids(own).of(time, &self.shell.zones)
    }

    /// To ask [`Series::id_of`] many times.
    pub(crate) fn ids<'a>(&'a self, own: &'a TimeZone) -> Ids<'a> {
        Ids(Plan::unchanged(self, own))
    }

    /// When its first occurrence begins and its last one ends; the end is `None` when it has none, or it cannot be
    /// told. `None` altogether for an event without a time.
    #[must_use]
    pub fn bounds(&self, own: &TimeZone) -> Option<(Timestamp, Option<Timestamp>)> {
        self.bounds_by(own, |window| self.expand(window))
    }

    /// The same, as one of many: what it takes is taken from `budget`.
    #[must_use]
    pub fn bounds_within(
        &self,
        own: &TimeZone,
        budget: &mut Budget,
    ) -> Option<(Timestamp, Option<Timestamp>)> {
        self.bounds_by(own, |window| self.expand_within(window, budget))
    }

    fn bounds_by(
        &self,
        own: &TimeZone,
        expand: impl FnOnce(&Window) -> Expansion,
    ) -> Option<(Timestamp, Option<Timestamp>)> {
        let is_endless = self
            .master
            .as_ref()
            .is_some_and(|master| master.repeats().rules.iter().any(Rule::is_endless));
        let window = Window {
            from: Timestamp::MIN,
            // Of an endless one only the first is looked for, among those of the first ten years: a change to an
            // earlier day of a later one is as far as it goes.
            until: if is_endless {
                let start = self.master.as_ref()?.start()?;
                let start = self.shell.zones.moment(&start, own)?;
                start
                    .checked_add(SignedDuration::from_hours(10 * 366 * 24))
                    .unwrap_or(Timestamp::MAX)
            } else {
                Timestamp::MAX
            },
            zone: own.clone(),
            most: usize::MAX,
        };
        let expansion = expand(&window);
        let moments = expansion
            .instances
            .iter()
            .filter_map(|instance| instance.time.moments(own));
        let first = moments.clone().map(|(start, _)| start).min()?;
        let last = moments.map(|(_, end)| end).max();
        Some((first, last.filter(|_| !is_endless && !expansion.is_cut)))
    }

    /// Changes one occurrence: gives the event that says what is different about it, which is made when there is
    /// none yet and then says what the series says. `None` when there is no such occurrence.
    pub fn change(&mut self, id: InstanceId, own: &TimeZone) -> Option<&mut Event> {
        self.change_within(id, own, &mut Steps::new(MAX_STEPS))
    }

    pub(crate) fn change_within(
        &mut self,
        id: InstanceId,
        own: &TimeZone,
        steps: &mut Steps,
    ) -> Option<&mut Event> {
        let plan = Plan::new(self, own);
        // Where nothing is known of the series, no later ones are.
        let is_alone = plan.master.is_none();
        let known = plan
            .changes
            .iter()
            .find(|change| change.id == id)
            .map(|change| (change.content.source, change.and_later && !is_alone));
        if let Some((Source::Changed(at), false)) = known {
            return self.changed.get_mut(at);
        }
        let (instance, planned) = plan.find(id, steps)?;
        let master = plan.master.as_ref()?;
        let original = master.start.at(planned);
        let mut event = self.event_of(instance.source)?.clone();
        let end = self.end_of(&event, &instance, own)?;
        for name in ["RRULE", "RDATE", "EXRULE", "EXDATE", "RECURRENCE-ID"] {
            event.component.remove(name);
        }
        event.set_time(&instance.start, &end);
        self.keep_length(&mut event, instance.time, own);
        let at = event
            .component
            .properties()
            .iter()
            .position(|property| property.is("DTSTART"))
            .unwrap_or(0);
        event
            .component
            .properties_mut()
            .insert(at, original.to_property("RECURRENCE-ID"));
        if let Some((Source::Changed(at), true)) = known {
            // This one is about itself from now on.
            self.begin_after(at, id, own)?;
        }
        self.changed.push(event);
        self.changed.last_mut()
    }

    /// What is said of `id` and all later ones, in the changed one with this number, stays with the later ones: it
    /// begins with the next. Nothing is changed when that cannot be written (`None`).
    fn begin_after(&mut self, at: usize, id: InstanceId, own: &TimeZone) -> Option<()> {
        let mut steps = Steps::new(MAX_STEPS_TO_NEXT);
        let next = self.after(id, own, &mut steps).ok()?;
        let later = self.changed.get_mut(at)?;
        if let Some(next) = next {
            let end = later_end(later, &next, &self.shell, own)?;
            let property = next.original.to_property("RECURRENCE-ID");
            later.component.set(property.with("RANGE", "THISANDFUTURE"));
            let length = later.length();
            later.set_time(&next.start, &end);
            match length {
                // Days, which are not always as long.
                Some(length) => later.set_length(length),
                None => keep_length(later, next.time, &self.shell, own),
            }
        } else {
            self.changed.remove(at);
        }
        Some(())
    }

    /// The end of an occurrence, on the clock its event writes ends in.
    fn end_of(&self, event: &Event, instance: &Instance, own: &TimeZone) -> Option<CalendarTime> {
        end_on_clock(event, instance.time, &self.shell, own)
    }

    fn keep_length(&self, event: &mut Event, time: InstanceTime, own: &TimeZone) {
        keep_length(event, time, &self.shell, own);
    }

    /// The next occurrence after `id` that was planned and not changed by itself. An error when there may be one, but it
    /// cannot be said which.
    pub(crate) fn after(
        &self,
        id: InstanceId,
        own: &TimeZone,
        budget: &mut Steps,
    ) -> Result<Option<Next>, Unknown> {
        let plan = Plan::new(self, own);
        let master = plan.master.as_ref().ok_or(Unknown)?;
        let clock = plan.clock_of(id);
        // Step by step: a rule can be for every minute, or for every hundredth year, and be without an end.
        let ends = [2, 366, 36_600].map(|days| Length::days(days).after(clock));
        let ends = ends.into_iter().flatten().chain([DateTime::MAX]);
        for to in ends {
            let given = budget.left().min(MAX_STEPS);
            let mut steps = Steps::new(given);
            let (mut originals, _) = plan.originals(plan.earlier(id), to, None, &mut steps);
            budget.take(given - steps.left());
            plan.take_changed(&mut originals);
            // What would be past the last year is nowhere.
            let next = originals
                .into_iter()
                .filter(|(other, _)| *other > id)
                .find_map(|(next, (clock, long))| {
                    let instance = plan.instance(next, clock, long)?;
                    Some((next, clock, instance))
                });
            // No rule has anything before the start.
            let is_start = |clock: DateTime| clock <= master.start.clock();
            if steps.are_used_up() && !next.as_ref().is_some_and(|(_, clock, _)| is_start(*clock)) {
                return Err(Unknown);
            }
            // Extra dates are there whatever the end is.
            let Some((next, clock, instance)) = next.filter(|(_, clock, _)| *clock <= to) else {
                continue;
            };
            // From another change on, all later ones are what that one says.
            let is_other = |change: &Change| change.and_later && change.id > id && change.id < next;
            if plan.changes.iter().any(is_other) {
                return Ok(None);
            }
            return Ok(Some(Next {
                id: next,
                original: master.start.at(clock),
                start: instance.start.clone(),
                time: instance.time,
            }));
        }
        Ok(None)
    }

    /// Writes days that stand for times (see the top of this file) as those times, so that they still mean the same when
    /// the series is another one.
    fn name_days(&mut self, own: &TimeZone) {
        self.name_extra_days(own);
        let plan = Plan::new(self, own);
        let Some(master) = plan.master.as_ref().filter(|master| !master.start.is_day()) else {
            return;
        };
        let changed = plan.all_changes().into_iter().filter_map(|change| {
            let Source::Changed(at) = change.content.source else {
                return None;
            };
            let property = master.start.at(change.clock).to_property("RECURRENCE-ID");
            change.is_whole_day.then(|| {
                let property = if change.and_later {
                    property.with("RANGE", "THISANDFUTURE")
                } else {
                    property
                };
                (at, property)
            })
        });
        let changed: Vec<(usize, Property)> = changed.collect();
        let except = plan.named_exceptions();
        for (at, property) in changed {
            if let Some(event) = self.changed.get_mut(at) {
                event.component.set(property);
            }
        }
        if let (Some(master), Some(except)) = (&mut self.master, except) {
            master.component.replace_all("EXDATE", except);
        }
    }

    fn name_extra_days(&mut self, own: &TimeZone) {
        let plan = Plan::unchanged(self, own);
        let (Some(start), Some(master)) = (&plan.master, &self.master) else {
            return;
        };
        let extra = master.repeats().extra;
        if start.start.is_day() || !extra.iter().any(|(time, _)| time.is_day()) {
            return;
        }
        let extra: Vec<Property> = extra
            .into_iter()
            .map(|(time, end)| {
                let time = if time.is_day() {
                    start.start.at(plan.planned(&time))
                } else {
                    time
                };
                extra_property(&(time, end))
            })
            .collect();
        if let Some(master) = &mut self.master {
            master.component.replace_all("RDATE", extra);
        }
    }

    /// Takes back what was changed about one occurrence. `false` when nothing was.
    pub fn revert(&mut self, id: InstanceId, own: &TimeZone) -> bool {
        let plan = Plan::new(self, own);
        let mut known: Vec<usize> = plan
            .all_changes()
            .into_iter()
            .filter(|change| change.id == id && !change.and_later)
            .filter_map(|change| match change.content.source {
                Source::Changed(at) => Some(at),
                Source::Master => None,
            })
            .collect();
        known.sort_unstable();
        for at in known.iter().rev() {
            self.changed.remove(*at);
        }
        !known.is_empty()
    }

    /// Leaves out one occurrence. `false` when there is none. Where only single ones are known, nothing may be
    /// left ([`Series::any`] is `None`): then the whole thing is to be deleted. `false`, too, for the first of those that
    /// were changed together when it cannot be written which one is the first of them then.
    pub fn leave_out(&mut self, id: InstanceId, own: &TimeZone) -> bool {
        let plan = Plan::new(self, own);
        if plan.master.is_none() {
            // Nothing but this is known of the series, no later ones either.
            let is_it: Vec<bool> = (0..self.changed.len())
                .map(|at| plan.change(at, None).is_some_and(|change| change.id == id))
                .collect();
            let mut is_it = is_it.into_iter();
            let before = self.changed.len();
            self.changed.retain(|_| is_it.next() != Some(true));
            return self.changed.len() < before;
        }
        let found = plan.find(id, &mut Steps::new(MAX_STEPS));
        let is_there = found.is_some();
        let original = plan
            .master
            .as_ref()
            .zip(found)
            .map(|(master, (_, planned))| master.start.at(planned));
        let is_later = |change: &&Change| change.id == id && change.and_later;
        let later = plan.changes.iter().find(is_later);
        if let Some(Source::Changed(at)) = later.map(|change| change.content.source)
            && self.begin_after(at, id, own).is_none()
        {
            return false;
        }
        self.revert(id, own);
        if let (true, Some(original), Some(master)) = (is_there, original, &mut self.master) {
            master.component.push(original.to_property("EXDATE"));
        }
        is_there
    }

    /// Writes down that nothing takes place at `time`, on whatever clock it is, though the rule may have nothing then or cannot be read: a
    /// program that reads it leaves that time out. Where it can be told which occurrence is meant, [`Series::leave_out`] is right.
    /// `false`, and nothing written, when only single ones are known.
    pub fn leave_out_time(&mut self, time: &CalendarTime) -> bool {
        let Some(master) = &mut self.master else {
            return false;
        };
        if !master.repeats().except.contains(time) {
            master.component.push(time.to_property("EXDATE"));
        }
        true
    }

    /// Moves the whole series, or a single event: `start` and `end` are for its first occurrence. What was
    /// left out, changed and set to end moves with it by as much, on the clock, so that the same ones are meant; the
    /// ones that were changed keep the times they were given. A rule for the day the series was on follows it
    /// ([`Rule::follow`]). One that says something of its own stays, and so do the days or hours of what was left out and changed:
    /// a meeting on Mondays and Wednesdays that was called off on a Wednesday stays called off.
    pub fn move_to(&mut self, start: &CalendarTime, end: &CalendarTime, own: &TimeZone) {
        self.name_days(own);
        self.move_by(start, end, own, false);
    }

    /// `is_exact`: every rule goes with it by as much ([`Rule::shift`]).
    fn move_by(
        &mut self,
        start: &CalendarTime,
        end: &CalendarTime,
        own: &TimeZone,
        is_exact: bool,
    ) {
        let plan = Plan::new(self, own);
        let Some(before) = plan.master.as_ref().map(|master| master.start.clone()) else {
            if let Some(event) = self.changed.first_mut() {
                event.set_time(start, end);
            }
            return;
        };
        let Some(repeats) = self.master.as_ref().map(Event::repeats) else {
            return;
        };
        let follow = |rule: &mut Rule| follow(rule, before.clock(), start.clock(), is_exact);
        let shift = shift_of_found(&repeats.rules, before.clock(), start.clock(), is_exact);
        let moved = |time: &CalendarTime| {
            let clock = plan.planned(time);
            // The first is where it was put.
            let clock = if clock == before.clock() {
                start.clock()
            } else {
                clock.checked_add(shift).ok()?
            };
            Some(start.at(clock))
        };
        let changed: Vec<Option<CalendarTime>> = self
            .changed
            .iter()
            .map(|event| moved(&event.occurrence()?.original))
            .collect();
        let rules = |rules: &[Rule], name: &str| -> Vec<Property> {
            let rules = rules.iter().map(|rule| {
                let mut rule = plan.for_frame(rule);
                rule.until = rule
                    .until
                    .as_ref()
                    .and_then(|until| match until {
                        // All of that day, also what is later than the start.
                        CalendarTime::Day(day) if !before.is_day() => {
                            let last = day.at(23, 59, 59, 0).checked_add(shift).ok()?;
                            Some(start.at(last))
                        }
                        until => moved(until),
                    })
                    .map(|until| self.shell.end_of_rule(&until, own));
                follow(&mut rule);
                Property::raw(name, rule.to_string())
            });
            rules.collect()
        };
        let except_rules = rules(&repeats.except_rules, "EXRULE");
        let rules = rules(&repeats.rules, "RRULE");
        let except: Vec<CalendarTime> = repeats.except.iter().filter_map(&moved).collect();
        let extra: Vec<(CalendarTime, Option<PeriodEnd>)> = repeats
            .extra
            .iter()
            .filter_map(|(time, end)| {
                let end = end.as_ref().map(|end| match end {
                    PeriodEnd::At(end) => moved(end).map(PeriodEnd::At),
                    PeriodEnd::After(length) => Some(PeriodEnd::After(*length)),
                });
                Some((moved(time)?, end.flatten()))
            })
            .collect();
        if let Some(master) = &mut self.master {
            let length = master
                .length()
                .filter(|length| length.after(start.clock()) == Some(end.clock()));
            master.set_time(start, end);
            if let Some(length) = length {
                master.set_length(length);
            }
            // A rule that was not understood stays as it is written.
            if repeats.problem.is_none() {
                master.component.replace_all("RRULE", rules);
                master.component.replace_all("EXRULE", except_rules);
            }
            master.component.replace_all(
                "EXDATE",
                except
                    .iter()
                    .map(|time| time.to_property("EXDATE"))
                    .collect(),
            );
            master
                .component
                .replace_all("RDATE", extra.iter().map(extra_property).collect());
        }
        for (event, original) in self.changed.iter_mut().zip(changed) {
            let and_later = event.occurrence().is_some_and(|known| known.and_later);
            if let Some(original) = original {
                let mut property = original.to_property("RECURRENCE-ID");
                if and_later {
                    property = property.with("RANGE", "THISANDFUTURE");
                }
                event.component.set(property);
            }
        }
    }

    /// A calendar with only this in it, and the time zones it needs.
    #[must_use]
    pub fn to_calendar(&self) -> Calendar {
        Calendar::of(self.clone())
    }
}

pub(crate) struct Next {
    pub(crate) id: InstanceId,
    original: CalendarTime,
    start: CalendarTime,
    time: InstanceTime,
}

fn later_end(event: &Event, next: &Next, shell: &Shell, own: &TimeZone) -> Option<CalendarTime> {
    end_on_clock(event, next.time, shell, own)
}

fn end_on_clock(
    event: &Event,
    time: InstanceTime,
    shell: &Shell,
    own: &TimeZone,
) -> Option<CalendarTime> {
    let written = event.end()?;
    Some(match time {
        InstanceTime::AllDay { until, .. } => CalendarTime::Day(until),
        InstanceTime::Timed { end, .. } => {
            let zone = shell.zones.zone_of(&written, own);
            written.at(whole_second(zone.to_datetime(end)))
        }
    })
}

/// Writes how long it is instead of its end where that end cannot be written: on the night the clocks are put back they show
/// the same hour twice, and the first of them is read.
fn keep_length(event: &mut Event, time: InstanceTime, shell: &Shell, own: &TimeZone) {
    let InstanceTime::Timed { start, end } = time else {
        return;
    };
    let read = event.end().and_then(|end| shell.zones.moment(&end, own));
    if read.map(Timestamp::as_second) != Some(end.as_second()) {
        event.set_length(Length {
            days: 0,
            seconds: end.duration_since(start).as_secs(),
        });
    }
}

fn extra_property((time, end): &(CalendarTime, Option<PeriodEnd>)) -> Property {
    let Some(end) = end else {
        return time.to_property("RDATE");
    };
    // A period has times. In a series of days it is that of as many days.
    let as_time = |time: &CalendarTime| match time {
        CalendarTime::Day(day) => CalendarTime::Floating(day.at(0, 0, 0, 0)),
        other => other.clone(),
    };
    let time = as_time(time);
    let property = time.to_property("RDATE");
    let end = match end {
        PeriodEnd::At(end) => as_time(end).value(),
        PeriodEnd::After(length) => length.to_string(),
    };
    let mut property = property.with("VALUE", "PERIOD");
    property.set_value(format!("{}/{end}", time.value()));
    property
}

impl Plan<'_> {
    /// An occurrence, and when it was planned on the clock of the series. That is not always what the clock shows at its
    /// moment: where it skips an hour, one planned at 2:30 is at 3:30.
    fn find(&self, id: InstanceId, steps: &mut Steps) -> Option<(Instance, DateTime)> {
        let clock = self.clock_of(id);
        let (from, to) = match self.frame {
            // The clock can show more than was planned, where it skips an hour.
            Frame::Zone(_) => (self.earlier(id), clock),
            Frame::Floating => (clock, clock),
            // A rule can give days an hour, which says nothing.
            Frame::Days => (clock, clock.date().at(23, 59, 59, 0)),
        };
        let (mut originals, _) = self.originals(from, to, None, steps);
        let planned = originals.get(&id).map(|(clock, _)| *clock);
        if let Some(change) = self.changes.iter().find(|change| change.id == id) {
            let planned = planned.unwrap_or(change.clock);
            let content = &change.content;
            let instance = content.instance(id, content.start.clock(), None)?;
            return Some((instance, planned));
        }
        self.take_changed(&mut originals);
        let (clock, long) = originals.remove(&id)?;
        Some((self.instance(id, clock, long)?, clock))
    }
}

/// A rule as it is when its series goes from one time to another. `is_exact`: by as much ([`Rule::shift`]).
fn follow(rule: &mut Rule, from: DateTime, to: DateTime, is_exact: bool) {
    if is_exact {
        rule.shift(from.date(), to.date());
        rule.shift_clock(from, to);
    } else {
        rule.follow(from.date(), to.date());
        rule.follow_clock(from, to);
    }
}

/// By how much what the rules of a series find is moved then: other days, other times of day, both, or neither.
fn shift_of_found(rules: &[Rule], from: DateTime, to: DateTime, is_exact: bool) -> SignedDuration {
    let whole = to.duration_since(from);
    if is_exact || rules.is_empty() {
        return whole;
    }
    let (mut has_other_days, mut has_other_times) = (false, false);
    for rule in rules {
        let mut moved = rule.clone();
        follow(&mut moved, from, to, false);
        has_other_days |= !rule.stays_on_its_days(&moved);
        has_other_times |= !rule.stays_at_its_times(&moved);
    }
    let days = SignedDuration::from_hours(days_between(from.date(), to.date()) * 24);
    match (has_other_days, has_other_times) {
        (true, true) => whole,
        (true, false) => days,
        (false, true) => whole.saturating_sub(days),
        (false, false) => SignedDuration::ZERO,
    }
}

/// Before anything that can be shown as `clock` was planned, where the clock is put on by some hours.
fn earlier(clock: DateTime) -> DateTime {
    clock
        .checked_sub(SignedDuration::from_hours(3))
        .unwrap_or(DateTime::MIN)
}

/// What the clock shows at `at`, or would show had it not been changed in the days before: the earlier and the later one. Samoa
/// skipped a whole day; what was planned for that day is there a day later.
fn clocks_at(zone: &TimeZone, at: Timestamp) -> (DateTime, DateTime) {
    let clock = zone.to_datetime(at);
    let days_before = at.checked_sub(SignedDuration::from_hours(3 * 24));
    let before = zone.to_offset(days_before.unwrap_or(at)).to_datetime(at);
    (clock.min(before), clock.max(before))
}

fn frame(start: &CalendarTime, zones: &crate::Zones, own: &TimeZone) -> Frame {
    match start {
        CalendarTime::Day(_) => Frame::Days,
        CalendarTime::Floating(_) => Frame::Floating,
        CalendarTime::Utc(_) => Frame::Zone(TimeZone::UTC),
        CalendarTime::Zoned(_, name) => match zones.find(name, own) {
            // Its ids must not change when the user travels.
            (_, ZoneSource::Unknown) => Frame::Floating,
            (zone, _) => Frame::Zone(zone),
        },
    }
}

/// Those of these dates that are times.
fn except_times(except: &[CalendarTime]) -> Vec<CalendarTime> {
    let times = except.iter().filter(|time| !time.is_day());
    times.cloned().collect()
}

/// What the occurrences of a series are known by.
pub(crate) struct Ids<'a>(Plan<'a>);

impl Ids<'_> {
    /// Which one was to begin at `time`, that stands in a file with these `zones`.
    pub(crate) fn of(&self, time: &CalendarTime, zones: &crate::Zones) -> Option<InstanceId> {
        let alone;
        let frame = if self.0.master.is_some() {
            &self.0.frame
        } else {
            alone = frame(time, zones, self.0.own);
            &alone
        };
        let clock = Plan::clock_of_time(time, zones, frame);
        frame.id(match &self.0.master {
            // A day in a series of times is at the time of its start.
            Some(master) if time.is_day() && !master.start.is_day() => {
                clock.date().to_datetime(master.start.clock().time())
            }
            _ => clock,
        })
    }
}

/// What the clock of `content` shows when that of the series shows `clock`.
fn on_clock_of(content: &Content, clock: DateTime, frame: &Frame) -> DateTime {
    match frame {
        Frame::Zone(zone) if !content.start.is_day() && *zone != content.zone => zone
            .to_timestamp(clock)
            .map_or(clock, |at| content.zone.to_datetime(at)),
        _ => clock,
    }
}
