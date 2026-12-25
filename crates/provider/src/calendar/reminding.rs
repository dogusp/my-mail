//! Reminders that hold on every device. Only Microsoft has them; elsewhere putting one off or being done with it stays on this
//! computer. my-mail works out by itself when to remind; what is asked here is what another device did.

use my_mail_gmail::AccessTokens as GoogleTokens;
use my_mail_graph::AccessTokens as GraphTokens;
use my_mail_model::{OccurrenceKey, RemoteId, Timestamp};

use super::error::{CalendarError, Refusal};
use super::{Calendars, Span};

/// A reminder that is still to come, or due and not dealt with on any device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueReminder {
    /// The event, or the one occurrence.
    pub event: RemoteId,
    /// When the user is reminded; another time than the event says when it was put off.
    pub at: Timestamp,
}

/// The reminders of the events in a span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueReminders {
    /// Those there are, by when they are due.
    pub all: Vec<DueReminder>,
    /// So many more could not be read. Unless this is zero, an event that is not among them may still have its reminder.
    pub unreadable: usize,
}

impl<M: GraphTokens, G: GoogleTokens> Calendars<M, G> {
    /// The reminders of the account's own events that take place in `span`. An event there that has a reminder and is not
    /// among these was dealt with on another device. `None` where each device has its own
    /// ([`CalendarAbilities::shared_reminders`](my_mail_model::CalendarAbilities::shared_reminders)).
    ///
    /// # Errors
    ///
    /// Any [`CalendarError`].
    pub async fn reminders(&self, span: Span) -> Result<Option<DueReminders>, CalendarError> {
        if span.until <= span.from {
            return Err(Refusal::Invalid("a time that ends before it begins").into());
        }
        match self {
            Self::Microsoft(client) => client.reminders(span).await.map(Some),
            Self::Google(_) | Self::Dav(_) => Ok(None),
        }
    }

    /// The id of one occurrence of a series where reminders hold on every device: they name the occurrence, and what is stored of a
    /// series does not. `None` when the series has none like it any more, and where each device has its own reminders.
    ///
    /// # Errors
    ///
    /// Any [`CalendarError`].
    pub async fn occurrence_id(
        &self,
        calendar: &RemoteId,
        series: &RemoteId,
        key: OccurrenceKey,
    ) -> Result<Option<RemoteId>, CalendarError> {
        match self {
            Self::Microsoft(client) => client.occurrence_id(calendar, series, key).await,
            Self::Google(_) | Self::Dav(_) => Ok(None),
        }
    }

    /// Has every device remind of an event again at `until`. `false` when the server has nothing to do with it: it keeps no
    /// reminders, or the event is gone.
    ///
    /// # Errors
    ///
    /// Any [`CalendarError`]. It can be called again.
    pub async fn snooze(&self, event: &RemoteId, until: Timestamp) -> Result<bool, CalendarError> {
        match self {
            Self::Microsoft(client) => client.remind(event, Some(until)).await,
            Self::Google(_) | Self::Dav(_) => Ok(false),
        }
    }

    /// Has no device remind of an event any more. `false` as with [`Self::snooze`].
    ///
    /// # Errors
    ///
    /// Any [`CalendarError`]. It can be called again.
    pub async fn dismiss(&self, event: &RemoteId) -> Result<bool, CalendarError> {
        match self {
            Self::Microsoft(client) => client.remind(event, None).await,
            Self::Google(_) | Self::Dav(_) => Ok(false),
        }
    }
}
