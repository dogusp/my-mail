//! What is asked of Microsoft by itself: one event, others' busy times, reminders.

use my_mail_graph::{AccessTokens, EventId, GraphError, TimeSpan};
use my_mail_model::{EmailAddress, EventNews, OccurrenceKey, RemoteId, Timestamp};

use super::{BUSY, Microsoft, place, show_as, stored};
use crate::calendar::busy::BusyTime;
use crate::calendar::error::{CalendarError, Refusal};
use crate::calendar::reminding::{DueReminder, DueReminders};
use crate::calendar::{Span, reading, remote_id};
use crate::error::ErrorKind;

const NO_EVENT: Refusal = Refusal::Invalid("no event of Microsoft's");

pub(super) fn time_span(span: Span) -> Result<TimeSpan, Refusal> {
    TimeSpan::new(span.from, span.until)
        .ok_or(Refusal::Invalid("a time that ends before it begins"))
}

impl<M: AccessTokens> Microsoft<M> {
    pub(in crate::calendar) async fn one_event(
        &self,
        calendar: &RemoteId,
        id: &RemoteId,
    ) -> Result<Vec<EventNews>, CalendarError> {
        if calendar.as_str().starts_with(BUSY) {
            // A block has nothing behind it. What is stored of it is all there is.
            return Ok(Vec::new());
        }
        let place = place(calendar)?;
        let event = EventId::from_stored(id.as_str()).ok_or(NO_EVENT)?;
        if let Some(record) = self.client.whole_event(&place, &event).await? {
            return Ok(reading::told(stored(&record, &self.own), id.as_str()));
        }
        // Of an event in a calendar that is not there nothing is known.
        if self.client.calendar(&place).await?.is_none() {
            return Err(CalendarError::NoCalendar);
        }
        Ok(vec![EventNews::Removed(id.clone())])
    }

    pub(in crate::calendar) async fn with_uid(
        &self,
        calendar: &RemoteId,
        uid: &str,
    ) -> Result<Vec<EventNews>, CalendarError> {
        let found = self.client.events_with_uid(&place(calendar)?, uid).await?;
        let news = found
            .iter()
            .flat_map(|one| reading::told(stored(one, &self.own), one.event.id.as_str()));
        Ok(news.collect())
    }

    pub(in crate::calendar) async fn busy(
        &self,
        people: &[EmailAddress],
        span: Span,
    ) -> Result<Vec<Option<Vec<BusyTime>>>, CalendarError> {
        if !self.abilities().free_busy {
            return Ok(vec![None; people.len()]);
        }
        let found = self.client.free_busy(people, time_span(span)?).await?;
        Ok(found
            .into_iter()
            .map(|one| {
                let times = one.busy?.into_iter().map(|time| BusyTime {
                    from: time.time.start(),
                    until: time.time.end(),
                    show_as: show_as(time.show_as),
                });
                Some(times.collect())
            })
            .collect())
    }

    pub(in crate::calendar) async fn reminders(
        &self,
        span: Span,
    ) -> Result<DueReminders, CalendarError> {
        let found = self.client.reminders(time_span(span)?).await?;
        let count = found.reminders.len();
        let all: Vec<_> = found
            .reminders
            .iter()
            .filter_map(|one| {
                Some(DueReminder {
                    event: remote_id(one.event.as_str())?,
                    at: one.at,
                })
            })
            .collect();
        Ok(DueReminders {
            unreadable: found.unreadable + count - all.len(),
            all,
        })
    }

    pub(in crate::calendar) async fn occurrence_id(
        &self,
        calendar: &RemoteId,
        series: &RemoteId,
        key: OccurrenceKey,
    ) -> Result<Option<RemoteId>, CalendarError> {
        let series = EventId::from_stored(series.as_str()).ok_or(NO_EVENT)?;
        let found = self.occurrence_of(&place(calendar)?, &series, key).await?;
        Ok(found.and_then(|one| remote_id(one.event.id.as_str())))
    }

    /// Reminds of an event at `again`, or not any more.
    pub(in crate::calendar) async fn remind(
        &self,
        event: &RemoteId,
        again: Option<Timestamp>,
    ) -> Result<bool, CalendarError> {
        let event = EventId::from_stored(event.as_str()).ok_or(NO_EVENT)?;
        let done: Result<(), GraphError> = match again {
            Some(until) => self.client.snooze_reminder(&event, until).await,
            None => self.client.dismiss_reminder(&event).await,
        };
        match done {
            Err(error) if ErrorKind::from(error.kind()) == ErrorKind::NotFound => Ok(false),
            done => Ok(done.map(|()| true)?),
        }
    }
}
