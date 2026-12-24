//! Where a mail server's adapter writes down the moves it begins: the store, beside the message ([`Store::begin_moves`]).

use std::collections::HashMap;

use my_mail_model::{AccountId, ServerId};
use my_mail_provider::imap::{MoveLog, MoveLogUnavailable, Waiting};
use my_mail_store::{Store, StoreError};

/// The [`MoveLog`] of one account. Every mailbox at a mail server that an [`Engine`](crate::Engine) works with needs it: without it a move
/// that was cut off by the end of my-mail can leave a message twice.
#[derive(Debug, Clone)]
pub struct BegunMoves {
    store: Store,
    account: AccountId,
}

impl BegunMoves {
    /// The one of `account`, kept in `store`.
    #[must_use]
    pub const fn new(store: Store, account: AccountId) -> Self {
        Self { store, account }
    }
}

impl MoveLog for BegunMoves {
    fn begin(&self, moves: Vec<(ServerId, String)>) -> Waiting<'_, Result<(), MoveLogUnavailable>> {
        Box::pin(async move {
            match self.store.begin_moves(self.account, moves).await {
                Ok(true) => Ok(()),
                // One of the messages went from here a moment ago. The next work is about those that are left.
                Ok(false) => Err(MoveLogUnavailable),
                Err(error) => Err(unavailable(&error)),
            }
        })
    }

    fn begun(
        &self,
        messages: Vec<ServerId>,
    ) -> Waiting<'_, Result<HashMap<ServerId, String>, MoveLogUnavailable>> {
        Box::pin(async move {
            let begun = self.store.begun_moves(self.account, messages).await;
            begun.map_err(|error| unavailable(&error))
        })
    }
}

fn unavailable(error: &StoreError) -> MoveLogUnavailable {
    tracing::warn!(%error, "the moves that were begun are not to be had");
    MoveLogUnavailable
}
