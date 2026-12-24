//! An invitation that came by mail, where nobody but my-mail judges it: at a mail server and at Gmail (DESIGN §3.1,
//! "Invitations my-mail judges by itself").
//!
//! The mail's own calendar text is kept, not what it was found to mean: that depends on the calendar of the moment, and is
//! worked out each time the mail is shown. **Nothing here changes a calendar or sends anything**, and everything in the text
//! is a stranger's.
//!
//! What a card may claim depends on whether anybody looked into the calendar ([`Held`]). As long as nobody does, it says
//! nothing about it: neither that a meeting is there, nor that it is not.

use jiff::civil::Date;
use jiff::tz::TimeZone;
use my_mail_compose::MessageIdHeader;
use my_mail_ical::{
    Address, Answer as Said, CalendarTime, Event, Ignored, InMail, Known, Message, Method, Parties,
    SentBy, Series, Status, Unlike, Update, Verdict,
};
use my_mail_model::{ClaimedAddress, DisplayName, FolderRole, Mailbox as Person, Subject};
use my_mail_provider::sender_check::SenderCheck;
use my_mail_provider::{Body, MailInvitation};
use my_mail_store::{AttachmentRecord, MessageToRead};
use serde::{Deserialize, Serialize};

use super::{Answer, FromMail, Meeting, State, Time};
use crate::reading::sender::name_claims;
use crate::reading::view::InvitationNote;

/// The calendar texts of a mail as they are kept beside its body, and what the mail said of itself.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::reading) struct ByMail {
    /// Each with the method its part names.
    parts: Vec<(String, String)>,
    sender: Sender,
    /// The `Message-ID` of the mail, for an answer.
    id: Option<String>,
    /// Its `References`.
    references: Vec<String>,
}

/// What the message itself proves of who sent it ([`SenderCheck`]).
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Sender {
    Checked,
    Unknown,
    Failed,
}

/// Its form in the store, which no other kind of kept invitation reads as.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kept {
    ByMail(ByMail),
}

/// What a mail comes to.
#[derive(PartialEq, Eq)]
pub(in crate::reading) enum Found {
    /// No card: it is no invitation, or the mail says all there is to say.
    Nothing,
    /// So many different ones, which have no card.
    Several(usize),
    Card(Meeting),
}

/// Who reads the mail, and where.
pub(in crate::reading) struct Reading {
    /// The addresses of the account that received it, and of no other: from one's work to one's private address is an
    /// invitation too.
    me: Vec<Address>,
    /// Who the mail is from, if it says one.
    from: Option<Person>,
    subject: Subject,
    /// A click in junk tells the sender that the address lives, and what was deleted is over.
    is_thrown_away: bool,
    zone: TimeZone,
}

impl Reading {
    /// A mail as the store has it.
    pub(in crate::reading) fn of(read: &MessageToRead) -> Self {
        Self {
            me: read.own.iter().map(|own| Address::mailbox(own)).collect(),
            from: read.message.from.clone(),
            subject: read.message.subject.clone(),
            is_thrown_away: matches!(read.role, FolderRole::JunkEmail | FolderRole::DeletedItems),
            zone: TimeZone::system(),
        }
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "an answer, which waits for the outbox (`reply`)")
    )]
    pub(super) fn own(&self) -> &[Address] {
        &self.me
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "an answer, which waits for the outbox (`reply`)")
    )]
    pub(super) const fn zone(&self) -> &TimeZone {
        &self.zone
    }

    fn is_me(&self, address: &Address) -> bool {
        self.me.iter().any(|mine| mine.is_same(address))
    }
}

/// What the account's calendars have under the name of the meeting.
#[derive(Clone, Copy)]
pub(in crate::reading) enum Held<'a> {
    /// Nobody looked.
    NotAsked,
    /// They don't have it.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the calendars' store, which is merged after this")
    )]
    NotThere,
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the calendars' store, which is merged after this")
    )]
    There(&'a Known),
}

impl<'a> Held<'a> {
    const fn known(self) -> Option<&'a Known> {
        match self {
            Self::There(known) => Some(known),
            Self::NotAsked | Self::NotThere => None,
        }
    }
}

/// The files of `invitation` when it has several different ones: the bar above the text says that they are below.
pub(in crate::reading) fn files(invitation: &MailInvitation) -> Vec<AttachmentRecord> {
    let parts = invitation.parts.iter();
    let texts = parts
        .clone()
        .map(|part| (part.method.as_str(), part.text.as_bytes()));
    if !matches!(Message::of_mail(texts), InMail::Several(_)) {
        return Vec::new();
    }
    parts
        .map(|part| AttachmentRecord {
            is_inline: false,
            ..part.file.clone()
        })
        .collect()
}

impl ByMail {
    /// What there is to keep of a body that was read.
    pub(in crate::reading) fn of(body: &Body) -> Option<Self> {
        let invitation = body.invitation.as_ref()?;
        let names = body.names.as_ref();
        let texts = invitation.parts.iter();
        (!invitation.parts.is_empty()).then(|| Self {
            parts: texts
                .map(|part| (part.method.clone(), part.text.clone()))
                .collect(),
            sender: match invitation.sender {
                SenderCheck::Checked => Sender::Checked,
                SenderCheck::Unknown => Sender::Unknown,
                SenderCheck::Failed => Sender::Failed,
            },
            id: names.and_then(|names| Some(names.internet_id.as_ref()?.as_str().to_owned())),
            references: names
                .map(|names| {
                    let ids = names.references.iter();
                    ids.map(|id| id.as_str().to_owned()).collect()
                })
                .unwrap_or_default(),
        })
    }

    /// What [`write`](Self::write) wrote; `None` for anything else.
    pub(in crate::reading) fn read(kept: &str) -> Option<Self> {
        let Kept::ByMail(mail) = serde_json::from_str(kept).ok()?;
        Some(mail)
    }

    pub(in crate::reading) fn write(self) -> Option<String> {
        serde_json::to_string(&Kept::ByMail(self)).ok()
    }

    /// The `Message-ID` and the references of the mail, as an answer names them.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "an answer, which waits for the outbox (`reply`)")
    )]
    pub(super) fn names(&self) -> (Option<MessageIdHeader>, Vec<MessageIdHeader>) {
        let read = |id: &String| format!("<{id}>").parse().ok();
        (
            self.id.as_ref().and_then(read),
            self.references.iter().filter_map(read).collect(),
        )
    }

    /// The one message in it.
    pub(super) fn message(&self) -> InMail {
        let parts = self.parts.iter();
        Message::of_mail(parts.map(|(method, text)| (method.as_str(), text.as_bytes())))
    }

    /// What the mail comes to for whoever reads it. It takes time in proportion to the text: call it on a blocking thread.
    pub(in crate::reading) fn judge(&self, reading: &Reading, held: Held<'_>) -> Found {
        match self.message() {
            InMail::Nothing => Found::Nothing,
            InMail::Several(count) => Found::Several(count),
            InMail::One(message) => Judging::new(self, reading, held, &message)
                .and_then(Judging::card)
                .map_or(Found::Nothing, Found::Card),
        }
    }
}

/// One message, while it is judged.
struct Judging<'a> {
    reading: &'a Reading,
    held: Held<'a>,
    message: &'a Message,
    series: &'a Series,
    /// What it is about: the whole meeting, or the first of its days that it names.
    event: &'a Event,
    sender: SenderCheck,
    /// The address in `From`; one that is nobody's when there is none.
    from: Address,
}

impl<'a> Judging<'a> {
    fn new(
        mail: &ByMail,
        reading: &'a Reading,
        held: Held<'a>,
        message: &'a Message,
    ) -> Option<Self> {
        let series = message.calendar.series.first()?;
        let from = reading.from.as_ref();
        let sender = match (mail.sender, from) {
            // The name beside the address shows another one.
            (_, Some(from)) if name_claims(from).is_some() => SenderCheck::Failed,
            (Sender::Failed, _) | (_, None) => SenderCheck::Failed,
            (Sender::Checked, _) => SenderCheck::Checked,
            (Sender::Unknown, _) => SenderCheck::Unknown,
        };
        Some(Self {
            reading,
            held,
            message,
            series,
            event: series.any()?,
            sender,
            from: Address::mailbox(from.map_or("", |from| from.address.as_str())),
        })
    }

    fn verdict(&self) -> Option<Verdict> {
        let known = self.held.known();
        self.message
            .judge(self.parties(), |_| known.cloned())
            .next()
    }

    fn parties(&self) -> Parties<'_> {
        Parties {
            me: &self.reading.me,
            from: &self.from,
            zone: &self.reading.zone,
        }
    }

    fn card(self) -> Option<Meeting> {
        let is_new = matches!(self.held, Held::NotThere | Held::NotAsked);
        match self.verdict()? {
            Verdict::Update(update) => Some(self.organisers_word(&update)),
            Verdict::Proposed { by, start, end } => {
                Some(self.proposal(&by.who.address, &by.who.name, by.who.answer, &start, &end))
            }
            // The mail says all of it. Writing a guest's answer into the meeting waits for the calendars' store.
            Verdict::Answered { .. }
            | Verdict::ProposalDeclined { .. }
            | Verdict::AskedAgain(_) => None,
            Verdict::Ignore(why) => match why {
                Ignored::Older => Some(self.bare(State::OutOfDate)),
                Ignored::Known => self.known(),
                Ignored::Own if matches!(self.held, Held::NotThere) => {
                    Some(self.bare(State::NotInCalendar))
                }
                Ignored::Own => Some(self.bare(State::Own)),
                Ignored::NotTheOrganizer => self.of_another_organiser(),
                Ignored::NotInCalendar if is_new => self.of_no_known_meeting(),
                _ => None,
            },
        }
    }

    /// A card that says what it is and nothing more.
    fn bare(&self, state: State) -> Meeting {
        let title = Subject::new(&self.event.summary());
        let title = if title.as_str().is_empty() {
            self.reading.subject.as_str().to_owned()
        } else {
            title.as_str().to_owned()
        };
        Meeting {
            state,
            title,
            time: self.time_of(self.series, self.event),
            repeats: self.series.repeats(),
            // One line, however it was written.
            location: Subject::new(&self.event.location()).as_str().to_owned(),
            event: None,
            answer: None,
            asks_answer: false,
            takes_proposals: false,
            proposed: None,
            instead_of: None,
            from_mail: Some(FromMail::default()),
        }
    }

    /// An invitation, a change or a cancellation of whoever holds the meeting, as far as the mail says.
    fn organisers_word(&self, update: &Update) -> Meeting {
        let is_cancelled = self.is_cancellation();
        let state = if is_cancelled {
            State::Cancelled
        } else {
            State::Open
        };
        let mut card = self.bare(state);
        let is_there = !update.is_new;
        let unlike = self.show_differences(&mut card);
        // Anybody can invite, so it is no matter who passed on a first invitation. To call a meeting off is its holder's.
        let is_from_another = (is_there || is_cancelled) && update.sent_by == SentBy::SomebodyElse;
        if self.doubt(&mut card, is_from_another) {
            return card;
        }
        if is_there {
            card.answer = self.answer_to_this(&update.series);
        }
        if is_cancelled || unlike.is_any() {
            self.say_who_says_so(&mut card);
        }
        if !is_cancelled {
            self.ask(&mut card);
        }
        card
    }

    /// The version the calendar has already, going by its numbers. These are a stranger's words too: only what reads the same is
    /// the same, and anything else is a change like any other.
    fn known(&self) -> Option<Meeting> {
        let is_cancelled = match self.message.method {
            Method::Cancel => true,
            Method::Request | Method::Publish | Method::Add => self.is_cancellation(),
            // A guest's answer that was taken already: the mail says all of it.
            _ => return None,
        };
        let mut card = self.bare(if is_cancelled {
            State::Cancelled
        } else {
            State::Open
        });
        let unlike = self.show_differences(&mut card);
        let known = self.held.known()?;
        let is_from_another =
            unlike.is_any() && self.message.sent_by(known, &self.parties()) == SentBy::SomebodyElse;
        if self.doubt(&mut card, is_from_another) {
            return Some(card);
        }
        card.answer = self.answer_to_this(&known.series);
        if unlike.is_any() {
            self.say_who_says_so(&mut card);
        }
        if !is_cancelled {
            self.ask(&mut card);
        }
        Some(card)
    }

    /// Puts what the calendar has beside what the mail says differently.
    fn show_differences(&self, card: &mut Meeting) -> Unlike {
        let Some(known) = self.held.known() else {
            return Unlike::default();
        };
        card.instead_of = self.other_time_there(card.time);
        let unlike = self.message.unlike(&known.series, &self.reading.zone);
        let Some(there) = self.about_in(&known.series) else {
            return unlike;
        };
        let one_line = |text: &str| Subject::new(text);
        let (title, location) = (one_line(&there.summary()), one_line(&there.location()));
        let title = (unlike.summary && title != one_line(&self.event.summary())).then_some(title);
        let location = (unlike.place && location.as_str() != card.location)
            .then(|| location.as_str().to_owned());
        if title.is_some() || location.is_some() || unlike.repetition {
            let note = InvitationNote::InCalendar {
                title,
                location,
                repeats_otherwise: unlike.repetition,
            };
            add_note(card, note);
        }
        unlike
    }

    /// A change or a cancellation is the word of whoever wrote the mail, unless its sender is proven.
    fn say_who_says_so(&self, card: &mut Meeting) {
        if self.sender == SenderCheck::Unknown {
            let note = InvitationNote::SenderUncertain {
                organiser: self.organiser(),
                is_there: self.is_there(),
            };
            add_note(card, note);
        }
    }

    /// Something else in the calendar has the same name and is held by somebody else.
    fn of_another_organiser(&self) -> Option<Meeting> {
        let theirs = self.held.known()?.series.any()?;
        match self.message.method {
            Method::Request => {}
            // It speaks for a meeting that isn't its sender's.
            Method::Cancel | Method::Add if self.is_of_the_organiser() => {
                let mut card = self.bare(State::Open);
                self.doubt(&mut card, true);
                return Some(card);
            }
            _ => return None,
        }
        let mut card = self.bare(State::Open);
        if !self.doubt(&mut card, false) {
            let note = InvitationNote::OtherMeetingThere {
                title: Subject::new(&theirs.summary()),
                organiser: organiser_of(theirs),
            };
            add_note(&mut card, note);
            self.ask(&mut card);
        }
        Some(card)
    }

    /// A cancellation or an answer about a meeting that isn't there, as far as anybody knows.
    fn of_no_known_meeting(&self) -> Option<Meeting> {
        match self.message.method {
            _ if matches!(self.held, Held::NotThere) => Some(self.bare(State::NotInCalendar)),
            Method::Cancel => {
                let mut card = self.bare(State::Cancelled);
                let organiser = self.event.organizer();
                let is_theirs = organiser.is_some_and(|one| one.address.is_same(&self.from));
                if !self.doubt(&mut card, !is_theirs) {
                    self.say_who_says_so(&mut card);
                }
                Some(card)
            }
            Method::Counter => {
                let organiser = self.event.organizer()?;
                let [guest] = &self.event.attendees()[..] else {
                    return None;
                };
                let (start, end) = self.event.start().zip(self.event.end())?;
                self.reading
                    .is_me(&organiser.address)
                    .then(|| self.proposal(&guest.address, &guest.name, guest.answer, &start, &end))
            }
            _ => None,
        }
    }

    /// Another time a guest proposes for the user's own meeting.
    fn proposal(
        &self,
        guest: &Address,
        name: &str,
        answer: Said,
        start: &CalendarTime,
        end: &CalendarTime,
    ) -> Meeting {
        let mut card = self.bare(State::Proposal);
        card.time = self.time_between(self.series, start, end);
        card.repeats = false;
        card.instead_of = self.other_time_there(card.time);
        card.answer = match answer {
            Said::Declined => Some(Answer::Declined),
            _ => Some(Answer::Tentative),
        };
        if self.sender == SenderCheck::Failed {
            let person = Some(person(guest, name));
            add_note(
                &mut card,
                InvitationNote::SenderFailed {
                    person,
                    is_there: self.is_there(),
                },
            );
        } else if !guest.is_same(&self.from) {
            add_note(&mut card, self.not_theirs(Some(person(guest, name))));
        }
        card
    }

    /// Takes everything back that the mail may not say, and names the reason. `false` when there is none.
    fn doubt(&self, card: &mut Meeting, is_from_another: bool) -> bool {
        let note = if self.sender == SenderCheck::Failed {
            InvitationNote::SenderFailed {
                person: self.organiser(),
                is_there: self.is_there(),
            }
        } else if is_from_another {
            self.not_theirs(self.organiser())
        } else {
            return false;
        };
        // "This meeting was cancelled" is a stranger's claim.
        card.state = State::Open;
        add_note(card, note);
        true
    }

    fn not_theirs(&self, person: Option<Person>) -> InvitationNote {
        InvitationNote::FromSomebodyElse {
            person,
            from: self.reading.from.clone(),
            is_cancellation: self.is_cancellation(),
            is_there: self.is_there(),
        }
    }

    /// Whether the user can answer, and how.
    fn ask(&self, card: &mut Meeting) {
        let organiser = self.event.organizer();
        if organiser.is_none_or(|one| one.address.email().is_none()) {
            add_note(card, InvitationNote::OrganiserUnreachable);
            return;
        }
        let people = self.event.attendees();
        let mine = people.iter().find(|one| self.reading.is_me(&one.address));
        let is_asked = if let Some(mine) = mine {
            // Whoever says that the user has answered already does not ask, and did all the same.
            mine.asks || mine.answer != Said::NeedsAction
        } else {
            // They are invited to another day of it and not to this.
            let mut others = self.series.events().flat_map(Event::attendees);
            if others.any(|one| self.reading.is_me(&one.address)) {
                return;
            }
            add_note(card, InvitationNote::NotNamed);
            true
        };
        card.asks_answer = is_asked && !self.reading.is_thrown_away;
        // No program has proposals for a series or a day of one.
        card.takes_proposals = card.asks_answer
            && self.event.takes_proposals()
            && matches!(card.time, Some(Time::Timed { .. }))
            && !card.repeats
            && self.event.occurrence().is_none();
    }

    /// Some programs call a meeting off with an invitation that says so.
    fn is_cancellation(&self) -> bool {
        self.message.method == Method::Cancel || self.event.status() == Status::Cancelled
    }

    fn is_there(&self) -> bool {
        self.held.known().is_some()
    }

    /// Whoever holds the meeting: by the calendar if it knows, else as the mail says.
    fn organiser(&self) -> Option<Person> {
        let there = self.held.known().and_then(|known| known.series.any());
        there
            .and_then(organiser_of)
            .or_else(|| organiser_of(self.event))
    }

    /// Whether the mail names the same organiser as the calendar, or none.
    fn is_of_the_organiser(&self) -> bool {
        let there = self.held.known().and_then(|known| known.series.any());
        let theirs = there.and_then(Event::organizer);
        let said = self.event.organizer();
        match (said, theirs) {
            (Some(said), Some(theirs)) => said.address.is_same(&theirs.address),
            (None, _) => true,
            (Some(_), None) => false,
        }
    }

    /// What the user answered, by their own calendar `series`, if that has what the card shows: an answer is one to a time and
    /// a meeting. A mail that says it proves nothing.
    fn answer_to_this(&self, series: &Series) -> Option<Answer> {
        if self.message.unlike(series, &self.reading.zone).is_any() {
            return None;
        }
        let event = self.about_in(series)?;
        let people = event.attendees();
        let mine = people.iter().find(|one| self.reading.is_me(&one.address))?;
        match mine.answer {
            Said::Accepted => Some(Answer::Accepted),
            Said::Tentative => Some(Answer::Tentative),
            Said::Declined => Some(Answer::Declined),
            _ => None,
        }
    }

    /// What `series` of the calendar has of what the card shows.
    fn about_in(&self, series: &Series) -> Option<Event> {
        let which = match self.event.occurrence() {
            Some(which) => Some(which.original),
            // One more date is named by when it is.
            None if self.message.method == Method::Add => Some(self.event.start()?),
            None => None,
        };
        let id = match which {
            Some(which) => {
                // The names of the zones a file describes itself mean something in that file only.
                let which = match which {
                    CalendarTime::Zoned(..) => CalendarTime::from_moment(
                        self.series.zones().moment(&which, &self.reading.zone)?,
                    ),
                    _ => which,
                };
                Some(series.id_of(&which, &self.reading.zone)?)
            }
            None => None,
        };
        series.about(id, &self.reading.zone)
    }

    /// The time the calendar has, when `said` is another.
    fn other_time_there(&self, said: Option<Time>) -> Option<Time> {
        let series = &self.held.known()?.series;
        let there = self.about_in(series)?;
        self.time_of(series, &there)
            .filter(|there| said.is_some_and(|said| said != *there))
    }

    fn time_of(&self, series: &Series, event: &Event) -> Option<Time> {
        let (start, end) = event.start().zip(event.end())?;
        self.time_between(series, &start, &end)
    }

    fn time_between(
        &self,
        series: &Series,
        start: &CalendarTime,
        end: &CalendarTime,
    ) -> Option<Time> {
        if start.is_day() {
            return Some(Time::Days {
                first: epoch_days(start.date())?,
                until: epoch_days(end.date())?,
            });
        }
        let moment = |time| series.zones().moment(time, &self.reading.zone);
        Some(Time::Timed {
            start: moment(start)?.as_millisecond(),
            end: moment(end)?.as_millisecond(),
        })
    }
}

fn add_note(card: &mut Meeting, note: InvitationNote) {
    let mail = card.from_mail.get_or_insert_with(FromMail::default);
    mail.notes.push(note);
}

fn epoch_days(date: Date) -> Option<i64> {
    let since = Date::constant(1970, 1, 1).until(date).ok()?;
    Some(since.get_days().into())
}

fn organiser_of(event: &Event) -> Option<Person> {
    let organiser = event.organizer()?;
    organiser.address.email()?;
    Some(person(&organiser.address, &organiser.name))
}

fn person(address: &Address, name: &str) -> Person {
    let written = address.email();
    Person {
        name: DisplayName::new(name),
        address: ClaimedAddress::new(written.as_deref().unwrap_or(address.as_str())),
    }
}

#[cfg(test)]
mod tests;
