//! The calendars of an account, wherever they are: one client for each account.
//!
//! At Microsoft it is the client of the mail, whose limits hold for both. Google's calendars have an interface, and limits, of their own; a
//! server of calendars beside a mail server is another server altogether.

use std::fmt;

use my_mail_dav::{Dav, DavError};
use my_mail_gmail::sign_in::scope::GrantedScopes;
use my_mail_google::{CalendarClient, ServiceConfig};
use my_mail_model::AccountId;
use my_mail_provider::calendar::Calendars;
use my_mail_provider::gmail::AnyTokens;
use my_mail_store::{Store, StoreError};

use crate::mail::Mailbox;
use crate::mail::clients::Clients;

/// The calendars of an account whose mail is a `M`.
pub(super) type Client<M> = Calendars<M, AnyTokens>;

/// Where the calendars of an account are.
pub(crate) enum CalendarsAt {
    /// Behind Microsoft Graph, as the mail.
    Microsoft,
    /// Behind Google's Calendar API, with what gives its access tokens.
    Google(Box<ServiceConfig>, AnyTokens),
    /// At a server of calendars, with its password.
    Server(Box<Dav>),
}

/// Why nobody can look into an account's calendars now.
#[derive(Debug, thiserror::Error)]
pub(crate) enum NoCalendars {
    /// The account has none, or doesn't allow them.
    #[error("the account has no calendar")]
    Nowhere,
    /// Its servers are being changed, or another speaks for it by now: whoever asks hears of it in a moment.
    #[error("the account is being changed")]
    Changing,
    /// The keyring is locked.
    #[error("the keyring is locked")]
    KeyringLocked,
    /// The keyring has no password for them.
    #[error("there is no password for the calendars")]
    SignInAgain,
    /// Something else is in the way. It is tried again.
    #[error("the calendars cannot be reached")]
    Other(#[source] Box<dyn std::error::Error + Send + Sync>),
}

impl From<StoreError> for NoCalendars {
    fn from(error: StoreError) -> Self {
        match error {
            // The account went a moment ago.
            StoreError::NotFound { .. } => Self::Changing,
            error => Self::Other(Box::new(error)),
        }
    }
}

impl From<DavError> for NoCalendars {
    fn from(error: DavError) -> Self {
        Self::Other(Box::new(error))
    }
}

/// Makes the clients.
#[derive(Clone)]
pub(super) struct CalendarClients<M> {
    /// The mail's, for the calendars that are where the mail is.
    pub(super) mail: Clients<M>,
    pub(super) store: Store,
}

impl<M> fmt::Debug for CalendarClients<M> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CalendarClients")
            .finish_non_exhaustive()
    }
}

impl<M: Mailbox> CalendarClients<M> {
    /// The calendars of `account`, with what `mailbox` signs in with. No server is asked yet.
    pub(super) async fn make(
        &self,
        account: AccountId,
        mailbox: &M,
    ) -> Result<Client<M>, NoCalendars> {
        let server = self.store.dav_servers(account).await?.calendars;
        let at = mailbox.calendars_at(server.as_ref()).await?;
        let known = async || {
            let all = self.store.accounts().await?;
            let found = all.into_iter().find(|known| known.id == account);
            found.ok_or(NoCalendars::Changing)
        };
        Ok(match at {
            CalendarsAt::Microsoft => {
                let client = self.mail.get(account, mailbox);
                let client = client.map_err(|error| NoCalendars::Other(Box::new(error)))?;
                Calendars::microsoft(client, known().await?.kind())
            }
            CalendarsAt::Google(config, tokens) => {
                let granted = self.store.permissions(account).await?;
                let granted: Vec<&str> = granted.iter().collect();
                let granted = GrantedScopes::new(&granted.join(" "));
                let client = CalendarClient::new(*config, tokens);
                let client = client.map_err(|error| NoCalendars::Other(Box::new(error)))?;
                // Google's page has a box for each permission, and this one was left empty.
                Calendars::google(client, &granted).ok_or(NoCalendars::Nowhere)?
            }
            CalendarsAt::Server(client) => Calendars::dav(*client, known().await?.address),
        })
    }
}
