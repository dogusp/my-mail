//! An event with everything the calendar shows or changes, however it was read: in a span, as a change, or
//! whole.
//!
//! <https://learn.microsoft.com/graph/api/resources/event>, `attendee`, `location` (read 2026-12-23).
//!
//! - **Times** are asked for in UTC. The zone an event was made in comes beside them
//!   ([`CalendarEvent::time_zone`]), and [`EventRecord::clock`] gives its times on that clock, which is what an
//!   event is changed in.
//! - **Who answers what is known to the organiser**: in an attendee's calendar the others often stand as "no
//!   answer". What somebody wrote with their answer is not on the event but in their mail
//!   ([`MeetingMessage`](crate::MeetingMessage)).
//! - A series as Outlook keeps it in a delta round can bring its meetings with little more than their times;
//!   [`EventRecord::is_bare`] says so and [`EventRecord::filled_from`] takes the rest from the series.

use std::fmt;

use my_mail_model::{Timestamp, address_key};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::list::OnlineMeetingProvider;
use super::rule::SeriesRule;
use super::zones::Zone;
use crate::agenda::own_words;
use crate::bodies::{BodyContent, content};
use crate::calendar::{
    CalendarEvent, EVENT_SELECT, EventKind, MeetingTime, ResponseState, TimeSpan, location,
    meeting_time, parse_event, response,
};
use crate::folders::{MAX_ID_LEN, boolean};
use crate::messages::{self, Importance, MAX_NAME_CHARS, Mailbox};
use crate::pages::string;
use crate::recurrence::CalendarDate;
use crate::text;
use crate::wall_time::WallTime;

/// Beside [`EVENT_SELECT`]: what a view of the calendar needs. `createdDateTime` and `lastModifiedDateTime`
/// "don't support $select" in a calendar view, and `occurrenceId` is in none of Microsoft's schemas.
const VIEW_SELECT: &str = "changeKey,attendees,bodyPreview,sensitivity,categories,importance,\
isReminderOn,reminderMinutesBeforeStart,hasAttachments,hideAttendees,isDraft,isOnlineMeeting,\
onlineMeetingProvider,locations,originalStart,originalEndTimeZone,transactionId";
/// The most people of one event ([`MAX_INVITED`](crate::MAX_INVITED) with rooms).
const MAX_ATTENDEES: usize = crate::agenda::MAX_INVITED;
/// The most places of one event kept.
const MAX_PLACES: usize = 50;
/// The longest reminder kept: Outlook's own longest is two weeks.
const MAX_REMINDER_MINUTES: i64 = 366 * 24 * 60;

/// `$select` for the events of a span.
pub(super) fn view_select() -> String {
    format!("{EVENT_SELECT},{VIEW_SELECT}")
}

/// `$select` for one event.
pub(super) fn whole_select() -> String {
    format!("{EVENT_SELECT},{VIEW_SELECT},body,createdDateTime,lastModifiedDateTime")
}

/// What somebody or something is to a meeting (`attendeeType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AttendeeKind {
    /// Needed.
    Required,
    /// The meeting goes on without them.
    Optional,
    /// A room or equipment.
    Resource,
}

impl AttendeeKind {
    pub(super) fn graph_name(self) -> &'static str {
        match self {
            Self::Required => "required",
            Self::Optional => "optional",
            Self::Resource => "resource",
        }
    }
}

/// Somebody invited, with what they answered. `Debug` shows no name and no address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attendee {
    /// Who.
    pub mailbox: Mailbox,
    /// Needed or not, or a room.
    pub kind: AttendeeKind,
    /// The answer, as far as this calendar knows it.
    pub answer: ResponseState,
    /// When they gave it.
    #[serde(with = "crate::stored::moment")]
    pub answered_at: Option<Timestamp>,
    /// Another time they propose.
    pub proposes: Option<TimeSpan>,
}

/// Where an event is. `Debug` does not show it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    /// Its name.
    pub name: String,
    /// The address a room is invited by.
    pub address: Option<String>,
    /// Outlook's list of rooms gave it (`conferenceRoom`).
    pub is_room: bool,
    /// Its street address and where it is on the map. Take the place over as it is to keep them; another place has
    /// [`PlaceDetails::default`].
    pub details: PlaceDetails,
}

/// What Outlook knows of a place beside its name, as it said it: kept only to be written again. It belongs to the
/// name it came with, and is not written with another.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PlaceDetails {
    name: String,
    /// `address`, `coordinates` and `locationUri`. (`locationType` is read-only, `uniqueId` "for internal use
    /// only".)
    properties: Map<String, Value>,
}

impl PlaceDetails {
    /// What to write of a place that is called `name`.
    pub(super) fn of(&self, name: &str) -> Option<&Map<String, Value>> {
        (self.name == name).then_some(&self.properties)
    }
}

impl fmt::Debug for PlaceDetails {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlaceDetails").finish_non_exhaustive()
    }
}

impl fmt::Debug for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Place")
            .field("is_room", &self.is_room)
            .finish_non_exhaustive()
    }
}

/// How much others see of an event (`sensitivity`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[allow(missing_docs, reason = "the names say it")]
pub enum Sensitivity {
    Normal,
    Personal,
    Private,
    Confidential,
}

impl Sensitivity {
    const NAMES: [(Self, &str); 4] = [
        (Self::Normal, "normal"),
        (Self::Personal, "personal"),
        (Self::Private, "private"),
        (Self::Confidential, "confidential"),
    ];

    pub(super) fn graph_name(self) -> &'static str {
        Self::NAMES
            .iter()
            .find_map(|(known, name)| (*known == self).then_some(*name))
            .unwrap_or("private")
    }

    /// Something newer than this version is private: said to be open, it might be shown to somebody.
    fn parse(value: Option<&Value>) -> Self {
        match value.and_then(Value::as_str) {
            None => Self::Normal,
            Some(name) => Self::NAMES
                .iter()
                .find_map(|(known, said)| said.eq_ignore_ascii_case(name).then_some(*known))
                .unwrap_or(Self::Private),
        }
    }

    /// Whether only the user is meant to see what it is.
    #[must_use]
    pub fn is_private(self) -> bool {
        matches!(self, Self::Private | Self::Confidential)
    }
}

/// An event, its people and all that belongs to it.
///
/// Its texts come from whoever made it: untrusted, cleaned for one line, and the body not at all. `Debug`
/// shows ids, states and times only.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a property of its own at Microsoft"
)]
pub struct EventRecord {
    /// The event as the agenda knows it.
    pub event: CalendarEvent,
    /// The version of it ([`GraphClient::change_event`](crate::GraphClient::change_event) compares it).
    pub change_key: Option<String>,
    /// Everybody invited, rooms included. The organiser may be among them.
    pub people: Vec<Attendee>,
    /// How many more are invited of whom nobody can tell who they are. As long as there are any, the list of people
    /// cannot be changed: they would be uninvited.
    pub unread_people: usize,
    /// How many more places it has that cannot be read here (one without a name, or too many): as long as there are any, the
    /// places cannot be changed.
    pub unread_places: usize,
    /// Every place, the first of which is [`CalendarEvent::location`].
    pub places: Vec<Place>,
    /// The description, when the event was read whole or in a delta round.
    pub body: Option<BodyContent>,
    /// Its first words, without what Teams adds.
    pub preview: String,
    /// The names of its categories.
    pub categories: Vec<String>,
    /// How much others see of it.
    pub sensitivity: Sensitivity,
    /// How important it is.
    pub importance: Importance,
    /// How many minutes before the start the user is reminded; `None` for no reminder.
    pub reminder: Option<u32>,
    /// It has attachments.
    pub has_attachments: bool,
    /// The invited do not see each other.
    pub hides_people: bool,
    /// The organiser changed it in Outlook and has not told the others yet.
    pub has_unsent_changes: bool,
    /// Who holds it online, when somebody my-mail knows does.
    pub online: Option<OnlineMeetingProvider>,
    /// It is held online, by whomever. That can never be taken back.
    pub is_online: bool,
    /// When this meeting of a series was to be before it was moved.
    #[serde(with = "crate::stored::moment")]
    pub original_start: Option<Timestamp>,
    /// How the series repeats, with what is needed to write it.
    pub rule: Option<SeriesRule>,
    /// The zone of its end, when it is another than that of its start (a flight).
    pub end_zone: Option<String>,
    /// The id its creator gave it, when they did ([`TransactionId`](crate::TransactionId)).
    pub transaction: Option<String>,
    /// When it was made; only when read whole or in a delta round.
    #[serde(with = "crate::stored::moment")]
    pub created_at: Option<Timestamp>,
    /// When it last changed; as [`EventRecord::created_at`].
    #[serde(with = "crate::stored::moment")]
    pub modified_at: Option<Timestamp>,
    /// It says when it is and little else: the rest is what the series says.
    pub is_bare: bool,
}

impl fmt::Debug for EventRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EventRecord")
            .field("event", &self.event)
            .field("change_key", &self.change_key)
            .field("people", &self.people.len())
            .field("sensitivity", &self.sensitivity)
            .field("reminder", &self.reminder)
            .field("is_bare", &self.is_bare)
            .finish_non_exhaustive()
    }
}

/// When an event is, on the clock of its zone: how it is written and how it is changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum EventTime {
    /// From one time to another. The two may be in different zones.
    Timed {
        /// The start.
        start: WallTime,
        /// The end.
        end: WallTime,
    },
    /// On whole days.
    AllDay {
        /// The first day.
        first: CalendarDate,
        /// The day after the last.
        until: CalendarDate,
        /// The zone they are days of. It matters to a series and to what others see of the user's time.
        zone: String,
    },
}

impl EventTime {
    /// A moment to another, on the clock of `zone`. `None` for moments no clock shows.
    #[must_use]
    pub fn timed(span: TimeSpan, zone: &Zone) -> Option<Self> {
        Some(Self::Timed {
            start: zone.wall_time(span.start())?,
            end: zone.wall_time(span.end())?,
        })
    }

    /// The day it begins on, where it is.
    #[must_use]
    pub fn day(&self) -> Option<CalendarDate> {
        match self {
            Self::Timed { start, .. } => CalendarDate::parse(start.local()),
            Self::AllDay { first, .. } => Some(*first),
        }
    }
}

impl EventRecord {
    /// Whether it is a meeting: somebody besides the user is invited, or a room.
    #[must_use]
    pub fn has_people(&self) -> bool {
        let organizer = self.event.organizer.as_ref();
        let organizer = organizer.map(|organizer| address_key(&organizer.address));
        self.unread_people > 0
            || self
                .people
                .iter()
                .any(|person| organizer.as_ref() != Some(&address_key(&person.mailbox.address)))
    }

    /// Whether changing or deleting it is up to the user. Of somebody else's meeting, what is the user's own can
    /// be changed ([`EventChanges::is_own`](crate::EventChanges::is_own)).
    #[must_use]
    pub fn is_own(&self) -> bool {
        self.event.is_organizer || self.event.response == ResponseState::Organizer
    }

    /// Its zone; UTC when Outlook's own rules or nothing at all is said of it.
    #[must_use]
    pub fn zone(&self) -> Zone {
        Zone::named(&self.event.time_zone).unwrap_or_else(Zone::utc)
    }

    /// When it is, on its own clock.
    #[must_use]
    pub fn clock(&self) -> Option<EventTime> {
        let zone = self.zone();
        match self.event.time {
            MeetingTime::Timed(span) => {
                let end_zone = self.end_zone.as_deref().and_then(Zone::named);
                Some(EventTime::Timed {
                    start: zone.wall_time(span.start())?,
                    end: end_zone.unwrap_or(zone).wall_time(span.end())?,
                })
            }
            MeetingTime::AllDay { first, until } => Some(EventTime::AllDay {
                first,
                until,
                zone: zone.microsoft()?.to_owned(),
            }),
        }
    }

    /// The day this meeting has in its series, wherever it was moved to: where the series is cut
    /// ([`SeriesRule::split_at`]). `series` is the series itself.
    #[must_use]
    pub fn day_in(&self, series: &Self) -> Option<CalendarDate> {
        let named = series.rule.as_ref().and_then(|rule| rule.zone.as_deref());
        let zone = named.and_then(Zone::named).unwrap_or_else(|| series.zone());
        match (self.original_start, self.event.time) {
            (_, MeetingTime::AllDay { first, .. }) if self.event.kind == EventKind::Occurrence => {
                Some(first)
            }
            (Some(start), _) if matches!(series.event.time, MeetingTime::AllDay { .. }) => {
                whole_day(start, &zone)
            }
            (Some(start), _) => zone.date(start),
            (None, MeetingTime::Timed(span)) => zone.date(span.start()),
            (None, MeetingTime::AllDay { first, .. }) => Some(first),
        }
    }

    /// The day a whole-day meeting has in its series, wherever it was moved to. `None` for one with hours.
    #[must_use]
    pub fn original_day(&self) -> Option<CalendarDate> {
        let MeetingTime::AllDay { first, .. } = self.event.time else {
            return None;
        };
        match self.original_start {
            // What was moved is an exception.
            Some(start) if self.event.kind != EventKind::Occurrence => {
                whole_day(start, &self.zone())
            }
            _ => Some(first),
        }
    }

    /// This meeting with everything it did not say itself taken from its series: also that it takes whole days, without
    /// which its midnights are hours.
    #[must_use]
    pub fn filled_from(self, series: &Self) -> Self {
        if !self.is_bare {
            return self;
        }
        let mut whole = series.clone();
        let own = self.event;
        whole.event = CalendarEvent {
            id: own.id,
            ical_uid: own.ical_uid,
            series_id: own.series_id.or_else(|| Some(series.event.id.clone())),
            kind: own.kind,
            time: match (own.time, series.event.time) {
                (MeetingTime::Timed(span), MeetingTime::AllDay { .. }) => {
                    whole_days(span, &series.zone()).unwrap_or(own.time)
                }
                (time, _) => time,
            },
            recurrence: None,
            ..series.event.clone()
        };
        whole.rule = None;
        whole.change_key = self.change_key;
        whole.original_start = self.original_start;
        whole.is_bare = false;
        whole
    }

    /// Whether `other`, a later reading of the same event, says something else that a person could have
    /// changed. Answers that came in meanwhile are nothing of that kind, though they change
    /// [`EventRecord::change_key`].
    ///
    /// Two descriptions are compared only when both were read. Without them, "no" means "not as far as is
    /// known", which is enough to change something else: a change says nothing of what it leaves alone.
    #[must_use]
    pub fn was_changed_in(&self, other: &Self) -> bool {
        let who = |record: &Self| {
            let mut people: Vec<_> = record
                .people
                .iter()
                .map(|person| {
                    (
                        address_key(&person.mailbox.address),
                        person.kind.graph_name(),
                    )
                })
                .collect();
            people.sort_unstable();
            people
        };
        let body = |record: &Self| match &record.body {
            None => None,
            Some(BodyContent::Html(body) | BodyContent::Text(body)) => Some(body.clone()),
        };
        let bodies_differ = matches!((body(self), body(other)), (Some(a), Some(b)) if a != b);
        bodies_differ
            || self.preview != other.preview
            || self.event.subject != other.event.subject
            || self.event.time != other.event.time
            || self.event.time_zone != other.event.time_zone
            || self.event.show_as != other.event.show_as
            || self.event.is_cancelled != other.event.is_cancelled
            || self.event.asks != other.event.asks
            || self.places != other.places
            || self.categories != other.categories
            || self.sensitivity != other.sensitivity
            || self.importance != other.importance
            || self.reminder != other.reminder
            || self.hides_people != other.hides_people
            || self.is_online != other.is_online
            || self.has_attachments != other.has_attachments
            || self.rule != other.rule
            || self.unread_people != other.unread_people
            || who(self) != who(other)
    }
}

/// Reads an event. It needs an id and a time; everything else has a default.
pub(crate) fn parse_record(value: &Value) -> Result<EventRecord, &'static str> {
    let event = parse_event(value)?;
    let object = value.as_object().ok_or("an event is not an object")?;
    let flag = |name: &str| object.get(name).and_then(boolean).unwrap_or(false);
    let end_zone = string(object, "originalEndTimeZone")
        .map(|zone| text::one_line(zone, MAX_NAME_CHARS))
        .filter(|zone| !zone.is_empty() && *zone != event.time_zone);
    let of_series = matches!(event.kind, EventKind::Occurrence | EventKind::Exception);
    let (people, unread_people) = attendees(object.get("attendees"));
    let (mut places, unread_places) = places(object.get("locations"));
    if places.is_empty() && !event.location.is_empty() {
        places.extend(object.get("location").and_then(place));
    }
    Ok(EventRecord {
        change_key: string(object, "changeKey").and_then(|key| text::identifier(key, MAX_ID_LEN)),
        people,
        unread_people,
        unread_places,
        places,
        body: match object.get("body") {
            None => None,
            body => Some(content(body)?),
        },
        preview: own_words(string(object, "bodyPreview").unwrap_or_default()),
        categories: object
            .get("categories")
            .and_then(messages::categories)
            .unwrap_or_default(),
        sensitivity: Sensitivity::parse(object.get("sensitivity")),
        importance: object
            .get("importance")
            .and_then(messages::importance)
            .unwrap_or(Importance::Normal),
        reminder: flag("isReminderOn").then(|| {
            object
                .get("reminderMinutesBeforeStart")
                .and_then(Value::as_i64)
                .map(|minutes| minutes.clamp(0, MAX_REMINDER_MINUTES))
                .and_then(|minutes| u32::try_from(minutes).ok())
                .unwrap_or(0)
        }),
        has_attachments: flag("hasAttachments"),
        hides_people: flag("hideAttendees"),
        has_unsent_changes: flag("isDraft"),
        online: object
            .get("onlineMeetingProvider")
            .and_then(OnlineMeetingProvider::parse),
        is_online: flag("isOnlineMeeting"),
        original_start: object.get("originalStart").and_then(messages::time),
        rule: SeriesRule::parse(object.get("recurrence")),
        end_zone,
        transaction: string(object, "transactionId")
            .and_then(|id| text::identifier(id, MAX_ID_LEN)),
        created_at: object.get("createdDateTime").and_then(messages::time),
        modified_at: object.get("lastModifiedDateTime").and_then(messages::time),
        is_bare: of_series && !object.contains_key("subject"),
        event,
    })
}

/// Those who are invited, and how many more there are that could not be read.
fn attendees(value: Option<&Value>) -> (Vec<Attendee>, usize) {
    let all = value
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let people: Vec<Attendee> = all
        .iter()
        .filter_map(attendee)
        .take(MAX_ATTENDEES)
        .collect();
    let unread = all.len() - people.len();
    (people, unread)
}

fn attendee(value: &Value) -> Option<Attendee> {
    let object: &Map<String, Value> = value.as_object()?;
    let kind = string(object, "type").unwrap_or_default();
    let status = object.get("status");
    let proposed = object.get("proposedNewTime").and_then(|slot| {
        match meeting_time(slot.get("start"), slot.get("end"), false)? {
            MeetingTime::Timed(span) => Some(span),
            MeetingTime::AllDay { .. } => None,
        }
    });
    Some(Attendee {
        mailbox: messages::mailbox(value)?,
        kind: if kind.eq_ignore_ascii_case("optional") {
            AttendeeKind::Optional
        } else if kind.eq_ignore_ascii_case("resource") {
            AttendeeKind::Resource
        } else {
            AttendeeKind::Required
        },
        answer: response(status),
        answered_at: status
            .and_then(|status| status.get("time"))
            .and_then(messages::time)
            // "0001-01-01T00:00:00Z": never.
            .filter(|at| at.unix_millis() > 0),
        proposes: proposed,
    })
}

/// The places, and how many more there are of which something would be lost. Outlook's empty entry is none.
fn places(value: Option<&Value>) -> (Vec<Place>, usize) {
    let all = value
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let said = |value: &&Value| {
        [
            "displayName",
            "address",
            "coordinates",
            "locationEmailAddress",
        ]
        .iter()
        .any(|name| match value.get(*name) {
            None | Some(Value::Null) => false,
            Some(Value::String(text)) => !text.trim().is_empty(),
            Some(Value::Object(parts)) => parts
                .values()
                .any(|part| !part.is_null() && part.as_str() != Some("")),
            Some(_) => true,
        })
    };
    let places: Vec<Place> = all.iter().filter_map(place).take(MAX_PLACES).collect();
    let count = all.iter().filter(said).count();
    let unread = count.saturating_sub(places.len());
    (places, unread)
}

pub(super) fn place(value: &Value) -> Option<Place> {
    let name = location(Some(value));
    let object = value.as_object()?;
    let properties = ["address", "coordinates", "locationUri"]
        .into_iter()
        .filter_map(|name| Some((name.to_owned(), object.get(name)?.clone())))
        .filter(|(_, value)| !value.is_null() && value.as_object().is_none_or(|it| !it.is_empty()))
        .collect();
    (!name.is_empty()).then(|| Place {
        details: PlaceDetails {
            name: name.clone(),
            properties,
        },
        name,
        address: string(object, "locationEmailAddress")
            .and_then(|address| text::address(address, MAX_ID_LEN))
            .map(str::to_owned),
        is_room: string(object, "locationType")
            .is_some_and(|kind| kind.eq_ignore_ascii_case("conferenceRoom")),
    })
}

/// The day that begins at `at`. Microsoft says nowhere whether that is UTC's midnight or the one of its zone, which can be
/// more than half a day apart; when it is neither, noon is on the right day nearly everywhere.
fn whole_day(at: Timestamp, zone: &Zone) -> Option<CalendarDate> {
    let day = 24 * 3_600_000;
    let later = |by: i64| Timestamp::from_unix_millis(at.unix_millis().saturating_add(by));
    if at.unix_millis().rem_euclid(day) != 0 {
        let local = zone.date(at);
        if local.is_some() && local != zone.date(later(-1)) {
            return local;
        }
    }
    Zone::utc().date(later(day / 2))
}

/// The days between two midnights.
fn whole_days(span: TimeSpan, zone: &Zone) -> Option<MeetingTime> {
    let first = whole_day(span.start(), zone)?;
    let until = whole_day(span.end(), zone)?;
    let until = until.max(first.plus_days(1));
    Some(MeetingTime::AllDay { first, until })
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use serde_json::json;

    use super::*;

    fn at(text: &str) -> Timestamp {
        text::parse_timestamp(text).unwrap()
    }

    fn event(more: &Value) -> Value {
        let mut event = json!({
            "id": "FAKE-e1",
            "subject": "Design review",
            "isOrganizer": true,
            "originalStartTimeZone": "W. Europe Standard Time",
            "originalEndTimeZone": "W. Europe Standard Time",
            "start": {"dateTime": "2026-12-15T12:00:00.0000000", "timeZone": "UTC"},
            "end": {"dateTime": "2026-12-15T13:00:00.0000000", "timeZone": "UTC"}
        });
        for (name, value) in more.as_object().unwrap() {
            event[name] = value.clone();
        }
        event
    }

    fn record(more: &Value) -> EventRecord {
        parse_record(&event(more)).unwrap()
    }

    fn person(name: &str, kind: &str, answer: &str) -> Value {
        json!({
            "type": kind,
            "status": {"response": answer, "time": "2026-12-14T09:00:00Z"},
            "emailAddress": {"name": name, "address": format!("{name}@example.com")}
        })
    }

    #[test]
    fn people_have_their_answers_and_proposals() {
        let mut lena = person("lena", "optional", "declined");
        lena["proposedNewTime"] = json!({
            "start": {"dateTime": "2026-12-16T12:00:00.0000000", "timeZone": "UTC"},
            "end": {"dateTime": "2026-12-16T13:00:00.0000000", "timeZone": "UTC"}
        });
        let mut sam = person("sam", "unheardOf", "none");
        sam["status"]["time"] = json!("0001-01-01T00:00:00Z");
        let record = record(&json!({
            "attendees": [person("jonas", "required", "accepted"), lena, sam,
                person("room-4", "Resource", "accepted"), {"emailAddress": {}}, 7]
        }));
        let people: Vec<_> = record
            .people
            .iter()
            .map(|person| (person.kind, person.answer, person.answered_at.is_some()))
            .collect();
        assert_eq!(
            people,
            [
                (AttendeeKind::Required, ResponseState::Accepted, true),
                (AttendeeKind::Optional, ResponseState::Declined, true),
                (AttendeeKind::Required, ResponseState::None, false),
                (AttendeeKind::Resource, ResponseState::Accepted, true),
            ]
        );
        assert_eq!(
            record.people[1].proposes.unwrap().start(),
            at("2026-12-16T12:00:00Z")
        );
        assert!(record.has_people() && record.is_own());
        let shown = format!("{record:?} {:?}", record.people[0]);
        assert!(
            !shown.contains("jonas") && !shown.contains("Design"),
            "{shown}"
        );
    }

    #[test]
    fn the_organiser_alone_is_no_meeting() {
        let me = json!({"emailAddress": {"name": "Me", "address": "me@example.com"}});
        let mut alone =
            json!({"organizer": me, "attendees": [person("ME", "required", "organizer")]});
        assert!(!record(&alone).has_people());
        alone["attendees"] = json!([person("jonas", "required", "none")]);
        assert!(record(&alone).has_people());
        assert!(!record(&json!({})).has_people());
        let at = |address: &str| json!({"emailAddress": {"address": address}});
        let one = record(&json!({
            "organizer": at("me@m\u{fc}nchen.example"), "attendees": [at("me@xn--mnchen-3ya.example")]
        }));
        assert!(!one.has_people());
        let two = record(&json!({
            "organizer": at("me@m\u{fc}nchen.example"), "attendees": [at("me@munchen.example")]
        }));
        assert!(two.has_people());
    }

    #[test]
    fn everything_else_is_read_with_its_defaults() {
        let full = record(&json!({
            "changeKey": "FAKEkey==", "categories": ["Blue category", " "], "sensitivity": "Confidential",
            "importance": "high", "isReminderOn": true, "reminderMinutesBeforeStart": 15,
            "hasAttachments": true, "hideAttendees": true, "isDraft": true, "isOnlineMeeting": true,
            "onlineMeetingProvider": "teamsForBusiness", "transactionId": "FAKE-t",
            "body": {"contentType": "html", "content": "<p>Hello</p>"},
            "bodyPreview": "Hello\r\n______________________________\r\nJoin",
            "location": {"displayName": "Room 4"},
            "locations": [
                {"displayName": "Room 4", "locationType": "conferenceRoom", "locationEmailAddress": "room4@example.com"},
                {"displayName": ""}, {"displayName": "Harry's Bar", "locationEmailAddress": "a\u{200b}b@example.com"}
            ],
            "createdDateTime": "2026-12-01T09:00:00Z", "lastModifiedDateTime": "2026-12-02T09:00:00Z"
        }));
        assert_eq!(full.change_key.as_deref(), Some("FAKEkey=="));
        assert_eq!(full.categories, ["Blue category"]);
        assert!(full.sensitivity.is_private());
        assert_eq!(
            (full.importance, full.reminder),
            (Importance::High, Some(15))
        );
        assert!(
            full.has_attachments && full.hides_people && full.has_unsent_changes && full.is_online
        );
        assert_eq!(full.online, Some(OnlineMeetingProvider::Teams));
        assert_eq!(full.preview, "Hello");
        assert_eq!(
            full.body,
            Some(BodyContent::Html("<p>Hello</p>".to_owned()))
        );
        assert_eq!(full.places.len(), 2);
        assert_eq!(full.places[0].address.as_deref(), Some("room4@example.com"));
        assert!(full.places[0].is_room && !full.places[1].is_room);
        assert_eq!(full.places[1].address, None);
        assert_eq!(full.created_at, Some(at("2026-12-01T09:00:00Z")));

        let bare = record(
            &json!({"location": {"displayName": "Room 4"}, "reminderMinutesBeforeStart": 15}),
        );
        assert_eq!(
            (bare.reminder, bare.sensitivity),
            (None, Sensitivity::Normal)
        );
        assert_eq!(bare.places[0].name, "Room 4");
        assert_eq!((bare.body.clone(), bare.end_zone.clone()), (None, None));
        assert!(!bare.is_bare);
        // Newer than this version: rather too private than too open.
        assert!(
            record(&json!({"sensitivity": "secret"}))
                .sensitivity
                .is_private()
        );
        let odd = record(&json!({"isReminderOn": true, "reminderMinutesBeforeStart": -5}));
        assert_eq!(odd.reminder, Some(0));
        let odd = record(&json!({"isReminderOn": true}));
        assert_eq!(odd.reminder, Some(0));
        assert!(parse_record(&event(&json!({"body": {"contentType": "rtf"}}))).is_err());
        assert!(parse_record(&json!({"id": "x"})).is_err());
    }

    #[test]
    fn an_event_is_on_its_own_clock() {
        let Some(EventTime::Timed { start, end }) = record(&json!({})).clock() else {
            panic!("a timed event");
        };
        assert_eq!(
            (start.local(), start.zone()),
            ("2026-12-15T13:00:00", "W. Europe Standard Time")
        );
        assert_eq!(end.local(), "2026-12-15T14:00:00");
        let flight = record(&json!({"originalEndTimeZone": "Turkey Standard Time"}));
        let Some(EventTime::Timed { end, .. }) = flight.clock() else {
            panic!("a timed event");
        };
        assert_eq!(
            (end.local(), end.zone()),
            ("2026-12-15T16:00:00", "Turkey Standard Time")
        );
        let custom = record(&json!({
            "originalStartTimeZone": "tzone://Microsoft/Custom", "originalEndTimeZone": "tzone://Microsoft/Custom"
        }));
        assert_eq!(
            custom.clock().unwrap().day(),
            CalendarDate::new(2026, 12, 15)
        );
        let Some(EventTime::Timed { start, .. }) = custom.clock() else {
            panic!("a timed event");
        };
        assert_eq!(
            (start.local(), start.zone()),
            ("2026-12-15T12:00:00", "UTC")
        );
        let day = record(&json!({
            "isAllDay": true,
            "start": {"dateTime": "2026-12-15T00:00:00.0000000", "timeZone": "UTC"},
            "end": {"dateTime": "2026-12-17T00:00:00.0000000", "timeZone": "UTC"}
        }));
        assert_eq!(
            day.clock(),
            Some(EventTime::AllDay {
                first: CalendarDate::new(2026, 12, 15).unwrap(),
                until: CalendarDate::new(2026, 12, 17).unwrap(),
                zone: "W. Europe Standard Time".to_owned()
            })
        );
    }

    #[test]
    fn a_meeting_knows_its_day_in_the_series() {
        let series = record(&json!({
            "type": "seriesMaster", "originalStartTimeZone": "Tokyo Standard Time",
            "recurrence": {"pattern": {"type": "daily", "interval": 1}, "range": {"type": "noEnd", "startDate": "2026-12-15"}}
        }));
        // 22:00 UTC is 7:00 of the next day in Tokyo, and it was moved to the day after.
        let moved = record(&json!({"type": "exception", "originalStart": "2026-12-15T22:00:00Z"}));
        assert_eq!(moved.day_in(&series), CalendarDate::new(2026, 12, 16));
        let plain = record(&json!({
            "type": "occurrence", "start": {"dateTime": "2026-12-15T22:00:00", "timeZone": "UTC"},
            "end": {"dateTime": "2026-12-15T23:00:00", "timeZone": "UTC"}
        }));
        assert_eq!(plain.day_in(&series), CalendarDate::new(2026, 12, 16));
        let mut elsewhere = series.clone();
        elsewhere.rule.as_mut().unwrap().zone = Some("UTC".to_owned());
        assert_eq!(plain.day_in(&elsewhere), CalendarDate::new(2026, 12, 15));

        let days = json!({
            "isAllDay": true, "start": {"dateTime": "2026-12-16T00:00:00", "timeZone": "UTC"},
            "end": {"dateTime": "2026-12-17T00:00:00", "timeZone": "UTC"}, "type": "seriesMaster"
        });
        let whole_days = record(&days);
        let mut one = days.clone();
        one["type"] = json!("occurrence");
        assert_eq!(
            record(&one).day_in(&whole_days),
            CalendarDate::new(2026, 12, 16)
        );
        one["type"] = json!("exception");
        assert_eq!(
            record(&one).day_in(&whole_days),
            CalendarDate::new(2026, 12, 16)
        );
        for midnight in [
            "2026-12-14T00:00:00Z",
            "2026-12-13T21:00:00Z",
            "2026-12-14T08:00:00Z",
        ] {
            one["originalStart"] = json!(midnight);
            assert_eq!(
                record(&one).day_in(&whole_days),
                CalendarDate::new(2026, 12, 14)
            );
        }
    }

    #[test]
    fn a_bare_meeting_takes_the_rest_from_its_series() {
        let series = record(&json!({
            "type": "seriesMaster", "attendees": [person("jonas", "required", "accepted")],
            "recurrence": {"pattern": {"type": "daily", "interval": 1}, "range": {"type": "noEnd", "startDate": "2026-12-15"}}
        }));
        let bare = parse_record(&json!({
            "id": "FAKE-o1", "type": "occurrence", "seriesMasterId": "FAKE-e1", "changeKey": "k2",
            "start": {"dateTime": "2026-12-17T12:00:00.0000000", "timeZone": "UTC"},
            "end": {"dateTime": "2026-12-17T13:00:00.0000000", "timeZone": "UTC"}
        }))
        .unwrap();
        assert!(bare.is_bare);
        let whole = bare.clone().filled_from(&series);
        assert_eq!(whole.event.id.as_str(), "FAKE-o1");
        assert_eq!(
            (whole.event.subject.as_str(), whole.event.kind),
            ("Design review", EventKind::Occurrence)
        );
        assert_eq!(whole.event.time, bare.event.time);
        assert_eq!((whole.people.len(), whole.rule.clone()), (1, None));
        assert_eq!(whole.event.recurrence, None);
        assert_eq!(whole.change_key.as_deref(), Some("k2"));
        assert!(!whole.is_bare);
        // One that speaks for itself keeps its own words.
        let own = record(&json!({"subject": "Moved", "type": "exception"}));
        assert_eq!(own.clone().filled_from(&series), own);
    }

    #[test]
    fn a_whole_day_is_the_same_day_from_either_midnight() {
        let at = |text: &str| crate::text::parse_timestamp(text).unwrap();
        let expected = CalendarDate::parse("2027-03-15");
        for (zone, start) in [
            ("UTC", "2027-03-15T00:00:00Z"),
            ("New Zealand Standard Time", "2027-03-15T00:00:00Z"),
            ("New Zealand Standard Time", "2027-03-14T11:00:00Z"),
            ("Line Islands Standard Time", "2027-03-14T10:00:00Z"),
            ("W. Europe Standard Time", "2027-03-14T23:00:00Z"),
            ("Hawaiian Standard Time", "2027-03-15T10:00:00Z"),
            // Neither: a zone that was another one when it was written.
            ("UTC", "2027-03-14T23:00:00Z"),
        ] {
            let zone = Zone::named(zone).unwrap();
            assert_eq!(whole_day(at(start), &zone), expected, "{start}");
        }
    }

    #[test]
    fn an_answer_is_no_change_and_everything_else_is() {
        let base = json!({
            "attendees": [person("jonas", "required", "none"), person("lena", "required", "none")],
            "body": {"contentType": "text", "content": "Hello"}, "changeKey": "1"
        });
        let before = record(&base);
        let with = |name: &str, value: Value| {
            let mut other = base.clone();
            other[name] = value;
            record(&other)
        };
        let mut answered = base.clone();
        answered["changeKey"] = json!("2");
        answered["attendees"] = json!([
            person("LENA", "required", "declined"),
            person("jonas", "required", "accepted")
        ]);
        assert!(!before.was_changed_in(&record(&answered)));
        let at = |domain: &str| {
            let mut person = person("jonas", "required", "none");
            person["emailAddress"]["address"] = json!(format!("jonas@{domain}"));
            with("attendees", json!([person]))
        };
        let (written, sent) = (at("m\u{fc}nchen.example"), at("xn--mnchen-3ya.example"));
        assert!(!written.was_changed_in(&sent));
        assert!(written.was_changed_in(&at("munchen.example")));
        for (name, value) in [
            ("subject", json!("Another")),
            (
                "end",
                json!({"dateTime": "2026-12-15T13:30:00", "timeZone": "UTC"}),
            ),
            ("originalStartTimeZone", json!("UTC")),
            ("showAs", json!("oof")),
            ("isCancelled", json!(true)),
            ("allowNewTimeProposals", json!(false)),
            ("location", json!({"displayName": "Room 4"})),
            ("categories", json!(["Red"])),
            ("sensitivity", json!("private")),
            ("importance", json!("low")),
            ("isReminderOn", json!(true)),
            ("hideAttendees", json!(true)),
            ("isOnlineMeeting", json!(true)),
            ("hasAttachments", json!(true)),
            ("attendees", json!([person("jonas", "required", "none")])),
            (
                "attendees",
                json!([
                    person("jonas", "optional", "none"),
                    person("lena", "required", "none")
                ]),
            ),
            (
                "body",
                json!({"contentType": "text", "content": "Hello again"}),
            ),
            ("bodyPreview", json!("Hello")),
            (
                "recurrence",
                json!({"pattern": {"type": "daily", "interval": 1}, "range": {"type": "noEnd", "startDate": "2026-12-15"}}),
            ),
        ] {
            assert!(before.was_changed_in(&with(name, value)), "{name}");
        }
        // Read in a view, it has no body: that is no change.
        let mut view = base.clone();
        view.as_object_mut().unwrap().remove("body");
        assert!(!before.was_changed_in(&record(&view)));
    }

    fn any_json() -> impl Strategy<Value = Value> {
        let leaf = prop_oneof![
            Just(Value::Null),
            any::<bool>().prop_map(Value::from),
            any::<i64>().prop_map(Value::from),
            "\\PC{0,24}".prop_map(Value::from),
            Just(json!("2026-12-15T00:00:00.0000000")),
            Just(json!("UTC")),
        ];
        leaf.prop_recursive(3, 32, 4, |inner| {
            prop_oneof![
                prop::collection::vec(inner.clone(), 0..4).prop_map(Value::from),
                prop::collection::hash_map(
                    prop_oneof![
                        Just("dateTime".to_owned()),
                        Just("timeZone".to_owned()),
                        Just("emailAddress".to_owned()),
                        Just("address".to_owned()),
                        Just("displayName".to_owned()),
                        Just("pattern".to_owned()),
                        Just("range".to_owned()),
                        Just("type".to_owned())
                    ],
                    inner,
                    0..4
                )
                .prop_map(|map| Value::Object(map.into_iter().collect())),
            ]
        })
    }

    proptest! {
        #[test]
        fn any_event_is_read_or_refused(name in 0_usize..64, value in any_json()) {
            let select = whole_select();
            let names: Vec<&str> = select.split(',').collect();
            let mut event = event(&json!({}));
            event[names[name % names.len()]] = value;
            if let Ok(record) = parse_record(&event) {
                let _ = record.clock();
                let _ = record.day_in(&record);
                prop_assert!(!record.was_changed_in(&record));
                for place in &record.places {
                    prop_assert!(!place.name.chars().any(char::is_control));
                }
            }
        }
    }
}
