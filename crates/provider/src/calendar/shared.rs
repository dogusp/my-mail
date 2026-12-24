//! A colleague's main calendar, opened by their address. Microsoft has it, with one more permission. At Google and at other
//! servers a calendar somebody shares comes into the account's own list ([`Calendars::calendars`]).

use my_mail_gmail::AccessTokens as GoogleTokens;
use my_mail_graph::AccessTokens as GraphTokens;
use my_mail_model::{CalendarRecord, EmailAddress};

use super::Calendars;
use super::error::{CalendarError, Refusal};

/// What a colleague lets be seen of their calendar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Opened {
    /// Its events. It is stored and read like the account's own calendars.
    Calendar(Box<CalendarRecord>),
    /// Only when they are busy
    /// ([`CalendarRights::see_details`](my_mail_model::CalendarRights::see_details) is not given). It is stored and read the
    /// same way, and has a block without a title for each time.
    OnlyBusy(Box<CalendarRecord>),
    /// Nothing, or there is nobody by that address. Microsoft does not say which.
    No,
}

impl<M: GraphTokens, G: GoogleTokens> Calendars<M, G> {
    /// Looks at what a colleague shares. Nothing is changed anywhere, and they do not hear of it.
    ///
    /// The account needs
    /// [`SHARED_CALENDARS_PERMISSION`](my_mail_graph::SHARED_CALENDARS_PERMISSION) first: without it every calendar looks as
    /// if it were not shared.
    ///
    /// # Errors
    ///
    /// Any [`CalendarError`]; [`Refusal::NotOffered`] where
    /// [`CalendarAbilities::colleagues_calendars`](my_mail_model::CalendarAbilities::colleagues_calendars) is not given.
    pub async fn open(&self, who: &EmailAddress) -> Result<Opened, CalendarError> {
        match self {
            Self::Microsoft(client) => client.open(who).await,
            Self::Google(_) | Self::Dav(_) => Err(Refusal::NotOffered.into()),
        }
    }
}
