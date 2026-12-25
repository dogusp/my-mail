//! What a cut loses.
//!
//! **Nothing is looked for by name.** What Google said of the series is compared with what will be sent for the
//! second one, and what it said of a single meeting with the series: whatever is not the same is named, also a field
//! nobody has heard of. Left out is only what this file lists, with the reason.

use my_mail_ical::{Attendee, CalendarTime, MeetingService};
use my_mail_model::address_key;
use serde_json::{Map, Value};

use super::draft::EventDraft;
use super::range::SeriesExceptions;
use super::record::{EventKind, EventRecord, Online, address_of, without_nothing};
use super::time::moment_of;
use crate::ids::EventId;

/// What a single meeting can have of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Part {
    /// Its title.
    Title,
    /// Its description.
    Description,
    /// Its place.
    Place,
    /// When it begins or ends.
    Time,
    /// How the series repeats, or when it ends; never of a single meeting.
    Rule,
    /// Who is invited to it.
    People,
    /// What somebody answered to it alone.
    Answers,
    /// How it is joined online.
    Online,
    /// Something else, which [`LostChange::other`] names: busy or free, private, reminders, files, or what this
    /// version does not know.
    Other,
}

/// A later meeting with something of its own, which becomes as the series is.
#[derive(Debug, Clone, PartialEq)]
pub struct LostChange {
    /// When it was to begin.
    pub original: CalendarTime,
    /// As it is now.
    pub meeting: EventRecord,
    /// What it has of its own; never empty.
    pub parts: Vec<Part>,
    /// What [`Part::Other`] is, by Google's names: only for the details.
    pub other: Vec<String>,
}

/// Somebody who has to answer again.
#[derive(Clone, PartialEq)]
pub struct LostAnswer {
    /// Who, with their answer and words.
    pub person: Attendee,
    /// How many more people they said they bring.
    pub guests: u64,
}

impl std::fmt::Debug for LostAnswer {
    /// Without who it is and what they wrote.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "LostAnswer({:?})", self.person.answer)
    }
}

/// What becomes of the online meeting of the later meetings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum OnlineLoss {
    /// They get a new Google Meet: the link and numbers people have do not lead to them.
    AnotherMeet,
    /// They have none: it is another service's, whose link or telephone number cannot be made here. The
    /// service, where it is known.
    None(Option<MeetingService>),
}

/// What a cut loses. **The warning before it names all of it**, each only where there is some:
///
/// - every later meeting in [`CutLosses::changed`], by the day it was to be on, and which parts of it are lost;
/// - whose answers are lost, with the people they bring ([`CutLosses::answers`]): they are asked again;
/// - that the way to join, link or telephone, changes, or that there is none any more and of which service
///   ([`CutLosses::online`]);
/// - that something else is lost ([`CutLosses::other`], [`LostChange::other`]), with Google's names in the details.
///
/// With nothing in it ([`CutLosses::is_empty`]) there is nothing to warn of.
#[derive(Debug, Clone, PartialEq)]
pub struct CutLosses {
    /// Later meetings that have something of their own.
    pub changed: Vec<LostChange>,
    /// Everybody else who answered the series.
    pub answers: Vec<LostAnswer>,
    /// The online meeting.
    pub online: Option<OnlineLoss>,
    /// Everything else of the series that the second one will not have, by Google's name (`attendees.name` for
    /// what is said of somebody invited): only for the details.
    pub other: Vec<String>,
}

/// What happened to the first series and its later meetings after the user agreed and the second series was made: the cut
/// is made, and it was not in it.
#[derive(Debug, Clone, PartialEq)]
pub enum Since {
    /// It was looked at afterwards, and nothing had happened.
    Nothing,
    /// This happened. **The user has to be told**, and decides what to do about it: nobody was invited or called
    /// off for it.
    These(Box<SinceAgreed>),
    /// **Nobody can tell.** The series is as it was, but Google lists none of its later meetings any more, or
    /// not all that were known, and does not say whether it lists what happens to them once the series ends. It is
    /// to be said as that, not as an alarm: "look over the later meetings".
    CannotTell,
}

/// What happened. In the second series it is as the user agreed to, not like this.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SinceAgreed {
    /// What was changed of the first series itself. [`Part::Answers`] stands here only for what
    /// [`SinceAgreed::answers`] does not name: the user's own, and answers taken back.
    pub series: Vec<Part>,
    /// What [`Part::Other`] is there, by Google's names: only for the details.
    pub other: Vec<String>,
    /// Meetings called off, by when they were to begin in the first series. **They stand in the second one.**
    pub called_off: Vec<CalendarTime>,
    /// Meetings that had something of their own, as the user agreed to lose, and are not there any more:
    /// called off, or taken away by Google with the end of the series. Google does not say which. They stand in the
    /// second one.
    pub perhaps_called_off: Vec<CalendarTime>,
    /// Meetings changed or answered alone.
    pub changed: Vec<LostChange>,
    /// Answers to the series that came.
    pub answers: Vec<LostAnswer>,
    /// There may be more: nobody can tell, as with [`Since::CannotTell`].
    pub may_be_more: bool,
}

/// Whether what is listed after the end shows that Google goes on listing later meetings: each one known before is
/// there, and there was one.
fn still_lists(before: &SeriesExceptions, after: &SeriesExceptions, at: &CalendarTime) -> bool {
    let from = moment_of(at);
    let changed = |exceptions: &SeriesExceptions| -> Vec<CalendarTime> {
        let originals = exceptions.changed.iter().filter_map(|meeting| {
            let EventKind::Occurrence { original, .. } = &meeting.kind else {
                return None;
            };
            (moment_of(original) >= from).then(|| original.clone())
        });
        originals.collect()
    };
    let is_there = |known: &[CalendarTime], now: &[CalendarTime]| {
        known
            .iter()
            .all(|time| now.iter().any(|there| is_same_time(there, time)))
    };
    let (off, own) = (called_off(before, at), changed(before));
    after.unreadable == 0
        && !(off.is_empty() && own.is_empty())
        && is_there(&off, &called_off(after, at))
        && is_there(&own, &changed(after))
}

/// What of the first series is not as it was, but for its end before `at`.
fn changed_series(
    series: &EventRecord,
    first: &EventRecord,
    at: &CalendarTime,
) -> (Vec<Part>, Vec<String>) {
    let (mut parts, other) = own_parts(first, &series.start, series);
    if series.online == Online::Pending && !series.is_held_elsewhere(first) {
        // The link that was still to come.
        parts.retain(|part| *part != Part::Online);
    }
    let expected = series
        .repeats
        .as_ref()
        .and_then(|repeats| repeats.before(&series.start, &series.end, at));
    let is_as_cut = expected.is_some_and(|expected| {
        expected.has_same_meetings(first.repeats.as_ref(), &series.start, &series.end)
    });
    if !is_as_cut {
        parts.push(Part::Rule);
    }
    (parts, other)
}

impl Since {
    pub(super) fn of(
        series: &EventRecord,
        at: &CalendarTime,
        before: &SeriesExceptions,
        agreed: &CutLosses,
        first: &EventRecord,
        after: &SeriesExceptions,
    ) -> Self {
        let known = called_off(before, at);
        let had_its_own = |time: &CalendarTime| {
            before.changed.iter().any(|meeting| {
                matches!(&meeting.kind, EventKind::Occurrence { original, .. } if is_same_time(original, time))
            })
        };
        let gone = called_off(after, at).into_iter();
        let (perhaps_called_off, called_off) = gone
            .filter(|time| !known.iter().any(|known| is_same_time(known, time)))
            .partition(had_its_own);
        let mut changed = changed_of(series, after, at);
        changed.retain(|lost| {
            !agreed
                .changed
                .iter()
                .any(|known| known.is_same(lost) && known.has_same_answers(lost))
        });
        let mut answers = answers_of(first);
        answers.retain(|answer| !agreed.answers.contains(answer));
        let (mut parts, other) = changed_series(series, first, at);
        if !answers.is_empty() {
            parts.retain(|part| *part != Part::Answers);
        }
        let happened = SinceAgreed {
            series: parts,
            other,
            called_off,
            perhaps_called_off,
            changed,
            answers,
            may_be_more: false,
        };
        let is_known = still_lists(before, after, at);
        if happened != SinceAgreed::default() {
            Self::These(Box::new(SinceAgreed {
                may_be_more: !is_known,
                ..happened
            }))
        } else if is_known {
            Self::Nothing
        } else {
            Self::CannotTell
        }
    }
}

/// Whether the clock or the moment is the same.
fn is_same_time(one: &CalendarTime, other: &CalendarTime) -> bool {
    one == other || (one.is_day() == other.is_day() && moment_of(one) == moment_of(other))
}

/// The meetings from `at` on that were called off, in order, each once.
pub(super) fn called_off(exceptions: &SeriesExceptions, at: &CalendarTime) -> Vec<CalendarTime> {
    let from = moment_of(at);
    let left_out = exceptions.left_out.iter();
    let mut later: Vec<CalendarTime> = left_out
        .filter(|time| moment_of(time) >= from)
        .cloned()
        .collect();
    later.sort_by_key(moment_of);
    later.dedup_by(|one, other| is_same_time(one, other));
    later
}

/// All an event says, in one form: without what says nothing and what stands for the default.
fn said(event: &Map<String, Value>) -> Map<String, Value> {
    /// What Google keeps of an event for itself.
    const BOOKKEEPING: [&str; 8] = [
        "kind", "etag", "id", "htmlLink", "created", "updated", "sequence", "iCalUID",
    ];
    /// What an event is that does not say it.
    const DEFAULTS: [(&str, &str); 4] = [
        ("status", "confirmed"),
        ("eventType", "default"),
        ("transparency", "opaque"),
        ("visibility", "default"),
    ];
    let mut value = Value::Object(event.clone());
    without_nothing(&mut value);
    let Value::Object(mut event) = value else {
        return Map::new();
    };
    event.retain(|name, value| {
        !BOOKKEEPING.contains(&name.as_str())
            && !DEFAULTS
                .iter()
                .any(|(known, usual)| name == known && *value == *usual)
    });
    for name in ["summary", "description", "location"] {
        one_space(&mut event, name);
    }
    // Whose it is and who made it: the calendar's own in both series. Anything else said there is a field nobody
    // knows.
    for name in ["organizer", "creator"] {
        if let Some(Value::Object(who)) = event.get_mut(name) {
            who.retain(|name, _| !matches!(name.as_str(), "id" | "email" | "displayName" | "self"));
            if who.is_empty() {
                event.remove(name);
            }
        }
    }
    event
}

/// Spaces and ends of lines alone are no difference.
fn one_space(fields: &mut Map<String, Value>, name: &str) {
    if let Some(Value::String(text)) = fields.get_mut(name) {
        *text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    }
}

/// What a start or end says besides the time.
fn beside_time(time: Option<&Value>) -> Map<String, Value> {
    let mut time = time.and_then(Value::as_object).cloned().unwrap_or_default();
    time.retain(|name, _| !matches!(name.as_str(), "date" | "dateTime" | "timeZone"));
    time
}

/// How an event is joined: links, numbers, codes and notes. Empty when it is not.
fn conference(said: &Map<String, Value>) -> Map<String, Value> {
    let made = said.get("conferenceData").and_then(Value::as_object);
    let mut conference = made.cloned().unwrap_or_default();
    // How it was asked for, and Google's seal on it.
    conference.retain(|name, _| !matches!(name.as_str(), "createRequest" | "signature"));
    if conference.keys().all(|name| name == "conferenceSolution") {
        // The name of a service alone leads nowhere.
        conference.clear();
    }
    if let Some(link) = said.get("hangoutLink") {
        conference.insert("hangoutLink".to_owned(), link.clone());
    }
    conference
}

/// Somebody invited: who they are to the event, and what they answered.
struct Invited {
    address: Option<String>,
    is_own: bool,
    said: Map<String, Value>,
    /// Answer, words, and how many they bring.
    answer: (String, String, u64),
}

impl Invited {
    fn has_answered(&self) -> bool {
        let (answer, words, guests) = &self.answer;
        answer != "needsAction" || !words.is_empty() || *guests > 0
    }
}

fn invited(said: &Map<String, Value>) -> Vec<Invited> {
    let entries = said.get("attendees").and_then(Value::as_array);
    let one = |entry: &Value| {
        let mut entry = entry.clone();
        without_nothing(&mut entry);
        let address = address_of(&entry);
        let Value::Object(mut fields) = entry else {
            return Invited {
                address,
                is_own: false,
                said: Map::from_iter([("entry".to_owned(), entry)]),
                answer: (String::new(), String::new(), 0),
            };
        };
        let mut answer = (String::from("needsAction"), String::new(), 0);
        // Only what can be shown is an answer; anything else is a field nobody knows.
        if let Some(known @ ("accepted" | "declined" | "tentative" | "needsAction")) =
            fields.get("responseStatus").and_then(Value::as_str)
        {
            known.clone_into(&mut answer.0);
            fields.remove("responseStatus");
        }
        if let Some(words) = fields.get("comment").and_then(Value::as_str) {
            words.clone_into(&mut answer.1);
            fields.remove("comment");
        }
        if let Some(guests) = fields.get("additionalGuests").and_then(Value::as_u64) {
            answer.2 = guests;
            fields.remove("additionalGuests");
        }
        let is_own = fields.get("self") == Some(&Value::Bool(true));
        if let Some(address) = &address {
            fields.insert("email".to_owned(), Value::String(address.clone()));
        }
        // The id of their profile, and whose calendar it is.
        fields.retain(|name, _| !matches!(name.as_str(), "id" | "self" | "organizer"));
        one_space(&mut fields, "displayName");
        Invited {
            address,
            is_own,
            said: fields,
            answer,
        }
    };
    entries.into_iter().flatten().map(one).collect()
}

/// Everybody's answer that is one, in one order.
fn answers_in(event: &Map<String, Value>) -> Vec<(Option<String>, (String, String, u64))> {
    let mut answers: Vec<_> = invited(event)
        .into_iter()
        .filter(Invited::has_answered)
        .map(|person| (person.address, person.answer))
        .collect();
    answers.sort_unstable();
    answers
}

fn has_own_time(meeting: &EventRecord, original: &CalendarTime, series: &EventRecord) -> bool {
    let length = |event: &EventRecord| {
        let clocks = event.start.clock().until(event.end.clock()).ok();
        let moments = event.moments();
        (
            clocks.map(|length| length.to_string()),
            moments.map(|(start, end)| end.unix_millis() - start.unix_millis()),
        )
    };
    let (own, usual) = (length(meeting), length(series));
    (own.0 != usual.0 && (own.1 != usual.1 || own.1.is_none()))
        || !is_same_time(&meeting.start, original)
        || meeting.start.zone() != series.start.zone()
        || meeting.end.zone() != series.end.zone()
}

/// Whether somebody who is invited to the meeting answered it otherwise than the series.
fn has_own_answer(meeting: &Map<String, Value>, series: &Map<String, Value>) -> bool {
    let usual = invited(series);
    invited(meeting).iter().any(|person| {
        let of_series = usual.iter().find(|known| known.address == person.address);
        match of_series {
            Some(known) => known.answer != person.answer,
            None => person.has_answered(),
        }
    })
}

/// What a meeting has that the series has not, and the other way round.
fn own_parts(
    meeting: &EventRecord,
    original: &CalendarTime,
    series: &EventRecord,
) -> (Vec<Part>, Vec<String>) {
    let (there, usual) = (said(meeting.raw()), said(series.raw()));
    let differs = |name: &str| there.get(name) != usual.get(name);
    let people = |event: &Map<String, Value>| {
        let mut people: Vec<String> = invited(event)
            .into_iter()
            .map(|person| Value::Object(person.said).to_string())
            .collect();
        people.sort_unstable();
        people
    };
    let mut other: Vec<String> = Vec::new();
    for name in there.keys().chain(usual.keys()) {
        let is_other = match name.as_str() {
            // These have a part of their own.
            "summary" | "description" | "location" | "attendees" | "attendeesOmitted"
            | "conferenceData" | "hangoutLink"
            // These tell a meeting from its series.
            | "recurringEventId" | "originalStartTime" | "recurrence" => false,
            "start" | "end" => beside_time(there.get(name)) != beside_time(usual.get(name)),
            _ => differs(name),
        };
        if is_other && !other.contains(name) {
            other.push(name.clone());
        }
    }
    let parts = [
        (Part::Title, differs("summary")),
        (Part::Description, differs("description")),
        (Part::Place, differs("location")),
        (Part::Time, has_own_time(meeting, original, series)),
        (
            Part::People,
            people(&there) != people(&usual) || differs("attendeesOmitted"),
        ),
        (Part::Answers, has_own_answer(&there, &usual)),
        (Part::Online, conference(&there) != conference(&usual)),
        (Part::Other, !other.is_empty()),
    ];
    let parts = parts.into_iter();
    (
        parts
            .filter_map(|(part, differs)| differs.then_some(part))
            .collect(),
        other,
    )
}

/// The later meetings that have something of their own, in order.
fn changed_of(
    series: &EventRecord,
    exceptions: &SeriesExceptions,
    at: &CalendarTime,
) -> Vec<LostChange> {
    let from = moment_of(at);
    let mut changed: Vec<LostChange> = exceptions
        .changed
        .iter()
        .filter_map(|meeting| {
            let EventKind::Occurrence { original, .. } = &meeting.kind else {
                return None;
            };
            if moment_of(original) < from {
                return None;
            }
            let (parts, other) = own_parts(meeting, original, series);
            (!parts.is_empty()).then(|| LostChange {
                original: original.clone(),
                meeting: meeting.clone(),
                parts,
                other,
            })
        })
        .collect();
    changed.sort_by_key(|lost| moment_of(&lost.original));
    changed
}

/// Everybody else who answered. The user's own answer goes with the second series.
fn answers_of(series: &EventRecord) -> Vec<LostAnswer> {
    let said = said(series.raw());
    let answered = invited(&said).into_iter().filter_map(|entry| {
        let mut people = series.people.iter();
        let person = people.find(|person| {
            let address = person.address.email().map(|address| address_key(&address));
            address.is_some() && address == entry.address
        })?;
        (entry.has_answered() && !entry.is_own).then(|| LostAnswer {
            person: person.clone(),
            guests: entry.answer.2,
        })
    });
    answered.collect()
}

fn online_of(series: &EventRecord) -> Option<OnlineLoss> {
    if conference(&said(series.raw())).is_empty() && series.online != Online::Pending {
        return None;
    }
    Some(match &series.online {
        _ if series.has_meet() => OnlineLoss::AnotherMeet,
        Online::Link { service, .. } => OnlineLoss::None(*service),
        // By telephone only, or by something that is no link to be opened.
        _ => OnlineLoss::None(None),
    })
}

/// What the series says and the second one, sent as it is made of the first, will not.
fn not_carried(series: &EventRecord) -> Vec<String> {
    let id = EventId::new("second");
    let sent = EventDraft::again(series)
        .zip(id)
        .and_then(|(draft, id)| draft.to_json(&id).ok());
    let sent = sent.as_ref().and_then(Value::as_object);
    let sent = sent.map(said).unwrap_or_default();
    let mut lost: Vec<String> = Vec::new();
    for (name, value) in &said(series.raw()) {
        let is_lost = match name.as_str() {
            // The way to join has a loss of its own; the rule is cut, and refused where not all of it is read.
            "conferenceData" | "hangoutLink" | "recurrence" | "attendees" => false,
            "start" | "end" => !beside_time(Some(value)).is_empty(),
            _ => sent.get(name) != Some(value),
        };
        if is_lost {
            lost.push(name.clone());
        }
    }
    let there = invited(&sent);
    for person in invited(&said(series.raw())) {
        let of_them = there.iter().find(|sent| sent.address == person.address);
        for (field, value) in &person.said {
            let is_sent = of_them.is_some_and(|sent| sent.said.get(field) == Some(value));
            let name = format!("attendees.{field}");
            if !is_sent && !lost.contains(&name) {
                lost.push(name);
            }
        }
        let keeps_answer = of_them.is_some_and(|sent| sent.answer == person.answer);
        let name = "attendees.self";
        if person.is_own && !keeps_answer && !lost.iter().any(|known| known == name) {
            lost.push(name.to_owned());
        }
    }
    lost
}

impl LostChange {
    /// Whether the same is lost, whatever was answered meanwhile.
    fn is_same(&self, other: &Self) -> bool {
        is_same_time(&self.original, &other.original)
            && !self.meeting.differs_from(&other.meeting)
            && conference(&said(self.meeting.raw())) == conference(&said(other.meeting.raw()))
    }

    fn has_same_answers(&self, other: &Self) -> bool {
        answers_in(&said(self.meeting.raw())) == answers_in(&said(other.meeting.raw()))
    }
}

impl CutLosses {
    pub(super) fn of(
        series: &EventRecord,
        exceptions: &SeriesExceptions,
        at: &CalendarTime,
    ) -> Self {
        Self {
            changed: changed_of(series, exceptions, at),
            answers: answers_of(series),
            online: online_of(series),
            other: not_carried(series),
        }
    }

    /// Whether nothing is lost.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.changed.is_empty()
            && self.answers.is_empty()
            && self.online.is_none()
            && self.other.is_empty()
    }

    /// Whether single meetings lose the same in both, whatever was answered meanwhile.
    pub(super) fn has_same_changes(&self, other: &Self) -> bool {
        self.changed.len() == other.changed.len()
            && self
                .changed
                .iter()
                .zip(&other.changed)
                .all(|(one, two)| one.is_same(two))
    }

    /// Whether the same answers are lost, to the series and to single meetings.
    pub(super) fn has_same_answers(&self, other: &Self) -> bool {
        self.answers == other.answers
            && self
                .changed
                .iter()
                .zip(&other.changed)
                .all(|(one, two)| one.has_same_answers(two))
    }
}
