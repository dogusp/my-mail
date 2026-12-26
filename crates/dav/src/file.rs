//! One event or one contact as the server keeps it, with what is needed to change it safely.

use std::collections::HashMap;
use std::fmt;

use my_mail_ical::{Calendar, Component, Contact, Document, Property, ReadError};

use crate::href::Href;
use crate::service::Kind;

mod sealed {
    use my_mail_ical::{Calendar, Component, Contact};

    pub trait Sealed: Sized {
        /// Reads it. With it: whether nothing was left out.
        fn read(bytes: &[u8]) -> Result<(Self, bool), super::Problem>;
        fn write(&self) -> String;
        /// Every component in it that says something, without the time zones.
        fn components(&self) -> Vec<&Component>;
        fn identity(&self) -> String;
        /// Itself, if people can be invited in it.
        fn meetings(&self) -> Option<&Calendar>;
        /// The same with nobody told about it by the server.
        fn told_to_nobody(self) -> Self;
        /// The same with nobody in it left to others: the server tells all of them.
        fn told_by_server(self) -> Self;
        /// What `GET` asks for to receive it in the form it was read in.
        fn accept(&self) -> &'static str;
    }

    impl Sealed for Calendar {
        fn read(bytes: &[u8]) -> Result<(Self, bool), super::Problem> {
            super::read_calendar(bytes)
        }

        fn write(&self) -> String {
            self.to_text()
        }

        fn components(&self) -> Vec<&Component> {
            self.series
                .iter()
                .flat_map(my_mail_ical::Series::events)
                .map(my_mail_ical::Event::component)
                .chain(&self.others)
                .collect()
        }

        fn identity(&self) -> String {
            match self.series.first() {
                Some(series) => series.uid(),
                None => self
                    .others
                    .iter()
                    .find_map(|other| other.property("UID"))
                    .map(my_mail_ical::Property::as_text)
                    .unwrap_or_default(),
            }
        }

        fn meetings(&self) -> Option<&Calendar> {
            Some(self)
        }

        fn told_to_nobody(mut self) -> Self {
            self.set_schedule_agent(my_mail_ical::ScheduleAgent::Client);
            self
        }

        fn told_by_server(mut self) -> Self {
            self.let_the_server_tell();
            self
        }

        fn accept(&self) -> &'static str {
            super::CALENDAR
        }
    }

    impl Sealed for Contact {
        fn read(bytes: &[u8]) -> Result<(Self, bool), super::Problem> {
            super::read_contact(bytes)
        }

        fn write(&self) -> String {
            self.to_text()
        }

        fn components(&self) -> Vec<&Component> {
            vec![self.component()]
        }

        fn identity(&self) -> String {
            self.uid()
        }

        fn meetings(&self) -> Option<&Calendar> {
            None
        }

        fn told_to_nobody(self) -> Self {
            self
        }

        fn told_by_server(self) -> Self {
            self
        }

        fn accept(&self) -> &'static str {
            super::card_form(self.version() == my_mail_ical::CardVersion::V4)
        }
    }
}

/// What a server keeps at one address: a [`Calendar`] with one event, or a [`Contact`].
pub trait File: sealed::Sealed + Clone + fmt::Debug + Send + Sync + 'static {
    /// Where it is kept.
    const KIND: Kind;
    /// Its media type.
    #[doc(hidden)]
    const MEDIA: &'static str;
}

impl File for Calendar {
    const KIND: Kind = Kind::Calendars;
    const MEDIA: &'static str = "text/calendar; charset=utf-8";
}

impl File for Contact {
    const KIND: Kind = Kind::Contacts;
    const MEDIA: &'static str = "text/vcard; charset=utf-8";
}

pub(crate) const CALENDAR: &str = "text/calendar";

/// The form in which a contact is asked for. Without a version it is the server that chooses.
pub(crate) const fn card_form(v4: bool) -> &'static str {
    if v4 {
        "text/vcard; version=4.0"
    } else {
        "text/vcard"
    }
}

/// Lines about what the user keeps for themselves: nobody is told when they change.
const PRIVATE: [&str; 5] = [
    "TRANSP",
    "CATEGORIES",
    "CLASS",
    "COLOR",
    "X-MICROSOFT-CDO-BUSYSTATUS",
];

/// Whether what is different between the two concerns nobody but the user: reminders, "show as", category, privacy.
pub(crate) fn differs_privately<F: File>(one: &F, other: &F) -> bool {
    let shared = |file: &F| {
        let mut lines = lines(file);
        lines.retain(|line, _| {
            let (path, rest) = line.split_once('\n').unwrap_or_default();
            let name = rest.split(';').next().unwrap_or_default();
            !path.contains("/VALARM") && !PRIVATE.contains(&name)
        });
        lines
    };
    shared(one) == shared(other)
}

/// Why something at the server can't be shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
#[non_exhaustive]
pub enum Problem {
    /// There is nothing in it.
    #[error("it is empty")]
    Empty,
    /// It is no event or contact.
    #[error("it is no event and no contact")]
    SomethingElse,
    /// It is larger than anything my-mail reads.
    #[error("it is too large")]
    TooLarge,
    /// Several contacts are in one place, where only one belongs.
    #[error("there are several in one place")]
    Several,
    /// The server does not give it to this user.
    #[error("the server does not allow reading it")]
    NotAllowed,
    /// The server fails with it, though it answers otherwise.
    #[error("the server fails with it")]
    ServerFails,
    /// The server sends my-mail for it to another one, which nobody confirmed.
    #[error("it is at another server")]
    Elsewhere,
}

impl From<ReadError> for Problem {
    fn from(error: ReadError) -> Self {
        match error {
            ReadError::TooLarge => Self::TooLarge,
            _ => Self::SomethingElse,
        }
    }
}

fn check_empty(bytes: &[u8]) -> Result<(), Problem> {
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Err(Problem::Empty);
    }
    Ok(())
}

fn read_calendar(bytes: &[u8]) -> Result<(Calendar, bool), Problem> {
    check_empty(bytes)?;
    let calendar = Calendar::read(bytes)?;
    if calendar.series.is_empty() && calendar.others.is_empty() {
        return Err(Problem::Empty);
    }
    let is_whole = calendar.left_out() == 0 && !calendar.is_cut();
    Ok((calendar, is_whole))
}

fn read_contact(bytes: &[u8]) -> Result<(Contact, bool), Problem> {
    check_empty(bytes)?;
    let mut cards = Contact::read_all(bytes)?;
    if cards.len() > 1 {
        return Err(Problem::Several);
    }
    let document = Document::read(bytes)?;
    let is_whole = document.left_out == 0 && !document.is_cut;
    Ok((cards.swap_remove(0), is_whole))
}

/// An event with all its occurrences, or a contact, and which version of it this is.
///
/// It is changed by changing a copy of [`file`](Self::file) and giving both to [`Dav::change`](crate::Dav::change): the
/// item says what the change was made from. `Debug` shows nothing of what is in it.
#[derive(Clone)]
pub struct Item<F> {
    /// Where it is.
    pub href: Href,
    /// What it says. A calendar without any [`series`](Calendar::series) is a task or something else that is no event:
    /// it is kept, and not shown.
    pub file: F,
    pub(crate) version: Option<String>,
    pub(crate) listed: Option<String>,
    pub(crate) is_whole: bool,
}

impl<F> Item<F> {
    /// The same file at another address, where it is by now. Which version is there is not known: it is compared before anything is
    /// written.
    #[must_use]
    pub fn at(self, href: Href) -> Self {
        Self {
            href,
            version: None,
            listed: None,
            ..self
        }
    }
}

impl<F> fmt::Debug for Item<F> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Item")
            .field("is_whole", &self.is_whole)
            .field("has_version", &self.version.is_some())
            .finish_non_exhaustive()
    }
}

impl<F: File> Item<F> {
    pub(crate) fn read(
        href: Href,
        version: Option<String>,
        listed: Option<String>,
        bytes: &[u8],
    ) -> Result<Self, Problem> {
        let (file, is_whole) = F::read(bytes)?;
        Ok(Self {
            href,
            file,
            version,
            listed,
            is_whole,
        })
    }

    /// The same from what was stored: [`href`](Self::href), [`version`](Self::version), [`listed`](Self::listed) and
    /// [`to_text`](Self::to_text). It reads a file, so it is called where blocking is allowed when there are many.
    ///
    /// # Errors
    /// When the text is no event or contact.
    pub fn of_stored(
        href: Href,
        version: Option<String>,
        listed: Option<String>,
        text: &str,
        is_whole: bool,
    ) -> Result<Self, Problem> {
        let mut item = Self::read(href, version, listed, text.as_bytes())?;
        item.is_whole &= is_whole;
        Ok(item)
    }

    /// The version changes are checked against. Opaque.
    #[must_use]
    pub fn version(&self) -> Option<&str> {
        self.version.as_deref()
    }

    /// The version as the server lists it. Some servers list another one than they give with the event itself, so
    /// lists are compared with this one ([`Known`](crate::Known)).
    #[must_use]
    pub fn listed(&self) -> Option<&str> {
        self.listed.as_deref()
    }

    /// Whether everything in it was understood. If not, it is shown and can't be changed: writing it would lose the rest.
    #[must_use]
    pub const fn is_whole(&self) -> bool {
        self.is_whole
    }

    /// The text to store.
    #[must_use]
    pub fn to_text(&self) -> String {
        self.file.write()
    }

    /// What it is known by everywhere (`UID`).
    #[must_use]
    pub fn uid(&self) -> String {
        self.file.identity()
    }
}

/// What it is known by everywhere (`UID`).
pub(crate) fn uid<F: File>(file: &F) -> String {
    file.identity()
}

/// Lines that say when something was written and not what.
const STAMPS: [&str; 5] = ["DTSTAMP", "LAST-MODIFIED", "CREATED", "SEQUENCE", "REV"];
/// Lines about the program that wrote it.
const ENVELOPE: [&str; 2] = ["PRODID", "VERSION"];
/// What a server writes beside people.
const SERVERS: [&str; 2] = ["SCHEDULE-STATUS", "SCHEDULE-FORCE-SEND"];

/// Every line, in a form in which the same thing said differently is the same, with how often it is there.
fn lines(file: &impl File) -> HashMap<String, u32> {
    let mut found = HashMap::new();
    for component in file.components() {
        let occurrence = component
            .property("RECURRENCE-ID")
            .map(Property::value)
            .unwrap_or_default();
        collect(
            component,
            &format!("{} {occurrence}", component.name().to_ascii_uppercase()),
            &mut found,
        );
    }
    found
}

fn collect(component: &Component, path: &str, found: &mut HashMap<String, u32>) {
    for property in component.properties() {
        let name = property.name().to_ascii_uppercase();
        if STAMPS.contains(&&*name) || ENVELOPE.contains(&&*name) {
            continue;
        }
        let mut parameters: Vec<String> = property
            .parameters()
            .iter()
            .filter(|parameter| !SERVERS.iter().any(|name| parameter.is(name)))
            .flat_map(|parameter| {
                let name = parameter.name().to_ascii_uppercase();
                // The quotes around a value and the case of a word mean nothing.
                parameter
                    .values()
                    .map(move |value| format!("{name}={}", value.to_lowercase()))
            })
            .collect();
        parameters.sort_unstable();
        parameters.dedup();
        let line = format!(
            "{path}\n{name};{}:{}",
            parameters.join(";"),
            property.value().trim()
        );
        *found.entry(line).or_default() += 1;
    }
    for inside in component.components() {
        let path = format!("{path}/{}", inside.name().to_ascii_uppercase());
        collect(inside, &path, found);
    }
}

fn stamps(file: &impl File) -> Vec<String> {
    file.components()
        .into_iter()
        .flat_map(|component| {
            STAMPS
                .iter()
                .filter(|name| **name != "CREATED")
                .filter_map(|name| component.property(name))
                .map(|property| format!("{}:{}", property.name(), property.value()))
        })
        .collect()
}

/// Whether both say the same, whenever and by whichever program they were written.
#[must_use]
pub fn is_same<F: File>(one: &F, other: &F) -> bool {
    lines(one) == lines(other)
}

/// Whether `now` is this very version of an event, by its time stamps.
pub(crate) fn is_version<F: File>(version: &F, now: &F) -> bool {
    stamps(version) == stamps(now)
}

/// Whether what `wished` changed in `base` is in `now`: everything it added is there, and nothing it took out. What else
/// is different is somebody else's and stays.
///
/// Without a `base` it is about something new.
pub(crate) fn has_all<F: File>(base: Option<&F>, wished: &F, now: &F) -> bool {
    let before = base.map(lines).unwrap_or_default();
    let (wanted, there) = (lines(wished), lines(now));
    let count = |lines: &HashMap<String, u32>, line: &str| lines.get(line).copied().unwrap_or(0);
    let is_added = wanted
        .iter()
        .filter(|(line, wanted)| **wanted > count(&before, line))
        .all(|(line, wanted)| count(&there, line) >= *wanted);
    let is_taken_out = before
        .iter()
        .filter(|(line, before)| **before > count(&wanted, line))
        .all(|(line, _)| count(&there, line) <= count(&wanted, line));
    is_added && is_taken_out
}

/// Whether the change from `base` to `wished` was done. A server may write what it was given in its own way, or leave
/// something out. Then the time stamps tell: those of the change are there. A program can write many in one second, so they
/// say nothing of another event.
pub(crate) fn is_done<F: File>(base: Option<&F>, wished: &F, now: &F) -> bool {
    if has_all(base, wished, now) {
        return true;
    }
    if wished.identity() != now.identity() {
        return false;
    }
    let new = stamps(wished);
    !new.is_empty() && base.map(stamps).as_ref() != Some(&new) && new == stamps(now)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(lines: &str) -> Calendar {
        let text = format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:1\r\nDTSTART:20261215T090000Z\r\n{lines}END:VEVENT\r\n\
             END:VCALENDAR\r\n"
        );
        Calendar::read(text.as_bytes()).unwrap()
    }

    /// Names are text, of an event and of anything else in a calendar.
    #[test]
    fn a_task_is_known_by_its_name_as_text() {
        for kind in ["VEVENT", "VTODO"] {
            let text = format!(
                "BEGIN:VCALENDAR\r\nBEGIN:{kind}\r\nUID:a\\,b\r\nEND:{kind}\r\nEND:VCALENDAR\r\n"
            );
            let file = Calendar::read(text.as_bytes()).unwrap();
            assert_eq!(uid(&file), "a,b", "{kind}");
        }
    }

    #[test]
    fn a_wish_is_recognised_whatever_the_server_did_beside_it() {
        let base = event("SUMMARY:Old\r\nLOCATION:Room 1\r\nDTSTAMP:20261201T000000Z\r\n");
        let wished = event("SUMMARY:New\r\nDTSTAMP:20261202T000000Z\r\n");
        for (now, is_there) in [
            // As it was sent.
            ("SUMMARY:New\r\nDTSTAMP:20261202T000000Z\r\n", true),
            // The server added something and wrote its own time.
            (
                "X-SERVER:1\r\nSUMMARY:New\r\nDTSTAMP:20261203T000000Z\r\n",
                true,
            ),
            // The title is there, the place was not taken out.
            ("SUMMARY:New\r\nLOCATION:Room 1\r\n", false),
            ("SUMMARY:Old\r\nLOCATION:Room 1\r\n", false),
            // Somebody else's.
            ("SUMMARY:Theirs\r\n", false),
            // The server cut the title, but it is this change.
            ("SUMMARY:N\r\nDTSTAMP:20261202T000000Z\r\n", true),
        ] {
            assert_eq!(
                is_done(Some(&base), &wished, &event(now)),
                is_there,
                "{now}"
            );
        }
    }

    #[test]
    fn what_a_server_writes_beside_people_is_no_change() {
        let one = event("ATTENDEE;PARTSTAT=NEEDS-ACTION;CN=\"Ben\":mailto:ben@example.com\r\n");
        let same = event(
            "ATTENDEE;CN=Ben;PARTSTAT=needs-action;SCHEDULE-STATUS=\"1.1\":mailto:ben@example.com\r\nSEQUENCE:2\r\n",
        );
        assert!(is_same(&one, &same));
        let answered = event("ATTENDEE;PARTSTAT=ACCEPTED;CN=Ben:mailto:ben@example.com\r\n");
        assert!(!is_same(&one, &answered));
        assert!(is_same(&one, &one.clone()));
    }

    #[test]
    fn one_line_of_two_that_are_equal_counts() {
        let base = event("BEGIN:VALARM\r\nTRIGGER:-PT5M\r\nEND:VALARM\r\n");
        let twice = event(
            "BEGIN:VALARM\r\nTRIGGER:-PT5M\r\nEND:VALARM\r\nBEGIN:VALARM\r\nTRIGGER:-PT5M\r\nEND:VALARM\r\n",
        );
        assert!(!is_done(Some(&base), &twice, &base));
        assert!(!is_done(Some(&twice), &base, &twice));
        assert!(is_done(Some(&twice), &base, &base));
    }

    #[test]
    fn what_is_not_whole_is_told() {
        let href: Href = "https://a.org/1.ics".parse().unwrap();
        let read = |text: &str| {
            Item::<Calendar>::read(href.clone(), None, None, text.as_bytes())
                .map(|item| item.is_whole())
        };
        let whole = event("SUMMARY:a\r\n").to_text();
        assert_eq!(read(&whole), Ok(true));
        assert_eq!(read(&whole.replace("SUMMARY:a", "SUMMARY a")), Ok(false));
        assert_eq!(read(&whole[..whole.len() - 20]), Ok(false));
        assert_eq!(read(" \r\n"), Err(Problem::Empty));
        assert_eq!(
            read("BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n"),
            Err(Problem::Empty)
        );
        assert_eq!(read("<html>"), Err(Problem::SomethingElse));
        let card = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Ann\r\nEND:VCARD\r\n";
        let read = |text: &str| {
            Item::<Contact>::read(href.clone(), None, None, text.as_bytes())
                .map(|item| item.is_whole())
        };
        assert_eq!(read(card), Ok(true));
        assert_eq!(read(&card.replace("FN:Ann", "FN:Ann\r\nbroken")), Ok(false));
        assert_eq!(read(&card.repeat(2)), Err(Problem::Several));
        // What was not whole when it was stored does not become so.
        let stored = Item::<Contact>::of_stored(href.clone(), None, None, card, false).unwrap();
        assert!(!stored.is_whole());
        assert!(!format!("{stored:?}").contains("Ann"));
    }
}
