//! Invitations, answers and cancellations as they travel by mail (iTIP, RFC 5546; in mail, RFC 6047).
//!
//! [`Message`] is what came. [`Message::judge`] says what it does to the calendar: what is held there afterwards, or
//! why it is to be ignored. The functions of [`Series`] beside it write what goes out.
//!
//! **Nothing in a message proves who sent it.** Whoever knows the name of a meeting can write a cancellation of it. So
//! - what comes from another organiser than the one the calendar knows is always ignored;
//! - who the mail is from is compared with who the message speaks for, and [`SentBy`] says what came out. **Only
//!   what comes from themselves or from somebody they named in a mail of their own may change the calendar by itself**;
//!   the rest waits for the user ([`Verdict::is_trusted`]). `From` can be forged where the mail server does not check
//!   it: whoever calls this gives the address only if the server found it good, if that is known;
//! - **what a message says beyond that is a claim** ([`Claim`]): it is taken out of what is to be kept, and named. So an
//!   invitation the user takes from a stranger gives the stranger nothing for the next one;
//! - an answer changes the line of the one who sent it and nothing else.
//!
//! The rules are in `itip/trust.rs`. Whether something known reads the same too: `itip/unlike.rs`.
//!
//! **Which is newer** is told by `SEQUENCE` and then `DTSTAMP`, for the series and for each changed occurrence by
//! itself (RFC 5546 2.1.5): mails overtake one another.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::calendar::{Calendar, Shell};
use crate::content::Property;
use crate::error::ReadError;
use crate::event::{Event, Status};
use crate::meeting::{Own, Shown};
use crate::person::{Address, Answer, Attendee, Organizer};
use crate::recur::Steps;
use crate::series::{Ids, InstanceId, Series};
use crate::time::CalendarTime;
use crate::zone::ZoneSource;

mod outside;
mod trust;
mod unlike;

use trust::Which;
pub use trust::{Claim, Delegate, Known, SentBy};
use trust::{Claims, Proved, version};
pub use unlike::Unlike;

/// On an `ATTENDEE`: when the answer that is written there was given. It stays in the organiser's own calendar.
const ANSWERED: &str = "X-MY-MAIL-ANSWERED";

/// The most single occurrences an answer or a cancellation is about: each is looked for by itself. People send one.
const MAX_SINGLE: usize = 200;

/// So much of what a guest writes beside an answer is kept, in characters. It comes into the calendar with each day he answers.
const MAX_COMMENT: usize = 2000;

/// The most comparisons of single occurrences of an answer or a cancellation with changed ones of the calendar.
const MAX_COMPARED: usize = 100_000;
/// How much the series of the calendar may be counted for one message.
const MAX_STEPS: u32 = 600_000;

/// Beside a person in an organiser's message: what only the user's own calendar or their server writes there (RFC 6638 7).
const NOT_IN_A_MESSAGE: [&str; 5] = [
    ANSWERED,
    trust::UNPROVED,
    "SCHEDULE-AGENT",
    "SCHEDULE-STATUS",
    "SCHEDULE-FORCE-SEND",
];

/// What a message is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[allow(missing_docs, reason = "the standard's words")]
pub enum Method {
    Publish,
    Request,
    Reply,
    Add,
    Cancel,
    Refresh,
    Counter,
    DeclineCounter,
}

impl Method {
    const NAMES: [(Self, &str); 8] = [
        (Self::Publish, "PUBLISH"),
        (Self::Request, "REQUEST"),
        (Self::Reply, "REPLY"),
        (Self::Add, "ADD"),
        (Self::Cancel, "CANCEL"),
        (Self::Refresh, "REFRESH"),
        (Self::Counter, "COUNTER"),
        (Self::DeclineCounter, "DECLINECOUNTER"),
    ];

    /// As it is written, in the file and in the type of the mail's part.
    #[must_use]
    pub fn name(self) -> &'static str {
        Self::NAMES
            .iter()
            .find_map(|(known, name)| (*known == self).then_some(*name))
            .unwrap_or("PUBLISH")
    }

    fn parse(text: &str) -> Option<Self> {
        Self::NAMES
            .iter()
            .find_map(|(known, name)| name.eq_ignore_ascii_case(text).then_some(*known))
    }
}

/// Why a message changes nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Ignored {
    /// The calendar has a newer version already.
    Older,
    /// It was done already.
    Known,
    /// It is about a meeting somebody else organises, or that only its organiser can change.
    NotTheOrganizer,
    /// It is about a meeting the calendar does not have.
    NotInCalendar,
    /// The user organises this meeting: nobody can invite them to it.
    Own,
    /// It lacks what it needs.
    Incomplete,
    /// It is about more occurrences at once than anybody means.
    TooMany,
}

/// What is different from what the calendar had.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools, reason = "each is said by itself")]
pub struct Differences {
    /// When it is, or how it repeats.
    pub time: bool,
    /// Where it is.
    pub place: bool,
    /// What it is called.
    pub summary: bool,
    /// What is written about it.
    pub description: bool,
    /// Who is invited.
    pub people: bool,
    /// How to join it online.
    pub links: bool,
    /// It does not take place, or does again.
    pub status: bool,
}

impl Differences {
    /// What people see differently in `after`, another version of the same event.
    #[must_use]
    pub fn of(before: &Event, after: &Event) -> Self {
        Self::between(&Shown::of(before), &Shown::of(after))
    }

    fn between(before: &Shown, after: &Shown) -> Self {
        Self {
            time: before.time != after.time,
            place: before.place != after.place,
            summary: before.summary != after.summary,
            description: before.description != after.description,
            people: before.people != after.people,
            links: before.links != after.links,
            status: before.status != after.status,
        }
    }

    const fn or(self, other: Self) -> Self {
        Self {
            time: self.time || other.time,
            place: self.place || other.place,
            summary: self.summary || other.summary,
            description: self.description || other.description,
            people: self.people || other.people,
            links: self.links || other.links,
            status: self.status || other.status,
        }
    }

    /// Whether there is any.
    #[must_use]
    pub fn is_any(self) -> bool {
        self != Self::default()
    }
}

/// What the calendar holds after a message of the organiser.
#[derive(Debug, Clone, PartialEq)]
pub struct Update {
    /// The event or series, whole, as it is to be kept.
    pub series: Series,
    /// The calendar did not have it.
    pub is_new: bool,
    /// What is different, when it had it.
    pub differences: Differences,
    /// Who sent it.
    pub sent_by: SentBy,
    /// What it says and its sender can't prove; the series does not have it.
    pub claims: Vec<Claim>,
    /// Who may send for the organiser from now on. It is stored beside the series, in place of what was there, and given
    /// back with it ([`Known`]).
    pub delegates: Vec<Delegate>,
    /// The calendar did not have this meeting, so it says nothing about who invites; only the mail does. **It is a
    /// trusted invitation all the same**: anybody can invite. Whoever shows it says that this is somebody the user has
    /// not met, unless their contacts or earlier mail say otherwise.
    pub first_from: Option<Address>,
    /// The user is invited, and their answer is asked for.
    pub asks: bool,
    /// The user is among those invited, by one of their addresses. Without it the invitation came by a list or was passed
    /// on: they may answer all the same, and the organiser decides ([`Series::let_in`]).
    pub is_named: bool,
}

/// What somebody invited answers or asks.
#[derive(Debug, Clone, PartialEq)]
pub struct FromAttendee {
    /// Who, with their answer.
    pub who: Attendee,
    /// Which one of a series they mean; `None` for all.
    pub occurrence: Option<InstanceId>,
    /// What they wrote.
    pub comment: String,
    /// Who sent it.
    pub sent_by: SentBy,
    /// They were not invited. Taking the answer lets them in.
    pub is_uninvited: bool,
    /// The one who was invited and has said themselves that this one comes instead.
    pub instead_of: Option<Address>,
    /// What it says and its sender can't prove; the series does not have it.
    pub claims: Vec<Claim>,
}

/// What a message does.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// Nothing.
    Ignore(Ignored),
    /// The organiser's word: an invitation, a change, a cancellation.
    Update(Box<Update>),
    /// Somebody answered the user's invitation; the series has it written down.
    Answered {
        /// What they said, for each occurrence that was meant. All of it is from one person.
        answers: Vec<FromAttendee>,
        /// The series as it is to be kept.
        series: Box<Series>,
    },
    /// Somebody proposes another time for the user's meeting.
    Proposed {
        /// Who.
        by: Box<FromAttendee>,
        /// From when,
        start: CalendarTime,
        /// to when.
        end: CalendarTime,
    },
    /// The organiser does not take the time the user proposed.
    ProposalDeclined {
        /// What they wrote.
        comment: String,
        /// Who sent it.
        sent_by: SentBy,
        /// What it says and its sender can't prove.
        claims: Vec<Claim>,
    },
    /// Somebody asks to be sent the invitation again.
    AskedAgain(Box<FromAttendee>),
}

impl Verdict {
    /// Whether it may be done without asking the user: it comes from whom it speaks for, or from somebody the calendar
    /// knows to act for them, and says nothing that only it says. Someone nobody invited is never let in by themselves.
    #[must_use]
    pub fn is_trusted(&self) -> bool {
        let is_known = |sent_by: SentBy, claims: &[Claim]| {
            sent_by != SentBy::SomebodyElse && claims.is_empty()
        };
        let is_guest = |by: &FromAttendee| !by.is_uninvited && is_known(by.sent_by, &by.claims);
        match self {
            Self::Ignore(_) => false,
            Self::Update(update) => {
                // The organiser's list can be behind what the user answered since. What it says of that is left out of the series, so of a
                // meeting that is there it takes nothing from the rest of the news.
                let is_behind =
                    |claim: &Claim| !update.is_new && matches!(claim, Claim::AnsweredForTheUser(_));
                update.sent_by != SentBy::SomebodyElse && update.claims.iter().all(is_behind)
            }
            Self::Answered { answers, .. } => answers.iter().all(is_guest),
            Self::Proposed { by, .. } | Self::AskedAgain(by) => is_guest(by),
            Self::ProposalDeclined {
                sent_by, claims, ..
            } => is_known(*sent_by, claims),
        }
    }
}

/// An invitation, an answer or a cancellation.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    /// What it is for.
    pub method: Method,
    /// What it holds; nearly always one series.
    pub calendar: Calendar,
}

/// What a mail has of these messages.
#[derive(Debug, Clone, PartialEq)]
pub enum InMail {
    /// None. What it has of calendars are files.
    Nothing,
    /// One, about one event or series.
    One(Box<Message>),
    /// So many, which do not say the same.
    Several(usize),
}

/// An event's name, which occurrence of it, and its version.
type Said = (String, Option<String>, trust::Version);

/// What a series is about, and which version: two that say the same are one message.
fn says(series: &Series) -> Vec<Said> {
    let mut says: Vec<Said> = series
        .events()
        .map(|event| {
            let which = event.component.property("RECURRENCE-ID");
            let which = which.map(|which| which.value().to_owned());
            (event.uid(), which, version(event))
        })
        .collect();
    says.sort_unstable();
    says
}

/// Who the user is, and who a mail is from.
#[derive(Debug, Clone, Copy)]
pub struct Parties<'a> {
    /// Every address of the user.
    pub me: &'a [Address],
    /// Who the mail is from.
    pub from: &'a Address,
    /// Where the user is.
    pub zone: &'a TimeZone,
}

impl Parties<'_> {
    fn is_me(&self, address: &Address) -> bool {
        self.me.iter().any(|mine| mine.is_same(address))
    }
}

/// Whether `who` is invited to `event` of the calendar.
fn is_invited(event: &Event, who: &Address) -> bool {
    event
        .attendees()
        .iter()
        .any(|person| person.address.is_same(who))
}

/// The one who is invited to `event` and has sent `who` instead, as the event has it. It is shown, and proves nothing.
fn sent_instead(event: &Event, who: &Address) -> Option<Address> {
    let sent = |person: &Attendee| {
        person
            .delegated_to
            .as_ref()
            .is_some_and(|to| to.is_same(who))
    };
    event
        .attendees()
        .into_iter()
        .find(sent)
        .map(|person| person.address)
}

/// What an event is to the version that is known.
fn compare(incoming: &Event, known: trust::Version) -> Option<Ignored> {
    match version(incoming).cmp(&known) {
        std::cmp::Ordering::Less => Some(Ignored::Older),
        std::cmp::Ordering::Equal => Some(Ignored::Known),
        std::cmp::Ordering::Greater => None,
    }
}

impl Message {
    /// Reads the calendar part of a mail. `None` as the method means something this standard does not have.
    ///
    /// # Errors
    /// As [`Calendar::read`].
    pub fn read(bytes: &[u8]) -> Result<Option<Self>, ReadError> {
        let calendar = Calendar::read(bytes)?;
        // Without a word it is a calendar somebody sent.
        let method = calendar
            .method()
            .map_or(Some(Method::Publish), Method::parse);
        Ok(method.map(|method| Self { method, calendar }))
    }

    /// The message of a mail, from its parts of the type `text/calendar`: each with the `method` its `Content-Type` names,
    /// and its bytes.
    ///
    /// A part is one only when both name the same method (RFC 6047 2.4), and it is about an event. A calendar that somebody
    /// sent along (`PUBLISH`) asks nothing, and what can't be read whole says nothing: these are files. Many programs send
    /// the same twice, as a version of the text and as a file: that is one.
    #[must_use]
    pub fn of_mail<'a>(parts: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> InMail {
        let mut first: Option<Self> = None;
        let mut said: HashSet<(Method, Vec<Said>)> = HashSet::new();
        for (method, bytes) in parts {
            let Some(method) = Method::parse(method.trim()) else {
                continue;
            };
            let Ok(Some(message)) = Self::read(bytes) else {
                continue;
            };
            // What is missing at its end could be another day, or who is invited.
            if message.calendar.is_cut() || message.method != method || method == Method::Publish {
                continue;
            }
            said.extend(
                message
                    .calendar
                    .series
                    .iter()
                    .map(|series| (method, says(series))),
            );
            if !message.calendar.series.is_empty() {
                first.get_or_insert(message);
            }
        }
        match (said.len(), first) {
            (1, Some(message)) => InMail::One(Box::new(message)),
            (0, _) | (_, None) => InMail::Nothing,
            (count, Some(_)) => InMail::Several(count),
        }
    }

    /// What this does to the calendar, for each event in it. `held` gives what the calendar has under a name: a [`Known`],
    /// or a [`Series`] about which nothing more is known.
    pub fn judge<'a, K: Into<Known>>(
        &'a self,
        parties: Parties<'a>,
        held: impl Fn(&str) -> Option<K> + 'a,
    ) -> impl Iterator<Item = Verdict> + 'a {
        // For all of it together: a mail can be about many series, and each can take long to count.
        let mut steps = Steps::new(MAX_STEPS);
        self.calendar.series.iter().map(move |series| {
            let uid = series.uid();
            if uid.is_empty() {
                return Verdict::Ignore(Ignored::Incomplete);
            }
            let held = held(&uid).map(Into::into);
            self.judge_one(series, held.as_ref(), &parties, &mut steps)
        })
    }

    fn judge_one(
        &self,
        came: &Series,
        held: Option<&Known>,
        parties: &Parties<'_>,
        steps: &mut Steps,
    ) -> Verdict {
        let is_invitation = matches!(self.method, Method::Publish | Method::Request);
        let known = held.map_or(0, |held| held.series.changed.len());
        if !is_invitation
            && (came.changed.len() > MAX_SINGLE
                || came.changed.len().saturating_mul(known) > MAX_COMPARED)
        {
            return Verdict::Ignore(Ignored::TooMany);
        }
        // About one of them, and which can't be read: it is not about all of them for that.
        let is_lost = |event: &Event| {
            event.component.property("RECURRENCE-ID").is_some() && event.occurrence().is_none()
        };
        if came.events().any(is_lost) {
            return Verdict::Ignore(Ignored::Incomplete);
        }
        let result = match self.method {
            Method::Publish | Method::Request => self.invitation(came, held, parties),
            Method::Add => added(came, held, parties, steps),
            Method::Cancel => cancelled(came, held, parties, steps),
            Method::Reply | Method::Counter | Method::Refresh => {
                self.answer(came, held, parties, steps)
            }
            Method::DeclineCounter => declined(came, held, parties),
        };
        result.unwrap_or_else(Verdict::Ignore)
    }

    fn invitation(
        &self,
        came: &Series,
        held: Option<&Known>,
        parties: &Parties<'_>,
    ) -> Result<Verdict, Ignored> {
        let mut came = came.clone();
        let mut claims = Claims::default();
        trust::clean(&mut came, &NOT_IN_A_MESSAGE, &mut claims);
        let any = came.any().filter(|event| event.start().is_some());
        let any = any.ok_or(Ignored::Incomplete)?;
        let organizer = any.organizer();
        if organizer
            .as_ref()
            .is_some_and(|organizer| parties.is_me(&organizer.address))
        {
            return Err(Ignored::Own);
        }
        if came.is_time_disputed() {
            claims.add(Claim::AnotherTime);
        }
        // Of the message as it came: whether it names the organiser counts.
        let holds = held.and_then(|held| held.series.any()?.organizer());
        let sent_by = match (held, &holds, &organizer) {
            (None, _, Some(organizer)) => trust::sent_by(parties.from, &organizer.address, &[]),
            (None, _, None) => SentBy::SomebodyElse,
            // A calendar without people is anybody's.
            (_, None, None) if self.method == Method::Publish => SentBy::SomebodyElse,
            _ => organizer_of(&came, held, parties)?,
        };
        // Who acts for them does not come from the event: it proves nothing.
        let organizer = organizer.or(holds.map(|holds| Organizer {
            sent_by: None,
            ..holds
        }));
        trust::one_organizer(&mut came, organizer.as_ref(), &mut claims);
        let answered = without_my_answer(&mut came, parties);
        let Some(known) = held else {
            if let Some(answered) = answered {
                claims.add(Claim::AnsweredForTheUser(answered));
            }
            trust::without_rights(&mut came, None, sent_by, &mut claims);
            for event in came.events_mut() {
                trust::mark(event, sent_by);
            }
            let claims = claims.all();
            return Ok(Verdict::Update(Box::new(Update {
                asks: asks(&came, parties, &claims),
                is_named: is_named(&came, parties),
                delegates: trust::delegates_after(&came, organizer.as_ref(), sent_by, &[]),
                first_from: organizer.map(|organizer| organizer.address),
                series: came,
                is_new: true,
                differences: Differences::default(),
                sent_by,
                claims,
            })));
        };
        let held = &known.series;
        let mine = my_answer(held, parties);
        if let Some(answered) = answered.filter(|answered| *answered != mine) {
            claims.add(Claim::AnsweredForTheUser(answered));
        }
        trust::without_rights(&mut came, Some(known), sent_by, &mut claims);
        let delegates =
            trust::delegates_after(&came, organizer.as_ref(), sent_by, &known.delegates);

        // The rules of the zones it names come with it, and those of what stays are kept.
        let shell = into_shell_of(held, &mut came);
        let mut merged = Merged {
            series: held.clone(),
            problem: Ignored::Known,
            differences: Differences::default(),
            is_changed: false,
            has_new_master: false,
            by: sent_by,
            proved: Proved::of(held, parties.zone),
        };
        merged.series.shell = shell;
        if let Some(master) = &came.master {
            merged.take_master(master, held, parties);
        }
        merged.take_changes(&came, held, parties);
        if !merged.is_changed {
            return Err(merged.problem);
        }
        merged.proved.write_into(&mut merged.series, parties.zone);
        let claims = claims.all();
        Ok(Verdict::Update(Box::new(Update {
            asks: asks(&merged.series, parties, &claims),
            is_named: is_named(&merged.series, parties),
            series: merged.series,
            is_new: false,
            delegates,
            first_from: None,
            differences: merged.differences,
            sent_by,
            claims,
        })))
    }

    fn answer(
        &self,
        came: &Series,
        held: Option<&Known>,
        parties: &Parties<'_>,
        steps: &mut Steps,
    ) -> Result<Verdict, Ignored> {
        let known = held.ok_or(Ignored::NotInCalendar)?;
        let held = &known.series;
        let own = held.any().and_then(Event::organizer);
        if !own.is_some_and(|organizer| parties.is_me(&organizer.address)) {
            return Err(Ignored::NotTheOrganizer);
        }
        let mut series = held.clone();
        let mut problem = Ignored::Incomplete;
        let ids = held.ids(parties.zone);
        let mut of_all = Claims::default();
        let parts = trust::answering(came, parties.from, &mut of_all);
        let of_all = of_all.all();
        let mut answers = Vec::new();
        for (event, mut who) in parts {
            let id = change_id(&ids, event, came);
            let about = match id {
                // What is said of all later ones may be what says who is invited to this one.
                Some(id) => {
                    let found = held.instance_within(id, parties.zone, steps);
                    if found.is_none() && steps.are_used_up() {
                        return Err(Ignored::TooMany);
                    }
                    found.and_then(|found| held.event_of(found.source))
                }
                // It is about one, and nobody can say which.
                None if event.occurrence().is_some() => None,
                None => held.any(),
            };
            let Some(about) = about else {
                problem = Ignored::NotInCalendar;
                continue;
            };
            let sent_by = trust::sent_by(parties.from, &who.address, &known.delegates);
            let is_uninvited = !is_invited(about, &who.address);
            let mut claims = Claims::default();
            for claim in &of_all {
                claims.add(claim.clone());
            }
            // The one it is about, and the time that is proposed; when the meeting is, the calendar knows.
            let original = event.occurrence().map(|occurrence| occurrence.original);
            claims.add_time(came, &[original]);
            if self.method == Method::Counter {
                claims.add_time(came, &[event.start(), event.end()]);
            }
            trust::of_answer(&mut who, sent_by, !is_uninvited, &mut claims);
            let from = FromAttendee {
                sent_by,
                is_uninvited,
                instead_of: sent_instead(about, &who.address).filter(|_| is_uninvited),
                claims: claims.all(),
                comment: Some(event.comment())
                    .filter(|comment| !comment.is_empty())
                    .unwrap_or_else(|| who.comment.clone())
                    .chars()
                    .take(MAX_COMMENT)
                    .collect(),
                occurrence: id,
                who,
            };
            match self.method {
                Method::Refresh => return Ok(Verdict::AskedAgain(Box::new(from))),
                _ if event.sequence() < about.sequence() => problem = Ignored::Older,
                Method::Counter => {
                    let (start, end) = event.start().zip(event.end()).ok_or(Ignored::Incomplete)?;
                    return Ok(Verdict::Proposed {
                        by: Box::new(from),
                        start: by_itself(start, came),
                        end: by_itself(end, came),
                    });
                }
                _ => match write_answer(&mut series, &from, event.stamp(), parties.zone, steps) {
                    Ok(()) => answers.push(from),
                    Err(why) => problem = why,
                },
            }
        }
        if answers.is_empty() {
            return Err(problem);
        }
        Ok(Verdict::Answered {
            answers,
            series: Box::new(series),
        })
    }
}

/// A series the calendar has, with what came put into it.
struct Merged {
    series: Series,
    /// Why nothing was changed, if nothing was.
    problem: Ignored,
    differences: Differences,
    is_changed: bool,
    /// The message had a newer version of the series itself.
    has_new_master: bool,
    /// Who sent it.
    by: SentBy,
    /// What the organiser said last.
    proved: Proved,
}

impl Merged {
    /// Why a change that somebody else sent is no news, by what the calendar has.
    fn why_not(
        &self,
        change: &Event,
        key: Which,
        there: &Changes<'_>,
        held: &Series,
    ) -> Option<Ignored> {
        if let Some(itself) = there.all.get(&key) {
            return compare(change, version(itself));
        }
        // They were changed since with what it is one of, the later ones that were changed together or the series.
        let whole = match (there.around(key), &held.master) {
            (Some(whole), _) => whole,
            (None, Some(master)) if !self.has_new_master => master,
            _ => return None,
        };
        is_before(change, version(whole)).then_some(Ignored::Older)
    }

    /// The same for one of the organiser's own, by what they said last.
    fn why_not_theirs(&self, change: &Event, key: Which) -> Option<Ignored> {
        // The series came with it, and says what is true of all that was said before.
        if self.has_new_master && self.proved.is_overtaken(key) {
            return None;
        }
        if let Some(is_known) = self.proved.is_known(key, version(change)) {
            return is_known.then(|| {
                let is_same = self.proved.get(Some(key)) == Some(version(change));
                if is_same {
                    Ignored::Known
                } else {
                    Ignored::Older
                }
            });
        }
        let whole = self.proved.get(None).filter(|_| !self.has_new_master);
        let mut since = self.proved.around(key).into_iter().chain(whole);
        since
            .any(|since| is_before(change, since))
            .then_some(Ignored::Older)
    }

    fn take_master(&mut self, master: &Event, held: &Series, parties: &Parties<'_>) {
        let is_proved = self.by != SentBy::SomebodyElse;
        let known = if is_proved {
            self.proved.get(None)
        } else {
            held.master.as_ref().map(version)
        };
        if let Some(why) = known.and_then(|known| compare(master, known)) {
            self.problem = why;
            return;
        }
        self.is_changed = true;
        self.has_new_master = true;
        if let Some(before) = &held.master {
            let different = Differences::between(&Shown::of(before), &Shown::of(master));
            self.differences = self.differences.or(different);
        }
        let own = held
            .master
            .as_ref()
            .map(|before| Own::of(before, parties.me));
        let mut new = keep_own(master, own.as_ref());
        trust::mark(&mut new, self.by);
        self.series.master = Some(new);
        if is_proved {
            self.proved.set(None, version(master));
        }
        // A new version of the series is one of all of it. What was changed later than that stays: the mail about
        // the series was overtaken.
        let ids = held.ids(parties.zone);
        self.series.changed.retain(|event| {
            let known = match change_key(&ids, event, held) {
                Some(key) if is_proved => self.proved.get(Some(key)),
                _ => Some(version(event)),
            };
            known.is_some_and(|known| trust::is_later_than(known, version(master)))
        });
    }

    fn take_changes(&mut self, came: &Series, held: &Series, parties: &Parties<'_>) {
        if came.changed.is_empty() {
            return;
        }
        let held_ids = held.ids(parties.zone);
        let came_ids = came.ids(parties.zone);
        let ids = if self.has_new_master {
            &came_ids
        } else {
            &held_ids
        };
        let known = Changes::of(&held_ids, &held.changed, held);
        // Those that are newer than what came about the series. The others are what the message says they are, also when
        // it says of one what it said before: it is sent again so that it is not lost.
        let still_there = Changes::of(&held_ids, &self.series.changed, held);
        let of_master = held
            .master
            .as_ref()
            .map(|master| (Shown::of(master), Own::of(master, parties.me)));
        let length_of_master = held.master.as_ref().and_then(length);
        // The whole series was said anew after this message was written, single ones included: what it says of them is as old as what it says
        // of the series, though each counts its versions by itself. A series that was moved since names them by other times, too.
        let whole = match self.by {
            SentBy::SomebodyElse => held.master.as_ref().map(version),
            _ => self.proved.get(None),
        };
        let whole = whole.filter(|whole| {
            let mut came = came.master.iter().map(version);
            came.any(|came| came < *whole && came.1 < whole.1)
        });
        let mut taken = HashMap::new();
        for change in &came.changed {
            let Some(id) = change_id(ids, change, came) else {
                continue;
            };
            let key = (id, change.occurrence().is_some_and(|which| which.and_later));
            let why = if self.by == SentBy::SomebodyElse {
                self.why_not(change, key, &still_there, held)
            } else {
                self.why_not_theirs(change, key)
            };
            let why = why.or_else(|| {
                let is_old = whole.is_some_and(|whole| change.stamp() < whole.1);
                is_old.then_some(Ignored::Older)
            });
            if let Some(why) = why {
                self.problem = why;
                continue;
            }
            self.is_changed = true;
            let shown = Shown::of(change);
            let own;
            let before = if let Some(known) = known.all.get(&key) {
                self.differences = self
                    .differences
                    .or(Differences::between(&Shown::of(known), &shown));
                own = Own::of(known, parties.me);
                Some(&own)
            } else if let Some((before, own)) = &of_master {
                let mut different = Differences::between(before, &shown);
                // Another time than that of the series, which it has anyway.
                different.time = change.occurrence().map(|known| known.original) != change.start()
                    || length(change) != length_of_master;
                self.differences = self.differences.or(different);
                Some(own)
            } else {
                None
            };
            let mut new = keep_own(change, before);
            trust::mark(&mut new, self.by);
            taken.insert(key, new);
        }
        if self.by != SentBy::SomebodyElse {
            for (key, event) in &taken {
                self.proved.set(Some(*key), version(event));
            }
        }
        self.series.changed.retain(|event| {
            let Some(id) = change_id(&held_ids, event, held) else {
                return true;
            };
            let is_later = event.occurrence().is_some_and(|which| which.and_later);
            // Of all from this one on: this one too, unless it was changed by itself since.
            let is_covered = taken.get(&(id, true)).is_some_and(|range| {
                let known = if self.by == SentBy::SomebodyElse {
                    Some(version(event))
                } else {
                    self.proved.get(Some((id, is_later)))
                };
                known.is_none_or(|known| !trust::is_later_than(known, version(range)))
            });
            !taken.contains_key(&(id, is_later)) && !is_covered
        });
        let mut taken: Vec<_> = taken.into_iter().collect();
        taken.sort_unstable_by_key(|(key, _)| *key);
        self.series
            .changed
            .extend(taken.into_iter().map(|(_, event)| event));
    }
}

/// How long it takes, on its clock.
fn length(event: &Event) -> Option<jiff::SignedDuration> {
    let (start, end) = event.start().zip(event.end())?;
    Some(end.clock().duration_since(start.clock()))
}

/// Whether it is from before `since` in every way.
fn is_before(change: &Event, since: trust::Version) -> bool {
    change.sequence() < since.0 && change.stamp() < since.1
}

/// What was changed in a series, by which occurrence it is about and whether by all later ones too: these are two things.
struct Changes<'a> {
    all: HashMap<(InstanceId, bool), &'a Event>,
    /// Those of all later ones.
    later: BTreeMap<InstanceId, &'a Event>,
}

impl<'a> Changes<'a> {
    fn of(ids: &Ids<'_>, events: &'a [Event], from: &Series) -> Self {
        let with_key = events.iter().filter_map(|event| {
            let is_later = event.occurrence()?.and_later;
            Some(((change_id(ids, event, from)?, is_later), event))
        });
        let all: HashMap<_, _> = with_key.collect();
        let later = all.iter().filter(|((_, is_later), _)| *is_later);
        let later = later.map(|((id, _), event)| (*id, *event)).collect();
        Self { all, later }
    }

    /// The change of all later ones that `key` is one of.
    fn around(&self, (id, is_later): (InstanceId, bool)) -> Option<&'a Event> {
        let mut before = self.later.range(..=id).rev();
        before
            .find(|(first, _)| !is_later || **first != id)
            .map(|(_, event)| *event)
    }
}

/// Which occurrence an event from the file of `from` is about, where it is about one.
fn change_id(ids: &Ids<'_>, event: &Event, from: &Series) -> Option<InstanceId> {
    ids.of(&event.occurrence()?.original, from.zones())
}

/// The same with whether it is about all later ones too.
fn change_key(ids: &Ids<'_>, event: &Event, from: &Series) -> Option<Which> {
    let is_later = event.occurrence()?.and_later;
    Some((change_id(ids, event, from)?, is_later))
}

/// Puts the time zones of `came` beside those of `held`. A zone that has the name of another one there gets a new one.
fn into_shell_of(held: &Series, came: &mut Series) -> Arc<Shell> {
    let (shell, renamed) = held.shell.with_zones_of(&came.shell);
    let shell = Arc::new(shell);
    if !renamed.is_empty() {
        let before = Arc::clone(&came.shell);
        for event in came.events_mut() {
            for property in event.component.properties_mut() {
                let new = property
                    .parameter("TZID")
                    .and_then(|name| renamed.get(before.zones.name_of(&name)));
                if let Some(new) = new {
                    property.set_parameter("TZID", Some(new));
                }
            }
        }
    }
    came.shell = Arc::clone(&shell);
    shell
}

/// A time that is understood without the file it is from.
fn by_itself(time: CalendarTime, from: &Series) -> CalendarTime {
    let CalendarTime::Zoned(_, name) = &time else {
        return time;
    };
    match from.zones().find(name, &TimeZone::UTC) {
        (_, ZoneSource::Name) => time,
        (_, ZoneSource::File) => from
            .zones()
            .moment(&time, &TimeZone::UTC)
            .map_or(time, CalendarTime::from_moment),
        (_, ZoneSource::Unknown) => CalendarTime::Floating(time.clock()),
    }
}

/// Takes back what a message says the user has answered. Gives what it was.
fn without_my_answer(came: &mut Series, parties: &Parties<'_>) -> Option<Answer> {
    let mut answered = None;
    for event in came.events_mut() {
        for me in parties.me {
            let mine = event
                .attendees()
                .into_iter()
                .find(|person| person.address.is_same(me) && person.answer != Answer::NeedsAction);
            if let Some(mine) = mine {
                answered = answered.or(Some(mine.answer));
                event.set_answer(&mine.address, Answer::NeedsAction);
            }
        }
    }
    answered
}

fn my_answer(held: &Series, parties: &Parties<'_>) -> Answer {
    held.any()
        .map(Event::attendees)
        .unwrap_or_default()
        .into_iter()
        .find(|person| parties.is_me(&person.address))
        .map_or(Answer::NeedsAction, |person| person.answer)
}

/// Who sent a message of the organiser about something the calendar has, if the organiser is the same.
fn organizer_of(
    came: &Series,
    held: Option<&Known>,
    parties: &Parties<'_>,
) -> Result<SentBy, Ignored> {
    let held = held.ok_or(Ignored::NotInCalendar)?;
    let known = held.series.any().and_then(Event::organizer);
    let known = known.ok_or(Ignored::NotTheOrganizer)?;
    if parties.is_me(&known.address) {
        return Err(Ignored::Own);
    }
    let sent_by = trust::sent_by(parties.from, &known.address, &held.delegates);
    match came.any().and_then(Event::organizer) {
        Some(said) if said.address.is_same(&known.address) => Ok(sent_by),
        Some(_) => Err(Ignored::NotTheOrganizer),
        // Some leave it out of a cancellation: then only who the mail is from can say.
        None if sent_by == SentBy::SomebodyElse => Err(Ignored::NotTheOrganizer),
        None => Ok(sent_by),
    }
}

fn declined(
    came: &Series,
    held: Option<&Known>,
    parties: &Parties<'_>,
) -> Result<Verdict, Ignored> {
    let sent_by = organizer_of(came, held, parties)?;
    let mut claims = Claims::default();
    trust::without_rights(&mut came.clone(), held, sent_by, &mut claims);
    Ok(Verdict::ProposalDeclined {
        comment: came.any().map(Event::comment).unwrap_or_default(),
        sent_by,
        claims: claims.all(),
    })
}

fn is_named(series: &Series, parties: &Parties<'_>) -> bool {
    let mut people = series.events().flat_map(Event::attendees);
    people.any(|person| parties.is_me(&person.address))
}

fn asks(series: &Series, parties: &Parties<'_>, claims: &[Claim]) -> bool {
    // Whoever says that the user has answered does not ask.
    let is_said = claims
        .iter()
        .any(|claim| matches!(claim, Claim::AnsweredForTheUser(_)));
    series
        .events()
        .filter(|event| event.status() != Status::Cancelled)
        .flat_map(Event::attendees)
        .any(|person| {
            parties.is_me(&person.address)
                && (person.asks || is_said)
                && person.answer == Answer::NeedsAction
        })
}

/// The organiser's version with what is the user's own in it: reminders, categories, how private it is and how it shows
/// the time; and their answer, unless the meeting is at another time now.
fn keep_own(came: &Event, before: Option<&Own>) -> Event {
    let mut event = came.clone();
    if let Some(before) = before {
        before.put_into(&mut event);
    }
    event
}

fn added(
    came: &Series,
    held: Option<&Known>,
    parties: &Parties<'_>,
    steps: &mut Steps,
) -> Result<Verdict, Ignored> {
    let sent_by = organizer_of(came, held, parties)?;
    let known = held.ok_or(Ignored::NotInCalendar)?;
    let held = &known.series;
    let organizer = held.any().and_then(Event::organizer);
    let mut came = came.clone();
    let mut claims = Claims::default();
    trust::clean(&mut came, &NOT_IN_A_MESSAGE, &mut claims);
    if came.is_time_disputed() {
        claims.add(Claim::AnotherTime);
    }
    trust::one_organizer(&mut came, organizer.as_ref(), &mut claims);
    if let Some(answered) = without_my_answer(&mut came, parties) {
        claims.add(Claim::AnsweredForTheUser(answered));
    }
    trust::without_rights(&mut came, Some(known), sent_by, &mut claims);
    let mut series = held.clone();
    series.shell = into_shell_of(held, &mut came);
    let ids = held.ids(parties.zone);
    let mut proved = Proved::of(held, parties.zone);
    let is_proved = sent_by != SentBy::SomebodyElse;
    let mut is_changed = false;
    for event in came.events() {
        let start = event.start().ok_or(Ignored::Incomplete)?;
        let Some(master) = &mut series.master else {
            return Err(Ignored::NotInCalendar);
        };
        let known = if is_proved {
            proved.get(None)
        } else {
            Some(version(master))
        };
        if known.is_some_and(|(sequence, _)| event.sequence() < sequence) {
            return Err(Ignored::Older);
        }
        let master_start = master.start().ok_or(Ignored::Incomplete)?;
        let id = ids.of(&start, came.zones());
        let is_there =
            id.is_some_and(|id| series.instance_within(id, parties.zone, steps).is_some());
        // It was there, and they took it out since.
        let is_known = |id| is_proved && proved.is_known((id, false), version(event)) == Some(true);
        if is_there || id.is_some_and(is_known) {
            continue;
        }
        is_changed = true;
        // Both the date and what is different about it: programs that know only one of the two see it too.
        if let Some(master) = &mut series.master {
            let original = if master_start.is_day() {
                CalendarTime::Day(start.date())
            } else {
                start.clone()
            };
            master.component.push(original.to_property("RDATE"));
            // When it was said counts only where what was known of that is not proved.
            if trust::is_marked(master) && is_proved {
                take_version(master, event);
            }
            master.set_sequence(event.sequence());
            trust::mark(master, sent_by);
            let mut change = keep_own(event, None);
            trust::mark(&mut change, sent_by);
            if is_proved {
                proved.set(None, version(master));
                if let Some(id) = id {
                    proved.set(Some((id, false)), version(event));
                }
            }
            change.component.remove("RRULE");
            change.component.set(original.to_property("RECURRENCE-ID"));
            series.changed.push(change);
        }
    }
    if !is_changed {
        return Err(Ignored::Known);
    }
    proved.write_into(&mut series, parties.zone);
    let claims = claims.all();
    Ok(Verdict::Update(Box::new(Update {
        asks: asks(&series, parties, &claims),
        is_named: is_named(&series, parties),
        // One more date is not the organiser's word about who acts for them.
        delegates: known.delegates.clone(),
        first_from: None,
        series,
        is_new: false,
        differences: Differences {
            time: true,
            ..Differences::default()
        },
        sent_by,
        claims,
    })))
}

fn cancelled(
    came: &Series,
    held: Option<&Known>,
    parties: &Parties<'_>,
    steps: &mut Steps,
) -> Result<Verdict, Ignored> {
    let sent_by = organizer_of(came, held, parties)?;
    let mut claims = Claims::default();
    trust::without_rights(&mut came.clone(), held, sent_by, &mut claims);
    let known = held.ok_or(Ignored::NotInCalendar)?;
    let held = &known.series;
    let ids = held.ids(parties.zone);
    let proved = Proved::of(held, parties.zone);
    let mut cancelled = Cancelled {
        series: held.clone(),
        problem: Ignored::Known,
        is_changed: false,
        by: sent_by,
        hidden: proved.hidden_in(held, parties.zone),
        proved,
    };
    if let Some(by) = &came.master {
        cancelled.take_all(by, held, &ids)?;
    }
    for by in &came.changed {
        let Some(occurrence) = by.occurrence() else {
            continue;
        };
        let Some(id) = ids.of(&occurrence.original, came.zones()) else {
            continue;
        };
        claims.add_time(came, &[Some(occurrence.original.clone())]);
        cancelled.take_one(by, (id, occurrence.and_later), (held, &ids), parties, steps)?;
    }
    let Cancelled {
        mut series,
        problem,
        is_changed,
        proved,
        ..
    } = cancelled;
    if !is_changed {
        return Err(problem);
    }
    proved.write_into(&mut series, parties.zone);
    Ok(Verdict::Update(Box::new(Update {
        is_named: is_named(&series, parties),
        series,
        is_new: false,
        differences: Differences {
            status: true,
            ..Differences::default()
        },
        sent_by,
        claims: claims.all(),
        delegates: known.delegates.clone(),
        first_from: None,
        asks: false,
    })))
}

/// A series the calendar has, with what was called off in it.
struct Cancelled {
    series: Series,
    /// Why nothing was changed, if nothing was.
    problem: Ignored,
    is_changed: bool,
    /// Who called it off.
    by: SentBy,
    /// What the organiser said last.
    proved: Proved,
    /// What they said of occurrences that something else stands for now.
    hidden: Vec<(Which, trust::Version)>,
}

impl Cancelled {
    fn is_proved(&self) -> bool {
        self.by != SentBy::SomebodyElse
    }

    /// Whether nothing is left to be called off: it is, and if the organiser says so, it was they who did it.
    fn is_done(&self, event: &Event) -> bool {
        event.status() == Status::Cancelled && !(self.is_proved() && trust::is_marked(event))
    }

    /// Whether it is not for `by` to call off what is said of `key`, or of the series: it stands for something the organiser
    /// said later, which would be called off with it.
    fn stands_for_later(&self, by: &Event, key: Option<Which>) -> bool {
        let is_part = |(id, _): Which| match key {
            None => true,
            Some((first, is_later)) => is_later && id >= first,
        };
        self.is_proved()
            && self.hidden.iter().any(|(which, said)| {
                Some(*which) != key && is_part(*which) && trust::is_later_than(*said, version(by))
            })
    }

    /// The version of `event` that counts for who calls it off. `None` when there is none.
    fn known(&self, ids: &Ids<'_>, event: &Event, from: &Series) -> Option<trust::Version> {
        match event.occurrence() {
            _ if !self.is_proved() => Some(version(event)),
            None => self.proved.get(None),
            // Where something else stands for it, all they said about that day counts.
            Some(_) if trust::is_marked(event) => {
                self.proved.last_about(change_key(ids, event, from)?)
            }
            Some(_) => self.proved.get(Some(change_key(ids, event, from)?)),
        }
    }

    fn take_all(&mut self, by: &Event, held: &Series, ids: &Ids<'_>) -> Result<(), Ignored> {
        let any = held.any().ok_or(Ignored::NotInCalendar)?;
        let known = match self.proved.get(None) {
            Some(whole) if self.is_proved() => Some(whole),
            _ => self.known(ids, any, held),
        };
        if known.is_some_and(|known| version(by) < known) {
            self.problem = Ignored::Older;
            return Ok(());
        }
        let mut series = self.series.clone();
        for event in series.events_mut() {
            let known = self.known(ids, event, held);
            // What was said later of one of them stays: the cancellation was overtaken.
            let is_overtaken = known.is_some_and(|known| trust::is_later_than(known, version(by)));
            let is_left = is_overtaken || self.stands_for_later(by, change_key(ids, event, held));
            if !is_left && !self.is_done(event) {
                self.is_changed = true;
                cancel(event, by, known, self.by);
            }
        }
        self.series = series;
        if self.is_changed && self.is_proved() {
            self.proved.set(None, version(by));
        }
        Ok(())
    }

    /// Why a cancellation of `key` is no news, by the version `event` has, which says what it is now.
    fn why_not(&self, by: &Event, key: Which, event: &Event) -> Option<Ignored> {
        let is_before =
            |(sequence, stamp): trust::Version| by.sequence() < sequence || by.stamp() < stamp;
        let is_before_all = |(sequence, _): trust::Version| by.sequence() < sequence;
        let is_old = if !self.is_proved() {
            match event.occurrence() {
                Some(_) => is_before(version(event)),
                None => is_before_all(version(event)),
            }
        } else if let Some(known) = self.proved.get(Some(key)) {
            // Said once more, it may be what a forged one undid.
            is_before(known)
                || self.proved.is_overtaken(key)
                    && self.proved.is_known(key, version(by)) == Some(true)
        } else {
            self.proved.around(key).is_some_and(is_before)
                || self.proved.get(None).is_some_and(is_before_all)
        };
        is_old.then_some(Ignored::Older)
    }

    fn take_one(
        &mut self,
        by: &Event,
        (id, and_later): Which,
        (held, ids): (&Series, &Ids<'_>),
        parties: &Parties<'_>,
        steps: &mut Steps,
    ) -> Result<(), Ignored> {
        let known = held.instance_within(id, parties.zone, steps);
        if known.is_none() && steps.are_used_up() {
            return Err(Ignored::TooMany);
        }
        let Some(event) = known.and_then(|known| held.event_of(known.source)) else {
            let first = if and_later {
                first_after(id, (held, ids), parties, steps)?
            } else {
                None
            };
            if let Some(first) = first {
                self.take_range(by, first, (held, ids), parties, steps);
            } else {
                self.problem = Ignored::NotInCalendar;
            }
            return Ok(());
        };
        if and_later {
            self.take_range(by, id, (held, ids), parties, steps);
            return Ok(());
        }
        if let Some(why) = self.why_not(by, (id, false), event) {
            self.problem = why;
            return Ok(());
        }
        if self.is_done(event) {
            return Ok(());
        }
        let is_proved = self.is_proved();
        if let Some(event) = self.series.change_within(id, parties.zone, steps) {
            self.is_changed = true;
            let known = if is_proved {
                self.proved.get(Some((id, false)))
            } else {
                Some(version(event))
            };
            cancel(event, by, known, self.by);
            if is_proved {
                self.proved.set(Some((id, false)), version(event));
            }
        }
        Ok(())
    }

    /// Calls off `id` and all later ones. What was said of one of them alone since stays.
    fn take_range(
        &mut self,
        by: &Event,
        id: InstanceId,
        (held, ids): (&Series, &Ids<'_>),
        parties: &Parties<'_>,
        steps: &mut Steps,
    ) {
        let key = (id, true);
        let there = Changes::of(ids, &held.changed, held);
        let alone = there.all.get(&(id, false)).copied();
        let itself = there.all.get(&key).copied();
        // What says what they are now: only where there is no series, it is the one that was changed by itself.
        let whole = itself.or_else(|| there.around(key));
        let Some(whole) = whole.or(held.master.as_ref()).or(alone) else {
            return;
        };
        let why = self
            .stands_for_later(by, Some(key))
            .then_some(Ignored::Older);
        if let Some(why) = why.or_else(|| self.why_not(by, key, whole)) {
            self.problem = why;
            return;
        }
        self.take_later(by, id, held, ids);
        if itself.is_some() || self.is_done(whole) {
            return;
        }
        // It is made from what all of them are, not from what is different about the first.
        let is_alone = |event: &Event| change_key(ids, event, held) == Some((id, false));
        let (alone, others) = std::mem::take(&mut self.series.changed)
            .into_iter()
            .partition(is_alone);
        self.series.changed = others;
        let alone: Vec<Event> = alone;
        let mut range = self
            .series
            .change_within(id, parties.zone, steps)
            .map(|event| event.clone());
        if range.is_some() {
            self.series.changed.pop();
        } else {
            // No rule has the first one.
            range = alone.first().cloned();
        }
        self.series.changed.extend(alone);
        let Some(mut range) = range else {
            return;
        };
        if let Some(property) = range.component.property("RECURRENCE-ID").cloned() {
            range.component.set(property.with("RANGE", "THISANDFUTURE"));
        }
        let known = if self.is_proved() {
            self.proved.get(Some(key))
        } else {
            Some(version(&range))
        };
        cancel(&mut range, by, known, self.by);
        if self.is_proved() {
            self.proved.set(Some(key), version(&range));
        }
        self.series.changed.push(range);
        self.is_changed = true;
    }

    /// What was changed from `id` on keeps its own version of everything, and would go on taking place.
    fn take_later(&mut self, by: &Event, id: InstanceId, held: &Series, ids: &Ids<'_>) {
        let mut changed = std::mem::take(&mut self.series.changed);
        for event in &mut changed {
            let Some(key) = change_key(ids, event, held).filter(|(other, _)| *other >= id) else {
                continue;
            };
            let known = self.known(ids, event, held);
            let is_newer = known
                .is_none_or(|(sequence, stamp)| by.sequence() >= sequence && by.stamp() >= stamp);
            let is_left = !is_newer || self.stands_for_later(by, Some(key));
            if !is_left && !self.is_done(event) {
                self.is_changed = true;
                cancel(event, by, known, self.by);
                if self.is_proved() {
                    self.proved.set(Some(key), version(event));
                }
            }
        }
        self.series.changed = changed;
    }
}

/// The first that the calendar has after `id`, which it does not have itself: the user was invited to single days of a series, or
/// that one was left out. What is said of `id` and all later ones is about those from there on.
fn first_after(
    id: InstanceId,
    (held, ids): (&Series, &Ids<'_>),
    parties: &Parties<'_>,
    steps: &mut Steps,
) -> Result<Option<InstanceId>, Ignored> {
    let changed = held.changed.iter();
    let changed = changed.filter_map(|event| change_id(ids, event, held));
    let changed = changed.filter(|other| *other > id).min();
    let planned = if held.master.is_some() {
        let next = held.after(id, parties.zone, steps);
        next.map_err(|_| Ignored::TooMany)?.map(|next| next.id)
    } else {
        None
    };
    Ok(changed.into_iter().chain(planned).min())
}

/// Calls `event` off, whose last version was `known`.
fn cancel(event: &mut Event, by: &Event, known: Option<trust::Version>, sent_by: SentBy) {
    event.set_status(Status::Cancelled);
    take_version(event, by);
    let known = known.map_or(0, |(sequence, _)| sequence);
    event.set_sequence(by.sequence().max(known));
    trust::mark(event, sent_by);
    let comment = by.comment();
    if !comment.is_empty() {
        event.component.set(Property::text("COMMENT", &comment));
    }
}

/// Gives `event` the version of `by`.
fn take_version(event: &mut Event, by: &Event) {
    event.set_sequence(by.sequence());
    if let Some(stamp) = by.component.property("DTSTAMP") {
        event.component.set(stamp.clone());
    }
}

/// Writes an answer into the organiser's own series.
fn write_answer(
    series: &mut Series,
    from: &FromAttendee,
    stamp: Option<Timestamp>,
    zone: &TimeZone,
    steps: &mut Steps,
) -> Result<(), Ignored> {
    let about = match from.occurrence {
        Some(id) => series
            .instance_within(id, zone, steps)
            .and_then(|found| series.event_of(found.source)),
        None => series.master.as_ref(),
    };
    let about = about.ok_or(Ignored::NotInCalendar)?;
    // What was said of all of them is there for this one too, and may be from the same mail: "yes, but not on the 16th".
    let is_itself = match about.occurrence() {
        Some(which) => !which.and_later,
        None => from.occurrence.is_none(),
    };
    let key = from.who.address.key();
    let stamp = stamp.map(|stamp| CalendarTime::from_moment(stamp).value());
    let known = about
        .component
        .all("ATTENDEE")
        .find(|property| Attendee::read(property).address.key() == key);
    let before = known.and_then(|property| property.parameter(ANSWERED));
    // When they last answered themselves, if somebody else did since.
    let own = known.and_then(|property| property.parameter(trust::UNPROVED));
    let own = own.map(|own| Some(own).filter(|own| own != trust::NONE));
    let is_proved = from.sent_by != SentBy::SomebodyElse;
    let newest = match &own {
        Some(own) if is_proved => own.as_ref(),
        _ => before.as_ref(),
    };
    // Written like this, the later is the greater.
    if let (Some(before), Some(stamp)) = (newest, &stamp) {
        if stamp < before {
            return Err(Ignored::Older);
        }
        if stamp == before && is_itself {
            return Err(Ignored::Known);
        }
    }
    let event = match from.occurrence {
        Some(id) => series
            .change_within(id, zone, steps)
            .ok_or(Ignored::NotInCalendar)?,
        None => series.master.as_mut().ok_or(Ignored::NotInCalendar)?,
    };
    let mut people = event.attendees();
    if let Some(person) = people.iter_mut().find(|person| person.address.key() == key) {
        person.answer = from.who.answer;
        person.asks &= from.who.answer == Answer::NeedsAction;
        person.comment.clone_from(&from.comment);
        // Who comes instead of them only they can say; what is known of it stays as long as they don't.
        if from.sent_by != SentBy::SomebodyElse {
            person.delegated_to.clone_from(&from.who.delegated_to);
        }
    } else {
        // Who was not invited. Only that they come is theirs to say.
        let mut person = Attendee::new(from.who.address.clone(), &from.who.name);
        person.answer = from.who.answer;
        person.asks = false;
        person.comment.clone_from(&from.comment);
        person.delegated_from.clone_from(&from.instead_of);
        people.push(person);
    }
    let own = own
        .unwrap_or(before)
        .unwrap_or_else(|| trust::NONE.to_owned());
    event.set_attendees(&people);
    for property in event.component.properties_mut() {
        if property.is("ATTENDEE") && Attendee::read(property).address.key() == key {
            property.set_parameter(ANSWERED, stamp.as_deref());
            let own = (!is_proved).then_some(own.as_str());
            property.set_parameter(trust::UNPROVED, own);
        }
    }
    Ok(())
}

impl Calendar {
    /// Says of an answer, a proposal or a question of somebody invited that `sender` sends it for them: the mail goes out from
    /// another address than the one that was invited. It does nothing to any other message, nor when both are the same.
    pub fn set_answer_sent_by(&mut self, sender: &Address) {
        let of_attendee = [Method::Reply, Method::Counter, Method::Refresh];
        let method = self.method().and_then(Method::parse);
        if !method.is_some_and(|method| of_attendee.contains(&method)) {
            return;
        }
        for event in self.series.iter_mut().flat_map(Series::events_mut) {
            for property in event.component.properties_mut() {
                if property.is("ATTENDEE") && !Attendee::read(property).address.is_same(sender) {
                    property.set_parameter("SENT-BY", Some(sender.as_str()));
                }
            }
        }
    }
}

impl Series {
    /// Puts the user among those invited when none of their addresses `mine` is there: the invitation came by a list, or
    /// somebody passed it on. Then it can be answered as `who`, and the organiser decides whether they are let in (RFC 5546
    /// 3.2.2.6). `false`, and nothing is changed, when they are invited, even to one occurrence alone, or organise it.
    pub fn let_in(&mut self, mine: &[Address], who: &Address, name: &str) -> bool {
        let is_mine = |address: &Address| {
            address.is_same(who) || mine.iter().any(|mine| mine.is_same(address))
        };
        let is_in = |event: &Event| {
            let organizes = event.organizer().is_some_and(|one| is_mine(&one.address));
            organizes || event.attendees().iter().any(|one| is_mine(&one.address))
        };
        if self.events().any(is_in) {
            return false;
        }
        for event in self.events_mut() {
            let mut people = event.attendees();
            people.push(Attendee::new(who.clone(), name));
            event.set_attendees(&people);
        }
        true
    }

    /// This series as `who` may see it, who is invited to it as a whole: without the occurrences they are not invited to. `None` when
    /// they are left out of all later ones at once, which can't be said to them this way.
    #[must_use]
    pub fn seen_by(&self, who: &Address, own: &TimeZone) -> Option<Self> {
        let mut seen = self.clone();
        if self.master.is_none() {
            return Some(seen);
        }
        for event in self.changed.iter().filter(|event| !is_invited(event, who)) {
            let which = event.occurrence();
            if which.as_ref().is_some_and(|which| which.and_later) {
                return None;
            }
            let id = which.and_then(|which| self.id_of(&which.original, own));
            if let Some(id) = id {
                seen.leave_out(id, own);
            }
        }
        // Whatever could or could not be left out by its day: nothing of the others stays.
        seen.changed.retain(|event| is_invited(event, who));
        Some(seen)
    }

    /// The invitation to everybody in it, or the news of a change. Of the event it has what others may see, and nothing else.
    /// Guests who are not invited to every occurrence get that of [`Series::seen_by`].
    #[must_use]
    pub fn to_request(&self, now: Timestamp) -> Calendar {
        let mut series = self.clone();
        for event in series.events_mut() {
            prepare(event, now);
        }
        message(&series, Method::Request)
    }

    /// The same for one occurrence alone, with its `RECURRENCE-ID`: only that one is news, or somebody is invited to no other and
    /// must not see the rest. `None` when there is no such occurrence.
    #[must_use]
    pub fn to_request_for(
        &self,
        id: InstanceId,
        now: Timestamp,
        own: &TimeZone,
    ) -> Option<Calendar> {
        let event = self.about(Some(id), own)?;
        Some(self.of_event(event).to_request(now))
    }

    /// The cancellation of the whole, or of one occurrence, to those of `people` who are uninvited, or to all when
    /// it is empty. It is newer than anything sent before. `None` when there is no such occurrence.
    #[must_use]
    pub fn to_cancellation(
        &self,
        id: Option<InstanceId>,
        people: &[Address],
        comment: &str,
        now: Timestamp,
        own: &TimeZone,
    ) -> Option<Calendar> {
        let sequence = self.events().map(Event::sequence).max()?.saturating_add(1);
        let mut event = self.about(id, own)?;
        reduce(&mut event);
        event.set_sequence(sequence);
        prepare(&mut event, now);
        if !people.is_empty() {
            let mut left = event.attendees();
            left.retain(|person| people.iter().any(|gone| gone.is_same(&person.address)));
            event.set_attendees(&left);
        }
        // The meeting itself goes on without them.
        if people.is_empty() {
            event.set_status(Status::Cancelled);
        }
        set_comment(&mut event, comment);
        Some(message(&self.of_event(event), Method::Cancel))
    }

    /// The user's answer to an invitation, for the whole or for one occurrence. `None` when `me` is not
    /// invited, or there is no such occurrence.
    #[must_use]
    pub fn to_answer(
        &self,
        id: Option<InstanceId>,
        me: &Address,
        answer: Answer,
        comment: &str,
        now: Timestamp,
        own: &TimeZone,
    ) -> Option<Calendar> {
        let mut event = self.answer_event(id, me, answer, comment, now, own)?;
        event
            .component
            .push(Property::raw("REQUEST-STATUS", "2.0;Success"));
        Some(message(&self.of_event(event), Method::Reply))
    }

    /// Asks the organiser to send the invitation again. `None` as in [`Series::to_answer`].
    #[must_use]
    pub fn to_refresh(
        &self,
        id: Option<InstanceId>,
        me: &Address,
        now: Timestamp,
        own: &TimeZone,
    ) -> Option<Calendar> {
        let mut event = self.about(id, own)?;
        reduce(&mut event);
        prepare(&mut event, now);
        only(&mut event, me)?;
        Some(message(&self.of_event(event), Method::Refresh))
    }

    /// Another time the user proposes to the organiser, with a maybe or a no. `None` as in [`Series::to_answer`], and with
    /// any other answer: a yes is one to the time the meeting has.
    #[must_use]
    #[allow(clippy::too_many_arguments, reason = "an answer and a time")]
    pub fn to_proposal(
        &self,
        id: Option<InstanceId>,
        me: &Address,
        answer: Answer,
        (start, end): (&CalendarTime, &CalendarTime),
        comment: &str,
        now: Timestamp,
        own: &TimeZone,
    ) -> Option<Calendar> {
        if !matches!(answer, Answer::Tentative | Answer::Declined) {
            return None;
        }
        let mut event = self.answer_event(id, me, answer, comment, now, own)?;
        event.set_time(start, end);
        Some(message(&self.of_event(event), Method::Counter))
    }

    /// "Not at that time", from the organiser to `who` proposed it.
    #[must_use]
    pub fn to_declined_proposal(
        &self,
        id: Option<InstanceId>,
        who: &Address,
        comment: &str,
        now: Timestamp,
        own: &TimeZone,
    ) -> Option<Calendar> {
        let mut event = self.about(id, own)?;
        reduce(&mut event);
        prepare(&mut event, now);
        only(&mut event, who)?;
        set_comment(&mut event, comment);
        Some(message(&self.of_event(event), Method::DeclineCounter))
    }

    fn answer_event(
        &self,
        id: Option<InstanceId>,
        me: &Address,
        answer: Answer,
        comment: &str,
        now: Timestamp,
        own: &TimeZone,
    ) -> Option<Event> {
        let mut event = self.about(id, own)?;
        reduce(&mut event);
        prepare(&mut event, now);
        only(&mut event, me)?;
        event.set_answer(me, answer);
        // Who answered for the user before, or passed it on to them, does not do so now.
        for property in event.component.properties_mut() {
            if property.is("ATTENDEE") {
                property.set_parameter("SENT-BY", None);
            }
        }
        set_comment(&mut event, comment);
        Some(event)
    }

    /// The event for the whole, or what is said of one occurrence, with its `RECURRENCE-ID` and its own time, also where nothing
    /// is different about it. `None` when there is no such occurrence.
    #[must_use]
    pub fn about(&self, id: Option<InstanceId>, own: &TimeZone) -> Option<Event> {
        match id {
            None => self.any().cloned(),
            Some(id) => self.clone().change(id, own).cloned(),
        }
    }

    fn of_event(&self, event: Event) -> Self {
        let is_change = event.occurrence().is_some();
        let (master, changed) = if is_change {
            (None, vec![event])
        } else {
            (Some(event), Vec::new())
        };
        Self {
            shell: std::sync::Arc::clone(&self.shell),
            master,
            changed,
        }
    }
}

fn message(series: &Series, method: Method) -> Calendar {
    let mut calendar = series.to_calendar();
    calendar.keep_only_zones(outside::keep_the_clock);
    for event in calendar.series.iter_mut().flat_map(Series::events_mut) {
        outside::keep_what_is_seen(&mut event.component, method);
    }
    calendar.set_method(Some(method.name()));
    calendar
}

/// What goes out says when it was said.
fn prepare(event: &mut Event, now: Timestamp) {
    let now = CalendarTime::from_moment(now).value();
    event.component.set(Property::raw("DTSTAMP", now));
}

/// Leaves what an answer or a cancellation needs (RFC 5546 3.2.3, 3.2.5): not the text, the files or the user's own.
fn reduce(event: &mut Event) {
    const NEEDED: [&str; 13] = [
        "UID",
        "SEQUENCE",
        "DTSTAMP",
        "RECURRENCE-ID",
        "DTSTART",
        "DTEND",
        "DURATION",
        "RRULE",
        "SUMMARY",
        "LOCATION",
        "ORGANIZER",
        "ATTENDEE",
        "STATUS",
    ];
    event
        .component
        .properties_mut()
        .retain(|property| NEEDED.iter().any(|name| property.is(name)));
    event.component.components_mut().clear();
}

/// Leaves only `who` of the people. `None` when they are not among them.
fn only(event: &mut Event, who: &Address) -> Option<()> {
    let mut people = event.attendees();
    people.retain(|person| person.address.is_same(who));
    people.truncate(1);
    event.set_attendees(&people);
    (!people.is_empty()).then_some(())
}

fn set_comment(event: &mut Event, comment: &str) {
    event.component.remove("COMMENT");
    if !comment.trim().is_empty() {
        event.component.push(Property::text("COMMENT", comment));
    }
}
