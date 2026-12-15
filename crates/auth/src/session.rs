//! One signed-in account's tokens while my-mail runs: the access token in memory, refreshed a
//! little before it expires, and every new refresh token saved to the credential store in the
//! background.
//!
//! # A request Microsoft Graph refuses
//!
//! An access token can stop working before its time: the user changed their password, an
//! administrator revoked the sessions, continuous access evaluation ended it, or the computer's
//! clock is wrong. Microsoft Graph then answers `401 Unauthorized`. Every caller (the Graph
//! client) follows the same contract:
//!
//! 1. take a token with [`Session::access_token`] and send the request;
//! 2. on `401`, call [`Session::reject`] with that token, take a new one with
//!    [`Session::access_token`] (which now refreshes) and send the request **once** more;
//! 3. if that is refused too, report the error. Never loop: a second `401` with a token that is
//!    minutes old is not a stale token, and refreshing again would not help.
//!
//! A [`AuthError::SignInAgain`] from step 2 means the refresh token itself is no longer accepted:
//! the account needs a new sign-in in the browser.

use std::fmt;
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use tokio::sync::Mutex;

use crate::AuthError;
use crate::ids::{AccountIdentity, SignInRegistration};
use crate::keyring::{CredentialStore, CredentialStoreError};
use crate::secret::{AccessToken, RefreshToken};
use crate::sign_in::{Authenticator, SignedIn};

/// How long before its expiry an access token is replaced: five minutes, as Microsoft's own
/// libraries do, so a request never starts with a token that expires on the way and small clock
/// differences do not matter.
pub const EXPIRY_MARGIN: Duration = Duration::from_mins(5);

/// How long one background save of a refresh token may take. The save never asks the user
/// anything, so a keyring that takes longer is stuck; the token stays unsaved and the next refresh
/// tries again.
const SAVE_TIMEOUT: Duration = Duration::from_secs(30);

/// Where a [`Session`] keeps the refresh token Microsoft rotates. [`CredentialStore`] in the app.
pub trait RefreshTokenStore: Send + Sync + 'static {
    /// Stores (or replaces) the account's refresh token **without asking the user anything**: it
    /// runs in the background, where a question (such as the keyring's unlock prompt) would pop up
    /// out of nowhere. A locked store answers [`CredentialStoreError::Locked`]; the session keeps
    /// the token in memory and tries again at its next refresh.
    fn save_quietly(
        &self,
        account: &AccountIdentity,
        token: &RefreshToken,
    ) -> impl Future<Output = Result<(), CredentialStoreError>> + Send;
}

impl RefreshTokenStore for CredentialStore {
    fn save_quietly(
        &self,
        account: &AccountIdentity,
        token: &RefreshToken,
    ) -> impl Future<Output = Result<(), CredentialStoreError>> + Send {
        CredentialStore::save_if_unlocked(self, account, token)
    }
}

/// The tokens in memory.
struct Tokens {
    refresh: RefreshToken,
    access: Option<AccessToken>,
    /// Counts the refresh tokens held: it grows by one each time Microsoft rotates it.
    generation: u64,
    /// The newest generation known to be in the store.
    saved: u64,
    /// A background save is running; it saves the newest generation before it ends.
    saving: bool,
}

/// What the session and its background saves share.
struct Shared<S> {
    account: AccountIdentity,
    store: S,
    tokens: Mutex<Tokens>,
}

/// A signed-in account's tokens.
///
/// Its locks are never held while the credential store works: a slow or stuck keyring delays
/// nothing but the save itself.
pub struct Session<S> {
    authenticator: Authenticator,
    registration: SignInRegistration,
    shared: Arc<Shared<S>>,
    /// One refresh at a time: concurrent callers wait for it and share its token.
    refreshing: Mutex<()>,
}

impl<S> fmt::Debug for Session<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session")
            .field("account", &self.shared.account.id)
            .field("registration", &self.registration)
            .finish_non_exhaustive()
    }
}

impl<S: RefreshTokenStore> Session<S> {
    /// A session from a stored refresh token (my-mail starting with an account already added).
    /// The first [`Session::access_token`] refreshes.
    #[must_use]
    pub fn new(
        authenticator: Authenticator,
        registration: SignInRegistration,
        account: AccountIdentity,
        refresh: RefreshToken,
        store: S,
    ) -> Self {
        Self::with_tokens(authenticator, registration, account, refresh, None, store)
    }

    /// A session right after a sign-in, whose refresh token the caller has already saved (with
    /// [`CredentialStore::save`], which may ask to unlock the keyring: the user is there).
    #[must_use]
    pub fn signed_in(authenticator: Authenticator, signed_in: SignedIn, store: S) -> Self {
        Self::with_tokens(
            authenticator,
            signed_in.registration,
            signed_in.account,
            signed_in.tokens.refresh,
            Some(signed_in.tokens.access),
            store,
        )
    }

    fn with_tokens(
        authenticator: Authenticator,
        registration: SignInRegistration,
        account: AccountIdentity,
        refresh: RefreshToken,
        access: Option<AccessToken>,
        store: S,
    ) -> Self {
        Self {
            authenticator,
            registration,
            shared: Arc::new(Shared {
                account,
                store,
                tokens: Mutex::new(Tokens {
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
    pub fn account(&self) -> &AccountIdentity {
        &self.shared.account
    }

    /// The registration the account uses.
    #[must_use]
    pub fn registration(&self) -> &SignInRegistration {
        &self.registration
    }

    /// An access token good for at least [`EXPIRY_MARGIN`] more by the wall clock. The one in
    /// memory while it is, otherwise a new one from the refresh token. Concurrent callers wait for
    /// one refresh and share its token. Must run inside a Tokio runtime.
    ///
    /// A new refresh token is saved to the store in the background, without asking the user
    /// anything ([`RefreshTokenStore::save_quietly`]); the access token is returned without
    /// waiting for it. If the save fails (the keyring is locked, or stuck), the new refresh token
    /// stays in memory and is saved at the next refresh. Microsoft does not revoke a refresh token
    /// when it issues a new one, so the stored one keeps working meanwhile. The failure is logged.
    ///
    /// When Microsoft Graph refuses the token, follow the contract in the [module
    /// documentation](self): [`Session::reject`], then this once more.
    ///
    /// # Errors
    ///
    /// The errors of [`Authenticator::refresh`]; [`AuthError::SignInAgain`] means the user has
    /// to sign in again in the browser.
    pub async fn access_token(&self) -> Result<AccessToken, AuthError> {
        if let Some(access) = self.fresh_access().await {
            return Ok(access);
        }
        let _refreshing = self.refreshing.lock().await;
        // Another caller may have refreshed while this one waited.
        if let Some(access) = self.fresh_access().await {
            return Ok(access);
        }
        let refresh = self.shared.tokens.lock().await.refresh.clone();
        let fresh = self
            .authenticator
            .refresh(&self.registration, &self.shared.account.id, &refresh)
            .await?;
        let mut tokens = self.shared.tokens.lock().await;
        if fresh.refresh.expose_secret() != tokens.refresh.expose_secret() {
            tokens.refresh = fresh.refresh;
            tokens.generation += 1;
        }
        tokens.access = Some(fresh.access.clone());
        Shared::save_in_background(&self.shared, &mut tokens);
        Ok(fresh.access)
    }

    async fn fresh_access(&self) -> Option<AccessToken> {
        let tokens = self.shared.tokens.lock().await;
        tokens
            .access
            .as_ref()
            .filter(|access| access.is_fresh_at(SystemTime::now(), EXPIRY_MARGIN))
            .cloned()
    }

    /// Forgets an access token Microsoft Graph refused (`401`), so the next
    /// [`Session::access_token`] refreshes. A token already replaced by another task is left
    /// alone, so several requests refused at once cause one refresh, not one each.
    pub async fn reject(&self, refused: &AccessToken) {
        let mut tokens = self.shared.tokens.lock().await;
        if tokens
            .access
            .as_ref()
            .is_some_and(|current| current.same_token(refused))
        {
            tokens.access = None;
        }
    }

    /// Whether the newest refresh token is only in memory: its save is still running, or failed
    /// and waits for the next refresh.
    pub async fn has_unsaved_refresh_token(&self) -> bool {
        let tokens = self.shared.tokens.lock().await;
        tokens.saved != tokens.generation
    }
}

impl<S: RefreshTokenStore> Shared<S> {
    /// Starts saving the newest refresh token unless it is saved or a save is running (which
    /// saves the newest before it ends).
    fn save_in_background(shared: &Arc<Self>, tokens: &mut Tokens) {
        if tokens.saving || tokens.saved == tokens.generation {
            return;
        }
        tokens.saving = true;
        let shared = Arc::clone(shared);
        tokio::spawn(async move { shared.save_newest().await });
    }

    /// Saves the newest refresh token until the store holds it or a save fails.
    async fn save_newest(&self) {
        loop {
            let (token, generation) = {
                let mut tokens = self.tokens.lock().await;
                if tokens.saved == tokens.generation {
                    tokens.saving = false;
                    return;
                }
                (tokens.refresh.clone(), tokens.generation)
            };
            let result =
                tokio::time::timeout(SAVE_TIMEOUT, self.store.save_quietly(&self.account, &token))
                    .await;
            let mut tokens = self.tokens.lock().await;
            match result {
                Ok(Ok(())) => {
                    tokens.saved = tokens.saved.max(generation);
                }
                Ok(Err(error)) => {
                    tokens.saving = false;
                    tracing::warn!(
                        %error,
                        "the new refresh token could not be saved; the stored one stays valid \
                         and the next refresh tries again"
                    );
                    return;
                }
                Err(_) => {
                    tokens.saving = false;
                    tracing::warn!(
                        timeout_s = SAVE_TIMEOUT.as_secs(),
                        "saving the new refresh token took too long; the next refresh tries again"
                    );
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use my_mail_model::{IdentityKey, ObjectId, TenantId};

    use super::*;
    use crate::sign_in::AuthConfig;

    /// A store whose saves never finish, counting how often one starts.
    #[derive(Default)]
    struct Stuck {
        started: AtomicUsize,
    }

    impl RefreshTokenStore for Stuck {
        fn save_quietly(
            &self,
            _: &AccountIdentity,
            _: &RefreshToken,
        ) -> impl Future<Output = Result<(), CredentialStoreError>> + Send {
            self.started.fetch_add(1, Ordering::SeqCst);
            std::future::pending()
        }
    }

    fn session<S: RefreshTokenStore>(store: S) -> Session<S> {
        Session::new(
            Authenticator::new(&AuthConfig::default()).unwrap(),
            SignInRegistration::ours(),
            AccountIdentity {
                id: IdentityKey {
                    tenant_id: TenantId::PERSONAL_ACCOUNTS,
                    object_id: ObjectId::from_bytes([1; 16]).unwrap(),
                },
                username: None,
                display_name: None,
            },
            RefreshToken::new("rt-0".to_owned()),
            store,
        )
    }

    /// Puts a new refresh token in memory as a refresh would, and starts its save.
    async fn rotate(session: &Session<impl RefreshTokenStore>, token: &str) {
        let mut tokens = session.shared.tokens.lock().await;
        tokens.refresh = RefreshToken::new(token.to_owned());
        tokens.generation += 1;
        Shared::save_in_background(&session.shared, &mut tokens);
    }

    #[tokio::test(start_paused = true)]
    async fn a_stuck_save_times_out_and_the_next_refresh_tries_again() {
        let session = session(Stuck::default());
        rotate(&session, "rt-1").await;
        tokio::task::yield_now().await;
        assert_eq!(session.shared.store.started.load(Ordering::SeqCst), 1);
        assert!(session.shared.tokens.lock().await.saving);
        // Another rotation while the save hangs starts no second save.
        rotate(&session, "rt-2").await;
        tokio::task::yield_now().await;
        assert_eq!(session.shared.store.started.load(Ordering::SeqCst), 1);
        assert!(session.has_unsaved_refresh_token().await);

        tokio::time::sleep(SAVE_TIMEOUT + Duration::from_secs(1)).await;
        assert!(!session.shared.tokens.lock().await.saving);
        assert!(session.has_unsaved_refresh_token().await);

        // The next refresh starts a new save.
        rotate(&session, "rt-3").await;
        tokio::task::yield_now().await;
        assert_eq!(session.shared.store.started.load(Ordering::SeqCst), 2);
    }

    /// A store that saves at once and records what it saved.
    #[derive(Default)]
    struct Recording {
        saved: std::sync::Mutex<Vec<String>>,
    }

    impl RefreshTokenStore for Recording {
        fn save_quietly(
            &self,
            _: &AccountIdentity,
            token: &RefreshToken,
        ) -> impl Future<Output = Result<(), CredentialStoreError>> + Send {
            self.saved
                .lock()
                .unwrap()
                .push(token.expose_secret().to_owned());
            std::future::ready(Ok(()))
        }
    }

    #[tokio::test]
    async fn a_rotation_during_a_save_is_saved_by_the_same_task() {
        let session = session(Recording::default());
        {
            // Two rotations before the save task runs: it saves the newest once, then stops.
            let mut tokens = session.shared.tokens.lock().await;
            tokens.refresh = RefreshToken::new("rt-1".to_owned());
            tokens.generation += 1;
            Shared::save_in_background(&session.shared, &mut tokens);
            tokens.refresh = RefreshToken::new("rt-2".to_owned());
            tokens.generation += 1;
            Shared::save_in_background(&session.shared, &mut tokens);
        }
        while session.has_unsaved_refresh_token().await {
            tokio::task::yield_now().await;
        }
        assert_eq!(*session.shared.store.saved.lock().unwrap(), ["rt-2"]);
        assert!(!session.shared.tokens.lock().await.saving);
        // Nothing new: no save starts.
        {
            let mut tokens = session.shared.tokens.lock().await;
            Shared::save_in_background(&session.shared, &mut tokens);
            assert!(!tokens.saving);
        }
    }
}
