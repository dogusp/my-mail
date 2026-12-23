//! Cutting a series in two, and ending it: "this and all later ones".
//!
//! A rule leaves much to the start of its series, and in the second part that is another one: the day, the hour, and from where
//! every second week is counted. What the rule left to its start is said by it then ([`Rule::say`]). **What cannot be said is
//! refused** ([`CannotCut::CannotBeWritten`]), and at the end both parts are counted beside the whole: no
//! meeting may be missing, be there twice or come back because of a cut.

use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};

use super::{InstanceId, MAX_STEPS, Plan, Series, Source, Window, earlier, keep_length};
use crate::content::{Component, Property};
use crate::event::Event;
use crate::person::Answer;
use crate::recur::{Rule, RuleRun, Steps, is_in_step};
use crate::time::CalendarTime;

/// How far the two parts are compared with the whole, in hours: a series with too many times in five years is compared
/// over less.
const COMPARED: [i64; 5] = [5 * 366 * 24, 366 * 24, 31 * 24, 24, 1];
/// How much is counted for each of these but the last: enough for a meeting every hour of a year.
const STEPS_TO_COMPARE: u32 = 20_000;

/// Why a series is not cut. Nothing was changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CannotCut {
    /// There is no such occurrence, or it is no series.
    #[error("the series has no such occurrence")]
    NoSuchOccurrence,
    /// Nothing would be left before it: the whole series is meant.
    #[error("nothing of the series would be left before this occurrence")]
    IsTheFirst,
    /// Its rule is not understood ([`Repeats::problem`](crate::Repeats::problem)).
    #[error("the rule of the series is not understood")]
    NotUnderstood,
    /// It has too many times to count.
    #[error("the rule of the series is too long to count")]
    TooLong,
    /// No file can say what the second part would be: a series has one start, and two rules beside each other with
    /// intervals of their own, or one that takes out every second day, can need two.
    #[error("the second part of the series cannot be written")]
    CannotBeWritten,
}

/// A rule after a cut.
struct Rest {
    rule: Rule,
    /// The first time after the cut.
    next: DateTime,
}

impl Series {
    /// [`try_end_before`](Self::try_end_before), for whoever does not ask why not: `false`, and nothing is done.
    pub fn end_before(&mut self, id: InstanceId, own: &TimeZone) -> bool {
        self.try_end_before(id, own).is_ok()
    }

    /// Ends the series before `id`: that one and all later ones are gone.
    ///
    /// # Errors
    /// See [`CannotCut`]; then nothing is done.
    pub fn try_end_before(&mut self, id: InstanceId, own: &TimeZone) -> Result<(), CannotCut> {
        let whole = self.to_cut(own);
        let at = Place::find(&whole, id, own)?;
        let before = whole.before(&at)?;
        is_whole(&whole, id, own, Some(&before), None)?;
        *self = before;
        Ok(())
    }

    /// [`try_split_at`](Self::try_split_at), for whoever does not ask why not.
    #[must_use]
    pub fn split_at(
        &self,
        id: InstanceId,
        uid: &str,
        now: Timestamp,
        own: &TimeZone,
    ) -> Option<(Self, Self)> {
        self.try_split_at(id, uid, now, own).ok()
    }

    /// Cuts the series in two: what is before `id`, and a new series from it on, with everything that was changed or
    /// left out there. The new one is called `uid` and nobody has answered it yet; `now` is when this is done.
    ///
    /// # Errors
    /// See [`CannotCut`]. The user can still change the whole series, or single ones of it.
    pub fn try_split_at(
        &self,
        id: InstanceId,
        uid: &str,
        now: Timestamp,
        own: &TimeZone,
    ) -> Result<(Self, Self), CannotCut> {
        let whole = self.to_cut(own);
        let at = Place::find(&whole, id, own)?;
        let mut before = whole.before(&at)?;
        let mut after = whole.after_cut(&at)?;
        is_whole(&whole, id, own, Some(&before), Some(&after))?;
        if let Some(master) = &mut before.master {
            master.touch(now, true);
        }
        let organizer = after.any().and_then(Event::organizer);
        for event in after.events_mut() {
            event.component.set(Property::text("UID", uid));
            event.set_sequence(0);
            event.touch(now, false);
            event.component.set(Property::raw(
                "CREATED",
                CalendarTime::from_moment(now).value(),
            ));
            let mut people = event.attendees();
            for person in &mut people {
                let is_organizer = organizer
                    .as_ref()
                    .is_some_and(|organizer| organizer.address.is_same(&person.address));
                if !is_organizer {
                    person.answer = Answer::NeedsAction;
                    person.asks = true;
                    person.comment.clear();
                }
            }
            event.set_attendees(&people);
        }
        Ok((before, after))
    }

    /// The series with every date written so that it means the same in a part of it.
    fn to_cut(&self, own: &TimeZone) -> Self {
        let mut whole = self.clone();
        whole.name_days(own);
        whole
    }

    /// What is before the cut.
    fn before(&self, at: &Place<'_>) -> Result<Self, CannotCut> {
        let mut before = self.clone();
        before
            .changed
            .retain(|event| at.has_before(event).unwrap_or(false));
        let rules = at.rules_before().ok_or(CannotCut::CannotBeWritten)?;
        let master = before.master.as_mut().ok_or(CannotCut::NoSuchOccurrence)?;
        write_rules(&mut master.component, "RRULE", &rules);
        keep_dates(&mut master.component, |name, time| {
            at.is_before(time) || (name == "EXDATE" && at.is_that_day(time))
        });
        // All that was before it may have been called off.
        let window = Window {
            from: Timestamp::MIN,
            until: Timestamp::MAX,
            zone: at.plan.own.clone(),
            most: 1,
        };
        let mut steps = Steps::new(STEPS_TO_COMPARE);
        let rest = Plan::new(&before, at.plan.own).expand(&window, &mut steps);
        if rest.instances.is_empty() && !rest.is_cut {
            return Err(CannotCut::IsTheFirst);
        }
        Ok(before)
    }

    /// The new series from the cut on.
    fn after_cut(&self, at: &Place<'_>) -> Result<Self, CannotCut> {
        let (plan, own) = (&at.plan, at.plan.own);
        let master = plan.master.as_ref().ok_or(CannotCut::NoSuchOccurrence)?;
        let event = self.master.as_ref().ok_or(CannotCut::NoSuchOccurrence)?;
        let repeats = event.repeats();
        let mut steps = Steps::new(MAX_STEPS);
        let rules = at.rules_after(&repeats.rules, false, &mut steps)?;
        let except_rules = at.rules_after(&repeats.except_rules, true, &mut steps)?;
        // Where only single dates are left, they are the series.
        let begins = rules.iter().map(|rest| rest.next).min().unwrap_or(at.clock);
        let rules = at.begun_at(rules, begins, false)?;
        let except_rules = at.begun_at(except_rules, begins, true)?;

        // What was said of all later ones is what the new series says.
        let change = plan.later_change(at.id);
        let base = change.map_or(Source::Master, |change| change.content.source);
        let first = plan.frame.id(begins).and_then(|id| {
            // Not what was said of all from a later one on, which stays beside it.
            let instance = plan.instance_after(change, id, begins, None)?;
            let event = self.event_of(base)?.clone();
            let end = self.end_of(&event, &instance, own)?;
            Some((instance, event, end))
        });
        let (instance, mut new_master, end) = first.ok_or(CannotCut::CannotBeWritten)?;
        for name in ["RRULE", "RDATE", "EXRULE", "EXDATE", "RECURRENCE-ID"] {
            new_master.component.remove(name);
        }
        for name in ["RDATE", "EXDATE"] {
            let properties: Vec<Property> = event.component.all(name).cloned().collect();
            new_master.component.properties_mut().extend(properties);
        }
        write_rules(&mut new_master.component, "RRULE", &rules);
        write_rules(&mut new_master.component, "EXRULE", &except_rules);
        keep_dates(&mut new_master.component, |_, time| !at.is_before(time));
        // First with the times as they were planned, so that all of them move together.
        let planned = master.start.at(begins);
        let length = new_master.length();
        new_master.set_time(&planned, &planned);

        let mut after = self.clone();
        after.master = Some(new_master);
        after
            .changed
            .retain(|event| at.has_before(event).is_some_and(|is_before| !is_before));
        if let Some(change) = change.filter(|change| change.id == at.id) {
            // It became the series. When the series was never to be then, it is one more, by itself.
            let is_planned = at.is_planned;
            after.changed.retain_mut(|event| {
                let is_it = event.occurrence().is_some_and(|known| {
                    known.and_later && plan.id_of_time(&known.original) == Some(change.id)
                });
                if is_it && let Some(known) = event.occurrence() {
                    event
                        .component
                        .set(known.original.to_property("RECURRENCE-ID"));
                }
                !is_it || !is_planned
            });
        }
        after.move_by(&instance.start, &end, own, true);
        if let Some(master) = &mut after.master {
            match length {
                // Days, which are not always as long.
                Some(length) => master.set_length(length),
                None => keep_length(master, instance.time, &self.shell, own),
            }
        }
        Ok(after)
    }
}

/// Where a series is cut.
struct Place<'a> {
    plan: Plan<'a>,
    id: InstanceId,
    /// When it was planned, on the clock of the series.
    clock: DateTime,
    /// The rule, or a date beside it, has it. Something can be said of one that was never to be.
    is_planned: bool,
}

impl<'a> Place<'a> {
    fn find(series: &'a Series, id: InstanceId, own: &'a TimeZone) -> Result<Self, CannotCut> {
        let plan = Plan::new(series, own);
        let (Some(master), Some(event)) = (&plan.master, &series.master) else {
            return Err(CannotCut::NoSuchOccurrence);
        };
        let repeats = event.repeats();
        if repeats.problem.is_some() {
            return Err(CannotCut::NotUnderstood);
        }
        let first = plan.frame.id(master.start.clock());
        let mut steps = Steps::new(MAX_STEPS);
        let Some((_, clock)) = plan.find(id, &mut steps) else {
            return Err(if steps.are_used_up() {
                CannotCut::TooLong
            } else {
                CannotCut::NoSuchOccurrence
            });
        };
        if !repeats.is_series() {
            return Err(CannotCut::NoSuchOccurrence);
        }
        if first.is_none_or(|first| id <= first) {
            return Err(CannotCut::IsTheFirst);
        }
        let mut steps = Steps::new(MAX_STEPS);
        let (originals, _) = plan.originals(earlier(clock), clock, None, &mut steps);
        let is_planned = originals.contains_key(&id);
        Ok(Self {
            plan,
            id,
            clock,
            is_planned,
        })
    }

    fn is_before(&self, time: &CalendarTime) -> bool {
        let id = self.plan.frame.id(self.plan.planned(time));
        id.is_some_and(|id| id < self.id)
    }

    /// Whether it is the day of the cut, in a series of times: a part of it is on either side.
    fn is_that_day(&self, time: &CalendarTime) -> bool {
        time.is_day() && time.date() == self.clock.date()
    }

    /// Whether what a changed one was is before the cut. `None` when it does not say which one it is.
    fn has_before(&self, event: &Event) -> Option<bool> {
        let id = self.plan.id_of_time(&event.occurrence()?.original)?;
        Some(id < self.id)
    }

    /// The rules as they are before the cut. Those that take times out go on as they are.
    fn rules_before(&self) -> Option<Vec<Rule>> {
        let series = self.plan.series;
        let until = match &self.plan.master.as_ref()?.start {
            CalendarTime::Day(_) => CalendarTime::Day(self.clock.date().yesterday().ok()?),
            other => {
                let last = self.clock.checked_sub(SignedDuration::from_secs(1)).ok()?;
                series.shell.end_of_rule(&other.at(last), self.plan.own)
            }
        };
        let repeats = series.master.as_ref()?.repeats();
        let rules = repeats.rules.iter().map(|rule| {
            let ends = self.plan.for_frame(rule).until;
            // One that was counted and is over by then keeps its count.
            if ends.is_some_and(|end| self.is_before(&end))
                || (rule.count.is_some() && self.is_over(rule))
            {
                return rule.clone();
            }
            let mut rule = rule.clone();
            rule.count = None;
            rule.until = Some(until.clone());
            rule
        });
        Some(rules.collect())
    }

    /// Whether a rule has nothing more from the cut on.
    fn is_over(&self, rule: &Rule) -> bool {
        let mut steps = Steps::new(MAX_STEPS);
        self.rules_after(std::slice::from_ref(rule), false, &mut steps)
            .is_ok_and(|rest| rest.is_empty())
    }

    /// Those of these rules that have something from the cut on, with what is left of their count.
    fn rules_after(
        &self,
        rules: &[Rule],
        is_except: bool,
        steps: &mut Steps,
    ) -> Result<Vec<Rest>, CannotCut> {
        let plan = &self.plan;
        let master = plan.master.as_ref().ok_or(CannotCut::NoSuchOccurrence)?;
        let start = master.start.clock();
        let mut after = Vec::new();
        for rule in rules {
            let mut rule = plan.for_frame(rule);
            let begin = if is_except {
                RuleRun::from
            } else {
                RuleRun::after
            };
            let mut run = begin(&rule, start, plan.frame.zone());
            run.skip_to(plan.earlier(self.id));
            let mut passed = u32::from(!is_except);
            let next = loop {
                match run.next(steps) {
                    Some((clock, _)) if plan.frame.id(clock).is_some_and(|id| id < self.id) => {
                        passed += 1;
                    }
                    Some((clock, _)) => break Some(clock),
                    None if steps.are_used_up() => return Err(CannotCut::TooLong),
                    None => break None,
                }
            };
            if let Some(next) = next {
                rule.count = rule.count.map(|count| count.saturating_sub(passed));
                after.push(Rest { rule, next });
            }
        }
        Ok(after)
    }

    /// The rules so that they find the same when the series begins at `begins`.
    fn begun_at(
        &self,
        rules: Vec<Rest>,
        begins: DateTime,
        is_except: bool,
    ) -> Result<Vec<Rule>, CannotCut> {
        let master = self.plan.master.as_ref();
        let master = master.ok_or(CannotCut::NoSuchOccurrence)?;
        let start = master.start.clock();
        let rules = rules.into_iter().map(|Rest { mut rule, next }| {
            if !is_in_step(&rule, start, begins) {
                return Err(CannotCut::CannotBeWritten);
            }
            rule.say(start, begins, master.start.is_day());
            // The start counts as one, whether the rule has it or not.
            if !is_except && next != begins {
                rule.count = rule.count.map(|count| count.saturating_add(1));
            }
            Ok(rule)
        });
        rules.collect()
    }
}

impl Plan<'_> {
    fn id_of_time(&self, time: &CalendarTime) -> Option<InstanceId> {
        self.frame.id(self.planned(time))
    }
}

/// Counts the parts beside the whole.
fn is_whole(
    whole: &Series,
    id: InstanceId,
    own: &TimeZone,
    before: Option<&Series>,
    after: Option<&Series>,
) -> Result<(), CannotCut> {
    let at = Plan::new(whole, own);
    let at = at.frame.zone().to_timestamp(at.clock_of(id));
    let at = at.map_err(|_| CannotCut::CannotBeWritten)?;
    // Where it was planned and where it is: all later ones can be somewhere else altogether.
    let shown = whole
        .instance(id, own)
        .and_then(|one| one.time.moments(own));
    let (first, last) = shown.map_or((at, at), |(shown, _)| (at.min(shown), at.max(shown)));
    let times =
        |series: &Series, window: &Window, is_in: &dyn Fn(InstanceId) -> bool, most: u32| {
            let expansion = Plan::new(series, own).expand(window, &mut Steps::new(most));
            let mut times: Vec<_> = expansion
                .instances
                .into_iter()
                .filter(|one| is_in(one.id))
                .map(|one| one.time.moments(own))
                .collect();
            times.sort_unstable();
            (!expansion.is_cut).then_some(times)
        };
    for (round, hours) in COMPARED.into_iter().enumerate() {
        let most = if round + 1 < COMPARED.len() {
            STEPS_TO_COMPARE
        } else {
            MAX_STEPS
        };
        let span = SignedDuration::from_hours(hours);
        let window = Window {
            from: first.checked_sub(span).unwrap_or(Timestamp::MIN),
            until: last.checked_add(span).unwrap_or(Timestamp::MAX),
            zone: own.clone(),
            most: usize::MAX,
        };
        let compare = |part: Option<&Series>, is_in: &dyn Fn(InstanceId) -> bool| {
            part.map_or(Some(true), |part| {
                Some(times(part, &window, &|_| true, most)? == times(whole, &window, is_in, most)?)
            })
        };
        let is_same = compare(before, &|one| one < id)
            .zip(compare(after, &|one| one >= id))
            .map(|(before, after)| before && after);
        match is_same {
            Some(true) => return Ok(()),
            Some(false) => return Err(CannotCut::CannotBeWritten),
            None => {}
        }
    }
    Err(CannotCut::TooLong)
}

fn write_rules(component: &mut Component, name: &str, rules: &[Rule]) {
    let rules = rules
        .iter()
        .map(|rule| Property::raw(name, rule.to_string()));
    component.replace_all(name, rules.collect());
}

/// Keeps the dates beside the rule for which `is_kept` says so, each as it is written.
fn keep_dates(component: &mut Component, is_kept: impl Fn(&str, &CalendarTime) -> bool) {
    component.properties_mut().retain_mut(|property| {
        let name = ["EXDATE", "RDATE"]
            .into_iter()
            .find(|name| property.is(name));
        let Some(name) = name else {
            return true;
        };
        let zone = property.parameter("TZID");
        let is_day = property.has("VALUE", "DATE");
        let kept: Vec<&str> = property
            .value()
            .split(',')
            .filter(|value| {
                let start = value.split('/').next().unwrap_or(value);
                CalendarTime::parse(start, zone.as_deref()).is_some_and(|time| {
                    is_kept(
                        name,
                        &if is_day {
                            CalendarTime::Day(time.date())
                        } else {
                            time
                        },
                    )
                })
            })
            .collect();
        let kept = kept.join(",");
        let is_empty = kept.is_empty();
        property.set_value(kept);
        !is_empty
    });
}
