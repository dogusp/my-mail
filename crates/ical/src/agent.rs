//! What a server that sends invitations by itself (RFC 6638) is told, and what it says about them: the parameters
//! `SCHEDULE-AGENT` and `SCHEDULE-STATUS` beside the people of an event.
//!
//! None of it leaves in a message: what goes out by mail is without them.
//!
//! **Only `CLIENT` keeps every server quiet.** `SabreDAV`, which is in Nextcloud, Baïkal and others, knows that word alone and
//! invites people in spite of `NONE` (seen at Nextcloud, 2026-12-23). So `CLIENT` is what is to be written, and an event
//! with anything else counts as one the server may tell people about.

use crate::calendar::Calendar;
use crate::content::Property;
use crate::event::Event;
use crate::person::Address;

/// Who tells the people of an event about it (`SCHEDULE-AGENT`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ScheduleAgent {
    /// The server, if it does such a thing. Also when nothing is said.
    #[default]
    Server,
    /// The program that writes the event.
    Client,
    /// Nobody, which not every server heeds. It is read, and [`Client`](Self::Client) is written.
    Nobody,
}

impl ScheduleAgent {
    fn name(self) -> Option<&'static str> {
        match self {
            Self::Server => None,
            Self::Client => Some("CLIENT"),
            Self::Nobody => Some("NONE"),
        }
    }

    /// A word that isn't known means nobody (RFC 6638 7.1).
    fn read(property: &Property) -> Self {
        match property.parameter("SCHEDULE-AGENT") {
            None => Self::Server,
            Some(word) if word.eq_ignore_ascii_case("SERVER") => Self::Server,
            Some(word) if word.eq_ignore_ascii_case("CLIENT") => Self::Client,
            Some(_) => Self::Nobody,
        }
    }
}

impl Event {
    /// Whether a server that sends invitations may tell anybody invited: for the one who holds the event.
    #[must_use]
    pub fn server_tells_the_invited(&self) -> bool {
        let organizer = self.organizer().map(|organizer| organizer.address);
        self.component().all("ATTENDEE").any(|property| {
            ScheduleAgent::read(property) != ScheduleAgent::Client
                && organizer
                    .as_ref()
                    .is_none_or(|organizer| !organizer.is_same(&Address::read(property)))
        })
    }

    /// Whether such a server may tell the organiser what an invited user does with the event.
    #[must_use]
    pub fn server_tells_the_organizer(&self) -> bool {
        self.component()
            .property("ORGANIZER")
            .is_some_and(|property| ScheduleAgent::read(property) != ScheduleAgent::Client)
    }

    /// Who is invited and left to others by the event, by `CLIENT`, `NONE` or a word nobody knows: a server need not tell them
    /// anything, not that they are uninvited either.
    #[must_use]
    pub fn left_to_others(&self) -> Vec<Address> {
        self.component()
            .all("ATTENDEE")
            .filter(|property| ScheduleAgent::read(property) != ScheduleAgent::Server)
            .map(Address::read)
            .collect()
    }

    /// Whom the server tried to tell and could not (`SCHEDULE-STATUS` 3, 4 and 5): they know nothing of it.
    #[must_use]
    pub fn not_reached(&self) -> Vec<Address> {
        self.component()
            .properties()
            .iter()
            .filter(|property| property.is("ATTENDEE") || property.is("ORGANIZER"))
            .filter(|property| {
                property
                    .parameter("SCHEDULE-STATUS")
                    .is_some_and(|status| status.trim_start().starts_with(['3', '4', '5']))
            })
            .map(Address::read)
            .collect()
    }
}

impl Calendar {
    /// Says for everybody in every event who tells them.
    pub fn set_schedule_agent(&mut self, agent: ScheduleAgent) {
        for event in self
            .series
            .iter_mut()
            .flat_map(crate::series::Series::events_mut)
        {
            for property in event.component.properties_mut() {
                if property.is("ATTENDEE") || property.is("ORGANIZER") {
                    property.set_parameter("SCHEDULE-AGENT", agent.name());
                }
            }
        }
    }

    /// Says that the organiser hears by mail what the user does with the meeting, and not from the server (RFC 6638 3.2.2.2): the
    /// invitation came by mail. Who else is invited is not the user's to tell.
    pub fn answer_the_organizer_by_mail(&mut self) {
        for event in self
            .series
            .iter_mut()
            .flat_map(crate::series::Series::events_mut)
        {
            for property in event.component.properties_mut() {
                if property.is("ORGANIZER") {
                    property.set_parameter("SCHEDULE-AGENT", ScheduleAgent::Client.name());
                }
            }
        }
    }

    /// Leaves everybody to the server, also whom it was not to tell before: they are new to it, and it invites them.
    pub fn let_the_server_tell(&mut self) {
        self.set_schedule_agent(ScheduleAgent::Server);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(people: &str) -> Calendar {
        let text = format!(
            "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:1\r\nDTSTART:20261215T090000Z\r\n\
             ORGANIZER:mailto:ann@example.com\r\nATTENDEE:mailto:ann@example.com\r\n\
             {people}END:VEVENT\r\nEND:VCALENDAR\r\n"
        );
        Calendar::read(text.as_bytes()).unwrap()
    }

    fn event(calendar: &Calendar) -> &Event {
        calendar.series[0].any().unwrap()
    }

    #[test]
    fn who_tells_whom_is_read() {
        // The organiser is not told about their own meeting.
        assert!(!event(&read("")).server_tells_the_invited());
        for (parameter, tells) in [
            ("", true),
            (";SCHEDULE-AGENT=server", true),
            (";SCHEDULE-AGENT=CLIENT", false),
            (";SCHEDULE-AGENT=NONE", true),
            (";SCHEDULE-AGENT=X-SOMEBODY", true),
        ] {
            let calendar = read(&format!("ATTENDEE{parameter}:mailto:ben@example.com\r\n"));
            assert_eq!(
                event(&calendar).server_tells_the_invited(),
                tells,
                "{parameter}"
            );
            assert!(event(&calendar).server_tells_the_organizer());
        }
    }

    #[test]
    fn it_is_said_for_everybody_and_taken_back() {
        let mut calendar = read("ATTENDEE;CN=Ben;X-A=1:mailto:ben@example.com\r\n");
        let before = calendar.to_text();
        calendar.set_schedule_agent(ScheduleAgent::Client);
        let text = calendar.to_text();
        assert_eq!(text.matches("SCHEDULE-AGENT=CLIENT").count(), 3, "{text}");
        assert!(!event(&calendar).server_tells_the_invited());
        assert!(!event(&calendar).server_tells_the_organizer());
        assert_eq!(event(&calendar).left_to_others().len(), 2);
        calendar.let_the_server_tell();
        assert_eq!(calendar.to_text(), before);
        assert_eq!(event(&calendar).left_to_others(), []);
        calendar.set_schedule_agent(ScheduleAgent::Nobody);
        assert!(event(&calendar).server_tells_the_invited());
        assert_eq!(event(&calendar).left_to_others().len(), 2);
    }

    #[test]
    fn the_organiser_alone_can_be_answered_by_mail() {
        let mut calendar = read("ATTENDEE;CN=Ben:mailto:ben@example.com\r\n");
        calendar.answer_the_organizer_by_mail();
        assert!(!event(&calendar).server_tells_the_organizer());
        assert!(event(&calendar).server_tells_the_invited());
        assert_eq!(event(&calendar).left_to_others(), []);
        let once = calendar.to_text();
        assert_eq!(once.matches("SCHEDULE-AGENT").count(), 1, "{once}");
        calendar.answer_the_organizer_by_mail();
        assert_eq!(calendar.to_text(), once);
    }

    #[test]
    fn who_was_not_reached_is_named() {
        let calendar = read(
            "ATTENDEE;SCHEDULE-STATUS=\"1.1;Sent\":mailto:ben@example.com\r\n\
             ATTENDEE;SCHEDULE-STATUS=5.1:mailto:cem@example.com\r\n\
             ATTENDEE;SCHEDULE-STATUS=\"3.7;Invalid\":mailto:dia@example.com\r\n\
             ATTENDEE:mailto:eva@example.com\r\n",
        );
        let not_reached: Vec<_> = event(&calendar)
            .not_reached()
            .iter()
            .filter_map(Address::email)
            .collect();
        assert_eq!(not_reached, ["cem@example.com", "dia@example.com"]);
    }
}
