//! What the agenda shows of the coming days: the calendar's events with the people invited to them
//! and the first words of the invitation.
//!
//! The same `GET /me/calendarView` as in [`calendar`](crate::calendar), with `attendees`,
//! `bodyPreview` and `sensitivity` beside the rest
//! (<https://learn.microsoft.com/graph/api/resources/event>, read 2026-12-22). One request so
//! brings everything the agenda and its details need, also for reading it offline later.

use std::fmt;

use serde_json::Value;

use crate::calendar::{
    CalendarEvent, EVENT_SELECT, IN_UTC, ResponseState, TimeSpan, parse_event, response,
};
use crate::client::{GraphClient, IMMUTABLE_IDS};
use crate::error::GraphError;
use crate::messages::{self, Mailbox};
use crate::pages::string;
use crate::text;
use crate::tokens::AccessTokens;

/// The most people kept of one meeting: also the most Microsoft Graph's `event` has.
pub const MAX_INVITED: usize = 500;

/// How many events a page is asked to hold: fewer than elsewhere, as each brings its people.
const PAGE_SIZE: &str = "50";
/// The most events of one span read.
const MAX_EVENTS: usize = 2_500;
/// The longest description kept, in characters (`bodyPreview` has at most 255).
const MAX_PREVIEW_CHARS: usize = 255;
/// How many underscores in a row begin what Teams adds under an invitation's own words (how to
/// join, the meeting's number and passcode).
pub(crate) const RULE: &str = "__________";

/// Somebody invited to a meeting. `Debug` shows no name and no address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invited {
    /// Who.
    pub mailbox: Mailbox,
    /// The answer, as far as this calendar knows it: for a meeting somebody else organises,
    /// Exchange often does not tell the others' answers, and says "none".
    pub response: ResponseState,
    /// Whether the meeting goes on without them.
    pub optional: bool,
}

/// An event with everything the agenda shows. `Debug` shows none of its words.
#[derive(Clone, PartialEq, Eq)]
pub struct AgendaItem {
    /// The event.
    pub event: CalendarEvent,
    /// The people invited, without rooms and equipment; the organiser may be among them.
    pub people: Vec<Invited>,
    /// The first words of the description on one line, without what Teams adds; may be empty.
    pub preview: String,
    /// The user marked it as private or confidential.
    pub is_private: bool,
}

impl fmt::Debug for AgendaItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgendaItem")
            .field("event", &self.event)
            .field("people", &self.people.len())
            .field("is_private", &self.is_private)
            .finish_non_exhaustive()
    }
}

impl<T: AccessTokens> GraphClient<T> {
    /// Everything in the user's default calendar that has some time in `span`, for the agenda.
    ///
    /// An event that cannot be read is left out, so that it does not hide the others (unlike in
    /// [`GraphClient::calendar_view`], where a missing one would make the user look free).
    ///
    /// # Errors
    ///
    /// Any [`GraphError`].
    pub async fn agenda(&self, span: TimeSpan) -> Result<Vec<AgendaItem>, GraphError> {
        let select = format!("{EVENT_SELECT},attendees,bodyPreview,sensitivity");
        let url = self.calendar_view_url(span, &select, PAGE_SIZE);
        let read = |event: &Value| Ok(parse_item(event));
        let events = self
            .whole_list(url, &[IMMUTABLE_IDS, IN_UTC], MAX_EVENTS, read)
            .await?;
        let all = events.len();
        let events: Vec<AgendaItem> = events.into_iter().flatten().collect();
        if events.len() < all {
            tracing::warn!(
                unreadable = all - events.len(),
                "events of the calendar make no sense and are left out"
            );
        }
        Ok(events)
    }
}

/// Reads an event; `None` when it has no usable id or time.
pub(crate) fn parse_item(value: &Value) -> Option<AgendaItem> {
    let event = parse_event(value).ok()?;
    let object = value.as_object()?;
    let sensitivity = string(object, "sensitivity").unwrap_or_default();
    Some(AgendaItem {
        event,
        people: people(object.get("attendees")),
        preview: own_words(string(object, "bodyPreview").unwrap_or_default()),
        is_private: ["private", "confidential"]
            .iter()
            .any(|kind| sensitivity.eq_ignore_ascii_case(kind)),
    })
}

/// `attendees` without the rooms (`resource`) and without entries that name nobody.
fn people(value: Option<&Value>) -> Vec<Invited> {
    let kind = |attendee: &Value, name: &str| {
        attendee
            .get("type")
            .and_then(Value::as_str)
            .is_some_and(|kind| kind.eq_ignore_ascii_case(name))
    };
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|attendee| !kind(attendee, "resource"))
        .filter_map(|attendee| {
            Some(Invited {
                mailbox: messages::mailbox(attendee)?,
                response: response(attendee.get("status")),
                optional: kind(attendee, "optional"),
            })
        })
        .take(MAX_INVITED)
        .collect()
}

/// A description's own words: what is above the rule Teams draws.
pub(crate) fn own_words(preview: &str) -> String {
    let own = preview.split(RULE).next().unwrap_or_default();
    text::one_line(own, MAX_PREVIEW_CHARS)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use serde_json::json;

    use super::*;

    fn event(more: &Value) -> Value {
        let mut event = json!({
            "id": "e1",
            "subject": "Platform stand-up",
            "start": {"dateTime": "2026-12-17T13:00:00.0000000", "timeZone": "UTC"},
            "end": {"dateTime": "2026-12-17T13:15:00.0000000", "timeZone": "UTC"}
        });
        for (name, value) in more.as_object().unwrap() {
            event[name] = value.clone();
        }
        event
    }

    #[test]
    fn a_meeting_has_its_people_and_its_words() {
        let person = |name: &str, kind: &str, response: &str| {
            json!({
                "type": kind,
                "status": {"response": response, "time": "0001-01-01T00:00:00Z"},
                "emailAddress": {"name": name, "address": format!("{name}@example.com")}
            })
        };
        let item = parse_item(&event(&json!({
            "attendees": [
                person("jonas", "required", "accepted"),
                person("lena", "Optional", "tentativelyAccepted"),
                person("room-4", "resource", "accepted"),
                {"type": "required", "emailAddress": {"name": "", "address": ""}},
                person("sam", "required", "none"),
                "nonsense"
            ],
            "bodyPreview": "What moved yesterday.\r\nFifteen minutes.\r\n\r\n\
                ________________________________\r\nMicrosoft Teams  Meeting ID: 123",
            "sensitivity": "Private"
        })))
        .unwrap();
        let people: Vec<_> = item
            .people
            .iter()
            .map(|person| {
                (
                    person.mailbox.name.as_str(),
                    person.response,
                    person.optional,
                )
            })
            .collect();
        assert_eq!(
            people,
            [
                ("jonas", ResponseState::Accepted, false),
                ("lena", ResponseState::Tentative, true),
                ("sam", ResponseState::None, false),
            ]
        );
        assert_eq!(item.preview, "What moved yesterday. Fifteen minutes.");
        assert!(item.is_private);
        let shown = format!("{item:?}");
        assert!(
            !shown.contains("jonas") && !shown.contains("moved"),
            "{shown}"
        );
        assert!(!shown.contains("stand-up"), "{shown}");
    }

    #[test]
    fn what_is_missing_is_empty() {
        for more in [
            json!({}),
            json!({"attendees": null, "bodyPreview": null, "sensitivity": "normal"}),
            json!({"attendees": {}, "bodyPreview": 4, "sensitivity": 1}),
        ] {
            let item = parse_item(&event(&more)).unwrap();
            assert_eq!(
                (item.people.len(), item.preview.as_str()),
                (0, ""),
                "{more}"
            );
            assert!(!item.is_private);
        }
        assert_eq!(parse_item(&json!({"id": "e1"})), None);
        assert_eq!(parse_item(&json!([])), None);
    }

    #[test]
    fn a_meeting_of_thousands_keeps_the_first() {
        let many: Vec<Value> = (0..=MAX_INVITED)
            .map(|n| json!({"emailAddress": {"address": format!("p{n}@example.com")}}))
            .collect();
        let item = parse_item(&event(&json!({ "attendees": many }))).unwrap();
        assert_eq!(item.people.len(), MAX_INVITED);
    }

    proptest! {
        #[test]
        fn any_preview_is_one_short_line(text in "(\\PC|[\\r\\n_]){0,400}") {
            let words = own_words(&text);
            prop_assert!(words.chars().count() <= MAX_PREVIEW_CHARS);
            prop_assert!(!words.contains(['\r', '\n']));
        }
    }
}
