//! One signed-in account while my-mail runs: its access token in memory, a new one shortly before
//! it ends, and a new refresh token kept when Google gives one. It behaves as crates/auth's session
//! does.

use std::fmt;
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use my_mail_auth::{AccessToken, EXPIRY_MARGIN, RefreshToken};
use tokio::sync::Mutex;

use super::client_file::GoogleClient;
use super::error::same_token;
use super::{GoogleAccount, GoogleAuthenticator, SignInError, SignedIn};
use crate::tokens::{AccessTokens, TokenUnavailable};

/// How long one save may take. It asks the user nothing, so a keyring that takes longer is stuck.
const SAVE_TIMEOUT: Duration = Duration::from_secs(30);

/// Where a [`GoogleSession`] keeps a refresh token Google replaced: the operating system's
/// credential store.
pub trait GoogleTokenStore: Send + Sync + 'static {
    /// Why it was not kept.
    type Error: std::error::Error + Send + Sync + 'static;

    /// Keeps the account's refresh token **without asking the user anything**: it runs in the
    /// background. After an error the token stays in memory, and the next refresh tries again.
    fn save_quietly(
        &self,
        account: &GoogleAccount,
        token: &RefreshToken,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

impl<S: GoogleTokenStore> GoogleTokenStore for Arc<S> {
    type Error = S::Error;

    fn save_quietly(
        &self,
        account: &GoogleAccount,
        token: &RefreshToken,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        S::save_quietly(self, account, token)
    }
}

struct Held {
    refresh: RefreshToken,
    access: Option<AccessToken>,
    /// How many refresh tokens there were, and the newest one the store has.
    generation: u64,
    saved: u64,
    saving: bool,
}

struct Shared<S> {
    account: GoogleAccount,
    store: S,
    held: Mutex<Held>,
}

/// A signed-in account's tokens. No lock is held while the store works.
///
/// It serves every one of Google's services the sign-in was for: the clients of the calendar and of
/// contacts take the same one, in an [`Arc`].
pub struct GoogleSession<S> {
    authenticator: GoogleAuthenticator,
    client: GoogleClient,
    shared: Arc<Shared<S>>,
    /// One refresh at a time: whoever waits for it shares its token.
    refreshing: Mutex<()>,
}

impl<S> fmt::Debug for GoogleSession<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GoogleSession")
            .field("account", &self.shared.account)
            .finish_non_exhaustive()
    }
}

impl<S: GoogleTokenStore> GoogleSession<S> {
    /// From a stored refresh token.
    #[must_use]
    pub fn new(
        authenticator: GoogleAuthenticator,
        client: GoogleClient,
        account: GoogleAccount,
        refresh: RefreshToken,
        store: S,
    ) -> Self {
        Self::with(authenticator, client, account, refresh, None, store)
    }

    /// Right after a sign-in, whose refresh token the caller has already saved.
    #[must_use]
    pub fn signed_in(
        authenticator: GoogleAuthenticator,
        client: GoogleClient,
        signed_in: SignedIn,
        store: S,
    ) -> Self {
        let SignedIn {
            account,
            access,
            refresh,
            ..
        } = signed_in;
        Self::with(authenticator, client, account, refresh, Some(access), store)
    }

    fn with(
        authenticator: GoogleAuthenticator,
        client: GoogleClient,
        account: GoogleAccount,
        refresh: RefreshToken,
        access: Option<AccessToken>,
        store: S,
    ) -> Self {
        Self {
            authenticator,
            client,
            shared: Arc::new(Shared {
                account,
                store,
                held: Mutex::new(Held {
                    refresh,
                    access,
                    generation: 0,
                    saved: 0,
                    saving: false,
                }),
            }),
            refreshing: Mutex::new(()),
        }
    }

    /// The account.
    #[must_use]
    pub fn account(&self) -> &GoogleAccount {
        &self.shared.account
    }

    /// An access token good for a few more minutes. Must run inside a Tokio runtime.
    ///
    /// # Errors
    ///
    /// The errors of [`GoogleAuthenticator::refresh`].
    pub async fn fresh_token(&self) -> Result<AccessToken, SignInError> {
        if let Some(access) = self.held_token().await {
            return Ok(access);
        }
        let _turn = self.refreshing.lock().await;
        // Another caller may have refreshed while this one waited.
        if let Some(access) = self.held_token().await {
            return Ok(access);
        }
        let refresh = self.shared.held.lock().await.refresh.clone();
        let fresh = self
            .authenticator
            .refresh(&self.client, &self.shared.account, &refresh)
            .await?;
        let mut held = self.shared.held.lock().await;
        if let Some(new) = fresh.refresh
            && new.expose_secret() != held.refresh.expose_secret()
        {
            held.refresh = new;
            held.generation += 1;
        }
        held.access = Some(fresh.access.clone());
        if !held.saving && held.saved != held.generation {
            held.saving = true;
            let shared = Arc::clone(&self.shared);
            tokio::spawn(async move { shared.save_newest().await });
        }
        Ok(fresh.access)
    }

    async fn held_token(&self) -> Option<AccessToken> {
        let held = self.shared.held.lock().await;
        held.access
            .as_ref()
            .filter(|access| access.is_fresh_at(SystemTime::now(), EXPIRY_MARGIN))
            .cloned()
    }

    /// Whether the newest refresh token is only in memory.
    pub async fn has_unsaved_refresh_token(&self) -> bool {
        let held = self.shared.held.lock().await;
        held.saved != held.generation
    }
}

impl<S: GoogleTokenStore> Shared<S> {
    /// Saves the newest refresh token until the store has it or a save fails.
    async fn save_newest(&self) {
        loop {
            let (token, generation) = {
                let mut held = self.held.lock().await;
                if held.saved == held.generation {
                    held.saving = false;
                    return;
                }
                (held.refresh.clone(), held.generation)
            };
            let save = self.store.save_quietly(&self.account, &token);
            let problem = match tokio::time::timeout(SAVE_TIMEOUT, save).await {
                Ok(Ok(())) => {
                    self.held.lock().await.saved = generation;
                    continue;
                }
                Ok(Err(error)) => error.to_string(),
                Err(_) => "it took too long".to_owned(),
            };
            self.held.lock().await.saving = false;
            tracing::warn!(
                problem,
                "Google's new refresh token could not be saved; the next refresh tries again"
            );
            return;
        }
    }
}

impl<S: GoogleTokenStore> AccessTokens for GoogleSession<S> {
    async fn access_token(&self) -> Result<AccessToken, TokenUnavailable> {
        self.fresh_token().await.map_err(TokenUnavailable::from)
    }

    /// One already replaced is left alone, so that several refused requests cause one refresh.
    async fn reject(&self, refused: &AccessToken) {
        let mut held = self.shared.held.lock().await;
        if held
            .access
            .as_ref()
            .is_some_and(|current| same_token(current, refused))
        {
            held.access = None;
        }
    }
}
