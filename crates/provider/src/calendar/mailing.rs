//! What my-mail needs to tell the people of a meeting by itself: the meeting in calendar text, and which addresses the user has at the
//! server. Only a server of files has both; Microsoft and Google tell people themselves.

use my_mail_gmail::AccessTokens as GoogleTokens;
use my_mail_graph::AccessTokens as GraphTokens;
use my_mail_ical::{Address, Series};
use my_mail_model::Kept;

use super::error::CalendarError;
use super::{Calendars, dav, moving};

/// The event, whole, in what is kept of it, also in what is kept of its move to another calendar: there it is as it was when the user
/// moved it. `None` where it is not kept as calendar text (at Microsoft and Google), for a file without an event, and for something
/// that cannot be read.
///
/// A large series takes a moment: not on a thread that answers others.
#[must_use]
pub fn meeting_in(kept: &Kept) -> Option<Series> {
    let seen = moving::moved(kept);
    let item = dav::read_item(seen.as_ref().unwrap_or(kept)).ok()?;
    item.file.series.into_iter().next()
}

impl<M: GraphTokens, G: GoogleTokens> Calendars<M, G> {
    /// Every address the user is invited by or holds meetings with, the account's own first. Empty where the server knows by itself.
    ///
    /// The server is asked once and what it said is remembered while this lives.
    ///
    /// # Errors
    ///
    /// Any [`CalendarError`].
    pub async fn own_addresses(&self) -> Result<Vec<Address>, CalendarError> {
        match self {
            Self::Microsoft(_) | Self::Google(_) => Ok(Vec::new()),
            Self::Dav(client) => client.own_addresses().await,
        }
    }
}
