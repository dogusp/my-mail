//! An event by the name it has in everybody's calendar.

use serde_json::Value;

use super::list::CalendarPlace;
use super::record::{EventRecord, parse_record, whole_select};
use crate::calendar::IN_UTC;
use crate::client::{Call, GraphClient, IMMUTABLE_IDS, unexpected};
use crate::error::GraphError;
use crate::tokens::AccessTokens;

/// The most events read that have one name. One is expected: a series is one event here.
const MOST: usize = 50;

impl<T: AccessTokens> GraphClient<T> {
    /// The events and series of a calendar with this `iCalUId`, whole. One single occurrence has a name of its own
    /// ("different for each occurrence in a recurring series",
    /// <https://learn.microsoft.com/graph/api/resources/event>, read 2026-12-24) and is not found by that of its series.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]; "not found" when the calendar is gone, and [`GraphError::UnexpectedResponse`] when one is there
    /// that makes no sense, or when all that is there have another name: then Graph did not answer this question, and
    /// whether there is one is not known.
    pub async fn events_with_uid(
        &self,
        calendar: &CalendarPlace,
        uid: &str,
    ) -> Result<Vec<EventRecord>, GraphError> {
        let mut url = self.calendar_url(calendar, &["events"]);
        // OData writes a quotation mark in a text twice.
        let filter = format!("iCalUId eq '{}'", uid.replace('\'', "''"));
        url.query_pairs_mut()
            .append_pair("$filter", &filter)
            .append_pair("$select", &whole_select());
        let all = self
            .whole_list(url, &[IMMUTABLE_IDS, IN_UTC], MOST, named)
            .await?;
        let count = all.len();
        let is_it = |(name, _): &(Option<String>, EventRecord)| name.as_deref() == Some(uid);
        let found: Vec<_> = all.into_iter().filter(is_it).map(|(_, one)| one).collect();
        if found.is_empty() && count > 0 {
            return Err(unexpected(200, "events by other names than was asked for"));
        }
        Ok(found)
    }

    /// Whether anything is in a calendar, whenever it is: `events` of a calendar are its single events and its series, of every time
    /// (<https://learn.microsoft.com/graph/api/calendar-list-events>).
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]; "not found" when the calendar is gone.
    pub async fn has_events(&self, calendar: &CalendarPlace) -> Result<bool, GraphError> {
        let mut url = self.calendar_url(calendar, &["events"]);
        url.query_pairs_mut()
            .append_pair("$select", "id")
            .append_pair("$top", "1");
        let ask = |url| Call::get(url).prefer(IMMUTABLE_IDS);
        let (found, _) = self.first_items(url, 1, ask).await?;
        Ok(!found.is_empty())
    }
}

/// An event, and its name as Graph wrote it: a record leaves out one that is no identifier here.
fn named(value: &Value) -> Result<(Option<String>, EventRecord), &'static str> {
    let name = value.get("iCalUId").and_then(Value::as_str);
    Ok((name.map(str::to_owned), parse_record(value)?))
}
