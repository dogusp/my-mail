//! Who may change what by a mail, and what in one is only said.
//!
//! | What gives somebody a right | When it is believed |
//! | --- | --- |
//! | being the organiser | the mail is from them |
//! | acting for the organiser (`SENT-BY`) | the organiser's own mail said so: a [`Delegate`], kept **beside** the event |
//! | having answered | the mail is from them, and they are invited |
//! | coming instead of somebody, being invited by an answer | never: the user decides |
//!
//! An event is **never** asked who may act for whom: its lines can be a stranger's, by an invitation the user took or
//! by a server that takes them by itself. What a mail says and its sender can't prove is taken out of what is to be kept,
//! and named ([`Claim`]).
//!
//! **How new it is, is a claim too.** Whoever writes the largest `SEQUENCE` there is would keep the organiser's next mail out
//! for good. So what somebody else sent and the user took is marked ([`UNPROVED`]), and what the organiser sends is compared with
//! the last versions of their own ([`Proved`]). It makes nothing believed: it only lets go of what never was.

use std::collections::{BTreeMap, HashMap, HashSet};

use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::alarm::moment;
use crate::content::Property;
use crate::event::Event;
use crate::person::{Address, Answer, Attendee, Organizer};
use crate::series::{Ids, InstanceId, Series};
use crate::time::CalendarTime;

/// The most claims that are named, and the most people who may act for an organiser.
const MAX_CLAIMS: usize = 16;

/// In an event of the calendar: it is not from whom it speaks for. Beside somebody's answer: the same, and the value is when
/// they last answered themselves; [`NONE`] when they never did.
pub(super) const UNPROVED: &str = "X-MY-MAIL-UNPROVED";

/// There was nothing before.
pub(super) const NONE: &str = "-";

/// In the first event of a series: a version the organiser proved of what no event shows any more, one line for each
/// ([`Proved`]). `20261217T100000Z/5/20261205T000000Z` is an occurrence, its `SEQUENCE` and its `DTSTAMP`; with `RANGE`
/// it is about all later ones too, and `-` in place of the occurrence is the series.
pub(super) const PROVED: &str = "X-MY-MAIL-PROVED";

/// Which of two is newer: `SEQUENCE`, then `DTSTAMP`.
pub(super) type Version = (u32, Option<Timestamp>);

pub(super) fn version(event: &Event) -> Version {
    (event.sequence(), event.stamp())
}

/// Writes down whether `event` is from whom it speaks for.
pub(super) fn mark(event: &mut Event, by: SentBy) {
    event.component.remove(UNPROVED);
    if by == SentBy::SomebodyElse {
        event.component.push(Property::raw(UNPROVED, "TRUE"));
    }
}

pub(super) fn is_marked(event: &Event) -> bool {
    event.component.property(UNPROVED).is_some()
}

/// What an event says something about: one occurrence, or with `true` all later ones too.
pub(super) type Which = (InstanceId, bool);

/// The last versions the organiser proved, of the series and of every occurrence they spoke of: also of those an event
/// somebody else sent stands for now, and of those that are called off or gone. Without it an old mail of theirs would be
/// new again as soon as a forged one was taken.
#[derive(Clone, Default)]
pub(super) struct Proved {
    whole: Option<Version>,
    single: BTreeMap<InstanceId, Version>,
    later: BTreeMap<InstanceId, Version>,
}

impl Proved {
    /// What `held` knows.
    pub(super) fn of(held: &Series, zone: &TimeZone) -> Self {
        let ids = held.ids(zone);
        let mut proved = Self::default();
        for line in held.events().flat_map(|event| event.component.all(PROVED)) {
            let mut parts = line.value().split('/');
            let (Some(which), Some(sequence), Some(stamp)) =
                (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            let Ok(sequence) = sequence.parse() else {
                continue;
            };
            let which = if which == NONE {
                None
            } else {
                // The series may count in another way since.
                let time = CalendarTime::parse(which, None);
                let Some(id) = time.and_then(|time| ids.of(&time, held.zones())) else {
                    continue;
                };
                Some((id, line.parameter("RANGE").is_some()))
            };
            let version = (sequence, moment(&Property::raw("DTSTAMP", stamp)));
            proved.raise(which, version);
        }
        for event in held.events().filter(|event| !is_marked(event)) {
            if let Ok(which) = which(&ids, event, held) {
                proved.raise(which, version(event));
            }
        }
        proved
    }

    fn raise(&mut self, which: Option<Which>, version: Version) {
        if self.get(which).is_none_or(|known| known < version) {
            self.set(which, version);
        }
    }

    pub(super) fn get(&self, which: Option<Which>) -> Option<Version> {
        match which {
            None => self.whole,
            Some((id, false)) => self.single.get(&id).copied(),
            Some((id, true)) => self.later.get(&id).copied(),
        }
    }

    pub(super) fn set(&mut self, which: Option<Which>, version: Version) {
        match which {
            None => self.whole = Some(version),
            Some((id, false)) => {
                self.single.insert(id, version);
            }
            Some((id, true)) => {
                self.later.insert(id, version);
            }
        }
    }

    /// The version of the change of all later ones that `which` is one of.
    pub(super) fn around(&self, (id, is_later): Which) -> Option<Version> {
        let mut before = self.later.range(..=id).rev();
        before
            .find(|(first, _)| !is_later || **first != id)
            .map(|(_, version)| *version)
    }

    /// The last that was said about `which`: of itself, or of any range it is in.
    pub(super) fn last_about(&self, which: Which) -> Option<Version> {
        let ranges = self.later.range(..=which.0).map(|(_, version)| *version);
        self.get(Some(which)).max(ranges.max())
    }

    /// What `which` was said once more with: the series, or all from this one on.
    fn wholes(&self, (id, is_later): Which) -> impl Iterator<Item = Version> {
        let range = self.later.get(&id).filter(|_| !is_later);
        self.whole.iter().chain(range).copied()
    }

    /// Whether what was said of `which` was said once more since, with the series or with all from this one on.
    pub(super) fn is_overtaken(&self, which: Which) -> bool {
        self.get(Some(which)).is_some_and(|version| {
            self.wholes(which)
                .any(|since| !is_later_than(version, since))
        })
    }

    /// Whether `said` is no news of `which`, of which they spoke before. `None` when they never did.
    pub(super) fn is_known(&self, which: Which, said: Version) -> Option<bool> {
        let known = self.get(Some(which))?;
        let is_not_after = |other: Version| said.1.zip(other.1).map(|(said, other)| said <= other);
        // The numbers begin anew with some programs when the series is sent again; the time goes on.
        if self.is_overtaken(which) {
            let is_before = |since: Version| said.0 < since.0 && said.1 < since.1;
            return Some(
                is_not_after(known).unwrap_or(said <= known) || self.wholes(which).any(is_before),
            );
        }
        let is_before_both = is_not_after(known) == Some(true)
            && self
                .whole
                .is_some_and(|whole| is_not_after(whole) == Some(true));
        Some(said <= known || is_before_both)
    }

    /// What they said of occurrences that `series` has no events for: something else stands for them there.
    pub(super) fn hidden_in(&self, series: &Series, zone: &TimeZone) -> Vec<(Which, Version)> {
        let ids = series.ids(zone);
        let there: HashSet<Which> = series
            .events()
            .filter_map(|event| which(&ids, event, series).ok()?)
            .collect();
        let all = self.changes();
        all.filter(|(which, _)| !there.contains(which)).collect()
    }

    /// Of everything but the series.
    fn changes(&self) -> impl Iterator<Item = (Which, Version)> {
        let single = self.single.iter();
        let single = single.map(|(id, version)| ((*id, false), *version));
        let later = self.later.iter();
        single.chain(later.map(|(id, version)| ((*id, true), *version)))
    }

    /// Writes down in `series` what its own events don't show.
    pub(super) fn write_into(&self, series: &mut Series, zone: &TimeZone) {
        for event in series.events_mut() {
            event.component.remove(PROVED);
        }
        let mut shown = Self::default();
        let ids = series.ids(zone);
        for event in series.events().filter(|event| !is_marked(event)) {
            if let Ok(which) = which(&ids, event, series) {
                shown.raise(which, version(event));
            }
        }
        // What is from before the series in every way is old by that alone.
        let is_needed = |(_, (sequence, stamp)): &(Which, Version)| {
            self.whole
                .is_none_or(|whole| *sequence >= whole.0 || *stamp >= whole.1)
        };
        let changes = self.changes().filter(is_needed);
        let changes = changes.map(|(which, version)| (Some(which), version));
        let whole = self.whole.map(|version| (None, version));
        let hidden = whole.into_iter().chain(changes);
        let hidden = hidden.filter(|(which, version)| shown.get(*which) != Some(*version));
        let lines: Vec<_> = hidden
            .map(|(which, (sequence, stamp))| {
                let of = which.map_or_else(|| NONE.to_owned(), |(id, _)| id.to_string());
                let stamp = stamp.map(|stamp| CalendarTime::from_moment(stamp).value());
                let stamp = stamp.unwrap_or_default();
                let line = Property::raw(PROVED, format!("{of}/{sequence}/{stamp}"));
                match which {
                    Some((_, true)) => line.with("RANGE", "THISANDFUTURE"),
                    _ => line,
                }
            })
            .collect();
        if let Some(first) = series.events_mut().next() {
            first.component.replace_all(PROVED, lines);
        }
    }
}

/// Whether `one` was said after `since` and is not part of it.
pub(super) fn is_later_than(one: Version, since: Version) -> bool {
    one.0 >= since.0 && one.1 > since.1
}

/// Nobody can say what an event is about.
struct Unclear;

/// What `event` of `from` is about: `None` for the series.
fn which(ids: &Ids<'_>, event: &Event, from: &Series) -> Result<Option<Which>, Unclear> {
    let Some(occurrence) = event.occurrence() else {
        return Ok(None);
    };
    let id = ids.of(&occurrence.original, from.zones());
    Ok(Some((id.ok_or(Unclear)?, occurrence.and_later)))
}

/// Who the mail came from, seen from whom its content speaks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SentBy {
    /// From themselves.
    Themselves,
    /// From somebody who acts for them: they said so themselves, in an earlier mail of theirs.
    TheirDelegate,
    /// From somebody else: a forwarded invitation, a calendar service that sends for its users, or a forgery.
    SomebodyElse,
}

/// What a message says and its sender can't prove. It is for the user to read, not to act upon: what is to be kept does
/// not have it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Claim {
    /// `who` may send for `them`.
    ActsFor {
        /// The one who may.
        who: Address,
        /// The one they send for.
        them: Address,
    },
    /// `who` comes instead of `them`.
    ComesFor {
        /// The one who comes.
        who: Address,
        /// The one who was invited.
        them: Address,
    },
    /// This one answers, says the sender, who is somebody else and answers for themselves in the same message. Nothing
    /// was written down for them.
    AnswersToo(Address),
    /// This one is invited too, says somebody who is not the organiser.
    Invites(Address),
    /// One occurrence has this organiser and not that of the series. It was given that of the series.
    AnotherOrganizer(Address),
    /// The user has answered already. They have not, as far as the calendar knows, and it was set back.
    AnsweredForTheUser(Answer),
    /// By the message's own rules for its time zone, which are not those of the zone it names, it is at another time.
    AnotherTime,
}

/// The claims of one message, each once.
#[derive(Default)]
pub(super) struct Claims(Vec<Claim>);

impl Claims {
    pub(super) fn add(&mut self, claim: Claim) {
        if self.0.len() < MAX_CLAIMS && !self.0.contains(&claim) {
            self.0.push(claim);
        }
    }

    /// Of the times a message is about.
    pub(super) fn add_time(&mut self, came: &Series, times: &[Option<CalendarTime>]) {
        let mut times = times.iter().flatten();
        if times.any(|time| came.zones().is_disputed(time)) {
            self.add(Claim::AnotherTime);
        }
    }

    pub(super) fn all(self) -> Vec<Claim> {
        self.0
    }
}

/// Somebody who may send for the organiser of a meeting. Only the organiser's own mail makes one
/// ([`Update::delegates`](super::Update::delegates)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delegate {
    /// The one who may.
    pub who: Address,
    /// The one they send for.
    pub them: Address,
}

/// An event of the user's calendar with what my-mail knows about it and the event can't say: anybody can write into an
/// event.
#[derive(Debug, Clone, PartialEq)]
pub struct Known {
    /// The event.
    pub series: Series,
    /// Who may send for its organiser: what the last [`Update`](super::Update) that was taken gave. Empty for an event that
    /// came from anywhere else.
    pub delegates: Vec<Delegate>,
}

impl From<Series> for Known {
    fn from(series: Series) -> Self {
        Self {
            series,
            delegates: Vec::new(),
        }
    }
}

/// Whether a mail from `from` is one from `who`. One without a mailbox proves nothing.
fn is_from(from: &Address, who: &Address) -> bool {
    who.email().is_some() && from.is_same(who)
}

/// Who the mail is from, for `who`.
pub(super) fn sent_by(from: &Address, who: &Address, delegates: &[Delegate]) -> SentBy {
    if is_from(from, who) {
        SentBy::Themselves
    } else if delegates
        .iter()
        .any(|known| is_from(from, &known.who) && is_from(&known.them, who))
    {
        SentBy::TheirDelegate
    } else {
        SentBy::SomebodyElse
    }
}

/// Who may send for the organiser after a message that is taken.
pub(super) fn delegates_after(
    came: &Series,
    organizer: Option<&Organizer>,
    by: SentBy,
    before: &[Delegate],
) -> Vec<Delegate> {
    let Some(organizer) = organizer.filter(|_| by == SentBy::Themselves) else {
        return before.to_vec();
    };
    // What is said about the whole replaces what was known, what is said about one occurrence is added.
    let mut after = if came.master.is_some() {
        Vec::new()
    } else {
        before.to_vec()
    };
    // Every one of them has the one organiser by now.
    for said in came.events().filter_map(Event::organizer) {
        if let Some(who) = said.sent_by.filter(|who| who.email().is_some())
            && after.len() < MAX_CLAIMS
            && !after.iter().any(|known| known.who.is_same(&who))
        {
            after.push(Delegate {
                who,
                them: organizer.address.clone(),
            });
        }
    }
    after
}

/// Takes out of an organiser's message what can't be in one: what belongs to whoever sent it, what only a server may
/// say, and a second organiser.
pub(super) fn clean(came: &mut Series, own: &[&str], claims: &mut Claims) {
    for event in came.events_mut() {
        event
            .component
            .components_mut()
            .retain(|inside| !inside.is("VALARM"));
        let mut first: Option<Organizer> = None;
        event.component.remove(UNPROVED);
        event.component.remove(PROVED);
        event.component.properties_mut().retain(|property| {
            if !property.is("ORGANIZER") {
                return true;
            }
            let organizer = Organizer::read(property);
            let Some(first) = &first else {
                first = Some(organizer);
                return true;
            };
            if !organizer.address.is_same(&first.address) {
                claims.add(Claim::AnotherOrganizer(organizer.address));
            } else if organizer.sent_by != first.sent_by
                && let Some(who) = organizer.sent_by
            {
                claims.add(Claim::ActsFor {
                    who,
                    them: organizer.address,
                });
            }
            false
        });
        for property in event.component.properties_mut() {
            if property.is("ORGANIZER") || property.is("ATTENDEE") {
                for name in own {
                    property.set_parameter(name, None);
                }
            }
        }
    }
}

/// Gives the series and every occurrence its one organiser, also where a line is missing: a meeting without one would be
/// taken for the user's own.
pub(super) fn one_organizer(came: &mut Series, organizer: Option<&Organizer>, claims: &mut Claims) {
    for event in came.events_mut() {
        let said = event.organizer();
        let is_right = match (&said, organizer) {
            (Some(said), Some(organizer)) => said.address.is_same(&organizer.address),
            (None, None) => true,
            _ => false,
        };
        if is_right {
            continue;
        }
        event.set_organizer(organizer);
        if let Some(other) = said {
            claims.add(Claim::AnotherOrganizer(other.address));
        }
    }
}

/// The parameters of somebody's line by which another one gets a right.
const RIGHTS: [&str; 3] = ["SENT-BY", "DELEGATED-TO", "DELEGATED-FROM"];

/// Takes out of an organiser's message every right its sender can't give, and names each. What stood in the event of the
/// calendar stays.
pub(super) fn without_rights(
    came: &mut Series,
    held: Option<&Known>,
    by: SentBy,
    claims: &mut Claims,
) {
    if by == SentBy::Themselves {
        return;
    }
    let delegates = held.map_or(&[][..], |held| &held.delegates);
    let held = held.map(|held| &held.series);
    let organizer = held.and_then(Series::any).and_then(Event::organizer);
    let known = organizer.and_then(|organizer| organizer.sent_by);
    for event in came.events_mut() {
        let Some(mut organizer) = event.organizer() else {
            continue;
        };
        let is_proved = organizer.sent_by.as_ref().is_some_and(|who| {
            let is_one =
                |known: &Delegate| known.who.is_same(who) && known.them.is_same(&organizer.address);
            delegates.iter().any(is_one)
        });
        if is_proved || organizer.sent_by == known {
            continue;
        }
        if let Some(who) = std::mem::replace(&mut organizer.sent_by, known.clone()) {
            claims.add(Claim::ActsFor {
                who,
                them: organizer.address.clone(),
            });
        }
        event.set_organizer(Some(&organizer));
    }
    // Who acts for the organiser speaks for them about everybody else.
    if by == SentBy::TheirDelegate {
        return;
    }
    let people = |series: &Series| -> HashMap<String, Property> {
        let lines = series
            .events()
            .flat_map(|event| event.component.all("ATTENDEE"));
        lines
            .map(|line| (Address::read(line).key(), line.clone()))
            .collect()
    };
    let there = held.map(people);
    let mut named = HashSet::new();
    for event in came.events_mut() {
        for line in event.component.properties_mut() {
            if !line.is("ATTENDEE") {
                continue;
            }
            let person = Attendee::read(line);
            let known = there
                .as_ref()
                .and_then(|there| there.get(&person.address.key()));
            for name in RIGHTS {
                let before = known.and_then(|known| known.parameter(name));
                if line.parameter(name) != before {
                    line.set_parameter(name, before.as_deref());
                }
            }
            let kept = Attendee::read(line);
            let them = person.address;
            if named.len() >= MAX_CLAIMS {
                continue;
            }
            if there.is_some() && known.is_none() && named.insert(them.key()) {
                claims.add(Claim::Invites(them.clone()));
            }
            if let Some(who) = person
                .sent_by
                .filter(|who| kept.sent_by.as_ref() != Some(who))
            {
                claims.add(Claim::ActsFor {
                    who,
                    them: them.clone(),
                });
            }
            let instead = person.delegated_to;
            if let Some(who) = instead.filter(|who| kept.delegated_to.as_ref() != Some(who)) {
                claims.add(Claim::ComesFor {
                    who,
                    them: them.clone(),
                });
            }
            let first = person.delegated_from;
            if let Some(first) = first.filter(|who| kept.delegated_from.as_ref() != Some(who)) {
                claims.add(Claim::ComesFor {
                    who: them,
                    them: first,
                });
            }
        }
    }
}

/// Who an answer is from, and the parts of it that are theirs to say.
///
/// Somebody answers for one person: themselves, when a line of theirs is in it, whatever else is. Only without such a
/// line can it be somebody else's answer, and then of one alone.
pub(super) fn answering<'a>(
    came: &'a Series,
    from: &Address,
    claims: &mut Claims,
) -> Vec<(&'a Event, Attendee)> {
    let own = |event: &'a Event| {
        let people = event.attendees();
        let own = people.into_iter().find(|who| is_from(from, &who.address));
        own.map(|who| (event, who))
    };
    let mut parts: Vec<_> = came.events().filter_map(own).collect();
    let mut one = parts.first().map(|(_, who)| who.address.clone());
    for event in came.events() {
        let mut people = event.attendees();
        // Some programs name everybody who is invited beside the one who answers.
        if people.iter().any(|who| is_from(from, &who.address)) || people.len() != 1 {
            continue;
        }
        let Some(who) = people.pop() else {
            continue;
        };
        let speaks_for = one.get_or_insert_with(|| who.address.clone());
        // With a line of the sender's own this is never so: they were seen above.
        if speaks_for.is_same(&who.address) {
            parts.push((event, who));
        } else {
            claims.add(Claim::AnswersToo(who.address));
        }
    }
    parts
}

/// What the one who answers says about others in their line: named, and taken out unless the calendar may keep it. That
/// somebody comes instead of them is theirs to say; that somebody sends for them is told, and never known from it.
pub(super) fn of_answer(who: &mut Attendee, by: SentBy, is_invited: bool, claims: &mut Claims) {
    let them = who.address.clone();
    if let Some(sender) = who.sent_by.take()
        && by != SentBy::Themselves
    {
        claims.add(Claim::ActsFor {
            who: sender,
            them: them.clone(),
        });
    }
    if by == SentBy::SomebodyElse
        && let Some(instead) = who.delegated_to.take()
    {
        claims.add(Claim::ComesFor {
            who: instead,
            them: them.clone(),
        });
    }
    if let Some(first) = who.delegated_from.take()
        && !is_invited
    {
        claims.add(Claim::ComesFor {
            who: them,
            them: first,
        });
    }
}
