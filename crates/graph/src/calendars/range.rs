//! Reading events: those of a span of time, what changed since, one of them whole, and the meetings of a
//! series.
//!
//! <https://learn.microsoft.com/graph/api/calendar-list-calendarview>, `event-delta`, `event-list-instances`,
//! `event-get`, <https://learn.microsoft.com/graph/delta-query-events> (read 2026-12-23).
//!
//! **A span read plainly** ([`GraphClient::events_in`]) works for every calendar. Microsoft works the series
//! out: single events, occurrences and exceptions come, never a series.
//!
//! **What changed since** ([`GraphClient::event_delta`]) is bound to the span its round began with, which is
//! inside the link. A view that moves on in time therefore needs a new round for the new span: my-mail keeps
//! one round for a fixed stretch (say a month back to a year on) and begins another when that has grown old.
//! Further:
//! - It takes no `$select`: every event comes whole, with its body.
//! - **"Removed" does not mean that something was there**: events outside the span that were added or changed
//!   come as removed too. What is not known is passed over.
//! - The reference says it is for the main calendar; the guide says "the default calendar or some other
//!   specified calendar". Where Graph refuses it ([`GraphError::Rejected`]), read the span plainly.
//! - An expired link is [`ErrorKind::DeltaExpired`](crate::ErrorKind::DeltaExpired): begin again, and keep
//!   what is stored until the new round is in.

use std::collections::{HashMap, HashSet};
use std::time::SystemTime;

use my_mail_model::Timestamp;
use serde_json::Value;
use url::Url;

use super::list::CalendarPlace;
use super::record::{EventRecord, parse_record, view_select, whole_select};
use super::write::tells;
use crate::calendar::{EventId, EventKind, IN_UTC, TimeSpan};
use crate::client::{GraphClient, IMMUTABLE_IDS, makes_no_sense, unexpected};
use crate::delta::{DeltaLink, NextLink, Page, PageNext, RemovalReason, Round};
use crate::error::GraphError;
use crate::pages::parse_object;
use crate::recurrence::CalendarDate;
use crate::tokens::AccessTokens;

/// How many events a page is asked to hold: each brings its people.
const PAGE_SIZE: &str = "50";
/// The most events of one piece of a span ([`PIECE`]).
const MAX_EVENTS: usize = 2_500;
/// A long span is read in pieces of so many days: a year of a full calendar in one list would be cut off by the
/// limits of a list.
const PIECE_DAYS: i64 = 31;
/// How far ahead the meetings of a series are looked through that does not say which of them differ.
const YEARS_AHEAD: i64 = 10;
const YEAR: i64 = 366 * 86_400_000;
/// The most pages and changes of one round.
const MAX_ROUND_PAGES: usize = 1_000;
const MAX_ROUND_CHANGES: usize = 100_000;
/// The longest series whose cancelled and changed meetings are read.
const MAX_EXCEPTIONS: usize = 5_000;

/// The events of a span. `unreadable` more made no sense and are left out: the free time around them is not
/// certain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventsInSpan {
    /// The events, by their start.
    pub events: Vec<EventRecord>,
    /// How many are missing.
    pub unreadable: usize,
}

/// One change of a calendar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventChange {
    /// This event is as said here. One of the kind [`EventKind::Series`] is the series behind meetings of the
    /// span and is not drawn itself.
    Upsert(Box<EventRecord>),
    /// An event that is new or changed makes no sense. What is stored of it is old: show it as uncertain, or ask
    /// for it plainly. This is said once, and not again before the event changes.
    Unreadable {
        /// Which, if that much could be read.
        id: Option<EventId>,
    },
    /// This event is not in the span (any more); it may never have been.
    Removed {
        /// Which.
        id: EventId,
        /// Why.
        reason: RemovalReason,
    },
}

/// Where a round of changes reads from.
#[derive(Debug, Clone, Copy)]
pub enum EventDelta<'a> {
    /// A new round of one calendar: everything in the span.
    Start {
        /// The calendar.
        calendar: &'a CalendarPlace,
        /// The span, which stays that of every later round.
        span: TimeSpan,
    },
    /// The next page of the round.
    Next(&'a NextLink<EventChange>),
    /// A new round from the link the last one ended with: only what changed.
    Resume(&'a DeltaLink<EventChange>),
}

/// What became of single meetings of a series.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeriesExceptions {
    /// The days whose meeting was cancelled or deleted, in order.
    pub cancelled: Vec<CalendarDate>,
    /// The meetings that differ from the series.
    pub changed: Vec<EventRecord>,
}

impl<T: AccessTokens> GraphClient<T> {
    /// Everything in a calendar that has some time in `span`, in the order it starts.
    ///
    /// Graph decides which all-day events touch the span; ask for a day more on both sides.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]; "not found" when the calendar is gone, "access denied" when a colleague does not
    /// share theirs (any more).
    pub async fn events_in(
        &self,
        calendar: &CalendarPlace,
        span: TimeSpan,
    ) -> Result<EventsInSpan, GraphError> {
        let mut found = EventsInSpan {
            events: Vec::new(),
            unreadable: 0,
        };
        let mut seen = HashSet::new();
        for piece in pieces(span) {
            let mut url = self.calendar_url(calendar, &["calendarView"]);
            url.set_query(
                self.calendar_view_url(piece, &view_select(), PAGE_SIZE)
                    .query(),
            );
            self.read_events(url, &mut found, &mut seen).await?;
        }
        found.sort();
        Ok(found)
    }

    /// The meetings of a series that have some time in `span`.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]; "not found" when the series is gone.
    pub async fn meetings_of_series(
        &self,
        calendar: &CalendarPlace,
        series: &EventId,
        span: TimeSpan,
    ) -> Result<EventsInSpan, GraphError> {
        let mut found = EventsInSpan {
            events: Vec::new(),
            unreadable: 0,
        };
        let mut seen = HashSet::new();
        for piece in pieces(span) {
            let mut url = self.event_url(calendar, series, &["instances"]);
            url.set_query(
                self.calendar_view_url(piece, &view_select(), PAGE_SIZE)
                    .query(),
            );
            self.read_events(url, &mut found, &mut seen).await?;
        }
        found.sort();
        Ok(found)
    }

    async fn read_events(
        &self,
        url: Url,
        found: &mut EventsInSpan,
        seen: &mut HashSet<EventId>,
    ) -> Result<(), GraphError> {
        let read = |event: &Value| Ok(parse_record(event).ok());
        let events = self
            .whole_list(url, &[IMMUTABLE_IDS, IN_UTC], MAX_EVENTS, read)
            .await?;
        for event in events {
            match event {
                // One that goes over the edge of a piece is in both.
                Some(event) => {
                    if seen.insert(event.event.id.clone()) {
                        found.events.push(event);
                    }
                }
                None => found.unreadable += 1,
            }
        }
        Ok(())
    }

    /// One page of what changed in a calendar. An event that makes no sense is named
    /// ([`EventChange::Unreadable`]) and does not stop the others; a page too large to read is asked for again with
    /// fewer events, and a single one that is too large is named as one that makes no sense. Read on until [`PageNext::Done`] and keep its link; or let
    /// [`GraphClient::event_round`] do that.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]; [`ErrorKind::DeltaExpired`](crate::ErrorKind::DeltaExpired) means that the span must
    /// be read again from [`EventDelta::Start`].
    pub async fn event_delta(&self, from: EventDelta<'_>) -> Result<Page<EventChange>, GraphError> {
        let url = match from {
            EventDelta::Start { calendar, span } => {
                let mut url = match calendar {
                    // The address of Microsoft's reference, which has none through `/calendar`.
                    CalendarPlace::Main => self.me(["calendarView", "delta"]),
                    CalendarPlace::One(_) => {
                        self.calendar_url(calendar, &["calendarView", "delta"])
                    }
                    CalendarPlace::Colleague(address) => {
                        let mut url = self.inner.config.endpoint.base().clone();
                        {
                            let Ok(mut path) = url.path_segments_mut() else {
                                unreachable!("a checked endpoint can take path segments")
                            };
                            path.pop_if_empty().extend([
                                "users",
                                address.as_str(),
                                "calendarView",
                                "delta",
                            ]);
                        }
                        url
                    }
                };
                let whole = self.calendar_view_url(span, "", "");
                url.query_pairs_mut().extend_pairs(
                    whole
                        .query_pairs()
                        .filter(|(name, _)| !name.starts_with('$')),
                );
                url
            }
            EventDelta::Next(link) => self.stored(link.url())?,
            EventDelta::Resume(link) => self.stored(link.url())?,
        };
        self.whole_items_page(url, &[IMMUTABLE_IDS, IN_UTC], read_change)
            .await
    }

    /// A whole round of changes. The last word on an event wins; meetings that came with little more than
    /// their times are filled from their series, which is asked for when the round did not bring it.
    ///
    /// # Errors
    ///
    /// As [`GraphClient::event_delta`]; a round that never ends is [`GraphError::EndlessRound`].
    pub async fn event_round(
        &self,
        calendar: &CalendarPlace,
        from: EventDelta<'_>,
    ) -> Result<Round<EventChange>, GraphError> {
        let mut page = self.event_delta(from).await?;
        let mut changes = Vec::new();
        let mut seen = HashSet::new();
        loop {
            changes.append(&mut page.changes);
            match page.next {
                PageNext::Done(delta_link) => {
                    let changes = self.filled(calendar, last_words(changes)).await?;
                    return Ok(Round {
                        changes,
                        delta_link,
                    });
                }
                PageNext::More(next) => {
                    if changes.len() > MAX_ROUND_CHANGES
                        || seen.len() + 1 >= MAX_ROUND_PAGES
                        || !seen.insert(next.as_str().to_owned())
                    {
                        return Err(GraphError::EndlessRound);
                    }
                    page = self.event_delta(EventDelta::Next(&next)).await?;
                }
            }
        }
    }

    /// The changes with every bare meeting filled. One whose series is gone meanwhile is asked for itself, and
    /// left out when it is gone too: the next round says so.
    async fn filled(
        &self,
        calendar: &CalendarPlace,
        changes: Vec<EventChange>,
    ) -> Result<Vec<EventChange>, GraphError> {
        let mut series: HashMap<EventId, Option<EventRecord>> = HashMap::new();
        for change in &changes {
            if let EventChange::Upsert(record) = change
                && record.event.kind == EventKind::Series
            {
                series.insert(record.event.id.clone(), Some((**record).clone()));
            }
        }
        let mut whole = Vec::with_capacity(changes.len());
        for change in changes {
            let record = match change {
                EventChange::Upsert(record) if record.is_bare => record,
                change => {
                    whole.push(change);
                    continue;
                }
            };
            let of = record.event.series_id.clone();
            if let Some(of) = &of
                && !series.contains_key(of)
            {
                let asked = match self.whole_event(calendar, of).await {
                    Err(error) if makes_no_sense(&error) => None,
                    asked => asked?,
                };
                series.insert(of.clone(), asked);
            }
            let filled = match of.and_then(|of| series.get(&of)).and_then(Option::as_ref) {
                Some(series) => Some(record.filled_from(series)),
                None => match self.whole_event(calendar, &record.event.id).await {
                    Err(error) if makes_no_sense(&error) => {
                        let id = Some(record.event.id.clone());
                        whole.push(EventChange::Unreadable { id });
                        continue;
                    }
                    asked => asked?,
                },
            };
            whole.extend(filled.map(|record| EventChange::Upsert(Box::new(record))));
        }
        Ok(whole)
    }

    /// One event with everything, its body included; `None` when it does not exist (any more).
    ///
    /// # Errors
    ///
    /// Any [`GraphError`] but "not found".
    pub async fn whole_event(
        &self,
        calendar: &CalendarPlace,
        id: &EventId,
    ) -> Result<Option<EventRecord>, GraphError> {
        let mut url = self.event_url(calendar, id, &[]);
        url.query_pairs_mut()
            .append_pair("$select", &whole_select());
        let Some(answer) = self.get_item(url, &[IMMUTABLE_IDS, IN_UTC]).await? else {
            return Ok(None);
        };
        parse_object(&answer.bytes)
            .and_then(|event| parse_record(&event))
            .map(Some)
            .map_err(|problem| unexpected(answer.status, problem))
    }

    /// Which meetings of a series were cancelled and which differ from it; `None` when the series does not
    /// exist (any more).
    ///
    /// For saying before a series is cut or changed what will be lost: Outlook puts the meetings after the
    /// change back to what the series says.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`] but "not found". When the answer leaves a list out, or an exception in it makes no sense,
    /// nobody can say what differs, and this is an error too: never "nothing".
    pub async fn series_exceptions(
        &self,
        calendar: &CalendarPlace,
        series: &EventId,
    ) -> Result<Option<SeriesExceptions>, GraphError> {
        let Some(series) = self.with_exceptions(calendar, series).await? else {
            return Ok(None);
        };
        let changed = self
            .whole_property(&series, "exceptionOccurrences", parse_record)
            .await?;
        let mut cancelled = self
            .whole_property(&series, "cancelledOccurrences", cancelled_day)
            .await?;
        cancelled.sort_unstable();
        Ok(Some(SeriesExceptions { cancelled, changed }))
    }

    /// The meetings that differ from their series and have people in them, of what
    /// [`GraphClient::with_exceptions`] gave; `None` when it does not say which meetings differ.
    pub(super) async fn changed_with_people(
        &self,
        series: &Value,
    ) -> Result<Option<Vec<EventRecord>>, GraphError> {
        let name = "exceptionOccurrences";
        if series.get(name).is_none_or(Value::is_null) {
            return Ok(None);
        }
        let found = self.whole_property(series, name, with_people).await?;
        Ok(Some(found.into_iter().flatten().collect()))
    }

    /// The meetings of a series that have people in them, looked for one by one: from a year before it begins (the
    /// first may have been moved) to a year after its last, and whether that was all of them. A series that goes on
    /// for more than [`YEARS_AHEAD`], or whose rule cannot be read, is read so far and no further.
    pub(super) async fn meetings_with_people(
        &self,
        calendar: &CalendarPlace,
        series: &EventRecord,
    ) -> Result<(Vec<EventRecord>, bool), GraphError> {
        let time = series.event.time.span(CalendarDate::utc_midnight);
        let today = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()
            .and_then(|since| i64::try_from(since.as_millis()).ok())
            .unwrap_or(0);
        let first = time.start().unix_millis();
        let furthest = first.max(today).saturating_add(YEARS_AHEAD * YEAR);
        let at_day = |day: CalendarDate| day.utc_midnight().unix_millis();
        // The end of a series that ends in time.
        let last = series.rule.as_ref().and_then(|rule| {
            let mut last = first;
            for day in rule.dates() {
                last = at_day(day);
                if last >= furthest {
                    return None;
                }
            }
            Some(last.saturating_add(YEAR))
        });
        let end = last.unwrap_or(furthest);
        let mut at = first.saturating_sub(YEAR);
        let mut found = Vec::new();
        let mut seen = HashSet::new();
        while at < end {
            let until = at.saturating_add(YEAR).min(end);
            let span = TimeSpan::new(
                Timestamp::from_unix_millis(at),
                Timestamp::from_unix_millis(until),
            );
            let span = span.unwrap_or_else(|| unreachable!("in order"));
            let mut url = self.event_url(calendar, &series.event.id, &["instances"]);
            let asked = self.calendar_view_url(span, &view_select(), PAGE_SIZE);
            url.set_query(asked.query());
            let prefer = [IMMUTABLE_IDS, IN_UTC];
            let meetings = self
                .whole_list(url, &prefer, MAX_EVENTS, with_people)
                .await?;
            for meeting in meetings.into_iter().flatten() {
                if seen.insert(meeting.event.id.clone()) {
                    found.push(meeting);
                }
            }
            at = until;
        }
        Ok((found, last.is_some()))
    }

    /// A series as Graph gives it with what differs; `None` when it does not exist (any more).
    pub(super) async fn with_exceptions(
        &self,
        calendar: &CalendarPlace,
        series: &EventId,
    ) -> Result<Option<Value>, GraphError> {
        let mut url = self.event_url(calendar, series, &[]);
        url.query_pairs_mut()
            .append_pair(
                "$select",
                &format!(
                    "{},exceptionOccurrences,cancelledOccurrences",
                    view_select()
                ),
            )
            .append_pair("$expand", "exceptionOccurrences");
        let Some(answer) = self.get_item(url, &[IMMUTABLE_IDS, IN_UTC]).await? else {
            return Ok(None);
        };
        let refused = |problem| unexpected(answer.status, problem);
        let series = parse_object(&answer.bytes).map_err(refused)?;
        if !series.get("id").is_some_and(Value::is_string) {
            return Err(refused("a series has no id"));
        }
        Ok(Some(series))
    }

    /// A list inside an answer, which may go on elsewhere (`name@odata.nextLink`).
    async fn whole_property<I>(
        &self,
        object: &Value,
        name: &str,
        parse: fn(&Value) -> Result<I, &'static str>,
    ) -> Result<Vec<I>, GraphError> {
        let refused = |problem| unexpected(200, problem);
        let list = object.get(name).and_then(Value::as_array);
        let list = list.ok_or_else(|| refused("a series does not say which meetings differ"))?;
        let mut items: Vec<I> = list
            .iter()
            .map(parse)
            .collect::<Result<_, _>>()
            .map_err(refused)?;
        match object.get(format!("{name}@odata.nextLink")) {
            None | Some(Value::Null) => {}
            Some(link) => {
                let link = link.as_str().and_then(|link| Url::parse(link).ok());
                let link = link.ok_or_else(|| refused("a link in the answer is not an address"))?;
                let url = self.checked_answer_link(link)?;
                let prefer = [IMMUTABLE_IDS, IN_UTC];
                items.extend(self.whole_list(url, &prefer, MAX_EXCEPTIONS, parse).await?);
            }
        }
        Ok(items)
    }
}

impl EventsInSpan {
    fn sort(&mut self) {
        self.events
            .sort_by_key(|record| record.event.time.span(CalendarDate::utc_midnight).start());
    }
}

/// `span` in pieces of [`PIECE_DAYS`].
fn pieces(span: TimeSpan) -> Vec<TimeSpan> {
    let piece = PIECE_DAYS * 86_400_000;
    let (start, end) = (span.start().unix_millis(), span.end().unix_millis());
    let mut pieces = Vec::new();
    let mut at = start;
    loop {
        let until = at.saturating_add(piece).min(end);
        pieces.extend(TimeSpan::new(
            Timestamp::from_unix_millis(at),
            Timestamp::from_unix_millis(until),
        ));
        if until >= end {
            return pieces;
        }
        at = until;
    }
}

/// Only the last change of each event, where it stood.
fn last_words(changes: Vec<EventChange>) -> Vec<EventChange> {
    let mut seen = HashSet::new();
    let mut last: Vec<EventChange> = changes
        .into_iter()
        .rev()
        .filter(|change| {
            let id = match change {
                EventChange::Upsert(record) => &record.event.id,
                EventChange::Removed { id, .. } | EventChange::Unreadable { id: Some(id) } => id,
                EventChange::Unreadable { id: None } => return true,
            };
            seen.insert(id.clone())
        })
        .collect();
    last.reverse();
    last
}

/// Reads an item of a delta round. What makes no sense is said to be so, and the rest is not lost for it.
#[allow(
    clippy::unnecessary_wraps,
    reason = "what a page of changes is read with"
)]
fn read_change(value: &Value) -> Result<EventChange, &'static str> {
    Ok(
        parse_change(value).unwrap_or_else(|_| EventChange::Unreadable {
            id: value
                .get("id")
                .and_then(Value::as_str)
                .and_then(EventId::from_stored),
        }),
    )
}

/// Reads an item of a delta round that makes sense.
pub(crate) fn parse_change(value: &Value) -> Result<EventChange, &'static str> {
    if let Some(removed) = value.get("@removed") {
        return Ok(EventChange::Removed {
            id: value
                .get("id")
                .and_then(Value::as_str)
                .and_then(EventId::from_stored)
                .ok_or("a removed event has no usable id")?,
            reason: RemovalReason::from_annotation(removed),
        });
    }
    parse_record(value).map(|record| EventChange::Upsert(Box::new(record)))
}

/// One meeting of a series, if deleting it tells anybody. What makes no sense is no obstacle when it says plainly that
/// nobody is invited.
fn with_people(meeting: &Value) -> Result<Option<EventRecord>, &'static str> {
    let attendees = meeting.get("attendees").and_then(Value::as_array);
    // A meeting that is as its series says may leave its people out.
    let is_usual = meeting.get("type").and_then(Value::as_str) == Some("occurrence");
    if attendees.is_none() && !is_usual {
        return Err("a meeting does not say who is invited");
    }
    match parse_record(meeting) {
        Ok(record) => Ok(tells(&record).then_some(record)),
        Err(_) if attendees.is_some_and(Vec::is_empty) => Ok(None),
        Err(problem) => Err(problem),
    }
}

/// The day of a cancelled meeting, which is only an `occurrenceId`: `OID.{series}.2026-12-15`, the day it had.
fn cancelled_day(id: &Value) -> Result<CalendarDate, &'static str> {
    let id = id.as_str().ok_or("a cancelled meeting is not text")?;
    let day = id.rsplit('.').next().filter(|day| day.len() == 10);
    day.and_then(CalendarDate::parse)
        .ok_or("a cancelled meeting has no day")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn span(start: i64, end: i64) -> TimeSpan {
        let day = |days: i64| Timestamp::from_unix_millis(days * 86_400_000);
        TimeSpan::new(day(start), day(end)).unwrap()
    }

    #[test]
    fn a_long_span_is_read_in_pieces_that_leave_nothing_out() {
        assert_eq!(pieces(span(0, 7)), [span(0, 7)]);
        assert_eq!(pieces(span(0, 31)), [span(0, 31)]);
        assert_eq!(
            pieces(span(5, 70)),
            [span(5, 36), span(36, 67), span(67, 70)]
        );
        assert_eq!(pieces(span(3, 3)), [span(3, 3)]);
    }

    #[test]
    fn a_change_is_an_event_or_one_less() {
        let removed = json!({"id": "FAKE-1", "@removed": {"reason": "deleted"}});
        assert!(matches!(
            parse_change(&removed),
            Ok(EventChange::Removed {
                reason: RemovalReason::Deleted,
                ..
            })
        ));
        assert!(parse_change(&json!({"@removed": {}})).is_err());
        assert!(parse_change(&json!({"id": "FAKE-1"})).is_err());
    }

    #[test]
    fn the_last_word_on_an_event_wins() {
        let removed = |id: &str| EventChange::Removed {
            id: EventId::from_stored(id).unwrap(),
            reason: RemovalReason::Deleted,
        };
        let event = |id: &str| {
            parse_change(&json!({
                "id": id, "subject": "x", "start": {"dateTime": "2026-12-15T12:00:00", "timeZone": "UTC"},
                "end": {"dateTime": "2026-12-15T13:00:00", "timeZone": "UTC"}
            }))
            .unwrap()
        };
        assert_eq!(
            last_words(vec![event("a"), removed("b"), removed("a"), event("b")]),
            [removed("a"), event("b")]
        );
    }

    #[test]
    fn a_cancelled_meeting_is_the_day_it_had() {
        let day = |id: &str| cancelled_day(&json!(id)).map(CalendarDate::year_month_day);
        assert_eq!(day("OID.FAKE.with.dots=.2020-05-07"), Ok((2020, 5, 7)));
        assert_eq!(day("OID.FAKE=.2020-04-30"), Ok((2020, 4, 30)));
        for bad in [
            json!(3),
            json!("OID.FAKE"),
            json!("OID.FAKE.2020-05-07T00:00"),
            json!(null),
        ] {
            assert!(cancelled_day(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn an_event_that_makes_no_sense_is_named() {
        let odd = |id| read_change(&json!({"id": id, "subject": 3})).unwrap();
        let id = EventId::from_stored("FAKE-1");
        assert_eq!(odd("FAKE-1"), EventChange::Unreadable { id });
        assert_eq!(odd(""), EventChange::Unreadable { id: None });
        // Nothing says which these are, so none of them stands for another.
        let nameless = vec![odd(""), odd(""), odd("FAKE-1"), odd("FAKE-1")];
        assert_eq!(last_words(nameless).len(), 3);
    }
}
