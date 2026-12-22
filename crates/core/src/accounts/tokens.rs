//! One account's access tokens while my-mail runs.
//!
//! A [`TokenService`] belongs to one visible account. Its refresh token is read from the keyring
//! the first time a token is asked for, and an access token is kept in memory and renewed shortly
//! before it expires (auth's [`Session`]). Concurrent callers share one load and one refresh: the
//! first does the work, the others wait for its result. A refresh token Microsoft rotates is
//! saved quietly (a locked keyring is not asked to unlock in the background; the session keeps the
//! new token in memory and saves it at the next refresh).
//!
//! When the refresh token no longer works (`invalid_grant` and its kin), or the keyring has none
//! for the account, the service marks the account "needs sign-in again", tells the account manager
//! once (which tells the interface), and from then on answers at once without asking Microsoft
//! again, until a new sign-in replaces the service. Tokens never leave this module in an event or
//! a log.

use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, MutexGuard, PoisonError};

use my_mail_auth::{
    AccessToken, AccountIdentity, AuthError, AuthErrorKind, Authenticator, CredentialStoreError,
    RefreshToken, RefreshTokenStore, Session, SignInRegistration, SignedIn,
};
use my_mail_graph::{AccessTokens, TokenProblem, TokenUnavailable};
use my_mail_model::AccountId;
use tokio::sync::{Mutex, OnceCell, mpsc, watch};

use super::ports::Vault;
use crate::mail::Mailbox;

/// Why no access token could be had.
#[derive(Debug, thiserror::Error)]
pub(crate) enum TokenError {
    /// The account must sign in again in the browser; the interface was told.
    #[error("the account has to sign in again")]
    SignInAgain,
    /// The keyring could not be read (locked, missing, failing); nothing was marked.
    #[error("the keyring could not be read")]
    Keyring(#[source] CredentialStoreError),
    /// Microsoft could not be asked, or refused for another reason (offline, throttled, …).
    #[error("no access token")]
    Auth(#[source] AuthError),
    /// The account was removed, or signed in anew; this service is retired. The account's
    /// current service, if it has one, is asked for again ([`Shared::tokens`]).
    #[error("the account was removed or signed in anew")]
    Retired,
}

/// Saves the refresh tokens a session rotates, unless the service was retired meanwhile: a
/// removed account must not get its keyring entry back from a refresh that was still running.
/// Saves hold the manager's keyring lock, so they never interleave with a removal or a sign-in.
pub(crate) struct SessionVault<V> {
    vault: Arc<V>,
    writes: Arc<Mutex<()>>,
    alive: Arc<AtomicBool>,
}

impl<V: Vault> RefreshTokenStore for SessionVault<V> {
    async fn save_quietly(
        &self,
        account: &AccountIdentity,
        token: &RefreshToken,
    ) -> Result<(), CredentialStoreError> {
        let _writes = self.writes.lock().await;
        if !self.alive.load(Ordering::SeqCst) {
            return Ok(());
        }
        self.vault.save_quietly(account, token).await
    }
}

/// What every token service of the manager shares.
pub(crate) struct Shared<V> {
    pub(crate) authenticator: Authenticator,
    pub(crate) vault: Arc<V>,
    /// The manager's keyring lock (see [`SessionVault`]).
    pub(crate) writes: Arc<Mutex<()>>,
    /// Where "needs sign-in again" is reported, by account.
    pub(crate) needs_sign_in: mpsc::UnboundedSender<AccountId>,
    /// The token service of every visible account; the manager keeps it current.
    pub(crate) services: std::sync::Mutex<HashMap<AccountId, TokenService<V>>>,
    /// The same, published for those who follow it (the mail hub runs a sync engine for each).
    mailboxes: watch::Sender<Mailboxes<TokenService<V>>>,
}

/// The mailbox of every visible account: whose it is, and what gives it access tokens.
pub(crate) type Mailboxes<M> = Vec<(AccountId, M)>;

impl<V> Shared<V> {
    /// What the manager and its token services share.
    pub(crate) fn new(
        authenticator: Authenticator,
        vault: Arc<V>,
        writes: Arc<Mutex<()>>,
        needs_sign_in: mpsc::UnboundedSender<AccountId>,
    ) -> Self {
        Self {
            authenticator,
            vault,
            writes,
            needs_sign_in,
            services: std::sync::Mutex::new(HashMap::new()),
            mailboxes: watch::Sender::new(Vec::new()),
        }
    }

    /// Follows the visible accounts and their token services: a new account, a removed one, one
    /// brought back and one signed in again (a new service) all show here.
    pub(crate) fn mailboxes(&self) -> watch::Receiver<Mailboxes<TokenService<V>>> {
        self.mailboxes.subscribe()
    }

    /// Publishes the token services after the manager changed them.
    pub(crate) fn publish_mailboxes(&self) {
        let mut now: Mailboxes<TokenService<V>> = self
            .services()
            .iter()
            .map(|(id, service)| (*id, service.clone()))
            .collect();
        now.sort_by_key(|(id, _)| *id);
        self.mailboxes.send_if_modified(|told| {
            let same = told.len() == now.len()
                && told
                    .iter()
                    .zip(&now)
                    .all(|((a, old), (b, new))| a == b && old.is_same(new));
            if !same {
                *told = now;
            }
            !same
        });
    }

    /// The token services, for the manager to change. Held only for a moment, never across an
    /// `await`.
    pub(crate) fn services(&self) -> MutexGuard<'_, HashMap<AccountId, TokenService<V>>> {
        // A panic while the map was held cannot leave it half-changed: every change is one call.
        self.services.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The token service of a visible account: where everything that calls Microsoft Graph gets
    /// its access tokens.
    pub(crate) fn tokens(&self, account: AccountId) -> Option<TokenService<V>> {
        self.services().get(&account).cloned()
    }
}

struct Inner<V> {
    account: AccountId,
    identity: AccountIdentity,
    registration: SignInRegistration,
    shared: Arc<Shared<V>>,
    alive: Arc<AtomicBool>,
    needs_sign_in: AtomicBool,
    /// What a claims challenge of Microsoft Graph asks the next sign-in for.
    claims: std::sync::Mutex<Option<String>>,
    session: OnceCell<Session<SessionVault<V>>>,
}

/// One account's tokens. Cheap to clone; clones share everything.
pub(crate) struct TokenService<V> {
    inner: Arc<Inner<V>>,
}

impl<V> Clone for TokenService<V> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<V> fmt::Debug for TokenService<V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokenService")
            .field("account", &self.inner.account)
            .field(
                "needs_sign_in",
                &self.inner.needs_sign_in.load(Ordering::SeqCst),
            )
            .finish_non_exhaustive()
    }
}

impl<V> TokenService<V> {
    /// Whether both are the same service (clones of one).
    pub(crate) fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl<V: Vault> TokenService<V> {
    /// A service whose refresh token is read from the keyring when first needed.
    pub(crate) fn stored(
        account: AccountId,
        identity: AccountIdentity,
        registration: SignInRegistration,
        shared: Arc<Shared<V>>,
    ) -> Self {
        Self::with_session(account, identity, registration, shared, None)
    }

    /// A service right after a sign-in whose refresh token was saved: it starts with the sign-in's
    /// access token.
    pub(crate) fn signed_in(
        account: AccountId,
        signed_in: SignedIn,
        shared: Arc<Shared<V>>,
    ) -> Self {
        let identity = signed_in.account.clone();
        let registration = signed_in.registration.clone();
        let alive = Arc::new(AtomicBool::new(true));
        let session = Session::signed_in(
            shared.authenticator.clone(),
            signed_in,
            SessionVault {
                vault: Arc::clone(&shared.vault),
                writes: Arc::clone(&shared.writes),
                alive: Arc::clone(&alive),
            },
        );
        Self::build(
            account,
            identity,
            registration,
            shared,
            alive,
            Some(session),
        )
    }

    fn with_session(
        account: AccountId,
        identity: AccountIdentity,
        registration: SignInRegistration,
        shared: Arc<Shared<V>>,
        session: Option<Session<SessionVault<V>>>,
    ) -> Self {
        let alive = Arc::new(AtomicBool::new(true));
        Self::build(account, identity, registration, shared, alive, session)
    }

    fn build(
        account: AccountId,
        identity: AccountIdentity,
        registration: SignInRegistration,
        shared: Arc<Shared<V>>,
        alive: Arc<AtomicBool>,
        session: Option<Session<SessionVault<V>>>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                account,
                identity,
                registration,
                shared,
                alive,
                needs_sign_in: AtomicBool::new(false),
                claims: std::sync::Mutex::new(None),
                session: OnceCell::new_with(session),
            }),
        }
    }

    /// Whether the account has to sign in again.
    pub(crate) fn needs_sign_in(&self) -> bool {
        self.inner.needs_sign_in.load(Ordering::SeqCst)
    }

    /// Microsoft Graph refused the account's sign-in: the account has to sign in again, and the
    /// interface is told. `claims` is what a claims challenge asked for; the next sign-in repeats
    /// it ([`TokenService::claims`]).
    pub(crate) fn refused(&self, claims: Option<String>) {
        if claims.is_some() {
            *self.lock_claims() = claims;
        }
        self.mark_needs_sign_in();
    }

    /// What the account's next sign-in has to ask for, after a claims challenge.
    pub(crate) fn claims(&self) -> Option<String> {
        self.lock_claims().clone()
    }

    fn lock_claims(&self) -> MutexGuard<'_, Option<String>> {
        // Every change is one assignment: a panic cannot leave half of one.
        self.inner
            .claims
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Retires the service: the account was removed or signed in anew. Callers get
    /// [`TokenError::Retired`], and a refresh still running does not save its token. Retiring
    /// under the keyring lock (`Shared::writes`) means no quiet save of this service writes the
    /// keyring after the lock is let go.
    pub(crate) fn retire(&self) {
        self.inner.alive.store(false, Ordering::SeqCst);
    }

    /// Whether the service still works (it was not retired).
    pub(crate) fn is_alive(&self) -> bool {
        self.inner.alive.load(Ordering::SeqCst)
    }

    /// An access token good for at least auth's expiry margin.
    pub(crate) async fn access_token(&self) -> Result<AccessToken, TokenError> {
        if !self.inner.alive.load(Ordering::SeqCst) {
            return Err(TokenError::Retired);
        }
        if self.needs_sign_in() {
            return Err(TokenError::SignInAgain);
        }
        let session = self
            .inner
            .session
            .get_or_try_init(|| self.load_session())
            .await?;
        match session.access_token().await {
            Ok(token) => Ok(token),
            Err(error)
                if error.kind() == AuthErrorKind::SignInAgain
                    || matches!(error, AuthError::AccountMismatch) =>
            {
                // Kind and code only: Microsoft's text can name the account.
                tracing::debug!(
                    kind = ?error.kind(),
                    code = ?error.code(),
                    "the account's refresh token was refused"
                );
                self.mark_needs_sign_in();
                Err(TokenError::SignInAgain)
            }
            Err(error) => Err(TokenError::Auth(error)),
        }
    }

    /// Forgets an access token Microsoft Graph refused, so the next request refreshes.
    pub(crate) async fn reject(&self, refused: &AccessToken) {
        if let Some(session) = self.inner.session.get() {
            session.reject(refused).await;
        }
    }

    async fn load_session(&self) -> Result<Session<SessionVault<V>>, TokenError> {
        let refresh = match self.inner.shared.vault.load(&self.inner.identity.id).await {
            Ok(Some(refresh)) => refresh,
            Ok(None) | Err(CredentialStoreError::Corrupt) => {
                tracing::debug!("the keyring has no usable sign-in for the account");
                self.mark_needs_sign_in();
                return Err(TokenError::SignInAgain);
            }
            Err(error) => return Err(TokenError::Keyring(error)),
        };
        Ok(Session::new(
            self.inner.shared.authenticator.clone(),
            self.inner.registration.clone(),
            self.inner.identity.clone(),
            refresh,
            SessionVault {
                vault: Arc::clone(&self.inner.shared.vault),
                writes: Arc::clone(&self.inner.shared.writes),
                alive: Arc::clone(&self.inner.alive),
            },
        ))
    }

    fn mark_needs_sign_in(&self) {
        if !self.inner.needs_sign_in.swap(true, Ordering::SeqCst)
            && self.inner.alive.load(Ordering::SeqCst)
        {
            // The manager may have stopped (shutdown); then nobody needs to hear it.
            let _ = self.inner.shared.needs_sign_in.send(self.inner.account);
        }
    }
}

/// Where the account's Microsoft Graph client gets its access tokens.
impl<V: Vault> AccessTokens for TokenService<V> {
    async fn access_token(&self) -> Result<AccessToken, TokenUnavailable> {
        let error = match TokenService::access_token(self).await {
            Ok(token) => return Ok(token),
            Err(error) => error,
        };
        let problem = match &error {
            TokenError::SignInAgain => TokenProblem::SignInAgain,
            // The account was removed or is being signed in anew: whoever asks is stopped, or
            // replaced with the new service, any moment. Until then there is no answer to give:
            // an error would only show the user a problem that is not one.
            TokenError::Retired => return std::future::pending().await,
            TokenError::Keyring(CredentialStoreError::Locked | CredentialStoreError::Dismissed) => {
                TokenProblem::KeyringLocked
            }
            TokenError::Auth(error) if error.kind() == AuthErrorKind::Offline => {
                TokenProblem::Offline
            }
            TokenError::Keyring(_) | TokenError::Auth(_) => TokenProblem::Other,
        };
        Err(TokenUnavailable::new(problem, error))
    }

    async fn reject(&self, refused: &AccessToken) {
        TokenService::reject(self, refused).await;
    }
}

impl<V: Vault> Mailbox for TokenService<V> {
    fn is_same(&self, other: &Self) -> bool {
        TokenService::is_same(self, other)
    }

    fn refused(&self, claims: Option<String>) {
        TokenService::refused(self, claims);
    }
}
