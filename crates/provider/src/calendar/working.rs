//! When the user works, as Microsoft and Google say it: my-mail has one time a day begins and one it ends, the same on all days.

use my_mail_gmail::AccessTokens as GoogleTokens;
use my_mail_graph::AccessTokens as GraphTokens;
use my_mail_model::{Weekdays, WorkTimes};

use super::error::CalendarError;
use super::google::Google;
use super::graph::Microsoft;
use super::rules::{of_civil, of_graph};

impl<M: GraphTokens> Microsoft<M> {
    pub(super) async fn work_times(&self) -> Result<Option<WorkTimes>, CalendarError> {
        let hours = self.client().working_hours().await?;
        Ok(hours.and_then(|hours| {
            let minute = |(hour, minute): (u8, u8)| u16::from(hour) * 60 + u16::from(minute);
            WorkTimes::new(
                hours.days.iter().map(|day| of_graph(*day)).collect(),
                minute(hours.from),
                minute(hours.until),
                hours.zone.iana().map(str::to_owned),
            )
        }))
    }
}

impl<G: GoogleTokens> Google<G> {
    /// Google has hours of their own for each day, and more than one time a day: here it is from the first to the last of them.
    ///
    /// Nobody is asked for the permission because of it: without it Google simply says nothing.
    pub(super) async fn work_times(&self) -> Result<Option<WorkTimes>, CalendarError> {
        if !self.reads_working_hours() {
            return Ok(None);
        }
        let settings = self.client().settings().await?;
        let times = settings.working_hours.unwrap_or_default();
        let days: Weekdays = times.iter().map(|time| of_civil(time.day)).collect();
        let from = times.iter().map(|time| time.from).min();
        let until = times.iter().map(|time| time.until).max();
        Ok(from
            .zip(until)
            .and_then(|(from, until)| WorkTimes::new(days, from, until, settings.zone)))
    }
}
