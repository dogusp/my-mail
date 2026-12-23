//! Google's calendar (Calendar API v3) and contacts (People API v1) for my-mail, for one account at a time.
//!
//! The sign-in, the tokens and the whole transport are those of `crates/gmail`
//! ([`my_mail_gmail::sign_in::GoogleSession`], [`my_mail_gmail::service`]); what an event and a contact are
//! made of, and the counting of series, is `crates/ical`'s. This crate knows what Google's two services say
//! and how they are changed:
//!
//! - [`CalendarClient`]: calendars, events in a span and by rounds of changes, series and "this one and all
//!   later ones", invitations and answers, Meet, free times;
//! - [`ContactsClient`]: people, groups and stars, and the organisation's directory;
//! - [`Feature`]: which permission is needed for what, and what is missing without it.
//!
//! **Nothing is written over.** Every change is made on what is there now: the event or person is read again,
//! compared with what the user saw, and written only on condition that it is still that version. What
//! my-mail does not understand is kept as Google sent it and never sent changed.
//!
//! **Nobody is told without being asked for.** Whatever can send mail to people takes a [`Tell`].
//!
//! **Nothing is made twice.** A new event has an id of ours and a new contact a name of ours, both to be
//! stored before they are sent, so that a lost answer can be settled.
//!
//! What Google answers is untrusted: ids are checked, sizes and pages are limited, one line is one line. An
//! item that cannot be read is said to be there, and does not spoil the others. `Debug` never shows a name,
//! an address, a title or a text.

mod calendar;
mod client;
mod contacts;
mod error;
#[cfg(feature = "test-endpoints")]
pub mod fake;
#[cfg(feature = "fuzzing")]
#[doc(hidden)]
pub mod fuzzing;
mod ids;
mod scope;
mod text;

pub use calendar::{
    AttachedFile, Busy, Calendar, CalendarAbilities, CalendarColour, CalendarRights, Calendars,
    ChangeOutcome, CutLosses, CutOutcome, EventChange, EventChanges, EventDraft, EventKind,
    EventRecord, EventRound, EventsInSpan, FreeBusy, GuestRights, LostAnswer, LostChange,
    MailboxSettings, Online, OnlineLoss, Organizer, Part, Reminder, ReminderMethod, Reminders,
    Repeats, Role, SeriesCut, SeriesExceptions, Settled, Since, SinceAgreed, Special, Tell,
    WorkingTime,
};
pub use client::{CalendarClient, ContactsClient, ServiceConfig};
pub use contacts::{
    ContactAbilities, ContactCard, ContactChange, ContactField, ContactOutcome, ContactRecord,
    ContactRound, CustomField, DirectoryAnswer, DirectoryPerson, Group, Groups, MembershipAnswer,
    Occasion, Related, SettledContact,
};
pub use error::{GoogleError, Service};
pub use ids::{CalendarId, ContactId, ContactName, Cursor, EventId, GroupId};
pub use my_mail_gmail::ErrorKind;
pub use scope::Feature;
