//! One client for each account, shared by everything that asks for its mail: the
//! limit on concurrent requests is the client's, so two clients of a mailbox would break it.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use my_mail_graph::{GraphClient, GraphConfig, GraphError, TokenProblem, TokenUnavailable};
use my_mail_imap::{ImapClient, ImapError};
use my_mail_model::AccountId;
use my_mail_provider::imap::ImapMailbox;
use my_mail_provider::{Client, ProviderError};

use super::{At, Mailbox};
use crate::accounts::tokens::Reached;

/// Each account's client, and the mailbox it was made for.
type Made<M> = BTreeMap<AccountId, (M, Client<M>)>;

/// The clients. Cheap to clone; every clone gives the same ones.
pub(crate) struct Clients<M> {
    config: GraphConfig,
    made: Arc<Mutex<Made<M>>>,
}

impl<M> Clone for Clients<M> {
    fn clone(&self) -> Self {
        Self {
            config: self.config.clone(),
            made: Arc::clone(&self.made),
        }
    }
}

impl<M: Mailbox> Clients<M> {
    pub(crate) fn new(config: GraphConfig) -> Self {
        Self {
            config,
            made: Arc::default(),
        }
    }

    /// The mailbox of `account`, with what `mailbox` signs in with. A new one of these (the account was signed in again, or
    /// has other servers) gets a new client in place of the old.
    pub(crate) fn mailbox(
        &self,
        account: AccountId,
        mailbox: &M,
    ) -> Result<Client<M>, ProviderError> {
        // Nothing panics while it is held; the map is whole either way.
        let mut made = self.made.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((known, client)) = made.get(&account)
            && known.is_same(mailbox)
        {
            return Ok(client.clone());
        }
        let client: Client<M> = match mailbox.at() {
            At::Microsoft => GraphClient::new(self.config.clone(), mailbox.clone())?.into(),
            At::Server(reached, credentials) => {
                let Reached {
                    server, tls, can, ..
                } = *reached;
                let client = ImapClient::new(server, tls, credentials, None);
                ImapMailbox::new(client, can).into()
            }
            // Whoever asks hasn't heard yet. The client there may be is the new one's.
            At::Over => return Err(ImapError::NotReady.into()),
            At::Paused | At::Unknown => {
                // The one before is over all the same.
                made.remove(&account);
                return Err(ImapError::NotReady.into());
            }
        };
        made.insert(account, (mailbox.clone(), client.clone()));
        Ok(client)
    }

    /// Microsoft Graph's client of `account`, as [`Self::mailbox`]; an error for an account that is elsewhere.
    pub(crate) fn get(
        &self,
        account: AccountId,
        mailbox: &M,
    ) -> Result<GraphClient<M>, GraphError> {
        if let Ok(Client::Graph(client)) = self.mailbox(account, mailbox) {
            return Ok(client);
        }
        if mailbox.at().is_microsoft() {
            // For the reason why there is none.
            return GraphClient::new(self.config.clone(), mailbox.clone());
        }
        let elsewhere = "the account is not at Microsoft";
        Err(TokenUnavailable::new(TokenProblem::Other, elsewhere).into())
    }

    /// Forgets the clients of accounts that are not among `visible`.
    pub(crate) fn keep_only(&self, visible: impl Fn(AccountId) -> bool) {
        let mut made = self.made.lock().unwrap_or_else(PoisonError::into_inner);
        made.retain(|account, _| visible(*account));
    }
}
