//! What is asked of Google by itself: one event, and others' busy times.

use my_mail_gmail::AccessTokens;
use my_mail_google::{EventId, FreeBusy};
use my_mail_model::{EmailAddress, EventNews, RemoteId, ShowAs};

use super::{Google, calendar_id, read};
use crate::calendar::Span;
use crate::calendar::busy::BusyTime;
use crate::calendar::error::{CalendarError, Refusal};

impl<G: AccessTokens> Google<G> {
    pub(in crate::calendar) async fn one_event(
        &self,
        calendar: &RemoteId,
        id: &RemoteId,
    ) -> Result<Vec<EventNews>, CalendarError> {
        let calendar = calendar_id(calendar)?;
        let event = EventId::new(id.as_str()).ok_or(Refusal::Invalid("no event of Google's"))?;
        // One without a zone of its own is in its calendar's, as in a round. A calendar need not be in the list.
        let zone = self.client.calendar(&calendar).await?.map(|one| one.zone);
        let zone = zone
            .filter(|zone| !zone.is_empty())
            .or_else(|| self.own.iana_name().map(str::to_owned));
        let zone = zone.as_deref().unwrap_or("UTC");
        let now = self.client.event_now(&calendar, &event, zone).await?;
        Ok(read(std::slice::from_ref(&now), &self.own).0)
    }

    pub(in crate::calendar) async fn with_uid(
        &self,
        calendar: &RemoteId,
        uid: &str,
    ) -> Result<Vec<EventNews>, CalendarError> {
        let calendar = calendar_id(calendar)?;
        let found = self.client.events_with_uid(&calendar, uid).await?;
        Ok(read(&found, &self.own).0)
    }

    pub(in crate::calendar) async fn busy(
        &self,
        people: &[EmailAddress],
        span: Span,
    ) -> Result<Vec<Option<Vec<BusyTime>>>, CalendarError> {
        if !self.can.free_busy {
            return Ok(vec![None; people.len()]);
        }
        let found = self.client.free_busy(people, span.from, span.until).await?;
        Ok(found
            .into_iter()
            .map(|one| match one {
                FreeBusy::NotKnown => None,
                FreeBusy::Known(times) => {
                    let times = times.into_iter().map(|time| BusyTime {
                        from: time.start,
                        until: time.end,
                        // Google says no more.
                        show_as: ShowAs::Busy,
                    });
                    Some(times.collect())
                }
            })
            .collect())
    }
}
