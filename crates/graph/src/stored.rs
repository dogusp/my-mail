//! Records as text, to be stored and read back: an event, a contact, a series on its way to be cut.
//!
//! The text says what it holds and in which form ([`FORM`]). One that cannot be read, of a form newer than this version
//! above all, is an error and never a guess: whoever stored it reads the item from the server again. What has rules of its
//! own (ids, dates, spans) is checked when it is read, as it was when it was made.

use my_mail_model::Timestamp;
use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use url::Url;

use crate::calendar::{EventId, TimeSpan};
use crate::calendars::{EventRecord, SeriesCut, TransactionId};
use crate::contacts::{ContactFolderId, ContactId, ContactRecord};
use crate::recurrence::CalendarDate;
use crate::wall_time::WallTime;

/// The form written now. It goes up when a text of an older version could not be read any more, or would say something else.
const FORM: u32 = 1;
/// The most days a date is from 1970: the years 1 to 9999 are within.
const MOST_DAYS: i64 = 4_000_000;

/// Why a stored record cannot be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum StoredError {
    /// A newer version of my-mail wrote it.
    #[error("the stored record has a form newer than this version")]
    NewerForm,
    /// It is damaged, or something else.
    #[error("the stored record cannot be read")]
    Unreadable,
}

#[derive(Serialize)]
struct Written<'a, T> {
    form: u32,
    what: &'a str,
    record: &'a T,
}

#[derive(Deserialize)]
struct Head {
    form: u32,
    what: String,
}

#[derive(Deserialize)]
struct Body<T> {
    record: T,
}

fn write<T: Serialize>(what: &str, record: &T) -> String {
    let written = Written {
        form: FORM,
        what,
        record,
    };
    // JSON fails only on a map whose keys are no text and on a type that refuses; there is neither in these records.
    serde_json::to_string(&written).unwrap_or_else(|_| unreachable!("plain data"))
}

fn read<T: DeserializeOwned>(what: &str, text: &str) -> Result<T, StoredError> {
    let head: Head = serde_json::from_str(text).map_err(|_| StoredError::Unreadable)?;
    if head.what != what {
        return Err(StoredError::Unreadable);
    }
    if head.form > FORM {
        return Err(StoredError::NewerForm);
    }
    let body: Body<T> = serde_json::from_str(text).map_err(|_| StoredError::Unreadable)?;
    Ok(body.record)
}

macro_rules! stored {
    ($($type:ident, $what:literal;)*) => {$(
        impl $type {
            /// Everything of it as text, to be stored; read again with [`Self::from_stored`]. It holds what people wrote.
            #[must_use]
            pub fn to_stored(&self) -> String {
                write($what, self)
            }

            /// One stored with [`Self::to_stored`].
            ///
            /// # Errors
            ///
            /// [`StoredError`] for anything else: read it from the server again.
            pub fn from_stored(text: &str) -> Result<Self, StoredError> {
                read($what, text)
            }
        }
    )*};
}

stored! {
    EventRecord, "event";
    SeriesCut, "series cut";
    ContactRecord, "contact";
}

/// Ids are text that is checked again when it is read.
macro_rules! ids {
    ($($type:ident)*) => {$(
        impl Serialize for $type {
            fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
                to.serialize_str(self.as_str())
            }
        }

        impl<'de> Deserialize<'de> for $type {
            fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
                let text = String::deserialize(from)?;
                Self::from_stored(&text).ok_or_else(|| D::Error::custom("no id"))
            }
        }
    )*};
}

ids! { EventId TransactionId ContactId ContactFolderId }

impl Serialize for CalendarDate {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        let epoch = Self::epoch();
        to.serialize_i64(self.days_since(epoch))
    }
}

impl<'de> Deserialize<'de> for CalendarDate {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let days = i64::deserialize(from)?;
        if (-MOST_DAYS..=MOST_DAYS).contains(&days) {
            Ok(Self::epoch().plus_days(days))
        } else {
            Err(D::Error::custom("no date"))
        }
    }
}

impl Serialize for WallTime {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        (self.local(), self.zone()).serialize(to)
    }
}

impl<'de> Deserialize<'de> for WallTime {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let (local, zone) = <(String, String)>::deserialize(from)?;
        Self::parse(&local, &zone).ok_or_else(|| D::Error::custom("no time"))
    }
}

impl Serialize for TimeSpan {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        (self.start().unix_millis(), self.end().unix_millis()).serialize(to)
    }
}

impl<'de> Deserialize<'de> for TimeSpan {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let (start, end) = <(i64, i64)>::deserialize(from)?;
        let at = Timestamp::from_unix_millis;
        Self::new(at(start), at(end)).ok_or_else(|| D::Error::custom("no span"))
    }
}

/// Moments, which are my-mail-model's.
pub(crate) mod moment {
    use super::{Deserialize, Deserializer, Serialize, Serializer, Timestamp};

    #[allow(clippy::ref_option, reason = "how serde calls it")]
    pub(crate) fn serialize<S: Serializer>(
        at: &Option<Timestamp>,
        to: S,
    ) -> Result<S::Ok, S::Error> {
        at.map(Timestamp::unix_millis).serialize(to)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        from: D,
    ) -> Result<Option<Timestamp>, D::Error> {
        let millis = Option::<i64>::deserialize(from)?;
        Ok(millis.map(Timestamp::from_unix_millis))
    }
}

/// Links, which were checked by the same crate that reads them again.
pub(crate) mod link {
    use super::{Deserialize, Deserializer, Serialize, Serializer, Url};
    use serde::de::Error as _;

    #[allow(clippy::ref_option, reason = "how serde calls it")]
    pub(crate) fn serialize<S: Serializer>(link: &Option<Url>, to: S) -> Result<S::Ok, S::Error> {
        link.as_ref().map(Url::as_str).serialize(to)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Url>, D::Error> {
        let link = Option::<String>::deserialize(from)?;
        link.map(|link| Url::parse(&link).map_err(|_| D::Error::custom("no link")))
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use serde_json::{Value, json};

    use super::*;
    use crate::calendars::parse_record;
    use crate::contacts::{ContactField, parse_contact};

    fn series() -> EventRecord {
        parse_record(&json!({
            "id": "FAKE-e1", "type": "seriesMaster", "iCalUId": "FAKE-uid", "changeKey": "k1",
            "subject": "Design review", "isOrganizer": true, "isAllDay": false, "showAs": "oof",
            "start": {"dateTime": "2026-12-15T09:00:00.0000000", "timeZone": "UTC"},
            "end": {"dateTime": "2026-12-15T12:00:00.0000000", "timeZone": "UTC"},
            "originalStartTimeZone": "W. Europe Standard Time", "originalEndTimeZone": "Turkey Standard Time",
            "organizer": {"emailAddress": {"name": "Me", "address": "me@example.com"}},
            "attendees": [
                {"type": "required", "status": {"response": "accepted", "time": "2026-12-14T09:00:00Z"},
                 "emailAddress": {"name": "Jonas", "address": "jonas@example.com"},
                 "proposedNewTime": {
                    "start": {"dateTime": "2026-12-16T09:00:00", "timeZone": "UTC"},
                    "end": {"dateTime": "2026-12-16T10:00:00", "timeZone": "UTC"}}},
            ],
            "body": {"contentType": "html", "content": "<p>Hello \"you\"</p>\r\n"},
            "bodyPreview": "Hello", "categories": ["Red"], "sensitivity": "personal", "importance": "high",
            "isReminderOn": true, "reminderMinutesBeforeStart": 15, "hasAttachments": true,
            "locations": [{"displayName": "Room 7", "locationType": "conferenceRoom",
                "locationEmailAddress": "room7@example.com", "coordinates": {"latitude": 1.5, "longitude": 2.25}}],
            "onlineMeeting": {"joinUrl": "https://teams.example.com/l/meetup-join/FAKE"},
            "isOnlineMeeting": true, "onlineMeetingProvider": "teamsForBusiness",
            "webLink": "https://outlook.example.com/owa/", "transactionId": "FAKE-transaction",
            "createdDateTime": "2026-12-01T09:00:00.123Z", "lastModifiedDateTime": "2026-12-02T09:00:00Z",
            "recurrence": {
                "pattern": {"type": "weekly", "interval": 2, "daysOfWeek": ["tuesday"], "firstDayOfWeek": "monday"},
                "range": {"type": "endDate", "startDate": "2026-12-15", "endDate": "2027-06-01",
                    "recurrenceTimeZone": "W. Europe Standard Time"}
            },
        }))
        .unwrap()
    }

    fn occurrence() -> EventRecord {
        parse_record(&json!({
            "id": "FAKE-o1", "type": "exception", "seriesMasterId": "FAKE-e1", "subject": "Later",
            "start": {"dateTime": "2026-12-29T00:00:00", "timeZone": "UTC"},
            "end": {"dateTime": "2026-12-30T00:00:00", "timeZone": "UTC"}, "isAllDay": true,
            "originalStart": "2026-12-28T23:00:00Z", "responseStatus": {"response": "tentativelyAccepted"},
        }))
        .unwrap()
    }

    fn cut() -> SeriesCut {
        let day = CalendarDate::new(2026, 12, 29).unwrap();
        let transaction = TransactionId::from_stored("FAKE-cut").unwrap();
        let mut cut = SeriesCut::new(series(), day, transaction).unwrap();
        cut.created = Some(occurrence());
        cut.in_doubt = true;
        cut
    }

    fn contact() -> ContactRecord {
        parse_contact(&json!({
            "id": "FAKE-c1", "changeKey": "k1", "parentFolderId": "FAKE-f1", "displayName": "Ada",
            "emailAddresses": [{"name": "Ada", "address": "ada@example.com"}], "birthday": "1990-02-28",
            "businessPhones": ["+1 555 0100"], "homeAddress": {"street": "1 Main Street\nBack door"},
            "personalNotes": "First\nSecond", "homePhones": 7, "createdDateTime": "2026-12-01T09:00:00Z",
        }))
        .unwrap()
    }

    #[test]
    fn a_record_comes_back_as_it_was() {
        for record in [series(), occurrence()] {
            assert_eq!(EventRecord::from_stored(&record.to_stored()), Ok(record));
        }
        // One that says little, and one filled from its series.
        let bare = parse_record(&json!({
            "id": "FAKE-o2", "type": "occurrence", "seriesMasterId": "FAKE-e1",
            "start": {"dateTime": "2026-12-29T09:00:00", "timeZone": "UTC"},
            "end": {"dateTime": "2026-12-29T10:00:00", "timeZone": "UTC"},
        }))
        .unwrap();
        for record in [bare.clone(), bare.filled_from(&series())] {
            assert_eq!(EventRecord::from_stored(&record.to_stored()), Ok(record));
        }
        assert_eq!(SeriesCut::from_stored(&cut().to_stored()), Ok(cut()));
        let contact = contact();
        assert_eq!(contact.in_part, [ContactField::HomePhones]);
        assert_eq!(
            ContactRecord::from_stored(&contact.to_stored()),
            Ok(contact)
        );
    }

    #[test]
    fn another_form_and_another_thing_are_not_guessed() {
        let text = series().to_stored();
        let mut newer: Value = serde_json::from_str(&text).unwrap();
        newer["form"] = json!(FORM + 1);
        // Whatever a newer version made of the record itself.
        newer["record"] = json!("something else");
        let newer = newer.to_string();
        assert_eq!(
            EventRecord::from_stored(&newer),
            Err(StoredError::NewerForm)
        );
        for other in [
            "",
            "{}",
            "null",
            "{\"form\":1,\"what\":\"event\"}",
            &contact().to_stored(),
            &cut().to_stored(),
        ] {
            assert_eq!(
                EventRecord::from_stored(other),
                Err(StoredError::Unreadable),
                "{other}"
            );
        }
        assert_eq!(SeriesCut::from_stored(&text), Err(StoredError::Unreadable));
        assert_eq!(
            ContactRecord::from_stored(&text),
            Err(StoredError::Unreadable)
        );
    }

    #[test]
    fn what_no_server_could_have_said_is_refused() {
        let damaged = |pointer: &str, value: Value| {
            let mut stored: Value = serde_json::from_str(&cut().to_stored()).unwrap();
            *stored.pointer_mut(pointer).expect(pointer) = value;
            SeriesCut::from_stored(&stored.to_string())
        };
        for (pointer, value) in [
            ("/record/series/event/id", json!("a b")),
            ("/record/transaction", json!("")),
            ("/record/series/event/time/Timed", json!([2, 1])),
            ("/record/series/event/join_link", json!("no link")),
            (
                "/record/split/after/recurrence/starts",
                json!(MOST_DAYS + 1),
            ),
            (
                "/record/following/time/Timed/start",
                json!(["2026-02-30T00:00:00", "UTC"]),
            ),
            ("/record/series/event/kind", json!("Something")),
        ] {
            assert_eq!(
                damaged(pointer, value),
                Err(StoredError::Unreadable),
                "{pointer}"
            );
        }
        assert!(damaged("/record/in_doubt", json!(false)).is_ok());
    }

    #[test]
    fn an_error_does_not_say_what_was_stored() {
        let error = EventRecord::from_stored("{\"form\": \"Jonas\"}").unwrap_err();
        assert!(!format!("{error} {error:?}").contains("Jonas"));
    }

    proptest! {
        #[test]
        fn damaged_text_is_an_error_and_no_panic(at in 0_usize..6_000, with in any::<u8>()) {
            let mut text = cut().to_stored().into_bytes();
            let at = at % text.len();
            text[at] = with;
            if let Ok(text) = String::from_utf8(text)
                && let Ok(cut) = SeriesCut::from_stored(&text)
            {
                // It can still be used.
                let _ = cut.series.clock();
                let _ = cut.split.after.dates().take(3).count();
                let _ = cut.series.day_in(&cut.series);
            }
        }
    }
}
