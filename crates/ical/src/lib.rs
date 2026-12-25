//! Reading and writing calendars and contacts as files hold them: iCalendar (RFC 5545, 5546, 7986, and what of
//! 7529, 9073 and 9074 servers use) and vCard (RFC 2426, 6350), (ARCHITECTURE, "iCalendar and vCard").
//!
//! `CalDAV` and `CardDAV` servers keep every event and every contact as such a text, and invitations travel in mail as
//! one. This crate owns
//! - the lines both are made of ([`Component`], [`Property`]);
//! - calendars: [`Calendar`] is a file, [`Series`] an event with all its repetitions, [`Event`] what is said about
//!   it;
//! - repetition: [`Rule`], and [`Series::expand`], which says when something takes place;
//! - time zones: [`Zones`], by the names of IANA and Windows and by the rules in a file;
//! - invitations: [`Message`] says what one does to the calendar;
//! - contacts and groups: [`Contact`].
//!
//! It knows no network and no files, and keeps nothing.
//!
//! **What is not understood is kept.** Every type holds the text it was read from. A change replaces the line it is
//! about and no other, so that what another program wrote is still there after my-mail saved.
//!
//! **Everything read is a stranger's.** Reading fails only on what is too large, too deep or no calendar at all; a
//! broken line is left out. Size, depth and number of pieces are limited ([`MAX_BYTES`], [`MAX_DEPTH`],
//! [`MAX_PIECES`]), counting out a rule has a budget, and no input costs more than in proportion to its size.
//! What it gives is not cleaned for showing: names can hold characters that turn text around, links are only links,
//! and HTML goes through `crates/sanitize`.
//!
//! **Who sent an invitation is not known here.** See [`SentBy`] before anything is changed without asking.
//!
//! No type shows a name, an address or text in its `Debug` output. Reading a large file and counting out many series
//! takes a while: call it on a blocking thread (`tokio::task::spawn_blocking`).

mod agent;
mod alarm;
mod calendar;
mod card;
mod content;
mod error;
mod event;
mod free_busy;
mod gather;
mod itip;
mod links;
mod meeting;
mod person;
mod recur;
mod series;
mod text;
mod time;
mod zone;

pub use agent::ScheduleAgent;
pub use alarm::{Alarm, AlarmAction, Trigger};
pub use calendar::Calendar;
pub use card::{
    CardDate, CardVersion, Chat, Contact, Email, Label, Member, Name, Page, PartialDate, Phone,
    Picture, PostalAddress,
};
pub use content::{Component, Document, MAX_BYTES, MAX_DEPTH, MAX_PIECES, Parameter, Property};
pub use error::ReadError;
pub use event::{Attachment, Class, Event, Occurrence, Repeats, ShowAs, Status};
pub use free_busy::{Busy, FreeBusy, free_busy, free_busy_request};
pub use gather::Gathering;
pub use itip::{
    Claim, Delegate, Differences, FromAttendee, Ignored, InMail, Known, Message, Method, Parties,
    SentBy, Unlike, Update, Verdict,
};
pub use links::MeetingLink;
pub use my_mail_model::{MeetingService, iana_zone, meeting_service, windows_zone};
pub use person::{Address, Answer, Attendee, AttendeeKind, Organizer, Role};
pub use recur::{Frequency, Rule, RuleError, Skip, WeekdayOf};
pub use series::{
    Budget, CannotCut, Expansion, Instance, InstanceId, InstanceTime, ParseInstanceIdError, Series,
    Source, Window,
};
pub use time::{CalendarTime, Length};
pub use zone::{ZoneSource, Zones, zone_named};
