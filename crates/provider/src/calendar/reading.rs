//! One event by itself: read whole again, or looked for by what everybody calls it.
//!
//! Both answer with [`EventNews`], which are stored like those of a round. They say nothing about any other event.

use my_mail_gmail::AccessTokens as GoogleTokens;
use my_mail_graph::AccessTokens as GraphTokens;
use my_mail_model::{EventNews, RemoteId};

use super::error::{CalendarError, Refusal};
use super::{Calendars, remote_id};

/// The longest `UID` that is looked for, in bytes. Outlook's have a few hundred.
const MAX_UID_LEN: usize = 1_000;

impl<M: GraphTokens, G: GoogleTokens> Calendars<M, G> {
    /// An event as it is now, with everything: for one that is stored in part or whose copy is old. A series comes without
    /// its occurrences where the server counts them out, and with those that differ where a file has them all.
    ///
    /// That it is not there is news as well ([`EventNews::Removed`], [`EventNews::LeftOut`]).
    ///
    /// # Errors
    ///
    /// Any [`CalendarError`]: nothing is known then. [`ErrorKind::NotFound`](crate::ErrorKind::NotFound) is about the calendar,
    /// never about the event.
    pub async fn event(
        &self,
        calendar: &RemoteId,
        id: &RemoteId,
    ) -> Result<Vec<EventNews>, CalendarError> {
        match self {
            Self::Microsoft(client) => client.one_event(calendar, id).await,
            Self::Google(client) => client.one_event(calendar, id).await,
            Self::Dav(client) => client.one_event(calendar, id).await,
        }
    }

    /// The event with this `UID` in a calendar, for a mail about one that is not stored: it can be further away than the
    /// calendar is followed. Empty when the server finds none. That does not prove that there is none: Microsoft gives some
    /// events a name of its own.
    ///
    /// # Errors
    ///
    /// Any [`CalendarError`]. [`ErrorKind::Unsupported`](crate::ErrorKind::Unsupported): the server knows no such question.
    pub async fn find(
        &self,
        calendar: &RemoteId,
        uid: &str,
    ) -> Result<Vec<EventNews>, CalendarError> {
        if uid.is_empty() || uid.len() > MAX_UID_LEN || uid.contains(char::is_control) {
            return Err(Refusal::Invalid("no name of an event").into());
        }
        match self {
            Self::Microsoft(client) => client.with_uid(calendar, uid).await,
            Self::Google(client) => client.with_uid(calendar, uid).await,
            Self::Dav(client) => client.with_uid(calendar, uid).await,
        }
    }
}

/// What is told of an event that was read: itself, or, when it makes no sense here, that it is there.
pub(super) fn told(stored: Option<my_mail_model::StoredEvent>, id: &str) -> Vec<EventNews> {
    stored
        .map(|stored| EventNews::Event(Box::new(stored)))
        .or_else(|| remote_id(id).map(EventNews::Unreadable))
        .into_iter()
        .collect()
}
