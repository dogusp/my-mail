//! Meeting messages: what an invitation says, what became of it, and the user's answer.
//!
//! An invitation is an `eventMessageRequest`; its `event` is the meeting in the user's calendar,
//! which Exchange puts there when the invitation arrives, and which is what an answer is given to
//! (<https://learn.microsoft.com/graph/api/eventmessage-get>, example 2; `event-accept`,
//! `event-tentativelyaccept`, `event-decline`; read 2026-12-22). The event is the truth: it
//! follows later updates, while the message keeps saying what it said. The message is what is left
//! when the event is gone.
//!
//! The message is asked for as Microsoft shows it, with
//! `$expand=microsoft.graph.eventMessage/event` and **without** `$select`: the properties of
//! `eventMessage` belong to a type derived from `message`, selecting them is documented nowhere,
//! and a refused request would leave the invitation without its buttons.

use std::fmt;

use reqwest::header::HeaderValue;
use serde_json::{Value, json};

use crate::calendar::{
    CalendarEvent, EventId, EventKind, IN_UTC, MeetingTime, TimeSpan, event_kind, location,
    meeting_time, parse_event, written_moment,
};
use crate::client::{Call, GraphClient, IMMUTABLE_IDS, Repeat, unexpected};
use crate::error::GraphError;
use crate::folders::boolean;
use crate::messages::MessageId;
use crate::pages::{parse_object, string};
use crate::recurrence::{Recurrence, parse_recurrence};
use crate::tokens::AccessTokens;

/// `$expand`: the meeting in the calendar.
const EXPAND_EVENT: &str = "microsoft.graph.eventMessage/event";

/// What a meeting message is about (`meetingMessageType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeetingMessageKind {
    /// An invitation, or an update of one.
    Request,
    /// The meeting was cancelled.
    Cancelled,
    /// Somebody accepted the user's invitation.
    Accepted,
    /// Somebody said maybe.
    Tentative,
    /// Somebody declined.
    Declined,
    /// Something else.
    Other,
}

/// A meeting message.
///
/// `Debug` shows states and times, never a place.
#[derive(Clone, PartialEq, Eq)]
pub struct MeetingMessage {
    /// What it is about.
    pub kind: MeetingMessageKind,
    /// A newer invitation to the same meeting replaced this one.
    pub is_out_of_date: bool,
    /// Single, or what it is to a series.
    pub event_kind: EventKind,
    /// The meeting's time as the message says it; a series' is its first meeting's. The event's
    /// own ([`MeetingMessage::time`]) is newer.
    pub said_time: Option<MeetingTime>,
    /// The place as the message says it; empty when it says none.
    pub said_location: String,
    /// How the meeting repeats, as the message says it.
    pub recurrence: Option<Recurrence>,
    /// The time before this update, when it changed.
    pub previous_time: Option<MeetingTime>,
    /// The place before this update, when it changed.
    pub previous_location: Option<String>,
    /// The other time somebody proposes with their answer.
    pub proposed_time: Option<MeetingTime>,
    /// The meeting in the user's calendar; `None` when it is not there (any more).
    pub event: Option<CalendarEvent>,
}

impl fmt::Debug for MeetingMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MeetingMessage")
            .field("kind", &self.kind)
            .field("is_out_of_date", &self.is_out_of_date)
            .field("event_kind", &self.event_kind)
            .field("said_time", &self.said_time)
            .field("event", &self.event)
            .finish_non_exhaustive()
    }
}

/// What can be done with a meeting message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeetingState<'a> {
    /// The invitation can be answered, or its answer changed, through this event, whose
    /// [`response`](CalendarEvent::response) is the answer so far.
    Open(&'a CalendarEvent),
    /// The meeting was cancelled. The event is there until it is taken out of the calendar
    /// ([`GraphClient::remove_event`]).
    Cancelled(Option<&'a CalendarEvent>),
    /// A newer invitation replaced this one: that is the one to answer.
    OutOfDate,
    /// The meeting is not in the calendar: it was declined or deleted, and nothing can be
    /// answered.
    NotInCalendar,
    /// The user organises the meeting: there is nothing to answer.
    Own(&'a CalendarEvent),
    /// Somebody's answer, or another message about a meeting.
    Notice,
}

impl MeetingMessage {
    /// When the meeting is: as the calendar has it, or else as the message said.
    #[must_use]
    pub fn time(&self) -> Option<MeetingTime> {
        self.event
            .as_ref()
            .map(|event| event.time)
            .or(self.said_time)
    }

    /// Where the meeting is: as the calendar has it, or else as the message said.
    #[must_use]
    pub fn location(&self) -> &str {
        self.event
            .as_ref()
            .map_or(&self.said_location, |event| &event.location)
    }

    /// What can be done with it.
    #[must_use]
    pub fn state(&self) -> MeetingState<'_> {
        let event = self.event.as_ref();
        match (self.kind, event) {
            (MeetingMessageKind::Cancelled, _) => MeetingState::Cancelled(event),
            (MeetingMessageKind::Request, Some(event)) if event.is_cancelled => {
                MeetingState::Cancelled(Some(event))
            }
            (MeetingMessageKind::Request, _) if self.is_out_of_date => MeetingState::OutOfDate,
            (MeetingMessageKind::Request, None) => MeetingState::NotInCalendar,
            (MeetingMessageKind::Request, Some(event)) if event.is_organizer => {
                MeetingState::Own(event)
            }
            (MeetingMessageKind::Request, Some(event)) => MeetingState::Open(event),
            _ => MeetingState::Notice,
        }
    }
}

/// What the user answers. Another time can be proposed with a maybe or a no only, as Microsoft
/// has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeetingReply {
    /// Accept.
    Accept,
    /// Maybe.
    Tentative {
        /// Another time.
        propose: Option<TimeSpan>,
    },
    /// Decline. Exchange takes the meeting out of the calendar.
    Decline {
        /// Another time.
        propose: Option<TimeSpan>,
    },
}

/// An answer to an invitation. `Debug` does not show the comment.
#[derive(Clone, PartialEq, Eq)]
pub struct MeetingAnswer {
    /// The answer.
    pub reply: MeetingReply,
    /// A few words to the organiser; empty for none.
    pub comment: String,
    /// Whether the organiser gets the answer, or only the user's calendar. An organiser who asked
    /// for none ([`OrganizerAsks::response_requested`](crate::OrganizerAsks::response_requested)) should get none. A comment and a proposed
    /// time are for the organiser: with either, the answer is always sent.
    pub tell_organizer: bool,
}

impl fmt::Debug for MeetingAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MeetingAnswer")
            .field("reply", &self.reply)
            .field("tell_organizer", &self.tell_organizer)
            .finish_non_exhaustive()
    }
}

impl MeetingAnswer {
    /// The action's name and its parameters.
    fn request(&self) -> (&'static str, Value) {
        let (action, propose) = match self.reply {
            MeetingReply::Accept => ("accept", None),
            MeetingReply::Tentative { propose } => ("tentativelyAccept", propose),
            MeetingReply::Decline { propose } => ("decline", propose),
        };
        let mut body = json!({"sendResponse": self.is_sent()});
        if !self.comment.is_empty() {
            body["comment"] = json!(self.comment);
        }
        if let Some(span) = propose {
            body["proposedNewTime"] = json!({
                "start": written_moment(span.start()),
                "end": written_moment(span.end()),
            });
        }
        (action, body)
    }

    /// Whether a mail goes to the organiser.
    fn is_sent(&self) -> bool {
        let proposes = matches!(
            self.reply,
            MeetingReply::Tentative { propose: Some(_) }
                | MeetingReply::Decline { propose: Some(_) }
        );
        self.tell_organizer || proposes || !self.comment.is_empty()
    }
}

impl<T: AccessTokens> GraphClient<T> {
    /// Opens a meeting message: the meeting it is about and what became of it. `None` when the
    /// message does not exist (any more).
    ///
    /// # Errors
    ///
    /// Any [`GraphError`] but "not found".
    pub async fn meeting_message(
        &self,
        id: &MessageId,
    ) -> Result<Option<MeetingMessage>, GraphError> {
        let prefer: [HeaderValue; 2] = [IMMUTABLE_IDS, IN_UTC];
        let message = self.me(["messages", id.as_str()]);
        let mut url = message.clone();
        url.query_pairs_mut().append_pair("$expand", EXPAND_EVENT);
        let answer = match self.get_item(url, &prefer).await? {
            Some(answer) => answer,
            // Not documented: what is missing may be the event and not the message.
            None => match self.get_item(message, &prefer).await? {
                Some(answer) => answer,
                None => return Ok(None),
            },
        };
        parse_object(&answer.bytes)
            .and_then(|message| parse_meeting(&message))
            .map(Some)
            .map_err(|problem| unexpected(answer.status, problem))
    }

    /// Answers an invitation (`POST /me/events/{id}/accept`, `/tentativelyAccept` or `/decline`)
    /// through its event ([`MeetingState::Open`]). An answer replaces the one before.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]. [`GraphError::OutcomeUnknown`] when an answer that sends the organiser
    /// a mail may or may not have been given: read the event ([`GraphClient::event`]) before
    /// giving it again. "Not found" means the meeting left the calendar. Microsoft refuses
    /// (`400`) a proposed time the organiser does not allow
    /// ([`OrganizerAsks::allows_proposals`](crate::OrganizerAsks::allows_proposals)).
    pub async fn answer_meeting(
        &self,
        event: &EventId,
        answer: &MeetingAnswer,
    ) -> Result<(), GraphError> {
        let (action, body) = answer.request();
        let repeat = if answer.is_sent() {
            Repeat::Never
        } else {
            Repeat::Harmless
        };
        let url = self.me(["events", event.as_str(), action]);
        self.done(&Call::post(url, repeat).prefer(IMMUTABLE_IDS).json(&body))
            .await
    }
}

/// Reads a meeting message, with its event when there is one. An event that cannot be read is an
/// error: taken for missing, it would say the meeting is not in the calendar.
pub(crate) fn parse_meeting(message: &Value) -> Result<MeetingMessage, &'static str> {
    let object = message.as_object().ok_or("the message is not an object")?;
    let all_day = object.get("isAllDay").and_then(boolean).unwrap_or(false);
    let time = |start: &str, end: &str| meeting_time(object.get(start), object.get(end), all_day);
    let named = |place: Option<&Value>| Some(location(place)).filter(|name| !name.is_empty());
    let proposed = object.get("proposedNewTime");
    Ok(MeetingMessage {
        kind: kind(string(object, "meetingMessageType")),
        is_out_of_date: object.get("isOutOfDate").and_then(boolean).unwrap_or(false)
            || string(object, "meetingRequestType")
                .is_some_and(|kind| kind.eq_ignore_ascii_case("outdated")),
        event_kind: event_kind(object),
        said_time: time("startDateTime", "endDateTime"),
        said_location: location(object.get("location")),
        recurrence: parse_recurrence(object.get("recurrence")),
        previous_time: time("previousStartDateTime", "previousEndDateTime"),
        previous_location: named(object.get("previousLocation")),
        proposed_time: proposed
            .and_then(|slot| meeting_time(slot.get("start"), slot.get("end"), all_day)),
        event: match object.get("event") {
            None | Some(Value::Null) => None,
            Some(event) => Some(parse_event(event)?),
        },
    })
}

fn kind(name: Option<&str>) -> MeetingMessageKind {
    let is = |expected: &str| name.is_some_and(|name| name.eq_ignore_ascii_case(expected));
    if is("meetingRequest") {
        MeetingMessageKind::Request
    } else if is("meetingCancelled") {
        MeetingMessageKind::Cancelled
    } else if is("meetingAccepted") {
        MeetingMessageKind::Accepted
    } else if is("meetingTenativelyAccepted") || is("meetingTentativelyAccepted") {
        // Graph's own name lacks a "t" (its metadata and the eventMessage page); the
        // eventMessageRequest page spells it right.
        MeetingMessageKind::Tentative
    } else if is("meetingDeclined") {
        MeetingMessageKind::Declined
    } else {
        MeetingMessageKind::Other
    }
}

#[cfg(test)]
mod tests {
    use my_mail_model::Timestamp;

    use super::*;

    fn event(change: impl FnOnce(&mut Value)) -> Value {
        let mut event = json!({
            "id": "event-1",
            "start": {"dateTime": "2026-12-17T13:00:00", "timeZone": "UTC"},
            "end": {"dateTime": "2026-12-17T14:00:00", "timeZone": "UTC"},
            "location": {"displayName": "Room 5"}
        });
        change(&mut event);
        event
    }

    fn message(change: impl FnOnce(&mut Value)) -> MeetingMessage {
        let mut message = json!({
            "meetingMessageType": "meetingRequest",
            "startDateTime": {"dateTime": "2026-12-16T13:00:00", "timeZone": "UTC"},
            "endDateTime": {"dateTime": "2026-12-16T14:00:00", "timeZone": "UTC"},
            "location": {"displayName": "Room 4"},
            "event": event(|_| {})
        });
        change(&mut message);
        parse_meeting(&message).unwrap()
    }

    fn at(millis: i64) -> Timestamp {
        Timestamp::from_unix_millis(millis)
    }

    #[test]
    fn the_calendar_knows_better_than_the_message() {
        let updated = message(|_| {});
        assert_eq!(updated.location(), "Room 5");
        assert_eq!(updated.time(), updated.event.as_ref().map(|e| e.time));
        assert_ne!(updated.time(), updated.said_time);
        let gone = message(|m| m["event"] = Value::Null);
        assert_eq!(gone.location(), "Room 4");
        assert_eq!(gone.time(), gone.said_time);
        assert!(gone.said_time.is_some());
    }

    #[test]
    fn the_state_says_what_can_be_done() {
        assert!(
            matches!(message(|_| {}).state(), MeetingState::Open(event) if event.id.as_str() == "event-1")
        );
        assert!(matches!(
            message(|m| m["meetingMessageType"] = json!("meetingCancelled")).state(),
            MeetingState::Cancelled(Some(_))
        ));
        assert_eq!(
            message(|m| {
                m["meetingMessageType"] = json!("meetingCancelled");
                m["event"] = Value::Null;
            })
            .state(),
            MeetingState::Cancelled(None)
        );
        // An invitation whose meeting was cancelled since, even when it is out of date.
        assert!(matches!(
            message(|m| {
                m["isOutOfDate"] = json!(true);
                m["event"] = event(|e| e["isCancelled"] = json!(true));
            })
            .state(),
            MeetingState::Cancelled(Some(_))
        ));
        assert_eq!(
            message(|m| m["isOutOfDate"] = json!(true)).state(),
            MeetingState::OutOfDate
        );
        assert_eq!(
            message(|m| m["meetingRequestType"] = json!("outdated")).state(),
            MeetingState::OutOfDate
        );
        assert_eq!(
            message(|m| m["event"] = Value::Null).state(),
            MeetingState::NotInCalendar
        );
        assert!(matches!(
            message(|m| m["event"] = event(|e| e["isOrganizer"] = json!(true))).state(),
            MeetingState::Own(_)
        ));
        for notice in [
            "none",
            "meetingAccepted",
            "meetingTenativelyAccepted",
            "meetingDeclined",
            "newer",
        ] {
            assert_eq!(
                message(|m| m["meetingMessageType"] = json!(notice)).state(),
                MeetingState::Notice,
                "{notice}"
            );
        }
    }

    #[test]
    fn both_spellings_of_tentatively_are_read() {
        for name in ["meetingTenativelyAccepted", "MeetingTentativelyAccepted"] {
            assert_eq!(kind(Some(name)), MeetingMessageKind::Tentative);
        }
        assert_eq!(kind(None), MeetingMessageKind::Other);
    }

    #[test]
    fn an_event_that_cannot_be_read_is_not_taken_for_missing() {
        let broken = json!({"meetingMessageType": "meetingRequest", "event": {"id": "e"}});
        assert_eq!(
            parse_meeting(&broken).err(),
            Some("an event has no usable time")
        );
        assert_eq!(
            parse_meeting(&json!([])).err(),
            Some("the message is not an object")
        );
    }

    #[test]
    fn an_answer_is_written_as_microsoft_takes_it() {
        let span = TimeSpan::new(at(1_797_512_400_000), at(1_797_516_000_000));
        let answer = |reply, comment: &str, tell_organizer| {
            MeetingAnswer {
                reply,
                comment: comment.into(),
                tell_organizer,
            }
            .request()
        };
        assert_eq!(
            answer(MeetingReply::Accept, "", true),
            ("accept", json!({"sendResponse": true}))
        );
        assert_eq!(
            answer(MeetingReply::Tentative { propose: None }, "", false),
            ("tentativelyAccept", json!({"sendResponse": false}))
        );
        // Words for the organiser are sent to the organiser.
        assert_eq!(
            answer(MeetingReply::Accept, "See you", false),
            (
                "accept",
                json!({"sendResponse": true, "comment": "See you"})
            )
        );
        // A proposal with `sendResponse: false` would be refused.
        assert_eq!(
            answer(MeetingReply::Decline { propose: span }, "", false),
            (
                "decline",
                json!({
                    "sendResponse": true,
                    "proposedNewTime": {
                        "start": {"dateTime": "2026-12-17T13:00:00", "timeZone": "UTC"},
                        "end": {"dateTime": "2026-12-17T14:00:00", "timeZone": "UTC"}
                    }
                })
            )
        );
    }

    #[test]
    fn debug_shows_no_words() {
        let answer = MeetingAnswer {
            reply: MeetingReply::Accept,
            comment: "secret".into(),
            tell_organizer: true,
        };
        assert!(!format!("{answer:?}").contains("secret"));
        let message = message(|m| m["event"] = event(|e| e["subject"] = json!("Room 6")));
        assert!(!format!("{message:?}").contains("Room"));
    }
}
