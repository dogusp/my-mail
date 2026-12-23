//! What the user set at Google for the calendar: only read, to begin with the same.
//!
//! <https://developers.google.com/workspace/calendar/api/v3/reference/settings>, and `workingHours` of
//! `…/calendars` (read 2026-12-23).

use jiff::civil::Weekday;
use my_mail_gmail::AccessTokens;
use reqwest::Method;
use serde_json::Value;

use crate::client::{CalendarClient, all_pages, object, take_list};
use crate::error::{GoogleError, Service};
use crate::text::iana_name;

/// Hours somebody works on one day of the week.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkingTime {
    /// The day.
    pub day: Weekday,
    /// From this minute of the day on.
    pub from: u16,
    /// Until this one.
    pub until: u16,
}

/// The user's settings at Google; what is `None` Google did not say.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MailboxSettings {
    /// The zone, by IANA's name.
    pub zone: Option<String>,
    /// The first day of the week.
    pub week_start: Option<Weekday>,
    /// How many minutes a new event has.
    pub event_minutes: Option<u32>,
    /// The working hours. Only accounts of organisations have them, and only when they are switched on.
    pub working_hours: Option<Vec<WorkingTime>>,
}

fn working_time(value: &Value) -> Option<WorkingTime> {
    let day = match value["dayOfWeek"].as_str()? {
        "monday" => Weekday::Monday,
        "tuesday" => Weekday::Tuesday,
        "wednesday" => Weekday::Wednesday,
        "thursday" => Weekday::Thursday,
        "friday" => Weekday::Friday,
        "saturday" => Weekday::Saturday,
        "sunday" => Weekday::Sunday,
        _ => return None,
    };
    let minute = |name: &str| {
        let minute = u16::try_from(value[name].as_u64()?).ok()?;
        (minute <= 24 * 60).then_some(minute)
    };
    let (from, until) = (minute("periodStart")?, minute("periodEnd")?);
    (from < until).then_some(WorkingTime { day, from, until })
}

impl<T: AccessTokens> CalendarClient<T> {
    /// Reads them.
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`].
    pub async fn settings(&self) -> Result<MailboxSettings, GoogleError> {
        let ask = |page: Option<String>| {
            let mut request = self
                .service
                .request(Method::GET, ["users", "me", "settings"])
                .query("maxResults", "250");
            if let Some(page) = page {
                request = request.query("pageToken", &page);
            }
            self.json(request)
        };
        let mut settings = MailboxSettings::default();
        all_pages(Service::Calendar, ask, |page| {
            for item in take_list(Service::Calendar, page, "items")? {
                let Some(value) = item["value"].as_str() else {
                    continue;
                };
                match item["id"].as_str() {
                    Some("timezone") => settings.zone = iana_name(value),
                    Some("weekStart") => {
                        settings.week_start = match value {
                            "0" => Some(Weekday::Sunday),
                            "1" => Some(Weekday::Monday),
                            "6" => Some(Weekday::Saturday),
                            _ => None,
                        }
                    }
                    Some("defaultEventLength") => {
                        settings.event_minutes = value
                            .parse()
                            .ok()
                            .filter(|minutes| (1..=1_440).contains(minutes));
                    }
                    _ => {}
                }
            }
            Ok(())
        })
        .await?;
        let request = self.service.request(Method::GET, ["calendars", "primary"]);
        let own = object(Service::Calendar, self.json(request).await?)?;
        settings.working_hours = own
            .get("workingHours")
            .filter(|hours| hours["workingHoursEnabled"] == true)
            .and_then(|hours| hours["availableTimes"].as_array())
            .map(|times| times.iter().filter_map(working_time).collect());
        Ok(settings)
    }
}
