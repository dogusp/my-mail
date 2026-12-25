//! When people are free.
//!
//! <https://developers.google.com/workspace/calendar/api/v3/reference/freebusy/query> (read 2026-12-23).

use my_mail_gmail::AccessTokens;
use my_mail_model::{EmailAddress, Timestamp, address_key};
use reqwest::Method;
use serde_json::{Value, json};

use crate::client::{CalendarClient, object};
use crate::error::{GoogleError, Service};
use crate::text::{timestamp, written};

/// "Maximal number of calendars for which `FreeBusy` information is to be provided … Maximum value is 50."
const MOST_AT_ONCE: usize = 50;

/// A time somebody is busy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Busy {
    /// From here on.
    pub start: Timestamp,
    /// Until here.
    pub end: Timestamp,
}

/// What is known of somebody's time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FreeBusy {
    /// They are busy at these times and free at all others.
    Known(Vec<Busy>),
    /// Nothing: they are elsewhere, or do not share it. **Not free.**
    NotKnown,
}

impl FreeBusy {
    /// Everything that is not said in full is not known.
    fn read(value: Option<&Value>) -> Self {
        let known = || -> Option<Vec<Busy>> {
            let calendar = value?.as_object()?;
            let has_errors = calendar
                .get("errors")
                .is_some_and(|errors| errors.as_array().is_none_or(|errors| !errors.is_empty()));
            let times = calendar.get("busy")?.as_array().filter(|_| !has_errors)?;
            times
                .iter()
                .map(|time| {
                    let (start, end) = (timestamp(time.get("start"))?, timestamp(time.get("end"))?);
                    (start <= end).then_some(Busy { start, end })
                })
                .collect()
        };
        known().map_or(Self::NotKnown, Self::Known)
    }
}

impl<T: AccessTokens> CalendarClient<T> {
    /// When each of `people` is busy from `from` to `until`, in their order.
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`].
    pub async fn free_busy(
        &self,
        people: &[EmailAddress],
        from: Timestamp,
        until: Timestamp,
    ) -> Result<Vec<FreeBusy>, GoogleError> {
        let (Some(start), Some(end)) = (written(from), written(until)) else {
            return Err(GoogleError::InvalidInput("a span beyond every calendar"));
        };
        if start >= end {
            return Err(GoogleError::InvalidInput("a span without a length"));
        }
        let mut found = Vec::with_capacity(people.len());
        for people in people.chunks(MOST_AT_ONCE) {
            let items: Vec<Value> = people
                .iter()
                .map(|who| json!({"id": who.as_str()}))
                .collect();
            let request = self
                .service
                .request(Method::POST, ["freeBusy"])
                .body(&json!({"timeMin": start, "timeMax": end, "items": items}));
            let answer = object(Service::Calendar, self.json(request).await?)?;
            let calendars = answer.get("calendars").and_then(Value::as_object);
            found.extend(people.iter().map(|who| {
                let calendar = calendars.and_then(|calendars| {
                    // Google may write the address its own way.
                    let mut all = calendars.iter();
                    let key = address_key(who.as_str());
                    let alike = |(name, _): &(&String, _)| address_key(name) == key;
                    calendars
                        .get(who.as_str())
                        .or_else(|| all.find(alike).map(|(_, found)| found))
                });
                FreeBusy::read(calendar)
            }));
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_not_said_is_not_free() {
        let busy = json!([{"start": "2026-12-16T10:00:00Z", "end": "2026-12-16T12:00:00+01:00"}]);
        assert_eq!(
            FreeBusy::read(Some(&json!({"busy": busy}))),
            FreeBusy::Known(vec![Busy {
                start: Timestamp::from_unix_millis(1_797_415_200_000),
                end: Timestamp::from_unix_millis(1_797_418_800_000),
            }])
        );
        assert_eq!(
            FreeBusy::read(Some(&json!({"busy": [], "errors": []}))),
            FreeBusy::Known(vec![])
        );
        for odd in [
            json!({"busy": [], "errors": [{"domain": "global", "reason": "notFound"}]}),
            json!({"busy": [], "errors": 1}),
            json!({}),
            json!({"busy": [{"start": "2026-12-16T10:00:00Z"}]}),
            json!({"busy": [{"start": "2026-12-16T10:00:00Z", "end": "2026-12-16T09:00:00Z"}]}),
            json!(null),
        ] {
            assert_eq!(FreeBusy::read(Some(&odd)), FreeBusy::NotKnown, "{odd}");
        }
        assert_eq!(FreeBusy::read(None), FreeBusy::NotKnown);
    }
}
