//! What of an event an invitation can change, and what in it is the user's own. Each is read once and compared or put in many
//! times: a mail can have thousands of single occurrences beside a series that is large itself.

use crate::content::{Component, Property};
use crate::event::{Event, Repeats, Status};
use crate::links::MeetingLink;
use crate::person::{Address, Answer};
use crate::time::CalendarTime;

/// The most reminders, categories and so on that are taken over, and how long they are together, in bytes. They go into
/// every occurrence that is changed, so what is large would become very large.
const MAX_OWN: usize = 100;
const MAX_OWN_BYTES: usize = 16 * 1024;

/// What people see of a meeting.
pub(crate) struct Shown {
    pub(crate) time: (Option<CalendarTime>, Option<CalendarTime>, Repeats),
    pub(crate) place: String,
    pub(crate) summary: String,
    pub(crate) description: String,
    pub(crate) people: Vec<(String, u8)>,
    pub(crate) links: Vec<MeetingLink>,
    pub(crate) status: Status,
}

impl Shown {
    pub(crate) fn of(event: &Event) -> Self {
        let mut people: Vec<_> = event
            .attendees()
            .iter()
            .map(|person| (person.address.key(), person.role as u8))
            .collect();
        people.sort_unstable();
        Self {
            time: (event.start(), event.end(), event.repeats()),
            place: event.location(),
            summary: event.summary(),
            description: event.description(),
            people,
            links: event.meeting_links(),
            status: event.status(),
        }
    }
}

/// What is the user's own in a meeting somebody else holds.
pub(crate) struct Own {
    alarms: Vec<Component>,
    properties: Vec<(&'static str, Vec<Property>)>,
    answers: Vec<(Address, Answer)>,
    start: Option<CalendarTime>,
    end: Option<CalendarTime>,
    is_series: bool,
    sequence: u32,
}

impl Own {
    pub(crate) fn of(event: &Event, me: &[Address]) -> Self {
        let mut left = (MAX_OWN, MAX_OWN_BYTES);
        let mut fits = |size: usize| {
            let is_fine = left.0 > 0 && size <= left.1;
            if is_fine {
                left = (left.0 - 1, left.1 - size);
            }
            is_fine
        };
        let alarms = event.component.components().iter();
        let alarms = alarms
            .filter(|inside| inside.is("VALARM") && fits(inside.to_text().len()))
            .cloned()
            .collect();
        let properties = [
            "CATEGORIES",
            "CLASS",
            "TRANSP",
            "X-MICROSOFT-CDO-BUSYSTATUS",
        ]
        .into_iter()
        .map(|name| {
            let own = event.component.all(name);
            let own = own.filter(|property| fits(property.value().len()));
            (name, own.cloned().collect())
        })
        .collect();
        // What takes place again, or whoever is invited again, is asked again.
        let is_off = event.status() == Status::Cancelled;
        Self {
            alarms,
            properties,
            answers: event
                .attendees()
                .into_iter()
                .filter(|person| {
                    !is_off
                        && person.answer != Answer::NeedsAction
                        && me.iter().any(|mine| mine.is_same(&person.address))
                })
                .map(|person| (person.address, person.answer))
                .take(me.len())
                .collect(),
            start: event.start(),
            end: event.end(),
            is_series: event.occurrence().is_none(),
            sequence: event.sequence(),
        }
    }

    pub(crate) fn put_into(&self, event: &mut Event) {
        event
            .component
            .components_mut()
            .extend(self.alarms.iter().cloned());
        for (name, own) in &self.properties {
            if !own.is_empty() {
                event.component.replace_all(name, own.clone());
            }
        }
        // The day of an occurrence is not that of its series: there, only how late it is can be compared.
        let is_same_time = match event.occurrence() {
            Some(known) if self.is_series => Some(known.original) == event.start(),
            _ => self.start == event.start() && self.end == event.end(),
        };
        if event.sequence() == self.sequence || is_same_time {
            for (address, answer) in &self.answers {
                event.set_answer(address, *answer);
            }
        }
    }
}
