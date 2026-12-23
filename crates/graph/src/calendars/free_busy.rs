//! When others are free, and the times Microsoft suggests.
//!
//! - [`GraphClient::free_busy`] asks `getSchedule`
//!   (<https://learn.microsoft.com/graph/api/calendar-getschedule>), with `Calendars.ReadWrite`;
//! - [`GraphClient::suggested_times`] asks `findMeetingTimes`
//!   (<https://learn.microsoft.com/graph/api/user-findmeetingtimes>), which needs
//!   [`SUGGESTIONS_PERMISSION`] or [`SHARED_CALENDARS_PERMISSION`](crate::SHARED_CALENDARS_PERMISSION).
//!
//! **Neither exists for personal accounts** ("Not supported", both
//! permission tables, read 2026-12-23): there only the user's own calendar is known. my-mail's own suggestions
//! are worked out from the free times (the same for every provider); Microsoft's are here for an account that
//! has the permission anyway.
//!
//! What is known of others is what they or their organisation let be seen: often only that they are busy.

use std::collections::HashMap;
use std::fmt;

use my_mail_model::EmailAddress;
use serde_json::{Value, json};

use super::draft::Invitee;
use super::record::{AttendeeKind, Place, place};
use super::settings::{WorkingHours, parse_hours};
use crate::calendar::{
    IN_UTC, MeetingTime, ShowAs, TimeSpan, free_busy_status, location, meeting_time, written_moment,
};
use crate::client::{Call, GraphClient, Repeat};
use crate::error::GraphError;
use crate::messages::MAX_SUBJECT_CHARS;
use crate::organise::email_address;
use crate::pages::string;
use crate::text;
use crate::tokens::AccessTokens;

/// The most calendars of one `getSchedule` ("maximum 20", Microsoft's guide to free and busy times).
const MAX_SCHEDULES: usize = 20;
/// "The time period … must be less than 62 days".
const MAX_DAYS: i64 = 62;
/// How long one character of `availabilityView` is: as finely as my-mail plans.
const VIEW_MINUTES: i64 = 15;
/// The most suggestions asked for.
const MAX_SUGGESTIONS: u8 = 50;

/// The least permission [`GraphClient::suggested_times`] needs. `AdminConsentRequired: No`.
pub const SUGGESTIONS_PERMISSION: &str = "Calendars.Read.Shared";

/// Some time somebody is not free. `Debug` does not show what it is.
#[derive(Clone, PartialEq, Eq)]
pub struct BusyTime {
    /// When.
    pub time: TimeSpan,
    /// Busy how.
    pub show_as: ShowAs,
    /// What it is, if the user may see that.
    pub subject: Option<String>,
    /// Where it is, if the user may see that.
    pub location: Option<String>,
}

impl fmt::Debug for BusyTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BusyTime")
            .field("time", &self.time)
            .field("show_as", &self.show_as)
            .finish_non_exhaustive()
    }
}

/// What is known of somebody's time. `Debug` does not show whose it is.
#[derive(Clone, PartialEq)]
pub struct FreeBusy {
    /// Whose.
    pub address: EmailAddress,
    /// When they are not free, in order; `None` when that is not known (outside the organisation, no such
    /// address, not shared).
    pub busy: Option<Vec<BusyTime>>,
    /// When they work, if that is said.
    pub hours: Option<WorkingHours>,
}

impl fmt::Debug for FreeBusy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FreeBusy")
            .field("busy", &self.busy.as_ref().map(Vec::len))
            .field("hours", &self.hours)
            .finish_non_exhaustive()
    }
}

/// What a meeting time is looked for with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeetingWish {
    /// Who should come. Microsoft counts every person as needed.
    pub people: Vec<Invitee>,
    /// How long it is to be, in minutes.
    pub minutes: u32,
    /// When it may be.
    pub within: Vec<TimeSpan>,
    /// Also outside working hours.
    pub any_hour: bool,
    /// The meeting may be without the user.
    pub without_me: bool,
    /// The most suggestions wanted.
    pub most: u8,
}

/// A time Microsoft suggests.
#[derive(Debug, Clone, PartialEq)]
pub struct SuggestedTime {
    /// When.
    pub time: TimeSpan,
    /// How likely everybody comes, 0 to 100.
    pub confidence: f64,
    /// What it means for the user.
    pub mine: ShowAs,
    /// What it means for the others: the address and how they are then.
    pub others: Vec<(EmailAddress, ShowAs)>,
    /// Where.
    pub places: Vec<Place>,
}

/// The times Microsoft suggests, or why there are none.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestions {
    /// The best first.
    pub times: Vec<SuggestedTime>,
    /// Why there are none.
    pub none_because: Option<NoTime>,
}

/// Why there is no time (`emptySuggestionsReason`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoTime {
    /// Too many of the others cannot.
    OthersBusy,
    /// Too little is known of the others.
    OthersNotKnown,
    /// The user cannot.
    MeBusy,
    /// No room is free.
    NoRoom,
    /// Microsoft does not say.
    Unknown,
}

impl<T: AccessTokens> GraphClient<T> {
    /// When people and rooms are not free, one answer for each address asked about, in that order. Not on
    /// personal accounts.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]: [`GraphError::InvalidInput`] for 62 days or more;
    /// [`EventProblem::TooManyEntries`](crate::EventProblem::TooManyEntries)
    /// ([`GraphError::event_problem`]) when somebody has more than 1,000 entries in that time.
    pub async fn free_busy(
        &self,
        people: &[EmailAddress],
        span: TimeSpan,
    ) -> Result<Vec<FreeBusy>, GraphError> {
        let length = span.end().unix_millis() - span.start().unix_millis();
        if length >= MAX_DAYS * 86_400_000 {
            return Err(GraphError::InvalidInput("free times of more than 61 days"));
        }
        let mut wanted: Vec<&EmailAddress> = Vec::new();
        for person in people {
            if !wanted
                .iter()
                .any(|known| same(known.as_str(), person.as_str()))
            {
                wanted.push(person);
            }
        }
        let mut known: HashMap<String, FreeBusy> = HashMap::new();
        for people in wanted.chunks(MAX_SCHEDULES) {
            let addresses: Vec<&str> = people.iter().map(|person| person.as_str()).collect();
            let body = json!({
                "schedules": addresses,
                "startTime": written_moment(span.start()),
                "endTime": written_moment(span.end()),
                "availabilityViewInterval": VIEW_MINUTES,
            });
            // Only asks.
            let call = Call::post(self.me(["calendar", "getSchedule"]), Repeat::Harmless)
                .prefer(IN_UTC)
                .json(&body);
            let answers = self
                .answer(&call, |answer| parse_schedules(answer, span))
                .await?;
            for answer in answers.into_iter().flatten() {
                known.insert(answer.address.as_str().to_lowercase(), answer);
            }
        }
        Ok(people
            .iter()
            .map(|person| {
                let found = known.get(&person.as_str().to_lowercase());
                FreeBusy {
                    address: person.clone(),
                    busy: found.and_then(|found| found.busy.clone()),
                    hours: found.and_then(|found| found.hours.clone()),
                }
            })
            .collect())
    }

    /// The times Microsoft suggests for a meeting. Not on personal accounts, and only with
    /// [`SUGGESTIONS_PERMISSION`]. The same question may get another answer later: "the algorithm … undergoes
    /// fine-tuning from time to time".
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]; [`GraphError::InvalidInput`] without a length or a time to look in.
    pub async fn suggested_times(&self, wish: &MeetingWish) -> Result<Suggestions, GraphError> {
        let call = Call::post(self.me(["findMeetingTimes"]), Repeat::Harmless)
            .prefer(IN_UTC)
            .json(&wish.to_json()?);
        self.answer(&call, parse_suggestions).await
    }
}

impl MeetingWish {
    fn to_json(&self) -> Result<Value, GraphError> {
        if self.minutes == 0 || self.within.is_empty() {
            return Err(GraphError::InvalidInput(
                "a meeting without a length or a time",
            ));
        }
        let people = self
            .people
            .iter()
            .map(|person| {
                // "Specify `required` for a person and `resource` for a resource."
                let kind = match person.kind {
                    AttendeeKind::Resource => "resource",
                    AttendeeKind::Required | AttendeeKind::Optional => "required",
                };
                Ok(json!({ "type": kind, "emailAddress": email_address(&person.mailbox)? }))
            })
            .collect::<Result<Vec<_>, GraphError>>()?;
        let slots: Vec<Value> = self
            .within
            .iter()
            .map(|span| json!({"start": written_moment(span.start()), "end": written_moment(span.end())}))
            .collect();
        Ok(json!({
            "attendees": people,
            "timeConstraint": {
                "activityDomain": if self.any_hour { "unrestricted" } else { "work" },
                "timeSlots": slots,
            },
            "isOrganizerOptional": self.without_me,
            "meetingDuration": format!("PT{}M", self.minutes),
            "maxCandidates": self.most.clamp(1, MAX_SUGGESTIONS),
        }))
    }
}

fn same(one: &str, other: &str) -> bool {
    one.eq_ignore_ascii_case(other)
}

fn timed(value: &Value) -> Option<TimeSpan> {
    match meeting_time(value.get("start"), value.get("end"), false)? {
        MeetingTime::Timed(span) => Some(span),
        MeetingTime::AllDay { .. } => None,
    }
}

/// Reads the answer of `getSchedule`: a list of `scheduleInformation`. One for an address nobody can read is
/// `None`.
fn parse_schedules(answer: &Value, span: TimeSpan) -> Result<Vec<Option<FreeBusy>>, &'static str> {
    let list = answer
        .get("value")
        .and_then(Value::as_array)
        .ok_or("the answer has no schedules")?;
    list.iter()
        .map(|value| parse_schedule(value, span))
        .collect()
}

fn parse_schedule(value: &Value, span: TimeSpan) -> Result<Option<FreeBusy>, &'static str> {
    let object = value.as_object().ok_or("a schedule is not an object")?;
    let Some(address) =
        string(object, "scheduleId").and_then(|address| address.trim().parse().ok())
    else {
        return Ok(None);
    };
    let failed = object.get("error").is_some_and(|error| !error.is_null());
    let view = string(object, "availabilityView").unwrap_or_default();
    let items = object.get("scheduleItems").and_then(Value::as_array);
    let busy = match items {
        _ if failed => None,
        // One entry that makes no sense: rather nothing is known than somebody called free.
        Some(items) if !items.is_empty() => {
            let times: Option<Vec<BusyTime>> = items.iter().map(entry).collect();
            times.map(|mut times| {
                times.retain(|time| time.show_as != ShowAs::Free);
                times
            })
        }
        // Only the coarse view, or neither.
        _ if !view.is_empty() => from_view(view, span),
        _ => None,
    };
    let busy = busy.map(|mut busy: Vec<BusyTime>| {
        busy.sort_by_key(|busy| (busy.time.start(), busy.time.end()));
        busy
    });
    Ok(Some(FreeBusy {
        address,
        busy,
        hours: object
            .get("workingHours")
            .and_then(Value::as_object)
            .and_then(parse_hours),
    }))
}

/// A `scheduleItem`, one that leaves its owner free included; `None` when it makes no sense.
fn entry(value: &Value) -> Option<BusyTime> {
    let object = value.as_object()?;
    let show_as = free_busy_status(string(object, "status").unwrap_or_default());
    let time = timed(value)?;
    let words =
        |text: &str, most: usize| Some(text::one_line(text, most)).filter(|t| !t.is_empty());
    let place = string(object, "location").map(|name| json!({ "displayName": name }));
    Some(BusyTime {
        time,
        show_as,
        subject: string(object, "subject").and_then(|subject| words(subject, MAX_SUBJECT_CHARS)),
        location: Some(location(place.as_ref())).filter(|place| !place.is_empty()),
    })
}

/// `availabilityView`: a character for every [`VIEW_MINUTES`], "0 = free or working elsewhere, 1 = tentative,
/// 2 = busy, 3 = out of office". `None` when it makes no sense.
fn from_view(view: &str, span: TimeSpan) -> Option<Vec<BusyTime>> {
    let step = VIEW_MINUTES * 60_000;
    let mut busy: Vec<BusyTime> = Vec::new();
    for (slot, character) in (0_i64..).zip(view.chars()) {
        let show_as = match character {
            '0' => continue,
            '1' => ShowAs::Tentative,
            '2' => ShowAs::Busy,
            '3' => ShowAs::OutOfOffice,
            '4' => ShowAs::WorkingElsewhere,
            _ => return None,
        };
        let at = span
            .start()
            .unix_millis()
            .checked_add(slot.checked_mul(step)?)?;
        let start = my_mail_model::Timestamp::from_unix_millis(at);
        let end = my_mail_model::Timestamp::from_unix_millis(at.saturating_add(step));
        match busy.last_mut() {
            Some(last) if last.time.end() == start && last.show_as == show_as => {
                last.time = TimeSpan::new(last.time.start(), end)?;
            }
            _ => busy.push(BusyTime {
                time: TimeSpan::new(start, end)?,
                show_as,
                subject: None,
                location: None,
            }),
        }
    }
    Some(busy)
}

fn parse_suggestions(answer: &Value) -> Result<Suggestions, &'static str> {
    let times = answer
        .get("meetingTimeSuggestions")
        .and_then(Value::as_array)
        .ok_or("the answer has no suggestions")?;
    let times = times
        .iter()
        .map(suggestion)
        .collect::<Option<Vec<_>>>()
        .ok_or("a suggestion has no time")?;
    let reason = answer
        .get("emptySuggestionsReason")
        .and_then(Value::as_str)
        .unwrap_or_default();
    // Written `AttendeesUnavailable` and `attendeesUnavailable` on Microsoft's own pages.
    let none_because = times
        .is_empty()
        .then(|| match reason.to_ascii_lowercase().as_str() {
            "attendeesunavailable" => NoTime::OthersBusy,
            "attendeesunavailableorunknown" => NoTime::OthersNotKnown,
            "organizerunavailable" => NoTime::MeBusy,
            "locationsunavailable" => NoTime::NoRoom,
            _ => NoTime::Unknown,
        });
    Ok(Suggestions {
        times,
        none_because,
    })
}

fn suggestion(value: &Value) -> Option<SuggestedTime> {
    let status = |status: Option<&Value>| {
        free_busy_status(status.and_then(Value::as_str).unwrap_or_default())
    };
    let list = |name: &str| {
        value
            .get(name)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    };
    Some(SuggestedTime {
        time: timed(value.get("meetingTimeSlot")?)?,
        confidence: value
            .get("confidence")
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
            .clamp(0.0, 100.0),
        mine: status(value.get("organizerAvailability")),
        others: list("attendeeAvailability")
            .filter_map(|other| {
                let address = other.pointer("/attendee/emailAddress/address")?.as_str()?;
                Some((
                    address.trim().parse().ok()?,
                    status(other.get("availability")),
                ))
            })
            .collect(),
        places: list("locations").filter_map(place).collect(),
    })
}

#[cfg(test)]
mod tests {
    use my_mail_model::Timestamp;

    use super::*;

    fn at(text: &str) -> Timestamp {
        text::parse_timestamp(text).unwrap()
    }

    fn day() -> TimeSpan {
        TimeSpan::new(at("2026-12-15T08:00:00Z"), at("2026-12-15T17:00:00Z")).unwrap()
    }

    fn schedule(more: &Value) -> Option<FreeBusy> {
        let mut schedule = json!({"scheduleId": "Jonas@example.com"});
        for (name, value) in more.as_object().unwrap() {
            schedule[name] = value.clone();
        }
        parse_schedule(&schedule, day()).unwrap()
    }

    fn item(status: &str, from: &str, until: &str) -> Value {
        json!({
            "status": status,
            "start": {"dateTime": format!("2026-12-15T{from}:00.0000000"), "timeZone": "UTC"},
            "end": {"dateTime": format!("2026-12-15T{until}:00.0000000"), "timeZone": "UTC"}
        })
    }

    #[test]
    fn what_leaves_somebody_free_is_not_busy() {
        let mut lunch = item("oof", "12:00", "13:00");
        lunch["subject"] = json!("Lunch\n");
        lunch["location"] = json!("Harry's Bar");
        let known = schedule(&json!({
            "scheduleItems": [lunch, item("free", "09:00", "10:00"), item("busy", "08:00", "09:00")],
            "availabilityView": "2"
        }))
        .unwrap();
        let busy = known.busy.as_ref().unwrap();
        assert_eq!(busy.len(), 2);
        assert_eq!(
            (busy[0].show_as, busy[0].time.start()),
            (ShowAs::Busy, at("2026-12-15T08:00:00Z"))
        );
        assert_eq!(busy[1].subject.as_deref(), Some("Lunch"));
        assert_eq!(busy[1].location.as_deref(), Some("Harry's Bar"));
        let shown = format!("{known:?} {busy:?}");
        assert!(
            !shown.contains("Lunch") && !shown.contains("onas"),
            "{shown}"
        );
    }

    #[test]
    fn a_bare_view_is_enough() {
        let known = schedule(&json!({"scheduleItems": [], "availabilityView": "0022213"})).unwrap();
        let busy: Vec<_> = known
            .busy
            .unwrap()
            .into_iter()
            .map(|busy| (busy.show_as, busy.time))
            .collect();
        let span = |from: &str, until: &str| TimeSpan::new(at(from), at(until)).unwrap();
        assert_eq!(
            busy,
            [
                (
                    ShowAs::Busy,
                    span("2026-12-15T08:30:00Z", "2026-12-15T09:15:00Z")
                ),
                (
                    ShowAs::Tentative,
                    span("2026-12-15T09:15:00Z", "2026-12-15T09:30:00Z")
                ),
                (
                    ShowAs::OutOfOffice,
                    span("2026-12-15T09:30:00Z", "2026-12-15T09:45:00Z")
                ),
            ]
        );
        assert_eq!(
            schedule(&json!({"availabilityView": "000"})).unwrap().busy,
            Some(vec![])
        );
        assert_eq!(
            schedule(&json!({"availabilityView": "4"}))
                .unwrap()
                .busy
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn nobody_is_called_free_who_is_not_known() {
        for unknown in [
            json!({}),
            json!({"error": {"message": "x", "responseCode": "ErrorMailRecipientNotFound"}, "availabilityView": "00"}),
            json!({"availabilityView": "0?0"}),
            json!({"scheduleItems": [{"status": "busy"}], "availabilityView": "00"}),
            json!({"scheduleItems": ["busy"], "availabilityView": "00"}),
        ] {
            assert_eq!(schedule(&unknown).unwrap().busy, None, "{unknown}");
        }
        assert_eq!(schedule(&json!({"scheduleId": "nobody"})), None);
        assert!(parse_schedule(&json!(3), day()).is_err());
        assert!(parse_schedules(&json!({}), day()).is_err());
        let mut odd = item("onTheMoon", "08:00", "09:00");
        assert_eq!(entry(&odd).unwrap().show_as, ShowAs::Unknown);
        odd.as_object_mut().unwrap().remove("status");
        assert_eq!(entry(&odd).unwrap().show_as, ShowAs::Unknown);
    }

    #[test]
    fn suggestions_say_who_is_free_or_why_there_are_none() {
        let some = parse_suggestions(&json!({
            "emptySuggestionsReason": "",
            "meetingTimeSuggestions": [{
                "confidence": 100, "order": 1, "organizerAvailability": "free",
                "attendeeAvailability": [
                    {"availability": "busy", "attendee": {"emailAddress": {"address": "jonas@example.com"}}},
                    {"availability": "free", "attendee": {}}
                ],
                "locations": [{"displayName": "Room 4"}],
                "meetingTimeSlot": {"start": item("", "09:00", "10:00")["start"], "end": item("", "09:00", "10:00")["end"]}
            }]
        }))
        .unwrap();
        assert_eq!(some.none_because, None);
        let time = &some.times[0];
        assert!((time.confidence - 100.0).abs() < f64::EPSILON);
        assert_eq!(
            (time.mine, time.others[0].1, time.others.len()),
            (ShowAs::Free, ShowAs::Busy, 1)
        );
        assert_eq!(time.places[0].name, "Room 4");
        for (reason, expected) in [
            ("AttendeesUnavailable", NoTime::OthersBusy),
            ("attendeesUnavailableOrUnknown", NoTime::OthersNotKnown),
            ("organizerUnavailable", NoTime::MeBusy),
            ("locationsUnavailable", NoTime::NoRoom),
            ("somethingNew", NoTime::Unknown),
        ] {
            let none = json!({"emptySuggestionsReason": reason, "meetingTimeSuggestions": []});
            assert_eq!(
                parse_suggestions(&none).unwrap().none_because,
                Some(expected)
            );
        }
        assert!(parse_suggestions(&json!({})).is_err());
        assert!(parse_suggestions(&json!({"meetingTimeSuggestions": [{}]})).is_err());
    }
}
