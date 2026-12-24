//! The mails about meetings, where my-mail tells people and not their calendar server (RFC 6047): the answer to an invitation,
//! and what an organiser sends.
//!
//! This crate owns
//! - who gets which mail: [`Answering`] for somebody invited, [`Organiser`] for whoever holds the meeting;
//! - their words, all of them in `words.rs` and nowhere else;
//! - what a calendar's outcome means for them ([`after_calendar`]).
//!
//! It knows no network, no files and no database, and sends nothing. **It decides nothing for the user either**: an answer is
//! made because they clicked, and whoever calls says so.
//!
//! A mail goes to the address in `ORGANIZER`, never to `From` or `Reply-To` of the invitation: a forged one gets at most one answer,
//! at the one address it names.
//!
//! No type shows a name, an address or text in its `Debug` output.

mod answer;
mod order;
mod organiser;
mod times;
mod words;

use std::fmt;

use my_mail_compose::{Recipient, RecipientList, ThreadHeaders};
use my_mail_ical::{Address, Calendar, Method};
use my_mail_mime::{CalendarPart, Outgoing, PlainText, Seed, SentTime};
use my_mail_model::Subject;
use sha2::{Digest, Sha256};

pub use answer::{Answering, OtherTime};
pub use order::{AfterCalendar, Written, after_calendar, is_as_agreed, stamp};
pub use organiser::{Mails, Organiser};

/// Why there is no mail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum MeetingMailError {
    /// The meeting names nobody who holds it, or no mail address of theirs.
    #[error("the organiser has no mail address")]
    NoAddressOfOrganiser,
    /// The user holds the meeting: they don't answer themselves.
    #[error("the user organises this meeting")]
    OwnMeeting,
    /// Somebody else holds the meeting: the user can't speak for them.
    #[error("somebody else organises this meeting")]
    NotTheOrganiser,
    /// There is no such meeting in the series, or it has no time.
    #[error("there is no such meeting")]
    NoMeeting,
    /// It is no answer, or none that goes with another time.
    #[error("this is no answer that can be given")]
    NoAnswer,
    /// The organiser takes no other time.
    #[error("the organiser takes no other time")]
    TakesNoOtherTime,
    /// The time ends before it begins, or is a day in place of a time.
    #[error("this is no time for the meeting")]
    ImpossibleTime,
    /// They are not invited.
    #[error("they are not invited")]
    NotInvited,
    /// Something is said of one meeting and all later ones at once. my-mail makes two series of that, and other programs' can't be
    /// told by mail without saying too much or too little.
    #[error("a change of all later meetings can't be told by mail")]
    LaterOnes,
    /// The time is new, but the meeting says it is the version people have already: their programs would keep the old answers.
    #[error("a new time without a new version")]
    SameVersion,
}

/// A mail about a meeting, ready but for its date and its `Message-ID`.
#[derive(Clone, PartialEq, Eq)]
pub struct MeetingMail {
    /// Who it is from.
    pub from: Recipient,
    /// Whom it goes to; at least one.
    pub to: Vec<Recipient>,
    /// The subject.
    pub subject: Subject,
    /// The text for whoever reads it.
    pub text: String,
    /// What the calendar text is for.
    pub method: Method,
    /// The text for their calendar.
    pub calendar: String,
    /// What it answers.
    pub thread: ThreadHeaders,
}

impl fmt::Debug for MeetingMail {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MeetingMail")
            .field("method", &self.method)
            .field("to", &self.to.len())
            .field("calendar_bytes", &self.calendar.len())
            .finish_non_exhaustive()
    }
}

impl MeetingMail {
    fn new(
        from: &Recipient,
        to: Vec<Recipient>,
        method: Method,
        calendar: &Calendar,
        (subject, text): (String, String),
    ) -> Self {
        Self {
            from: from.clone(),
            to,
            subject: Subject::new(&subject),
            text,
            method,
            calendar: calendar.to_text(),
            thread: ThreadHeaders::default(),
        }
    }

    /// The message to send. It has no signature text, no Bcc and asks for no receipt.
    #[must_use]
    pub fn outgoing(&self, date: SentTime, seed: Seed) -> Outgoing {
        Outgoing {
            to: self.to.clone(),
            subject: self.subject.clone(),
            thread: self.thread.clone(),
            text: PlainText(self.text.clone()),
            calendar: Some(CalendarPart {
                method: self.method.name().to_owned(),
                text: self.calendar.clone(),
            }),
            ..Outgoing::new(self.from.clone(), date, seed)
        }
    }

    /// What the user agreed to, all of it: who gets it, what they read, and what their calendar reads.
    #[must_use]
    pub fn digest(&self) -> [u8; 32] {
        let mut hash = Sha256::new();
        let mut add = |text: &str| {
            // With its length, so that nothing can move from one to the next.
            hash.update((text.len() as u64).to_le_bytes());
            hash.update(text);
        };
        add("meeting mail 1");
        add(&self.to.len().to_string());
        for person in std::iter::once(&self.from).chain(&self.to) {
            add(person.name().as_str());
            add(person.address().as_str());
        }
        add(self.subject.as_str());
        add(&self.text);
        add(self.method.name());
        add(&self.calendar);
        let answers = self.thread.in_reply_to.iter();
        add(&self.thread.references.len().to_string());
        for id in answers.chain(&self.thread.references) {
            add(id.as_str());
        }
        hash.finalize().into()
    }
}

/// The mailbox of somebody in a meeting. `None` when it has none that mail can go to.
fn mailbox_of(name: &str, address: &Address) -> Option<Recipient> {
    let mut read = RecipientList::default();
    read.add_text(&address.email()?);
    let [entry] = read.entries() else {
        return None;
    };
    Some(Recipient::new(name, entry.recipient()?.address().clone()))
}

/// The address of a mailbox as a meeting has it.
fn address_of(person: &Recipient) -> Address {
    Address::mailbox(person.address().as_str())
}

fn is_one_of(all: &[Address], one: &Address) -> bool {
    all.iter().any(|other| other.is_same(one))
}
