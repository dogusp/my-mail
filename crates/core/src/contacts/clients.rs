//! The contacts of an account, wherever they are: one client for each account.
//!
//! At Microsoft it is the client of the mail, whose limits hold for both. Google's People API has limits of its own; a server of address
//! books beside a mail server is another server altogether, and can be another one than that of the calendars.

use std::fmt;

use my_mail_dav::{Dav, DavError};
use my_mail_gmail::sign_in::scope::GrantedScopes;
use my_mail_google::{ContactsClient, ServiceConfig};
use my_mail_model::{AccountId, AccountKind};
use my_mail_provider::contacts::Contacts;
use my_mail_provider::gmail::AnyTokens;
use my_mail_store::{Store, StoreError};

use crate::accounts::manager::permission;
use crate::accounts::{Permission, PermissionState};
use crate::calendar::clients::NoCalendars;
use crate::mail::Mailbox;
use crate::mail::clients::Clients;

/// The contacts of an account whose mail is a `M`.
pub(crate) type Client<M> = Contacts<M, AnyTokens>;

/// Where the contacts of an account are.
pub(crate) enum ContactsAt {
    /// Behind Microsoft Graph, as the mail.
    Microsoft,
    /// Behind Google's People API, with what gives its access tokens.
    Google(Box<ServiceConfig>, AnyTokens),
    /// At a server of address books, with its password.
    Server(Box<Dav>),
}

/// Why nobody can look into an account's contacts now.
#[derive(Debug, thiserror::Error)]
pub(crate) enum NoContacts {
    /// The account has none, or doesn't allow them.
    #[error("the account has no contacts")]
    Nowhere,
    /// The provider would ask the user first; nothing is sent before they said yes.
    #[error("the contacts' permission is missing")]
    NotAllowed,
    /// Its servers are being changed, or another speaks for it by now: whoever asks hears of it in a moment.
    #[error("the account is being changed")]
    Changing,
    /// The keyring is locked.
    #[error("the keyring is locked")]
    KeyringLocked,
    /// The keyring has no password for them.
    #[error("there is no password for the contacts")]
    SignInAgain,
    /// Something else is in the way. It is tried again.
    #[error("the contacts cannot be reached")]
    Other(#[source] Box<dyn std::error::Error + Send + Sync>),
}

impl From<StoreError> for NoContacts {
    fn from(error: StoreError) -> Self {
        match error {
            // The account went a moment ago.
            StoreError::NotFound { .. } => Self::Changing,
            error => Self::Other(Box::new(error)),
        }
    }
}

impl From<DavError> for NoContacts {
    fn from(error: DavError) -> Self {
        Self::Other(Box::new(error))
    }
}

/// The way to a server beside the mail server is the same for calendars and contacts.
impl From<NoCalendars> for NoContacts {
    fn from(error: NoCalendars) -> Self {
        match error {
            NoCalendars::Nowhere => Self::Nowhere,
            NoCalendars::Changing => Self::Changing,
            NoCalendars::KeyringLocked => Self::KeyringLocked,
            NoCalendars::SignInAgain => Self::SignInAgain,
            NoCalendars::Other(error) => Self::Other(error),
        }
    }
}

/// Makes the clients.
#[derive(Clone)]
pub(crate) struct ContactClients<M> {
    /// The mail's, for the contacts that are where the mail is.
    pub(crate) mail: Clients<M>,
    pub(crate) store: Store,
}

impl<M> fmt::Debug for ContactClients<M> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ContactClients")
            .finish_non_exhaustive()
    }
}

impl<M: Mailbox> ContactClients<M> {
    /// The contacts of `account`, with what `mailbox` signs in with. No server is asked yet.
    pub(crate) async fn make(
        &self,
        account: AccountId,
        mailbox: &M,
    ) -> Result<Client<M>, NoContacts> {
        let server = self.store.dav_servers(account).await?.contacts;
        let at = mailbox.contacts_at(server.as_ref()).await?;
        let all = self.store.accounts().await?;
        let known = all.into_iter().find(|known| known.id == account);
        let known = known.ok_or(NoContacts::Changing)?;
        let kind = known.kind();
        let granted = self.store.permissions(account).await?;
        if permission::state(&known, &granted, Permission::Contacts) == PermissionState::Needed {
            return Err(NoContacts::NotAllowed);
        }
        Ok(match at {
            ContactsAt::Microsoft => {
                let client = self.mail.get(account, mailbox);
                let client = client.map_err(|error| NoContacts::Other(Box::new(error)))?;
                Contacts::microsoft(client, kind)
            }
            ContactsAt::Google(config, tokens) => {
                let granted: Vec<&str> = granted.iter().collect();
                let granted = GrantedScopes::new(&granted.join(" "));
                let client = ContactsClient::new(*config, tokens);
                let client = client.map_err(|error| NoContacts::Other(Box::new(error)))?;
                // Google's page has a box for each permission, and this one was left empty.
                let is_company = kind == AccountKind::GoogleWorkspace;
                Contacts::google(client, &granted, is_company).ok_or(NoContacts::Nowhere)?
            }
            ContactsAt::Server(client) => Contacts::dav(*client),
        })
    }
}
