//! Reminders, as Outlook keeps them: which are due, and snoozing and dismissing one for every device at once.
//!
//! <https://learn.microsoft.com/graph/api/user-reminderview>, `event-snoozereminder`, `event-dismissreminder`
//! (read 2026-12-23), with `Calendars.ReadWrite`, on work and personal accounts. my-mail works out from the
//! events themselves when to remind, so that it does offline too; what is asked here is what another device
//! snoozed or dismissed.

use std::fmt;

use my_mail_model::Timestamp;
use serde_json::{Value, json};

use crate::calendar::{
    EventId, IN_UTC, MeetingTime, TimeSpan, location, meeting_time, written_moment,
};
use crate::client::{Call, GraphClient, IMMUTABLE_IDS, Repeat};
use crate::error::GraphError;
use crate::messages::MAX_SUBJECT_CHARS;
use crate::pages::string;
use crate::text;
use crate::tokens::AccessTokens;

/// The most reminders read.
const MAX_REMINDERS: usize = 1_000;

/// A reminder. `Debug` does not show what it is about.
#[derive(Clone, PartialEq, Eq)]
pub struct Reminder {
    /// The event, a single meeting of a series included.
    pub event: EventId,
    /// Its title.
    pub subject: String,
    /// Where it is; empty when it is not said.
    pub location: String,
    /// When the event is. (Whether it is all day is not said here.)
    pub time: TimeSpan,
    /// When the user is reminded; later than first set when it was snoozed.
    pub at: Timestamp,
}

impl fmt::Debug for Reminder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Reminder")
            .field("event", &self.event)
            .field("time", &self.time)
            .field("at", &self.at)
            .finish_non_exhaustive()
    }
}

/// The reminders of a span. `unreadable` more made no sense and are left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reminders {
    /// The reminders, by when they are due.
    pub reminders: Vec<Reminder>,
    /// How many are missing.
    pub unreadable: usize,
}

impl<T: AccessTokens> GraphClient<T> {
    /// The reminders of the events that take place in `span`, by when they are due. `span` is about the events,
    /// not about the reminders: one of a week before is found by the week after.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`].
    pub async fn reminders(&self, span: TimeSpan) -> Result<Reminders, GraphError> {
        let moment = |at: Timestamp| {
            let written = written_moment(at);
            let written = written["dateTime"].as_str().unwrap_or_default();
            format!("'{written}'")
        };
        let call = format!(
            "reminderView(startDateTime={},endDateTime={})",
            moment(span.start()),
            moment(span.end())
        );
        let url = self.me([call.as_str()]);
        let read = |reminder: &Value| Ok(parse_reminder(reminder).ok());
        let found = self
            .whole_list(url, &[IMMUTABLE_IDS, IN_UTC], MAX_REMINDERS, read)
            .await?;
        let all = found.len();
        let mut reminders: Vec<Reminder> = found.into_iter().flatten().collect();
        reminders.sort_by_key(|reminder| reminder.at);
        Ok(Reminders {
            unreadable: all - reminders.len(),
            reminders,
        })
    }

    /// Reminds of an event again at `until`, on every device.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]; "not found" when the event is gone.
    pub async fn snooze_reminder(
        &self,
        event: &EventId,
        until: Timestamp,
    ) -> Result<(), GraphError> {
        let url = self.me(["events", event.as_str(), "snoozeReminder"]);
        let call = Call::post(url, Repeat::Harmless)
            .prefer(IMMUTABLE_IDS)
            .json(&json!({ "newReminderTime": written_moment(until) }));
        self.done(&call).await
    }

    /// Is done with the reminder of an event, on every device.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]; "not found" when the event is gone.
    pub async fn dismiss_reminder(&self, event: &EventId) -> Result<(), GraphError> {
        let url = self.me(["events", event.as_str(), "dismissReminder"]);
        let call = Call::post(url, Repeat::Harmless)
            .prefer(IMMUTABLE_IDS)
            .json(&json!({}));
        self.done(&call).await
    }
}

fn parse_reminder(value: &Value) -> Result<Reminder, &'static str> {
    let object = value.as_object().ok_or("a reminder is not an object")?;
    let time = meeting_time(
        value.get("eventStartTime"),
        value.get("eventEndTime"),
        false,
    );
    let Some(MeetingTime::Timed(time)) = time else {
        return Err("a reminder's event has no time");
    };
    let due = meeting_time(
        value.get("reminderFireTime"),
        value.get("reminderFireTime"),
        false,
    );
    let Some(MeetingTime::Timed(due)) = due else {
        return Err("a reminder has no time");
    };
    Ok(Reminder {
        event: string(object, "eventId")
            .and_then(EventId::from_stored)
            .ok_or("a reminder has no usable event")?,
        subject: string(object, "eventSubject")
            .map(|subject| text::one_line(subject, MAX_SUBJECT_CHARS))
            .unwrap_or_default(),
        location: location(value.get("eventLocation")),
        time,
        at: due.start(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reminder_needs_its_event_and_its_times() {
        let moment = |time: &str| json!({"dateTime": format!("2026-12-15T{time}:00.0000000"), "timeZone": "UTC"});
        let good = json!({
            "eventId": "FAKE-1", "changeKey": "k", "eventSubject": "Design\nreview",
            "eventStartTime": moment("12:00"), "eventEndTime": moment("13:00"),
            "eventLocation": {"displayName": "Room 4"}, "reminderFireTime": moment("11:45")
        });
        let reminder = parse_reminder(&good).unwrap();
        assert_eq!(
            (reminder.subject.as_str(), reminder.location.as_str()),
            ("Design review", "Room 4")
        );
        assert_eq!(
            reminder.at,
            text::parse_timestamp("2026-12-15T11:45:00Z").unwrap()
        );
        assert!(!format!("{reminder:?}").contains("Design"));
        for name in [
            "eventId",
            "eventStartTime",
            "eventEndTime",
            "reminderFireTime",
        ] {
            let mut bad = good.clone();
            bad.as_object_mut().unwrap().remove(name);
            assert!(parse_reminder(&bad).is_err(), "{name}");
        }
        assert!(parse_reminder(&json!(1)).is_err());
    }
}
