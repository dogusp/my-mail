//! Everything in a calendar, whenever it is: for a copy of it.
//!
//! Nothing of this is stored, and there is no link to go on from later. A list is read page after page while others may change the calendar,
//! and one that is deleted meanwhile moves the others up: so whoever wants to have all of them reads the ids again when the pages are over
//! ([`GraphClient::every_event_id`]).

use serde_json::Value;

use super::list::CalendarPlace;
use super::record::{EventRecord, parse_record, whole_select};
use crate::calendar::{EventId, IN_UTC};
use crate::client::{GraphClient, IMMUTABLE_IDS};
use crate::delta::NextLink;
use crate::error::GraphError;
use crate::tokens::AccessTokens;

/// So many ids are asked for at a time: the most Graph gives (<https://learn.microsoft.com/graph/query-parameters#top>).
const IDS: &str = "1000";

/// Some of the events of a calendar.
#[derive(Debug)]
pub struct EventsPage {
    /// Its events, and its series as one each. The same one can come again on a later page.
    pub events: Vec<EventRecord>,
    /// Those that make no sense, or are too large to come with others: by their id where they have one.
    pub unreadable: Vec<Option<EventId>>,
    /// Where the next ones are.
    pub next: Option<NextLink<Self>>,
}

/// Some of the ids of a calendar's events.
#[derive(Debug)]
pub struct EventIdsPage {
    /// The ids of single events and of series.
    pub ids: Vec<EventId>,
    /// Where the next ones are.
    pub next: Option<NextLink<Self>>,
}

fn id_of(event: &Value) -> Option<EventId> {
    event
        .get("id")
        .and_then(Value::as_str)
        .and_then(EventId::from_stored)
}

impl<T: AccessTokens> GraphClient<T> {
    /// A page of all single events and series of a calendar, whole (<https://learn.microsoft.com/graph/api/calendar-list-events>).
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]; "not found" when the calendar is gone.
    pub async fn every_event(
        &self,
        calendar: &CalendarPlace,
        from: Option<&NextLink<EventsPage>>,
    ) -> Result<EventsPage, GraphError> {
        let url = if let Some(link) = from {
            self.stored(link.url())?
        } else {
            let mut url = self.calendar_url(calendar, &["events"]);
            url.query_pairs_mut()
                .append_pair("$select", &whole_select());
            url
        };
        let page = self.whole_items_list(url, &[IMMUTABLE_IDS, IN_UTC]).await?;
        let mut found = EventsPage {
            events: Vec::new(),
            unreadable: Vec::new(),
            next: page.next.map(NextLink::new),
        };
        for event in &page.items {
            match parse_record(event) {
                Ok(record) => found.events.push(record),
                Err(problem) => {
                    tracing::debug!(problem, "an event of a calendar makes no sense");
                    found.unreadable.push(id_of(event));
                }
            }
        }
        Ok(found)
    }

    /// A page of the ids of the same ones.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]; "not found" when the calendar is gone.
    pub async fn every_event_id(
        &self,
        calendar: &CalendarPlace,
        from: Option<&NextLink<EventIdsPage>>,
    ) -> Result<EventIdsPage, GraphError> {
        let url = if let Some(link) = from {
            self.stored(link.url())?
        } else {
            let mut url = self.calendar_url(calendar, &["events"]);
            url.query_pairs_mut()
                .append_pair("$select", "id")
                .append_pair("$top", IDS);
            url
        };
        let page = self.whole_items_list(url, &[IMMUTABLE_IDS]).await?;
        Ok(EventIdsPage {
            ids: page.items.iter().filter_map(id_of).collect(),
            next: page.next.map(NextLink::new),
        })
    }
}
