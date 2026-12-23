//! When somebody works: the first values of my-mail's own settings, and the frame of suggested times.
//!
//! `workingHours` of the mailbox's settings
//! (<https://learn.microsoft.com/graph/api/resources/workinghours>, `user-get-mailboxsettings`, read
//! 2026-12-23), with the `MailboxSettings.ReadWrite` my-mail has. Microsoft notes that the newer "working hours
//! and location" of Outlook on the web are not in it. The mailbox's zone is
//! [`GraphClient::mailbox_time_zone`].

use my_mail_model::Timestamp;
use serde_json::{Map, Value};

use super::zones::{Zone, clock};
use crate::calendar::TimeSpan;
use crate::client::{GraphClient, Request, unexpected};
use crate::error::GraphError;
use crate::recurrence::{CalendarDate, Weekday};
use crate::tokens::AccessTokens;

/// The days and hours somebody works.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkingHours {
    /// The days.
    pub days: Vec<Weekday>,
    /// When the day's work begins: hour and minute.
    pub from: (u8, u8),
    /// When it ends. Not after [`WorkingHours::from`]: on the next day.
    pub until: (u8, u8),
    /// The zone of those hours.
    pub zone: Zone,
}

impl WorkingHours {
    /// The working time that begins on `day`; `None` on a day off.
    #[must_use]
    pub fn on(&self, day: CalendarDate) -> Option<TimeSpan> {
        if !self.days.contains(&day.weekday()) {
            return None;
        }
        let ends = day.plus_days(i64::from(self.until <= self.from));
        TimeSpan::new(self.at(day, self.from)?, self.at(ends, self.until)?)
    }

    fn at(&self, day: CalendarDate, (hour, minute): (u8, u8)) -> Option<Timestamp> {
        let (year, month, day) = day.year_month_day();
        let date = (
            u16::try_from(year).ok()?,
            u8::try_from(month).ok()?,
            u8::try_from(day).ok()?,
        );
        let time = crate::WallTime::new(date, (hour, minute, 0), "UTC")?;
        self.zone.moment(&time)
    }
}

impl<T: AccessTokens> GraphClient<T> {
    /// When the user works, as the mailbox has it; `None` when it has none that can be used.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`].
    pub async fn working_hours(&self) -> Result<Option<WorkingHours>, GraphError> {
        let url = self.me(["mailboxSettings", "workingHours"]);
        let body = self.get(url, Request::Plain, &[]).await?;
        let hours = body.json()?;
        let hours = hours
            .as_object()
            .ok_or_else(|| unexpected(body.status, "the working hours are not an object"))?;
        Ok(parse_hours(hours))
    }
}

/// Reads `workingHours`; `None` unless they are whole.
pub(super) fn parse_hours(hours: &Map<String, Value>) -> Option<WorkingHours> {
    let time = |name: &str| hours.get(name).and_then(Value::as_str).and_then(clock);
    let mut days: Vec<Weekday> = Vec::new();
    for day in hours.get("daysOfWeek")?.as_array()? {
        let day = Weekday::parse(day)?;
        if !days.contains(&day) {
            days.push(day);
        }
    }
    Some(WorkingHours {
        days,
        from: time("startTime")?,
        until: time("endTime")?,
        zone: hours.get("timeZone").and_then(Zone::parse)?,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn hours(from: &str, until: &str) -> Value {
        json!({
            "daysOfWeek": ["monday", "Friday", "monday"],
            "startTime": from, "endTime": until,
            "timeZone": {"name": "W. Europe Standard Time"}
        })
    }

    fn parse(value: &Value) -> Option<WorkingHours> {
        parse_hours(value.as_object().unwrap())
    }

    #[test]
    fn a_working_day_is_a_span_on_its_own_clock() {
        let day = |text| CalendarDate::parse(text).unwrap();
        let at = |text| crate::text::parse_timestamp(text).unwrap();
        let normal = parse(&hours("08:30:00.0000000", "17:00:00.0000000")).unwrap();
        assert_eq!(normal.days, [Weekday::Monday, Weekday::Friday]);
        let span = |from, until| TimeSpan::new(at(from), at(until));
        assert_eq!(
            normal.on(day("2027-01-04")),
            span("2027-01-04T07:30:00Z", "2027-01-04T16:00:00Z")
        );
        assert_eq!(
            normal.on(day("2027-07-05")),
            span("2027-07-05T06:30:00Z", "2027-07-05T15:00:00Z")
        );
        assert_eq!(normal.on(day("2027-01-05")), None);
        let night = parse(&hours("22:00:00", "06:00:00")).unwrap();
        assert_eq!(
            night.on(day("2027-01-04")),
            span("2027-01-04T21:00:00Z", "2027-01-05T05:00:00Z")
        );
        let all_day = parse(&hours("00:00:00", "00:00:00")).unwrap();
        assert_eq!(
            all_day.on(day("2027-01-04")),
            span("2027-01-03T23:00:00Z", "2027-01-04T23:00:00Z")
        );
    }

    #[test]
    fn hours_that_are_not_whole_are_none() {
        let good = hours("08:00:00", "17:00:00");
        for (name, value) in [
            ("daysOfWeek", json!(null)),
            ("daysOfWeek", json!(["someday"])),
            ("startTime", json!("8")),
            ("endTime", json!("24:00:00")),
            ("timeZone", json!({"name": "tzone://Microsoft/Custom"})),
            ("timeZone", json!(null)),
        ] {
            let mut bad = good.clone();
            bad[name] = value;
            assert_eq!(parse(&bad), None, "{name}");
        }
    }
}
