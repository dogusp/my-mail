//! What a request needs before it can leave, got in advance: an access token and one of the mailbox's
//! requests.
//!
//! Microsoft Graph has no "only if unchanged" for sending or writing a draft, so it is looked at right before.
//! That is worth nothing when the request then waits for a token to be renewed or for a free slot. Whoever has
//! to be quick takes both first ([`GraphClient::in_hand`]), then looks, then asks.

use std::sync::Arc;

use my_mail_auth::AccessToken;
use tokio::sync::{Mutex, OwnedSemaphorePermit, Semaphore, SemaphorePermit};
use tokio::time::Duration;

use crate::client::GraphClient;
use crate::error::GraphError;
use crate::limiter::Limiter;
use crate::tokens::{AccessTokens, TokenUnavailable};

/// A token and a slot that are there already. The clones of its client share it: their requests go one after
/// the other, for it is one slot.
pub(crate) struct InHand {
    /// `None` after Microsoft Graph refused it: the next request takes another one.
    token: Mutex<Option<AccessToken>>,
    turn: Semaphore,
    _slot: OwnedSemaphorePermit,
}

impl InHand {
    async fn token(&self, tokens: &impl AccessTokens) -> Result<AccessToken, TokenUnavailable> {
        let mut held = self.token.lock().await;
        if let Some(token) = &*held {
            return Ok(token.clone());
        }
        let token = tokens.access_token().await?;
        *held = Some(token.clone());
        Ok(token)
    }

    async fn reject(&self, refused: &AccessToken) {
        self.token
            .lock()
            .await
            .take_if(|token| token.expose_secret() == refused.expose_secret());
    }
}

impl<T: AccessTokens> GraphClient<T> {
    /// This client with an access token and one of the mailbox's requests in hand, until it and its clones are
    /// dropped: none of its requests waits for either, and they go one after the other. For a look and what may
    /// only be asked for right after it.
    ///
    /// Drop it soon, and ask for nothing with another client of the mailbox meanwhile: that may wait for this
    /// very slot.
    ///
    /// # Errors
    ///
    /// [`GraphError::Token`], or [`GraphError::MailboxPaused`] when Microsoft asked for a longer wait than is
    /// sat through.
    pub async fn in_hand(&self) -> Result<Self, GraphError> {
        // The token may take long; the slot is not kept from others meanwhile.
        let token = self.inner.tokens.access_token().await?;
        let slot = self
            .inner
            .limiter
            .slot_to_keep(self.inner.config.retry.max_delay)
            .await
            .map_err(|left| GraphError::MailboxPaused { retry_after: left })?;
        Ok(Self {
            inner: Arc::clone(&self.inner),
            in_hand: Some(Arc::new(InHand {
                token: Mutex::new(Some(token)),
                turn: Semaphore::new(1),
                _slot: slot,
            })),
        })
    }

    /// The token of the next request.
    pub(crate) async fn token(&self) -> Result<AccessToken, TokenUnavailable> {
        match &self.in_hand {
            Some(in_hand) => in_hand.token(&self.inner.tokens).await,
            None => self.inner.tokens.access_token().await,
        }
    }

    /// Microsoft Graph refused this token.
    pub(crate) async fn reject(&self, refused: &AccessToken) {
        self.inner.tokens.reject(refused).await;
        if let Some(in_hand) = &self.in_hand {
            in_hand.reject(refused).await;
        }
    }

    /// The slots of the next request, as [`Limiter::slots`].
    pub(crate) async fn slots(
        &self,
        weight: usize,
        longest_wait: Duration,
    ) -> Result<SemaphorePermit<'_>, Duration> {
        let limiter: &Limiter = &self.inner.limiter;
        match &self.in_hand {
            Some(in_hand) => limiter.within(&in_hand.turn, longest_wait).await,
            None => limiter.slots(weight, longest_wait).await,
        }
    }
}
