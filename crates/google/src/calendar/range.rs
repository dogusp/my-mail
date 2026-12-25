//! What is in a span of time, what changed since last time, and what single meetings of a series have of
//! their own.
//!
//! <https://developers.google.com/workspace/calendar/api/v3/reference/events/list>,
//! <https://developers.google.com/workspace/calendar/api/guides/sync> (read 2026-12-23).

use std::collections::{HashMap, HashSet};

use my_mail_gmail::AccessTokens;
use my_mail_ical::CalendarTime;
use my_mail_model::Timestamp;
use reqwest::Method;
use serde_json::{Map, Value};

use super::record::{Cancelled, Entry, EventKind, EventRecord, Reminder, parse};
use crate::client::{CalendarClient, all_pages, take_list};
use crate::error::{GoogleError, Service};
use crate::ids::{CalendarId, Cursor, EventId};
use crate::text::written;

/// "The page size can never be larger than 2500 events."
const PAGE: &str = "2500";

/// The events of a span of time.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EventsInSpan {
    /// Every event that touches it, the meetings of a series each by itself, by their start.
    pub events: Vec<EventRecord>,
    /// So many more are there and cannot be read.
    pub unreadable: usize,
}

/// Something that changed in a calendar.
#[derive(Debug, Clone, PartialEq)]
pub enum EventChange {
    /// It is new or different: a single event, a series, or one meeting that differs from its series.
    Upsert(Box<EventRecord>),
    /// It is gone.
    Removed {
        /// The event or series.
        id: EventId,
    },
    /// One meeting of a series does not take place; the others do.
    LeftOut {
        /// The meeting.
        id: EventId,
        /// Its series.
        series: EventId,
        /// When it was to begin.
        original: CalendarTime,
    },
    /// It is there and cannot be read: what is stored of it is old.
    Unreadable {
        /// The event.
        id: EventId,
    },
}

impl EventChange {
    /// Which event it is about.
    fn id(&self) -> &EventId {
        match self {
            Self::Upsert(event) => &event.id,
            Self::Removed { id } | Self::LeftOut { id, .. } | Self::Unreadable { id } => id,
        }
    }
}

/// What an entry of Google's says; `None` when it does not say which event it is about.
pub(super) fn change(entry: Entry) -> Option<EventChange> {
    Some(match entry {
        Entry::Event(event) => EventChange::Upsert(event),
        Entry::Cancelled(Cancelled { id, of: None }) => EventChange::Removed { id },
        Entry::Cancelled(Cancelled {
            id,
            of: Some((series, original)),
        }) => EventChange::LeftOut {
            id,
            series,
            original,
        },
        Entry::Unreadable(id) => EventChange::Unreadable { id: id? },
    })
}

/// What changed since the last round.
#[derive(Debug, Clone, PartialEq)]
pub struct EventRound {
    /// The changes, series unexpanded. What comes twice stands here once, as it was said last.
    pub changes: Vec<EventChange>,
    /// It is everything there is: what is stored and not among [`EventRound::changes`] is gone, **unless**
    /// [`EventRound::unnamed`] is above zero or it ended before the start of the round.
    pub is_full: bool,
    /// So many entries did not even say which event they are about.
    pub unnamed: usize,
    /// Where the next round begins. Store it together with the changes, never before them.
    pub cursor: Cursor,
    /// The calendar's zone.
    pub zone: String,
    /// The calendar's reminders, which count where an event says so.
    pub reminders: Vec<Reminder>,
}

/// What single meetings of a series have of their own.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SeriesExceptions {
    /// Meetings that differ from the series.
    pub changed: Vec<EventRecord>,
    /// When meetings were to begin that do not take place.
    pub left_out: Vec<CalendarTime>,
    /// So many more differ in a way that cannot be read.
    pub unreadable: usize,
}

/// The calendar's zone, as a page of events says it.
fn zone_of(page: &Map<String, Value>) -> String {
    let zone = page.get("timeZone").and_then(Value::as_str);
    zone.unwrap_or("UTC").to_owned()
}

impl<T: AccessTokens> CalendarClient<T> {
    /// Every event of a calendar that ends after `from` and begins before `until`.
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`].
    pub async fn events_in(
        &self,
        calendar: &CalendarId,
        from: Timestamp,
        until: Timestamp,
    ) -> Result<EventsInSpan, GoogleError> {
        self.span(calendar, from, until, None).await
    }

    /// Those of them that have `words` in their title, description, place or people, as Google finds them.
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`].
    pub async fn find_events(
        &self,
        calendar: &CalendarId,
        words: &str,
        from: Timestamp,
        until: Timestamp,
    ) -> Result<EventsInSpan, GoogleError> {
        if words.trim().is_empty() {
            return Err(GoogleError::InvalidInput("nothing to look for"));
        }
        self.span(calendar, from, until, Some(words.trim())).await
    }

    async fn span(
        &self,
        calendar: &CalendarId,
        from: Timestamp,
        until: Timestamp,
        words: Option<&str>,
    ) -> Result<EventsInSpan, GoogleError> {
        let (Some(start), Some(end)) = (written(from), written(until)) else {
            return Err(GoogleError::InvalidInput("a span beyond every calendar"));
        };
        // "If timeMin is set, timeMax must be greater than timeMin"; both to the second.
        if start >= end {
            return Ok(EventsInSpan::default());
        }
        let ask = |page: Option<String>| {
            let mut request = self
                .events(Method::GET, calendar, [])
                .query("singleEvents", "true")
                .query("orderBy", "startTime")
                .query("maxResults", PAGE)
                .query("timeMin", &start)
                .query("timeMax", &end);
            if let Some(words) = words {
                request = request.query("q", words);
            }
            if let Some(page) = page {
                request = request.query("pageToken", &page);
            }
            self.json(request)
        };
        let mut span = EventsInSpan::default();
        let mut known: HashMap<EventId, usize> = HashMap::new();
        all_pages(Service::Calendar, ask, |page| {
            let zone = zone_of(page);
            for item in take_list(Service::Calendar, page, "items")? {
                match parse(item, &zone) {
                    Entry::Event(event) => {
                        if let Some(at) = known.get(&event.id) {
                            // It moved from one page to the next while they were read.
                            span.events[*at] = *event;
                        } else {
                            known.insert(event.id.clone(), span.events.len());
                            span.events.push(*event);
                        }
                    }
                    Entry::Cancelled(_) => {}
                    Entry::Unreadable(_) => span.unreadable += 1,
                }
            }
            Ok(())
        })
        .await?;
        Ok(span)
    }

    /// What changed in a calendar since `cursor`; everything that ends after `since` when there is none.
    /// `since` counts only then, and every later round goes on from that one.
    ///
    /// # Errors
    ///
    /// [`GoogleError::CursorExpired`] when Google does not know any more what changed: call it without a
    /// cursor, and take away what is gone only when that round is complete. Any other [`GoogleError`]: the
    /// cursor stays good.
    pub async fn event_round(
        &self,
        calendar: &CalendarId,
        cursor: Option<&Cursor>,
        since: Option<Timestamp>,
    ) -> Result<EventRound, GoogleError> {
        let since = match (cursor, since) {
            (None, Some(since)) => Some(
                written(since).ok_or(GoogleError::InvalidInput("a span beyond every calendar"))?,
            ),
            _ => None,
        };
        // "All other query parameters should be the same as for the initial synchronization."
        let ask = |page: Option<String>| {
            let mut request = self
                .events(Method::GET, calendar, [])
                .query("singleEvents", "false")
                .query("maxResults", PAGE);
            if let Some(cursor) = cursor {
                request = request.query("syncToken", cursor.as_str());
            }
            if let Some(since) = &since {
                request = request.query("timeMin", since);
            }
            if let Some(page) = page {
                request = request.query("pageToken", &page);
            }
            self.json(request)
        };
        let mut changes: Vec<EventChange> = Vec::new();
        let mut known: HashMap<EventId, usize> = HashMap::new();
        let mut unnamed = 0;
        let mut keep = |id: EventId, change: EventChange| {
            if let Some(at) = known.get(&id) {
                changes[*at] = change;
            } else {
                known.insert(id, changes.len());
                changes.push(change);
            }
        };
        let last = all_pages(Service::Calendar, ask, |page| {
            let zone = zone_of(page);
            for item in take_list(Service::Calendar, page, "items")? {
                match change(parse(item, &zone)) {
                    Some(change) => keep(change.id().clone(), change),
                    None => unnamed += 1,
                }
            }
            Ok(())
        })
        .await
        .map_err(|error| expired(error, cursor.is_some()))?;
        let next = last.get("nextSyncToken").and_then(Value::as_str);
        let reminders = last.get("defaultReminders").and_then(Value::as_array);
        Ok(EventRound {
            is_full: cursor.is_none(),
            unnamed,
            cursor: next
                .and_then(Cursor::new)
                .ok_or(GoogleError::UnexpectedAnswer {
                    service: Service::Calendar,
                    problem: "the round does not say where the next one begins",
                })?,
            zone: zone_of(&last),
            reminders: reminders
                .into_iter()
                .flatten()
                .filter_map(Reminder::read)
                .collect(),
            changes,
        })
    }

    /// Whether anything is in a calendar, whenever it is.
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`].
    pub async fn has_events(&self, calendar: &CalendarId) -> Result<bool, GoogleError> {
        let ask = |page: Option<String>| {
            let mut request = self
                .events(Method::GET, calendar, [])
                .query("showDeleted", "false")
                .query("maxResults", PAGE);
            if let Some(page) = page {
                request = request.query("pageToken", &page);
            }
            self.json(request)
        };
        let mut is_any = false;
        all_pages(Service::Calendar, ask, |page| {
            // Meetings of a deleted series that did not take place are still listed.
            let mut there = take_list(Service::Calendar, page, "items")?.into_iter();
            is_any |= there.any(|event| event["status"] != "cancelled");
            Ok(())
        })
        .await?;
        Ok(is_any)
    }

    /// Everything of a calendar that is known by `uid` everywhere: an event, or a series with those of its meetings that
    /// differ from it or do not take place. Entries that do not say what they are about are left out.
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`]; [`GoogleError::UnexpectedAnswer`] also when all that is there have another name: then Google did not
    /// answer this question, and whether there is one is not known.
    pub async fn events_with_uid(
        &self,
        calendar: &CalendarId,
        uid: &str,
    ) -> Result<Vec<EventChange>, GoogleError> {
        let ask = |page: Option<String>| {
            let mut request = self
                .events(Method::GET, calendar, [])
                .query("iCalUID", uid)
                .query("maxResults", PAGE);
            if let Some(page) = page {
                request = request.query("pageToken", &page);
            }
            self.json(request)
        };
        let mut found = Vec::new();
        // A meeting that does not take place need not say more than whose it is.
        let mut nameless = Vec::new();
        let mut has_others = false;
        all_pages(Service::Calendar, ask, |page| {
            let zone = zone_of(page);
            for item in take_list(Service::Calendar, page, "items")? {
                match item.get("iCalUID").and_then(Value::as_str) {
                    Some(name) if name == uid => found.extend(change(parse(item, &zone))),
                    Some(_) => has_others = true,
                    None => nameless.extend(change(parse(item, &zone))),
                }
            }
            Ok(())
        })
        .await?;
        let series: HashSet<EventId> = found.iter().map(|one| one.id().clone()).collect();
        for one in nameless {
            match &one {
                EventChange::LeftOut { series: of, .. } if series.contains(of) => found.push(one),
                _ => has_others = true,
            }
        }
        if found.is_empty() && has_others {
            return Err(GoogleError::UnexpectedAnswer {
                service: Service::Calendar,
                problem: "events by other names than was asked for",
            });
        }
        Ok(found)
    }

    /// What single meetings of `series` have of their own: to be shown before the series' time or rule
    /// changes, and needed to cut it ([`SeriesCut::new`](crate::SeriesCut::new)).
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`].
    pub async fn series_exceptions(
        &self,
        calendar: &CalendarId,
        series: &EventRecord,
    ) -> Result<SeriesExceptions, GoogleError> {
        if series.uid.is_empty() || series.kind != EventKind::Series {
            return Err(GoogleError::InvalidInput("not a series"));
        }
        // "in recurring events, all occurrences … share the same icalUIDs"; "cancelled instances of recurring
        // events … will still be included if showDeleted and singleEvents are both False".
        let ask = |page: Option<String>| {
            let mut request = self
                .events(Method::GET, calendar, [])
                .query("iCalUID", &series.uid)
                .query("maxResults", PAGE);
            if let Some(page) = page {
                request = request.query("pageToken", &page);
            }
            self.json(request)
        };
        let mut found = SeriesExceptions::default();
        all_pages(Service::Calendar, ask, |page| {
            let zone = zone_of(page);
            for item in take_list(Service::Calendar, page, "items")? {
                match parse(item, &zone) {
                    Entry::Event(event) => {
                        let is_of_it = matches!(&event.kind,
                            EventKind::Occurrence { series: of, .. } if *of == series.id);
                        if is_of_it {
                            found.changed.push(*event);
                        }
                    }
                    Entry::Cancelled(Cancelled {
                        of: Some((of, original)),
                        ..
                    }) => {
                        if of == series.id {
                            found.left_out.push(original);
                        }
                    }
                    Entry::Cancelled(Cancelled { of: None, .. }) => {}
                    Entry::Unreadable(id) => {
                        if id.as_ref() != Some(&series.id) {
                            found.unreadable += 1;
                        }
                    }
                }
            }
            Ok(())
        })
        .await?;
        Ok(found)
    }
}

/// "If the syncToken expires, the server will respond with a 410 GONE response code and the client should
/// clear its storage and perform a full synchronization." A token Google calls bad (`400`) is no better: nothing
/// else in the request changes from round to round.
fn expired(error: GoogleError, has_cursor: bool) -> GoogleError {
    match error.service_error() {
        Some(answer) if has_cursor && matches!(answer.status(), 400 | 410) => {
            GoogleError::CursorExpired {
                service: Service::Calendar,
                error: answer.clone(),
            }
        }
        _ => error,
    }
}
