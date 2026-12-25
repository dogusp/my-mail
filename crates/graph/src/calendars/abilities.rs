//! What an account and a calendar can do, so that the interface offers nothing that would be refused, and the
//! places used before.

use std::collections::HashMap;

use my_mail_model::{AccountKind, Timestamp};

use super::list::{Calendar, OnlineMeetingProvider};
use super::record::{EventRecord, Place};
use crate::calendar::{MeetingTime, ShowAs};
use crate::recurrence::CalendarDate;

/// What an account's calendars can do at Microsoft. The same list has to be filled by every other provider;
/// each field says what is missing without it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a question the interface asks by itself"
)]
pub struct CalendarAbilities {
    /// When others are free ([`GraphClient::free_busy`](crate::GraphClient::free_busy)). Without it only the
    /// user's own day is known.
    pub free_busy: bool,
    /// Microsoft's own suggestions, with one more permission.
    pub suggested_times: bool,
    /// Colleagues' calendars that were not shared by invitation, with one more permission.
    pub colleagues_calendars: bool,
    /// A few words with a cancellation.
    pub cancel_message: bool,
    /// Proposing another time with an answer.
    pub propose_time: bool,
    /// Handing an invitation on tells the organiser.
    pub forwarding_tells_organizer: bool,
    /// Categories with colours.
    pub categories: bool,
    /// Private events.
    pub private: bool,
    /// Snoozing and dismissing on every device.
    pub shared_reminders: bool,
    /// How many reminders an event has.
    pub reminders: u8,
    /// A list of the organisation's rooms. Never at Microsoft without an administrator (`Place.Read.All`), so
    /// my-mail does not ask for it.
    pub room_list: bool,
    /// How an event can show its owner to others.
    pub show_as: &'static [ShowAs],
}

impl CalendarAbilities {
    /// What Microsoft offers an account.
    #[must_use]
    pub fn of(account: AccountKind) -> Self {
        let work = account == AccountKind::WorkOrSchool;
        Self {
            // "Delegated (personal Microsoft account): Not supported." (`calendar-getschedule`,
            // `user-findmeetingtimes`)
            free_busy: work,
            suggested_times: work,
            // `Calendars.ReadWrite.Shared` is not said to be there for personal accounts.
            colleagues_calendars: work,
            cancel_message: true,
            // Outlook.com has no proposals: "Propose New Time" is for accounts of work and school.
            propose_time: work,
            // "This feature isn't available when forwarding from an Outlook.com account." (`event-forward`)
            forwarding_tells_organizer: work,
            categories: true,
            private: true,
            shared_reminders: true,
            reminders: 1,
            room_list: false,
            show_as: &[
                ShowAs::Free,
                ShowAs::Tentative,
                ShowAs::Busy,
                ShowAs::OutOfOffice,
                ShowAs::WorkingElsewhere,
            ],
        }
    }
}

impl Calendar {
    /// The online meeting an event of this calendar gets unless the user says otherwise; `None` when it offers
    /// none. Which there are depends on the calendar, not on the account
    /// (<https://learn.microsoft.com/graph/outlook-calendar-online-meetings>).
    #[must_use]
    pub fn online_meeting(&self) -> Option<OnlineMeetingProvider> {
        self.usual_online_meeting
            .filter(|usual| self.online_meetings.contains(usual))
            .or_else(|| self.online_meetings.first().copied())
    }
}

/// A place, and how it was used. `Debug` does not show its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsedPlace {
    /// The place, with its address when an event had it.
    pub place: Place,
    /// In how many of the events.
    pub times: usize,
    /// The start of the latest of them.
    pub last: Timestamp,
}

/// The places and rooms of `events`, those used most first, then the latest: what is suggested while one types a
/// place, instead of a list of all rooms. Places of the same name are one; addresses of online meetings are
/// none.
#[must_use]
pub fn places_used<'a>(events: impl IntoIterator<Item = &'a EventRecord>) -> Vec<UsedPlace> {
    let mut used: HashMap<String, UsedPlace> = HashMap::new();
    for record in events {
        let last = match record.event.time {
            MeetingTime::Timed(span) => span.start(),
            MeetingTime::AllDay { first, .. } => CalendarDate::utc_midnight(first),
        };
        for place in &record.places {
            if place.name.contains("://") {
                continue;
            }
            let known = used
                .entry(place.name.to_lowercase())
                .or_insert_with(|| UsedPlace {
                    place: place.clone(),
                    times: 0,
                    last,
                });
            known.times += 1;
            if last > known.last {
                known.last = last;
                known.place.name.clone_from(&place.name);
            }
            known.place.is_room |= place.is_room;
            if known.place.address.is_none() {
                known.place.address.clone_from(&place.address);
            }
        }
    }
    let mut used: Vec<UsedPlace> = used.into_values().collect();
    used.sort_by(|a, b| {
        b.times
            .cmp(&a.times)
            .then(b.last.cmp(&a.last))
            .then_with(|| a.place.name.cmp(&b.place.name))
    });
    used
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::calendars::list::parse_calendar;
    use crate::calendars::record::parse_record;

    #[test]
    fn a_personal_account_can_do_less() {
        let work = CalendarAbilities::of(AccountKind::WorkOrSchool);
        let personal = CalendarAbilities::of(AccountKind::Personal);
        assert!(work.free_busy && work.suggested_times && work.colleagues_calendars);
        assert!(!personal.free_busy && !personal.suggested_times && !personal.colleagues_calendars);
        assert!(work.propose_time && !personal.propose_time);
        assert!(personal.cancel_message && personal.shared_reminders);
        assert!(!work.room_list && !personal.forwarding_tells_organizer);
    }

    #[test]
    fn a_calendar_has_its_own_online_meetings() {
        let calendar = |usual: &str, allowed: &[&str]| {
            parse_calendar(&json!({
                "id": "FAKE", "defaultOnlineMeetingProvider": usual, "allowedOnlineMeetingProviders": allowed
            }))
            .unwrap()
            .online_meeting()
        };
        let teams = "teamsForBusiness";
        assert_eq!(
            calendar(teams, &["skypeForBusiness", teams]),
            Some(OnlineMeetingProvider::Teams)
        );
        assert_eq!(
            calendar("unknown", &[teams]),
            Some(OnlineMeetingProvider::Teams)
        );
        assert_eq!(calendar(teams, &[]), None);
    }

    #[test]
    fn places_used_most_come_first() {
        let event = |day: u8, places: serde_json::Value| {
            parse_record(&json!({
                "id": format!("FAKE-{day}"), "locations": places,
                "start": {"dateTime": format!("2026-12-{day:02}T12:00:00"), "timeZone": "UTC"},
                "end": {"dateTime": format!("2026-12-{day:02}T13:00:00"), "timeZone": "UTC"}
            }))
            .unwrap()
        };
        let events = [
            event(
                1,
                json!([{"displayName": "Room 4", "locationEmailAddress": "room4@example.com", "locationType": "conferenceRoom"}]),
            ),
            event(
                3,
                json!([{"displayName": "ROOM 4"}, {"displayName": "https://meet.example.com/x"}]),
            ),
            event(2, json!([{"displayName": "Canteen"}])),
            event(4, json!([{"displayName": "Garden"}])),
        ];
        let used = places_used(&events);
        let names: Vec<_> = used
            .iter()
            .map(|used| (used.place.name.as_str(), used.times))
            .collect();
        assert_eq!(names, [("ROOM 4", 2), ("Garden", 1), ("Canteen", 1)]);
        assert_eq!(used[0].place.address.as_deref(), Some("room4@example.com"));
        assert!(used[0].place.is_room);
    }
}
