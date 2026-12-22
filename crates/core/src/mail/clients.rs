//! One Microsoft Graph client for each account, shared by everything that asks for its mail: the
//! limit on concurrent requests is the client's, so two clients of a mailbox would break it.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use my_mail_graph::{GraphClient, GraphConfig, GraphError};
use my_mail_model::AccountId;

use super::Mailbox;

/// Each account's client, and the mailbox it was made for.
type Made<M> = BTreeMap<AccountId, (M, GraphClient<M>)>;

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

    /// The client of `account` with the token service `mailbox`. A new token service (the account was
    /// signed in again) gets a new client in place of the old.
    pub(crate) fn get(
        &self,
        account: AccountId,
        mailbox: &M,
    ) -> Result<GraphClient<M>, GraphError> {
        // Nothing panics while it is held; the map is whole either way.
        let mut made = self.made.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((known, client)) = made.get(&account)
            && known.is_same(mailbox)
        {
            return Ok(client.clone());
        }
        let client = GraphClient::new(self.config.clone(), mailbox.clone())?;
        made.insert(account, (mailbox.clone(), client.clone()));
        Ok(client)
    }

    /// Forgets the clients of accounts that are not among `visible`.
    pub(crate) fn keep_only(&self, visible: impl Fn(AccountId) -> bool) {
        let mut made = self.made.lock().unwrap_or_else(PoisonError::into_inner);
        made.retain(|account, _| visible(*account));
    }
}
