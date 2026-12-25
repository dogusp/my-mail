//! The user's calendar, read only: what is in a span of time, for "You are free then", the day's
//! agenda and the next meeting.
//!
//! `GET /me/calendarView` (<https://learn.microsoft.com/graph/api/user-list-calendarview>, read
//! 2026-12-22) gives the default calendar's single meetings and the occurrences and exceptions of
//! its series, so nothing here works out a recurrence. Times are asked for in UTC
//! (`Prefer: outlook.timezone="UTC"`, also the default). A meeting that lasts all day has dates,
//! not moments: Graph sends midnight of its days whatever the zone, and they are kept as dates.

use std::fmt;

use my_mail_model::Timestamp;
use reqwest::header::HeaderValue;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use url::Url;

use crate::client::{Call, GraphClient, IMMUTABLE_IDS, unexpected};
use crate::error::GraphError;
use crate::folders::{MAX_ID_LEN, boolean};
use crate::messages::{self, MAX_NAME_CHARS, MAX_SUBJECT_CHARS, Mailbox};
use crate::pages::{parse_object, string, web_link};
use crate::recurrence::{CalendarDate, Recurrence, parse_recurrence};
use crate::text;
use crate::tokens::AccessTokens;

/// The properties of an event asked for (`$select`).
pub(crate) const EVENT_SELECT: &str = "subject,start,end,isAllDay,showAs,type,seriesMasterId,iCalUId,\
responseStatus,responseRequested,allowNewTimeProposals,isOrganizer,isCancelled,organizer,location,\
onlineMeeting,onlineMeetingUrl,webLink,originalStartTimeZone,recurrence";
/// `Prefer: outlook.timezone="UTC"`: start and end in UTC, which is also what Graph does without.
pub(crate) const IN_UTC: HeaderValue = HeaderValue::from_static("outlook.timezone=\"UTC\"");
/// How many events a page is asked to hold (`$top`; Outlook's own default is 10).
const PAGE_SIZE: &str = "100";
/// The most events of one span read.
const MAX_EVENTS: usize = 5_000;
/// The longest place kept, in characters.
const MAX_LOCATION_CHARS: usize = 512;

/// An event's id: opaque, as Graph gives it, and immutable
/// (`Prefer: IdType="ImmutableId"`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EventId(String);

impl EventId {
    /// An id stored earlier with [`EventId::as_str`]. `None` unless it is a non-empty id of
    /// visible ASCII characters.
    #[must_use]
    pub fn from_stored(id: &str) -> Option<Self> {
        text::identifier(id, MAX_ID_LEN).map(Self)
    }

    /// The id as text, to store it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A span of time; its end is not part of it and never before its start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeSpan {
    start: Timestamp,
    end: Timestamp,
}

impl TimeSpan {
    /// From `start` to `end`; `None` when it would end before it starts.
    #[must_use]
    pub fn new(start: Timestamp, end: Timestamp) -> Option<Self> {
        (start <= end).then_some(Self { start, end })
    }

    /// The start.
    #[must_use]
    pub fn start(self) -> Timestamp {
        self.start
    }

    /// The end.
    #[must_use]
    pub fn end(self) -> Timestamp {
        self.end
    }

    /// Whether both have some time in common. One that ends when the other starts does not
    /// overlap it; a span without length is taken as the moment it is at.
    #[must_use]
    pub fn overlaps(self, other: Self) -> bool {
        let last = |span: Self| {
            span.end
                .unix_millis()
                .max(span.start.unix_millis().saturating_add(1))
        };
        self.start.unix_millis() < last(other) && other.start.unix_millis() < last(self)
    }
}

/// When a meeting is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MeetingTime {
    /// From one moment to another.
    Timed(TimeSpan),
    /// On whole days, the same dates in every time zone.
    AllDay {
        /// The first day.
        first: CalendarDate,
        /// The day after the last.
        until: CalendarDate,
    },
}

impl MeetingTime {
    /// The span of time it takes where the user is: `midnight` says when a day starts there.
    #[must_use]
    pub fn span(&self, midnight: impl Fn(CalendarDate) -> Timestamp) -> TimeSpan {
        match *self {
            Self::Timed(span) => span,
            Self::AllDay { first, until } => {
                let start = midnight(first);
                TimeSpan {
                    start,
                    end: midnight(until).max(start),
                }
            }
        }
    }
}

/// The user's answer to a meeting (`responseStatus.response`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResponseState {
    /// No answer yet (`none` or `notResponded`, which Microsoft says to treat alike).
    None,
    /// The user is the organiser.
    Organizer,
    /// Accepted.
    Accepted,
    /// Said maybe.
    Tentative,
    /// Declined.
    Declined,
}

/// How a meeting shows the user to others (`showAs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShowAs {
    /// Free.
    Free,
    /// Maybe busy: also how an invitation not answered yet stands in the calendar.
    Tentative,
    /// Busy.
    Busy,
    /// Out of the office.
    OutOfOffice,
    /// Working somewhere else, and free to meet.
    WorkingElsewhere,
    /// Not known, or a value newer than this version.
    Unknown,
}

/// What an event is to a series.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EventKind {
    /// No series.
    Single,
    /// One meeting of a series.
    Occurrence,
    /// One meeting of a series that differs from the others.
    Exception,
    /// The series itself; its time is the first meeting's.
    Series,
}

/// An event of the calendar.
///
/// Its texts come from whoever sent the invitation: untrusted, cleaned for one line. `Debug`
/// shows ids, states and times, never the subject, a place, a person or a link.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarEvent {
    /// Its id.
    pub id: EventId,
    /// Its id in every attendee's calendar (`iCalUId`); each occurrence of a series has its own.
    pub ical_uid: Option<String>,
    /// The series it belongs to.
    pub series_id: Option<EventId>,
    /// Single, or what it is to a series.
    pub kind: EventKind,
    /// The title.
    pub subject: String,
    /// When it is.
    pub time: MeetingTime,
    /// The time zone it was made in, as Microsoft names it (`Pacific Standard Time`,
    /// `Europe/Berlin`, `tzone://Microsoft/Custom`); empty when not known.
    pub time_zone: String,
    /// Who organises it.
    pub organizer: Option<Mailbox>,
    /// Where it is, in the organiser's words; empty when not said.
    pub location: String,
    /// The address to join it online.
    #[serde(with = "crate::stored::link")]
    pub join_link: Option<Url>,
    /// The event in Outlook on the web.
    #[serde(with = "crate::stored::link")]
    pub web_link: Option<Url>,
    /// How it repeats, on the series itself.
    pub recurrence: Option<Recurrence>,
    /// The user's answer.
    pub response: ResponseState,
    /// How it shows the user to others.
    pub show_as: ShowAs,
    /// The user organises it.
    pub is_organizer: bool,
    /// It was cancelled.
    pub is_cancelled: bool,
    /// What the organiser wants of the invited.
    pub asks: OrganizerAsks,
}

/// What the organiser of a meeting wants of the invited.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrganizerAsks {
    /// An answer.
    pub response_requested: bool,
    /// Another time may be proposed with it.
    pub allows_proposals: bool,
}

impl fmt::Debug for CalendarEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CalendarEvent")
            .field("id", &self.id)
            .field("series_id", &self.series_id)
            .field("kind", &self.kind)
            .field("time", &self.time)
            .field("response", &self.response)
            .field("show_as", &self.show_as)
            .field("is_organizer", &self.is_organizer)
            .field("is_cancelled", &self.is_cancelled)
            .finish_non_exhaustive()
    }
}

impl CalendarEvent {
    /// Whether this event is `other`, or one meeting of the series `other`.
    #[must_use]
    pub fn belongs_to(&self, other: &Self) -> bool {
        self.id == other.id
            || self.series_id.as_ref() == Some(&other.id)
            || (self.ical_uid.is_some() && self.ical_uid == other.ical_uid)
    }

    /// Whether it takes the user's time: not when cancelled, declined, shown as free or worked
    /// elsewhere. One that may ("tentative") and one that does not say do.
    #[must_use]
    pub fn takes_time(&self) -> bool {
        self.takes_place() && !matches!(self.show_as, ShowAs::Free | ShowAs::WorkingElsewhere)
    }

    /// Whether the user can propose another time for it with their answer. Its organiser may not want that, Outlook has no
    /// proposals for a series or a meeting of one, and Microsoft Graph no way to say whole days in one. Whether the account has
    /// proposals at all is [`CalendarAbilities::propose_time`](crate::CalendarAbilities::propose_time).
    #[must_use]
    pub fn takes_proposals(&self) -> bool {
        !self.is_organizer
            && !self.is_cancelled
            && self.asks.response_requested
            && self.asks.allows_proposals
            && self.kind == EventKind::Single
            && matches!(self.time, MeetingTime::Timed(_))
    }

    /// Whether it still takes place for the user: neither cancelled nor declined.
    fn takes_place(&self) -> bool {
        !self.is_cancelled && self.response != ResponseState::Declined
    }
}

/// What in `events` takes the user's time during `span`, what is certain before what is
/// tentative, then the earliest first. None: "You are free then".
///
/// `events` must cover the span ([`GraphClient::calendar_view`]). `meeting`, the one it is asked
/// for, stands in the calendar itself while it is unanswered, and never conflicts with itself.
/// `midnight` says when a day starts where the user is, for meetings that last all day.
#[must_use]
pub fn conflicts<'a>(
    events: &'a [CalendarEvent],
    span: TimeSpan,
    meeting: Option<&CalendarEvent>,
    midnight: impl Fn(CalendarDate) -> Timestamp,
) -> Vec<&'a CalendarEvent> {
    let mut found: Vec<(bool, Timestamp, &CalendarEvent)> = events
        .iter()
        .filter(|event| event.takes_time())
        .filter(|event| meeting.is_none_or(|meeting| !event.belongs_to(meeting)))
        .map(|event| (event, event.time.span(&midnight)))
        .filter(|(_, taken)| taken.overlaps(span))
        .map(|(event, taken)| (event.show_as == ShowAs::Tentative, taken.start, event))
        .collect();
    found.sort_by_key(|(tentative, start, _)| (*tentative, *start));
    found.into_iter().map(|(_, _, event)| event).collect()
}

/// The meeting to show as the next one at `now`: the one going on, the last to have started when
/// there are several, or else the first to come. Meetings that last all day, or that do not take the
/// user's time ([`CalendarEvent::takes_time`]), are never it.
///
/// A long one that is going on stays until it ends; [`upcoming_meeting`] is what starts meanwhile.
#[must_use]
pub fn next_meeting(events: &[CalendarEvent], now: Timestamp) -> Option<&CalendarEvent> {
    timed(events)
        .filter(|(_, span)| span.start <= now && span.end > now)
        .max_by_key(|(_, span)| span.start)
        .map(|(event, _)| event)
        .or_else(|| upcoming_meeting(events, now))
}

/// The first meeting to start after `now`, whatever is going on: a day blocked from nine to five
/// does not hide the call at three. Of what counts for [`next_meeting`].
#[must_use]
pub fn upcoming_meeting(events: &[CalendarEvent], now: Timestamp) -> Option<&CalendarEvent> {
    timed(events)
        .filter(|(_, span)| span.start > now)
        .min_by_key(|(_, span)| span.start)
        .map(|(event, _)| event)
}

/// The meetings that take the user's time and do not last all day.
fn timed(events: &[CalendarEvent]) -> impl Iterator<Item = (&CalendarEvent, TimeSpan)> {
    events
        .iter()
        .filter(|event| event.takes_time())
        .filter_map(|event| match event.time {
            MeetingTime::Timed(span) => Some((event, span)),
            MeetingTime::AllDay { .. } => None,
        })
}

impl<T: AccessTokens> GraphClient<T> {
    /// Everything in the user's default calendar that has some time in `span`, in the order it
    /// starts: a day for the agenda, a meeting's time for [`conflicts`].
    ///
    /// Graph decides which all-day meetings touch the span; ask for a day more on both sides
    /// when they matter far from UTC.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]. An answer holding an event that cannot be read is an error too: left
    /// out, it would make the user look free.
    pub async fn calendar_view(&self, span: TimeSpan) -> Result<Vec<CalendarEvent>, GraphError> {
        let url = self.calendar_view_url(span, EVENT_SELECT, PAGE_SIZE);
        let mut events = self
            .whole_list(url, &[IMMUTABLE_IDS, IN_UTC], MAX_EVENTS, parse_event)
            .await?;
        events.sort_by_key(|event| event.time.span(CalendarDate::utc_midnight).start);
        Ok(events)
    }

    /// The first page of what is in `span`, with the properties `select`.
    pub(crate) fn calendar_view_url(&self, span: TimeSpan, select: &str, page_size: &str) -> Url {
        let start = span.start.unix_millis().div_euclid(1000);
        // Whole seconds, never cutting the end off, and at least one.
        let end = span
            .end
            .unix_millis()
            .saturating_add(999)
            .div_euclid(1000)
            .max(start + 1);
        let moment = |seconds: i64| {
            text::format_timestamp(Timestamp::from_unix_millis(seconds.saturating_mul(1000)))
        };
        let mut url = self.me(["calendarView"]);
        url.query_pairs_mut()
            .append_pair("startDateTime", &moment(start))
            .append_pair("endDateTime", &moment(end))
            .append_pair("$select", select)
            .append_pair("$top", page_size);
        url
    }

    /// One event by its id (`GET /me/events/{id}`); `None` when it is not in the calendar (any
    /// more). After an answer whose outcome is not known, its
    /// [`response`](CalendarEvent::response) says whether it arrived.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`] but "not found".
    pub async fn event(&self, id: &EventId) -> Result<Option<CalendarEvent>, GraphError> {
        let mut url = self.me(["events", id.as_str()]);
        url.query_pairs_mut().append_pair("$select", EVENT_SELECT);
        let Some(answer) = self.get_item(url, &[IMMUTABLE_IDS, IN_UTC]).await? else {
            return Ok(None);
        };
        parse_object(&answer.bytes)
            .and_then(|event| parse_event(&event))
            .map(Some)
            .map_err(|problem| unexpected(answer.status, problem))
    }

    /// Takes an event out of the user's calendar (`DELETE /me/events/{id}`): "Remove from
    /// calendar" on a cancelled meeting. One that is gone already is a success.
    ///
    /// **Not for a meeting the user organises**: Microsoft then sends everybody a cancellation, so
    /// it is refused. That is why this takes the whole event and not its id.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`] but "not found"; [`GraphError::InvalidInput`] for the user's own event.
    pub async fn remove_event(&self, event: &CalendarEvent) -> Result<(), GraphError> {
        if event.is_organizer || event.response == ResponseState::Organizer {
            return Err(GraphError::InvalidInput(
                "removing a meeting the user organises would send everybody a cancellation",
            ));
        }
        let call = Call::delete(self.me(["events", event.id.as_str()])).prefer(IMMUTABLE_IDS);
        match self.done(&call).await {
            Err(error) if error.is_missing_item() => Ok(()),
            done => done,
        }
    }
}

/// Reads an event. It needs an id and a time; everything else has a default.
pub(crate) fn parse_event(value: &Value) -> Result<CalendarEvent, &'static str> {
    let object = value.as_object().ok_or("an event is not an object")?;
    let id = string(object, "id")
        .and_then(EventId::from_stored)
        .ok_or("an event has no usable id")?;
    let flag = |name: &str, default: bool| object.get(name).and_then(boolean).unwrap_or(default);
    let line = |name: &str, most: usize| {
        string(object, name)
            .map(|line| text::one_line(line, most))
            .unwrap_or_default()
    };
    let time = meeting_time(
        object.get("start"),
        object.get("end"),
        flag("isAllDay", false),
    )
    .ok_or("an event has no usable time")?;
    Ok(CalendarEvent {
        id,
        ical_uid: string(object, "iCalUId").and_then(|uid| text::identifier(uid, MAX_ID_LEN)),
        series_id: string(object, "seriesMasterId").and_then(EventId::from_stored),
        kind: event_kind(object),
        subject: line("subject", MAX_SUBJECT_CHARS),
        time,
        time_zone: line("originalStartTimeZone", MAX_NAME_CHARS),
        organizer: object.get("organizer").and_then(messages::mailbox),
        location: location(object.get("location")),
        join_link: web_link(
            object
                .get("onlineMeeting")
                .and_then(|online| online.get("joinUrl")),
        )
        // "Will be deprecated", and until then the only address of a Skype meeting.
        .or_else(|| web_link(object.get("onlineMeetingUrl"))),
        web_link: web_link(object.get("webLink")),
        recurrence: parse_recurrence(object.get("recurrence")),
        response: response(object.get("responseStatus")),
        show_as: show_as(object),
        is_organizer: flag("isOrganizer", false),
        is_cancelled: flag("isCancelled", false),
        // Microsoft's defaults.
        asks: OrganizerAsks {
            response_requested: flag("responseRequested", true),
            allows_proposals: flag("allowNewTimeProposals", true),
        },
    })
}

/// A `location`: its name.
pub(crate) fn location(value: Option<&Value>) -> String {
    value
        .and_then(|location| location.get("displayName"))
        .and_then(Value::as_str)
        .map(|name| text::one_line(name, MAX_LOCATION_CHARS))
        .unwrap_or_default()
}

/// `type`, of an event and of a meeting message.
pub(crate) fn event_kind(object: &Map<String, Value>) -> EventKind {
    let kind = string(object, "type").unwrap_or_default();
    let is = |name: &str| kind.eq_ignore_ascii_case(name);
    if is("seriesMaster") {
        EventKind::Series
    } else if is("occurrence") {
        EventKind::Occurrence
    } else if is("exception") {
        EventKind::Exception
    } else {
        EventKind::Single
    }
}

pub(crate) fn response(value: Option<&Value>) -> ResponseState {
    let response = value
        .and_then(|status| status.get("response"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let is = |name: &str| response.eq_ignore_ascii_case(name);
    if is("organizer") {
        ResponseState::Organizer
    } else if is("accepted") {
        ResponseState::Accepted
    } else if is("tentativelyAccepted") {
        ResponseState::Tentative
    } else if is("declined") {
        ResponseState::Declined
    } else {
        ResponseState::None
    }
}

pub(crate) fn show_as(object: &Map<String, Value>) -> ShowAs {
    free_busy_status(string(object, "showAs").unwrap_or_default())
}

/// A `freeBusyStatus`.
pub(crate) fn free_busy_status(status: &str) -> ShowAs {
    let is = |name: &str| status.eq_ignore_ascii_case(name);
    if is("free") {
        ShowAs::Free
    } else if is("tentative") {
        ShowAs::Tentative
    } else if is("busy") {
        ShowAs::Busy
    } else if is("oof") {
        ShowAs::OutOfOffice
    } else if is("workingElsewhere") {
        ShowAs::WorkingElsewhere
    } else {
        ShowAs::Unknown
    }
}

/// A start and an end, each a `dateTimeTimeZone`. `None` when either cannot be read or the end is
/// before the start.
pub(crate) fn meeting_time(
    start: Option<&Value>,
    end: Option<&Value>,
    all_day: bool,
) -> Option<MeetingTime> {
    let (start, end) = (start?.as_object()?, end?.as_object()?);
    if all_day && let (Some(first), Some(until)) = (day(start), day(end)) {
        return (first <= until).then_some(MeetingTime::AllDay { first, until });
    }
    TimeSpan::new(moment(start)?, moment(end)?).map(MeetingTime::Timed)
}

/// The date of a `dateTimeTimeZone` at midnight, in whatever zone.
fn day(time: &Map<String, Value>) -> Option<CalendarDate> {
    let written = string(time, "dateTime")?;
    let (_, clock) = written.split_once('T')?;
    clock
        .chars()
        .all(|c| matches!(c, '0' | ':' | '.'))
        .then(|| CalendarDate::parse(written))
        .flatten()
}

/// The moment of a `dateTimeTimeZone` in UTC, which is what is asked for: `dateTime` has no
/// offset of its own. A time in another zone is not guessed at.
pub(crate) fn moment(time: &Map<String, Value>) -> Option<Timestamp> {
    let zone = string(time, "timeZone")?;
    if !["UTC", "Etc/UTC", "Etc/GMT", "tzone://Microsoft/Utc"]
        .iter()
        .any(|utc| zone.eq_ignore_ascii_case(utc))
    {
        return None;
    }
    let written = string(time, "dateTime")?;
    text::parse_timestamp(written).or_else(|| text::parse_timestamp(&format!("{written}Z")))
}

/// A `dateTimeTimeZone` for a request, in UTC and whole seconds.
pub(crate) fn written_moment(time: Timestamp) -> Value {
    serde_json::json!({
        "dateTime": text::format_timestamp(time).trim_end_matches('Z'),
        "timeZone": "UTC",
    })
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use serde_json::json;

    use super::*;

    const HOUR: i64 = 3_600_000;

    fn at(millis: i64) -> Timestamp {
        Timestamp::from_unix_millis(millis)
    }

    fn span(start: i64, end: i64) -> TimeSpan {
        TimeSpan::new(at(start), at(end)).unwrap()
    }

    /// An accepted, busy meeting.
    fn event(id: &str, start: i64, end: i64) -> CalendarEvent {
        let mut event = parse_event(&json!({
            "id": id,
            "start": {"dateTime": "2026-12-17T13:00:00.0000000", "timeZone": "UTC"},
            "end": {"dateTime": "2026-12-17T14:00:00.0000000", "timeZone": "UTC"},
            "showAs": "busy",
            "responseStatus": {"response": "accepted"}
        }))
        .unwrap();
        event.time = MeetingTime::Timed(span(start, end));
        event
    }

    fn ids<'a>(events: impl IntoIterator<Item = &'a CalendarEvent>) -> Vec<&'a str> {
        events.into_iter().map(|event| event.id.as_str()).collect()
    }

    #[test]
    fn a_bare_event_has_microsofts_defaults() {
        let event = parse_event(&json!({
            "id": "e1",
            "start": {"dateTime": "2026-12-17T13:00:00.0000000", "timeZone": "UTC"},
            "end": {"dateTime": "2026-12-17T14:00:00", "timeZone": "UTC"}
        }))
        .unwrap();
        assert_eq!(
            event.time,
            MeetingTime::Timed(span(1_797_512_400_000, 1_797_516_000_000))
        );
        assert_eq!(event.kind, EventKind::Single);
        assert_eq!(event.response, ResponseState::None);
        assert_eq!(event.show_as, ShowAs::Unknown);
        assert!(event.asks.response_requested && event.asks.allows_proposals);
        assert!(!event.is_cancelled && !event.is_organizer);
        assert_eq!((event.subject.as_str(), event.location.as_str()), ("", ""));
        assert_eq!(event.join_link, None);
        assert_eq!(event.organizer, None);
    }

    #[test]
    fn another_time_is_taken_only_for_somebody_elses_single_meeting() {
        let takes = |change: &Value| {
            let mut event = json!({
                "id": "e",
                "start": {"dateTime": "2026-12-17T00:00:00", "timeZone": "UTC"},
                "end": {"dateTime": "2026-12-18T00:00:00", "timeZone": "UTC"}
            });
            for (name, value) in change.as_object().unwrap() {
                event[name] = value.clone();
            }
            parse_event(&event).unwrap().takes_proposals()
        };
        assert!(takes(&json!({})));
        assert!(takes(
            &json!({"type": "singleInstance", "allowNewTimeProposals": true})
        ));
        for change in [
            json!({"allowNewTimeProposals": false}),
            json!({"responseRequested": false}),
            json!({"isOrganizer": true}),
            json!({"isCancelled": true}),
            json!({"type": "seriesMaster"}),
            json!({"type": "occurrence"}),
            json!({"type": "exception"}),
            json!({"isAllDay": true}),
        ] {
            assert!(!takes(&change), "{change}");
        }
    }

    #[test]
    fn the_states_are_read_whatever_their_case() {
        let with = |name: &str, value: Value| {
            let mut event = json!({
                "id": "e",
                "start": {"dateTime": "2026-12-17T13:00:00", "timeZone": "UTC"},
                "end": {"dateTime": "2026-12-17T14:00:00", "timeZone": "UTC"}
            });
            event[name] = value;
            parse_event(&event).unwrap()
        };
        for (name, state) in [
            ("none", ResponseState::None),
            ("notResponded", ResponseState::None),
            ("Organizer", ResponseState::Organizer),
            ("accepted", ResponseState::Accepted),
            ("tentativelyAccepted", ResponseState::Tentative),
            ("declined", ResponseState::Declined),
            ("newer", ResponseState::None),
        ] {
            let event = with("responseStatus", json!({"response": name}));
            assert_eq!(event.response, state, "{name}");
        }
        for (name, state) in [
            ("free", ShowAs::Free),
            ("Tentative", ShowAs::Tentative),
            ("busy", ShowAs::Busy),
            ("oof", ShowAs::OutOfOffice),
            ("workingElsewhere", ShowAs::WorkingElsewhere),
            ("unknown", ShowAs::Unknown),
            ("newer", ShowAs::Unknown),
        ] {
            assert_eq!(with("showAs", json!(name)).show_as, state, "{name}");
        }
        for (name, kind) in [
            ("singleInstance", EventKind::Single),
            ("occurrence", EventKind::Occurrence),
            ("exception", EventKind::Exception),
            ("seriesMaster", EventKind::Series),
        ] {
            assert_eq!(with("type", json!(name)).kind, kind, "{name}");
        }
        // The join address: the meeting's own first, the older property otherwise.
        let link = |event: CalendarEvent| event.join_link.map(String::from);
        assert_eq!(
            link(with(
                "onlineMeeting",
                json!({"joinUrl": "https://teams.example.com/j/1"})
            ))
            .as_deref(),
            Some("https://teams.example.com/j/1")
        );
        assert_eq!(
            link(with(
                "onlineMeetingUrl",
                json!("https://skype.example.com/2")
            ))
            .as_deref(),
            Some("https://skype.example.com/2")
        );
        assert_eq!(
            link(with("onlineMeeting", json!({"joinUrl": "file:///x"}))),
            None
        );
    }

    #[test]
    fn times_are_moments_or_days() {
        let time = |start: &str, end: &str, zone: &str, all_day| {
            meeting_time(
                Some(&json!({"dateTime": start, "timeZone": zone})),
                Some(&json!({"dateTime": end, "timeZone": zone})),
                all_day,
            )
        };
        let day = |text| CalendarDate::parse(text).unwrap();
        let all_day = MeetingTime::AllDay {
            first: day("2026-12-17"),
            until: day("2026-12-19"),
        };
        // An all-day meeting has the same dates whatever zone Graph names.
        for zone in ["UTC", "Tokyo Standard Time"] {
            assert_eq!(
                time(
                    "2026-12-17T00:00:00.0000000",
                    "2026-12-19T00:00:00",
                    zone,
                    true
                ),
                Some(all_day)
            );
        }
        // Said to last all day, but not from midnight: the moments are what is known.
        assert_eq!(
            time("2026-12-17T01:00:00", "2026-12-18T01:00:00", "UTC", true),
            Some(MeetingTime::Timed(span(
                1_797_469_200_000,
                1_797_555_600_000
            )))
        );
        for (start, end, zone) in [
            (
                "2026-12-17T13:00:00",
                "2026-12-17T14:00:00",
                "Tokyo Standard Time",
            ),
            ("2026-12-17T14:00:00", "2026-12-17T13:00:00", "UTC"),
            ("yesterday", "2026-12-17T13:00:00", "UTC"),
        ] {
            assert_eq!(time(start, end, zone, false), None, "{start} {zone}");
        }
        assert_eq!(
            time("2026-12-19T00:00:00", "2026-12-17T00:00:00", "UTC", true),
            None
        );
        assert_eq!(meeting_time(None, Some(&json!({})), false), None);
        assert_eq!(
            meeting_time(Some(&json!("x")), Some(&json!("y")), false),
            None
        );
    }

    #[test]
    fn a_moment_written_is_read_back() {
        let written = written_moment(at(1_797_512_400_999));
        assert_eq!(
            written,
            json!({"dateTime": "2026-12-17T13:00:00", "timeZone": "UTC"})
        );
        assert_eq!(
            moment(written.as_object().unwrap()),
            Some(at(1_797_512_400_000))
        );
    }

    #[test]
    fn spans_overlap_when_they_share_time() {
        assert_eq!(TimeSpan::new(at(2), at(1)), None);
        let meeting = span(10, 20);
        for (other, overlaps) in [
            (span(0, 10), false),
            (span(20, 30), false),
            (span(0, 11), true),
            (span(19, 30), true),
            (span(12, 13), true),
            (span(0, 100), true),
            (span(10, 10), true),
            (span(20, 20), false),
        ] {
            assert_eq!(meeting.overlaps(other), overlaps, "{other:?}");
            assert_eq!(other.overlaps(meeting), overlaps, "{other:?}");
        }
    }

    #[test]
    fn what_takes_time_conflicts_and_nothing_else() {
        let changed = |id: &str, change: fn(&mut CalendarEvent)| {
            let mut event = event(id, 0, 10 * HOUR);
            change(&mut event);
            event
        };
        let mut invitation = event("invitation", 2 * HOUR, 3 * HOUR);
        invitation.show_as = ShowAs::Tentative;
        invitation.ical_uid = Some("uid".into());
        let events = [
            changed("maybe", |e| e.show_as = ShowAs::Tentative),
            changed("busy", |_| {}),
            changed("away", |e| {
                e.show_as = ShowAs::OutOfOffice;
                e.time = MeetingTime::Timed(span(HOUR, 5 * HOUR));
            }),
            changed("free", |e| e.show_as = ShowAs::Free),
            changed("elsewhere", |e| e.show_as = ShowAs::WorkingElsewhere),
            changed("cancelled", |e| e.is_cancelled = true),
            changed("declined", |e| e.response = ResponseState::Declined),
            changed("occurrence", |e| {
                e.series_id = EventId::from_stored("invitation");
            }),
            changed("same", |e| e.ical_uid = Some("uid".into())),
            event("before", 0, 2 * HOUR),
            event("after", 3 * HOUR, 4 * HOUR),
            invitation.clone(),
        ];
        let when = span(2 * HOUR, 3 * HOUR);
        let midnight = CalendarDate::utc_midnight;
        assert_eq!(
            ids(conflicts(&events, when, Some(&invitation), midnight)),
            ["busy", "away", "maybe"]
        );
        assert_eq!(
            conflicts(&events[3..7], when, None, midnight),
            [] as [&CalendarEvent; 0]
        );
        // Without the meeting itself named, it is like any other.
        assert_eq!(
            ids(conflicts(&events[11..], when, None, midnight)),
            ["invitation"]
        );
    }

    #[test]
    fn a_whole_day_is_the_users_own_day() {
        let day = CalendarDate::parse("2026-12-17").unwrap();
        let until = CalendarDate::parse("2026-12-18").unwrap();
        let mut away = event("away", 0, 0);
        away.time = MeetingTime::AllDay { first: day, until };
        let events = [away];
        let midnight = day.utc_midnight().unix_millis();
        // 23:00 to 23:30 UTC on the 16th: the 17th in Istanbul (UTC+3), not in London.
        let late = span(midnight - HOUR, midnight - HOUR / 2);
        let istanbul = |date: CalendarDate| at(date.utc_midnight().unix_millis() - 3 * HOUR);
        assert_eq!(ids(conflicts(&events, late, None, istanbul)), ["away"]);
        let in_london = conflicts(&events, late, None, CalendarDate::utc_midnight);
        assert_eq!(in_london, [] as [&CalendarEvent; 0]);
    }

    #[test]
    fn the_next_meeting_is_the_one_going_on_or_the_first_to_come() {
        let mut events = vec![
            event("over", 0, HOUR),
            event("long", 0, 9 * HOUR),
            event("running", HOUR, 3 * HOUR),
            event("later", 5 * HOUR, 6 * HOUR),
            event("sooner", 4 * HOUR, 5 * HOUR),
        ];
        let next = |events: &[CalendarEvent], now| {
            next_meeting(events, at(now)).map(|event| event.id.as_str().to_owned())
        };
        assert_eq!(next(&events, 2 * HOUR).as_deref(), Some("running"));
        assert_eq!(next(&events, HOUR).as_deref(), Some("running"));
        assert_eq!(next(&events, 3 * HOUR).as_deref(), Some("long"));
        events.remove(1);
        assert_eq!(next(&events, 3 * HOUR).as_deref(), Some("sooner"));
        events[3].is_cancelled = true;
        assert_eq!(next(&events, 3 * HOUR).as_deref(), Some("later"));
        events[2].response = ResponseState::Declined;
        assert_eq!(next(&events, 3 * HOUR), None);
        let day = CalendarDate::parse("2026-12-17").unwrap();
        events[2] = event("all-day", 0, 0);
        events[2].time = MeetingTime::AllDay {
            first: day,
            until: CalendarDate::parse("2026-12-18").unwrap(),
        };
        assert_eq!(next(&events, 3 * HOUR), None);
        assert_eq!(next(&[], 0), None);
    }

    #[test]
    fn a_long_or_free_event_hides_no_meeting() {
        let mut events = [
            event("focus", 0, 9 * HOUR),
            event("free", HOUR, 8 * HOUR),
            event("home", HOUR, 8 * HOUR),
            event("later", 5 * HOUR, 6 * HOUR),
            event("call", 4 * HOUR, 5 * HOUR),
            event("free-later", 3 * HOUR, 4 * HOUR),
        ];
        events[1].show_as = ShowAs::Free;
        events[2].show_as = ShowAs::WorkingElsewhere;
        events[5].show_as = ShowAs::Free;
        let id = |event: Option<&CalendarEvent>| event.map(|event| event.id.as_str().to_owned());
        assert_eq!(
            id(next_meeting(&events, at(2 * HOUR))).as_deref(),
            Some("focus")
        );
        assert_eq!(
            id(next_meeting(&events[1..], at(2 * HOUR))).as_deref(),
            Some("call")
        );
        assert_eq!(
            id(upcoming_meeting(&events, at(2 * HOUR))).as_deref(),
            Some("call")
        );
        // It has started: the next one is up.
        assert_eq!(
            id(upcoming_meeting(&events, at(4 * HOUR))).as_deref(),
            Some("later")
        );
        assert_eq!(id(upcoming_meeting(&events, at(5 * HOUR))), None);
    }

    #[test]
    fn an_event_needs_an_id_and_a_time() {
        let time = json!({"dateTime": "2026-12-17T13:00:00", "timeZone": "UTC"});
        for (event, problem) in [
            (json!([]), "an event is not an object"),
            (
                json!({"start": time, "end": time}),
                "an event has no usable id",
            ),
            (
                json!({"id": "", "start": time, "end": time}),
                "an event has no usable id",
            ),
            (
                json!({"id": "e", "start": time}),
                "an event has no usable time",
            ),
        ] {
            assert_eq!(parse_event(&event).err(), Some(problem));
        }
    }

    #[test]
    fn debug_shows_nothing_of_the_meeting() {
        let mut event = event("e", 0, 1);
        event.subject = "secret subject".into();
        event.location = "secret place".into();
        event.join_link = Url::parse("https://secret.example/").ok();
        assert!(!format!("{event:?}").contains("secret"));
    }

    proptest! {
        #[test]
        fn overlapping_is_mutual(a in 0_i64..50, b in 0_i64..50, c in 0_i64..50, d in 0_i64..50) {
            let (one, two) = (span(a.min(b), a.max(b)), span(c.min(d), c.max(d)));
            prop_assert_eq!(one.overlaps(two), two.overlaps(one));
            prop_assert!(one.overlaps(one));
        }
    }
}
