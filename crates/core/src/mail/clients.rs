//! One client for each account, shared by everything that asks for its mail: the
//! limit on concurrent requests is the client's, so two clients of a mailbox would break it.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use my_mail_gmail::GmailClient;
use my_mail_graph::{GraphClient, GraphConfig, GraphError, TokenProblem, TokenUnavailable};
use my_mail_imap::{ImapClient, ImapError};
use my_mail_model::{AccountId, Capabilities, EmailAddress};
use my_mail_provider::gmail::GmailMailbox;
use my_mail_provider::imap::ImapMailbox;
use my_mail_provider::{Client, ProviderError};
use my_mail_store::Store;
use my_mail_sync::BegunMoves;

use super::{At, Beside, Mailbox};
use crate::accounts::tokens::Reached;

/// Each account's client, and the mailbox it was made for.
type Made<M> = BTreeMap<AccountId, (M, Client<M>)>;

/// The clients. Cheap to clone; every clone gives the same ones.
pub(crate) struct Clients<M> {
    config: GraphConfig,
    /// Where a mail server's client writes down the moves it begins.
    store: Store,
    made: Arc<Mutex<Made<M>>>,
}

impl<M> Clone for Clients<M> {
    fn clone(&self) -> Self {
        Self {
            config: self.config.clone(),
            store: self.store.clone(),
            made: Arc::clone(&self.made),
        }
    }
}

impl<M: Mailbox> Clients<M> {
    pub(crate) fn new(config: GraphConfig, store: Store) -> Self {
        Self {
            config,
            store,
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
                let begun = BegunMoves::new(self.store.clone(), account);
                ImapMailbox::new(client, can).with_move_log(begun).into()
            }
            At::Gmail(config, tokens) => {
                let client = GmailClient::new(*config, tokens).map_err(ProviderError::from)?;
                GmailMailbox::new(client).into()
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

    /// The mail server of an account at Microsoft, for the old mail that is brought in; `None` without the permission for it. It is made anew at
    /// every call and is in no list: an import, its look and its removal take one for their time and drop it.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the import, which is merged after this, is its caller"
        )
    )]
    pub(crate) async fn imap_beside_graph(
        mailbox: &M,
        address: &EmailAddress,
    ) -> Option<ImapMailbox> {
        let Beside {
            server,
            tls,
            credentials,
        } = mailbox.imap_beside_graph(address).await?;
        let client = ImapClient::new(server, tls, credentials, None);
        Some(ImapMailbox::new(client, Capabilities::IMAP))
    }

    /// Forgets the clients of accounts that are not among `visible`.
    pub(crate) fn keep_only(&self, visible: impl Fn(AccountId) -> bool) {
        let mut made = self.made.lock().unwrap_or_else(PoisonError::into_inner);
        made.retain(|account, _| visible(*account));
    }
}
