//! One account's access tokens while my-mail runs.
//!
//! A [`TokenService`] belongs to one visible account. Its refresh token is read from the keyring
//! the first time a token is asked for, without asking the user anything (a locked keyring is an error, and the
//! account manager is told how the keyring was found), and an access token is kept in memory and renewed shortly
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
use std::sync::{Arc, MutexGuard, OnceLock, PoisonError};

use my_mail_auth::{
    AccessToken, AccountIdentity, AccountSecret, AuthError, AuthErrorKind, Authenticator,
    CredentialStoreError, GoogleClientSecret, RefreshToken, RefreshTokenStore, Session,
    SignInRegistration, SignedIn,
};
use my_mail_dav::{Dav, DavError, Finder, Limits as DavLimits, Service};
use my_mail_discover::Discoverer;
use my_mail_gmail::sign_in::{
    GoogleAccount, GoogleAuthenticator, GoogleClient, GoogleSession, GoogleTokenStore,
    SignInConfig, SignInError, SignInErrorKind, SignedIn as GoogleSignedIn,
};
use my_mail_gmail::{
    AccessTokens as GoogleTokens, GmailConfig, TokenProblem as GoogleTokenProblem,
    TokenUnavailable as GoogleUnavailable,
};
use my_mail_google::ServiceConfig;
use my_mail_graph::{AccessTokens, TokenProblem, TokenUnavailable};
use my_mail_imap::{CredentialProblem, CredentialUnavailable, Credentials, ImapServer, Security};
use my_mail_model::{AccountId, Capabilities, DavServer, EmailAddress, Identity, MailServer};
use my_mail_net::{Credential, Host, Reach, TlsClient};
use my_mail_provider::gmail::AnyTokens;
use my_mail_provider::imap::AnyCredentials;
use my_mail_provider::post::Post;
use secrecy::{ExposeSecret as _, SecretString};
use std::time::Duration;

use tokio::sync::{Mutex, OnceCell, mpsc, watch};

use super::beside::BesideKind;
use super::manager::beside::service_of;
use super::ports::Vault;
use crate::calendar::clients::{CalendarsAt, NoCalendars};
use crate::calendar::places::Places;
use crate::contacts::clients::{ContactsAt, NoContacts};
use crate::mail::{At, Beside, Mailbox};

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
    /// Google could not be asked, or refused for another reason.
    #[error("no access token from Google")]
    Google(#[source] SignInError),
    /// The account was removed, or signed in anew; this service is retired. The account's
    /// current service, if it has one, is asked for again ([`Shared::tokens`]).
    #[error("the account was removed or signed in anew")]
    Retired,
    /// The user has to allow this in the browser (again); everything else of the account goes on.
    #[error("the account doesn't allow this")]
    NotAllowed,
    /// It was asked for a token and has a password, or the other way round.
    #[error("the account signs in in another way")]
    OtherWay,
}

/// What the token services tell the account manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Told {
    /// The account has to sign in again.
    NeedsSignIn(AccountId),
    /// The keyring's entry shows a change of the servers that did not end.
    Unsettled(AccountId),
    /// Microsoft no longer gives the account what it was allowed beside its mail.
    FurtherRefused(AccountId),
    /// The same for old mail alone ([`TokenService::imap_token`]).
    OldMailRefused(AccountId),
    /// The account's mail is stored as it is at the server.
    UpToDate(AccountId),
    /// How the keyring was when a refresh token was read.
    Keyring(Seen),
}

/// How the keyring was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Seen {
    /// Its secrets can be read.
    Open,
    /// It is locked.
    Locked,
    /// There is none.
    Missing,
}

impl Seen {
    /// What an answer of the keyring says about it; `None` for a failure that says nothing.
    pub(crate) fn of<T>(result: &Result<T, CredentialStoreError>) -> Option<Self> {
        match result {
            Ok(_) => Some(Self::Open),
            Err(error) => Self::of_error(error),
        }
    }

    /// What a failure of the keyring says about it.
    pub(crate) const fn of_error(error: &CredentialStoreError) -> Option<Self> {
        match error {
            CredentialStoreError::Corrupt | CredentialStoreError::TooNew => Some(Self::Open),
            CredentialStoreError::Locked | CredentialStoreError::Dismissed => Some(Self::Locked),
            CredentialStoreError::Unavailable(_) => Some(Self::Missing),
            // It failed, or in a way that is new here.
            _ => None,
        }
    }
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

/// How Google is reached.
#[derive(Clone)]
pub(crate) struct Google {
    pub(crate) authenticator: GoogleAuthenticator,
    pub(crate) gmail: GmailConfig,
    pub(crate) calendar: ServiceConfig,
    pub(crate) contacts: ServiceConfig,
}

impl Google {
    pub(crate) fn new() -> Result<Self, SignInError> {
        Ok(Self {
            authenticator: GoogleAuthenticator::new(SignInConfig::default())?,
            gmail: GmailConfig::default(),
            calendar: ServiceConfig::calendar(),
            contacts: ServiceConfig::contacts(),
        })
    }
}

/// How servers of calendars and contacts are found and reached.
#[derive(Debug, Clone)]
pub(crate) struct Davs {
    pub(crate) finder: Finder,
    /// The tests' own network.
    #[cfg(any(test, feature = "test-endpoints"))]
    pub(crate) network: Option<my_mail_dav::TestNetwork>,
    /// How long after a try that nobody answered the next one comes. It grows from there.
    pub(crate) first_pause: Duration,
}

impl Davs {
    /// After a try that nobody answered.
    #[cfg(any(not(test), feature = "test-endpoints"))]
    pub(super) const FIRST_PAUSE: Duration = Duration::from_secs(30);

    #[cfg(not(test))]
    pub(crate) async fn load() -> Result<Self, DavError> {
        let finder = Finder::load().await?;
        Ok(Self {
            finder,
            #[cfg(feature = "test-endpoints")]
            network: None,
            first_pause: Self::FIRST_PAUSE,
        })
    }

    /// In a test nothing is reached that the test didn't put up.
    #[cfg(test)]
    pub(crate) fn load() -> std::future::Ready<Result<Self, DavError>> {
        std::future::ready(Err(DavError::NoClient))
    }

    /// A client for one service. Nothing is asked yet.
    pub(crate) async fn client(
        &self,
        service: Service,
        credential: Credential,
        limits: DavLimits,
    ) -> Result<Dav, DavError> {
        #[cfg(any(test, feature = "test-endpoints"))]
        if let Some(network) = self.network.clone() {
            return Dav::for_tests(network, service, credential, limits).await;
        }
        Dav::new(service, credential, limits).await
    }
}

/// [`SessionVault`] for a sign-in at Google: its client is kept beside its token.
pub(crate) struct GoogleVault<V> {
    vault: Arc<V>,
    writes: Arc<Mutex<()>>,
    alive: Arc<AtomicBool>,
    identity: Identity,
    client: GoogleClientSecret,
}

impl<V: Vault> GoogleTokenStore for GoogleVault<V> {
    type Error = CredentialStoreError;

    async fn save_quietly(
        &self,
        _: &GoogleAccount,
        token: &RefreshToken,
    ) -> Result<(), CredentialStoreError> {
        let _writes = self.writes.lock().await;
        if !self.alive.load(Ordering::SeqCst) {
            return Ok(());
        }
        let mut secret = AccountSecret::of_refresh_token(token.clone());
        secret.google_client = Some(self.client.clone());
        self.vault
            .save_secret_quietly(&self.identity, &secret)
            .await
    }
}

/// What every token service of the manager shares.
pub(crate) struct Shared<V> {
    pub(crate) authenticator: Authenticator,
    pub(crate) vault: Arc<V>,
    /// What finds and checks mail servers, made when the first account is added by its address.
    pub(crate) discoverer: OnceCell<Discoverer>,
    /// What finds the calendars and contacts beside a mail server, made when they are first looked for.
    pub(crate) davs: OnceCell<Davs>,
    /// How mail servers are talked to safely, made when the first account at one is there.
    pub(crate) tls: OnceCell<TlsClient>,
    /// How Google is reached, made when it is first needed ([`Shared::google`]).
    pub(crate) google: OnceLock<Google>,
    /// Where Gmail's mail server is in a test.
    #[cfg(test)]
    pub(crate) gmail_imap: OnceLock<ImapServer>,
    /// Outlook's mail server, when it isn't the usual one.
    pub(crate) outlook: OnceLock<ImapServer>,
    /// How long an account's work may take to end before its servers are changed, when it isn't the usual time.
    pub(crate) work_ends_within: OnceCell<Duration>,
    /// How long an account goes on with its work before its change to the user's own client is tried again, when it isn't the usual time.
    pub(crate) between_tries: OnceCell<Duration>,
    /// Where the accounts' calendars are, for changing that while nobody works with them.
    pub(crate) places: Places,
    /// The same of their contacts, which can be at another server.
    pub(crate) address_books: Places,
    /// What the accounts at Microsoft were allowed beside what all of them are ([`Shared::further`]).
    pub(super) further: std::sync::Mutex<HashMap<AccountId, Vec<String>>>,
    /// The manager's keyring lock (see [`SessionVault`]).
    pub(crate) writes: Arc<Mutex<()>>,
    /// Where the manager hears what the services found out.
    pub(crate) told: mpsc::UnboundedSender<Told>,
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
        told: mpsc::UnboundedSender<Told>,
    ) -> Self {
        Self {
            authenticator,
            vault,
            discoverer: OnceCell::new(),
            davs: OnceCell::new(),
            tls: OnceCell::new(),
            google: OnceLock::new(),
            #[cfg(test)]
            gmail_imap: OnceLock::new(),
            outlook: OnceLock::new(),
            work_ends_within: OnceCell::new(),
            between_tries: OnceCell::new(),
            places: Places::default(),
            address_books: Places::default(),
            further: std::sync::Mutex::new(HashMap::new()),
            writes,
            told,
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

    /// Has everybody who follows the accounts read them again: the services are the same, but the accounts are called something else.
    pub(crate) fn accounts_renamed(&self) {
        self.mailboxes.send_modify(|_| {});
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
    shared: Arc<Shared<V>>,
    alive: Arc<AtomicBool>,
    needs_sign_in: AtomicBool,
    /// Microsoft no longer gives what the account was allowed beside its mail.
    further_refused: AtomicBool,
    /// Microsoft no longer lets it bring in old mail.
    old_mail_refused: AtomicBool,
    /// What a claims challenge of Microsoft Graph asks the next sign-in for.
    claims: std::sync::Mutex<Option<String>>,
    way: Way<V>,
    /// Dropped with the last clone ([`TokenService::gone`]).
    life: watch::Sender<()>,
}

/// What the account signs in with.
enum Way<V> {
    /// The browser gave a refresh token.
    Browser {
        identity: AccountIdentity,
        registration: SignInRegistration,
        session: OnceCell<Session<SessionVault<V>>>,
    },
    /// A password at a mail server.
    Password {
        identity: Identity,
        /// `None` when the database can't say where the server is, or how to reach one safely is not known.
        server: Option<Box<Reached>>,
        secret: OnceCell<AccountSecret>,
    },
    /// A sign-in at Google with the user's own client.
    Google {
        identity: Identity,
        session: OnceCell<GoogleSession<GoogleVault<V>>>,
    },
    /// Nothing for now: the account's servers are being changed, and nobody may speak for it meanwhile.
    Paused {
        /// What the account signed in with, for when it goes on as it was.
        secret: Option<AccountSecret>,
    },
}

/// How an account's mail server is reached.
#[derive(Debug, Clone)]
pub(crate) struct Reached {
    pub(crate) server: ImapServer,
    pub(crate) tls: TlsClient,
    /// The same as it is kept: the password for it goes to no other.
    pub(crate) kept: MailServer,
    /// Where its mails leave.
    pub(crate) outgoing: my_mail_smtp::Server,
    /// The same as it is kept: the password for sending goes to no other.
    pub(crate) outgoing_kept: MailServer,
    /// What it could do when it was asked last.
    pub(crate) can: Capabilities,
}

/// What one account signs in with, and whether that still works. Cheap to clone; clones share everything.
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
    pub(crate) async fn signed_in(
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
        let session = session.with_further(shared.further(account)).await;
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
        let session = OnceCell::new_with(session);
        Self::with_way(
            account,
            shared,
            alive,
            Way::Browser {
                identity,
                registration,
                session,
            },
        )
    }

    /// The service of an account at a mail server. Its password is read from the keyring when first needed, unless it is given:
    /// then it has just been saved there.
    pub(crate) fn at_server(
        account: AccountId,
        identity: Identity,
        server: Option<Reached>,
        secret: Option<AccountSecret>,
        shared: Arc<Shared<V>>,
    ) -> Self {
        Self::with_way(
            account,
            shared,
            Arc::new(AtomicBool::new(true)),
            Way::Password {
                identity,
                server: server.map(Box::new),
                secret: OnceCell::new_with(secret),
            },
        )
    }

    /// The service of an account at Google with the user's own client. Its sign-in is read from the keyring when first needed,
    /// unless it is given: then it has just been saved there.
    pub(crate) fn at_google(
        account: AccountId,
        identity: Identity,
        fresh: Option<(GoogleClient, GoogleSignedIn)>,
        shared: Arc<Shared<V>>,
    ) -> Self {
        let alive = Arc::new(AtomicBool::new(true));
        // Google was reached for it a moment ago.
        let session = fresh.and_then(|(client, signed_in)| {
            let google = shared.google().ok()?.authenticator.clone();
            let vault = google_vault(&shared, &alive, &identity, &client);
            Some(GoogleSession::signed_in(google, client, signed_in, vault))
        });
        let session = OnceCell::new_with(session);
        Self::with_way(account, shared, alive, Way::Google { identity, session })
    }

    /// Stands for an account whose servers are being changed.
    pub(crate) fn paused(account: AccountId, shared: Arc<Shared<V>>) -> Self {
        let alive = Arc::new(AtomicBool::new(true));
        Self::with_way(account, shared, alive, Way::Paused { secret: None })
    }

    /// The same with what the account signs in with since: it was saved while the change waited for the account's work.
    pub(crate) fn paused_with(
        account: AccountId,
        secret: AccountSecret,
        shared: Arc<Shared<V>>,
    ) -> Self {
        let secret = Some(secret);
        let alive = Arc::new(AtomicBool::new(true));
        Self::with_way(account, shared, alive, Way::Paused { secret })
    }

    /// Stands for the account of this service from now on, and knows what it goes on with ([`Self::resumed`]).
    pub(crate) fn pause(&self) -> Self {
        let secret = match &self.inner.way {
            Way::Password { secret, .. } => secret.get().cloned(),
            Way::Paused { secret } => secret.clone(),
            Way::Browser { .. } | Way::Google { .. } => None,
        };
        let (account, shared) = (self.inner.account, Arc::clone(&self.inner.shared));
        let alive = Arc::new(AtomicBool::new(true));
        let paused = Self::with_way(account, shared, alive, Way::Paused { secret });
        paused.copy_refusal(self);
        paused
    }

    /// The service with which a paused account goes on as it was: a locked keyring doesn't stop it, and a password that was
    /// refused isn't tried again.
    pub(crate) fn resumed(&self, identity: Identity, server: Option<Reached>) -> Self {
        let secret = match &self.inner.way {
            Way::Paused { secret } => secret.clone(),
            Way::Browser { .. } | Way::Password { .. } | Way::Google { .. } => None,
        };
        let shared = Arc::clone(&self.inner.shared);
        let resumed = Self::at_server(self.inner.account, identity, server, secret, shared);
        resumed.copy_refusal(self);
        resumed
    }

    fn copy_refusal(&self, from: &Self) {
        let refused = from.needs_sign_in();
        self.inner.needs_sign_in.store(refused, Ordering::SeqCst);
    }

    /// Whether it only stands for the account ([`Self::paused`]).
    pub(crate) fn is_paused(&self) -> bool {
        matches!(self.inner.way, Way::Paused { .. })
    }

    /// Ends when nobody has this service any more: no engine, no client and no work that was begun with it. Whatever they
    /// wrote is in the database then.
    pub(crate) fn gone(self) -> impl Future<Output = ()> + Send + 'static {
        let mut life = self.inner.life.subscribe();
        drop(self);
        async move { while life.changed().await.is_ok() {} }
    }

    fn with_way(
        account: AccountId,
        shared: Arc<Shared<V>>,
        alive: Arc<AtomicBool>,
        way: Way<V>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                account,
                shared,
                alive,
                needs_sign_in: AtomicBool::new(false),
                further_refused: AtomicBool::new(false),
                old_mail_refused: AtomicBool::new(false),
                claims: std::sync::Mutex::new(None),
                way,
                life: watch::Sender::new(()),
            }),
        }
    }

    /// Whether the account has to sign in again.
    pub(crate) fn needs_sign_in(&self) -> bool {
        self.inner.needs_sign_in.load(Ordering::SeqCst)
    }

    /// Whether what the account was allowed beside its mail was taken back.
    pub(crate) fn is_further_refused(&self) -> bool {
        self.inner.further_refused.load(Ordering::SeqCst)
    }

    /// Whether Microsoft took back that old mail may be brought in.
    pub(crate) fn is_old_mail_refused(&self) -> bool {
        self.inner.old_mail_refused.load(Ordering::SeqCst)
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

    /// The account's mail is stored as it is at the server: its manager looks there for what it lacks.
    pub(crate) fn mail_is_up_to_date(&self) {
        self.tell(Told::UpToDate(self.inner.account));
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

    /// Whether the secret was read from the keyring, or came from a sign-in.
    pub(crate) fn is_loaded(&self) -> bool {
        match &self.inner.way {
            Way::Browser { session, .. } => session.initialized(),
            Way::Password { secret, .. } => secret.initialized(),
            Way::Google { session, .. } => session.initialized(),
            // It isn't waiting for the keyring.
            Way::Paused { .. } => true,
        }
    }

    /// The password for the mail server, read from the keyring once. One that was given for another server is not given out,
    /// however it came here.
    pub(crate) async fn password(&self) -> Result<SecretString, TokenError> {
        let (secret, server) = self.secret().await?;
        secret.for_incoming(&server.kept).cloned().ok_or_else(|| {
            tracing::debug!("the keyring has no password for the account's server");
            self.mark_needs_sign_in();
            TokenError::SignInAgain
        })
    }

    /// The same for the outgoing server. That there is none says nothing about reading: only what is to be sent waits for one.
    async fn outgoing_password(&self) -> Result<SecretString, TokenError> {
        let (secret, server) = self.secret().await?;
        let password = secret.for_outgoing(&server.outgoing_kept).cloned();
        password.ok_or_else(|| {
            tracing::debug!("the keyring has no password for the account's outgoing server");
            TokenError::SignInAgain
        })
    }

    async fn secret(&self) -> Result<(&AccountSecret, &Reached), TokenError> {
        let Way::Password {
            identity,
            secret,
            server: Some(server),
        } = &self.inner.way
        else {
            return Err(TokenError::OtherWay);
        };
        if !self.is_alive() {
            return Err(TokenError::Retired);
        }
        if self.needs_sign_in() {
            return Err(TokenError::SignInAgain);
        }
        let is_first = !self.is_loaded();
        let load = async || {
            let kept = self.inner.shared.vault.load_secret(identity).await;
            self.kept(kept)
        };
        let secret = secret.get_or_try_init(load).await?;
        if is_first {
            self.tell(Told::Keyring(Seen::Open));
            if secret.is_unsettled() {
                self.tell(Told::Unsettled(self.inner.account));
            }
        }
        Ok((secret, server))
    }

    /// What the keyring gave; without a usable secret the account has to sign in again.
    fn kept<T>(&self, kept: Result<Option<T>, CredentialStoreError>) -> Result<T, TokenError> {
        if let Some(seen @ (Seen::Locked | Seen::Missing)) = Seen::of(&kept) {
            self.tell(Told::Keyring(seen));
        }
        match kept {
            Ok(Some(secret)) => Ok(secret),
            Ok(None) | Err(CredentialStoreError::Corrupt) => {
                tracing::debug!("the keyring has no usable sign-in for the account");
                self.mark_needs_sign_in();
                Err(TokenError::SignInAgain)
            }
            Err(error) => Err(TokenError::Keyring(error)),
        }
    }

    /// The session of an account at Microsoft, from the keyring when it is first needed.
    async fn session(&self) -> Result<&Session<SessionVault<V>>, TokenError> {
        let Way::Browser {
            identity,
            registration,
            session,
        } = &self.inner.way
        else {
            return Err(TokenError::OtherWay);
        };
        if !self.is_alive() {
            return Err(TokenError::Retired);
        }
        if self.needs_sign_in() {
            return Err(TokenError::SignInAgain);
        }
        let is_first = !self.is_loaded();
        let session = session
            .get_or_try_init(|| self.load_session(identity, registration))
            .await?;
        if is_first {
            // Told only now: the manager replaces the services that have loaded nothing.
            self.tell(Told::Keyring(Seen::Open));
        }
        Ok(session)
    }

    /// An access token good for at least auth's expiry margin.
    pub(crate) async fn access_token(&self) -> Result<AccessToken, TokenError> {
        let session = self.session().await?;
        match session.access_token().await {
            Ok(token) => {
                if session.is_further_refused().await
                    && !self.inner.further_refused.swap(true, Ordering::SeqCst)
                {
                    self.tell(Told::FurtherRefused(self.inner.account));
                }
                Ok(token)
            }
            Err(error) => Err(self.no_token(error)),
        }
    }

    fn no_token(&self, error: AuthError) -> TokenError {
        if error.kind() != AuthErrorKind::SignInAgain
            && !matches!(error, AuthError::AccountMismatch)
        {
            return TokenError::Auth(error);
        }
        // Kind and code only: Microsoft's text can name the account.
        tracing::debug!(
            kind = ?error.kind(),
            code = ?error.code(),
            "the account's refresh token was refused"
        );
        self.mark_needs_sign_in();
        TokenError::SignInAgain
    }

    /// An access token for Outlook's mail server, by which old mail is brought in. When this is refused, the mail goes on, and the
    /// permission has to be asked for again ([`TokenError::NotAllowed`]).
    pub(super) async fn imap_token(&self) -> Result<AccessToken, TokenError> {
        let session = self.session().await?;
        let account = self.inner.account;
        if self.is_old_mail_refused() || !self.inner.shared.may_bring_old_mail(account) {
            return Err(TokenError::NotAllowed);
        }
        match session.imap_token().await {
            Ok(token) => Ok(token),
            Err(error) if error.needs_permission() => {
                tracing::debug!(code = ?error.code(), "bringing in old mail isn't allowed any more");
                if !self.inner.old_mail_refused.swap(true, Ordering::SeqCst) {
                    self.tell(Told::OldMailRefused(account));
                }
                Err(TokenError::NotAllowed)
            }
            Err(error) => Err(self.no_token(error)),
        }
    }

    /// Forgets an access token Microsoft Graph refused, so the next request refreshes.
    pub(crate) async fn reject(&self, refused: &AccessToken) {
        if let Way::Browser { session, .. } = &self.inner.way
            && let Some(session) = session.get()
        {
            session.reject(refused).await;
        }
    }

    /// An access token for Google's services.
    async fn google_token(&self) -> Result<AccessToken, TokenError> {
        let Way::Google { identity, session } = &self.inner.way else {
            return Err(TokenError::OtherWay);
        };
        if !self.is_alive() {
            return Err(TokenError::Retired);
        }
        if self.needs_sign_in() {
            return Err(TokenError::SignInAgain);
        }
        let is_first = !self.is_loaded();
        let session = session
            .get_or_try_init(|| self.load_google(identity))
            .await?;
        if is_first {
            self.tell(Told::Keyring(Seen::Open));
        }
        session.fresh_token().await.map_err(|error| {
            if error.kind() == SignInErrorKind::SignInAgain {
                tracing::debug!(%error, "the account's refresh token was refused");
                self.mark_needs_sign_in();
                TokenError::SignInAgain
            } else {
                TokenError::Google(error)
            }
        })
    }

    async fn load_google(
        &self,
        identity: &Identity,
    ) -> Result<GoogleSession<GoogleVault<V>>, TokenError> {
        let shared = &self.inner.shared;
        let secret = self.kept(shared.vault.load_secret(identity).await)?;
        let client = secret.google_client.as_ref().and_then(|client| {
            let secret = client.secret.as_ref().map_or("", |one| one.expose_secret());
            GoogleClient::pasted(&client.id, secret).ok()
        });
        let (Some(client), Some(refresh), Identity::Google(subject)) =
            (client, secret.refresh, identity)
        else {
            tracing::debug!("the keyring has no usable sign-in for the account");
            self.mark_needs_sign_in();
            return Err(TokenError::SignInAgain);
        };
        let account = GoogleAccount {
            subject: subject.as_str().to_owned(),
            address: None,
            name: None,
            domain: None,
        };
        let google = shared.google().map_err(TokenError::Google)?;
        let vault = google_vault(shared, &self.inner.alive, identity, &client);
        let authenticator = google.authenticator.clone();
        Ok(GoogleSession::new(
            authenticator,
            client,
            account,
            refresh,
            vault,
        ))
    }

    async fn load_session(
        &self,
        identity: &AccountIdentity,
        registration: &SignInRegistration,
    ) -> Result<Session<SessionVault<V>>, TokenError> {
        let refresh = self.kept(self.inner.shared.vault.load(&identity.id).await)?;
        let session = Session::new(
            self.inner.shared.authenticator.clone(),
            registration.clone(),
            identity.clone(),
            refresh,
            SessionVault {
                vault: Arc::clone(&self.inner.shared.vault),
                writes: Arc::clone(&self.inner.shared.writes),
                alive: Arc::clone(&self.inner.alive),
            },
        );
        let further = self.inner.shared.further(self.inner.account);
        Ok(session.with_further(further).await)
    }

    fn mark_needs_sign_in(&self) {
        if !self.inner.needs_sign_in.swap(true, Ordering::SeqCst)
            && self.inner.alive.load(Ordering::SeqCst)
        {
            self.tell(Told::NeedsSignIn(self.inner.account));
        }
    }

    fn tell(&self, told: Told) {
        // The manager may have stopped (shutdown); then nobody needs to hear it.
        let _ = self.inner.shared.told.send(told);
    }
}

fn google_vault<V>(
    shared: &Shared<V>,
    alive: &Arc<AtomicBool>,
    identity: &Identity,
    client: &GoogleClient,
) -> GoogleVault<V> {
    GoogleVault {
        vault: Arc::clone(&shared.vault),
        writes: Arc::clone(&shared.writes),
        alive: Arc::clone(alive),
        identity: identity.clone(),
        client: GoogleClientSecret {
            id: client.id().to_owned(),
            secret: client.expose_secret().map(Into::into),
        },
    }
}

/// Where the clients of Google's services get their access tokens.
impl<V: Vault> GoogleTokens for TokenService<V> {
    async fn access_token(&self) -> Result<AccessToken, GoogleUnavailable> {
        let error = match self.google_token().await {
            Ok(token) => return Ok(token),
            // As for Microsoft: whoever asks is stopped, or gets the new service, any moment.
            Err(TokenError::Retired) => return std::future::pending().await,
            Err(TokenError::Google(error)) => return Err(error.into()),
            Err(error) => error,
        };
        let problem = match &error {
            TokenError::SignInAgain => GoogleTokenProblem::SignInAgain,
            TokenError::Keyring(CredentialStoreError::Locked | CredentialStoreError::Dismissed) => {
                GoogleTokenProblem::KeyringLocked
            }
            _ => GoogleTokenProblem::Other,
        };
        Err(GoogleUnavailable::new(problem, error))
    }

    async fn reject(&self, refused: &AccessToken) {
        if let Way::Google { session, .. } = &self.inner.way
            && let Some(session) = session.get()
        {
            GoogleTokens::reject(session, refused).await;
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
            TokenError::Keyring(_)
            | TokenError::Auth(_)
            | TokenError::Google(_)
            | TokenError::NotAllowed
            | TokenError::OtherWay => TokenProblem::Other,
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

    fn up_to_date(&self) {
        self.mail_is_up_to_date();
    }

    fn at(&self) -> At {
        match &self.inner.way {
            Way::Browser { .. } => At::Microsoft,
            Way::Paused { .. } => At::Paused,
            Way::Google { .. } | Way::Password { .. } if !self.is_alive() => At::Over,
            Way::Google { .. } => match self.inner.shared.google() {
                Ok(google) => {
                    At::Gmail(Box::new(google.gmail.clone()), AnyTokens::new(self.clone()))
                }
                Err(error) => {
                    tracing::error!(%error, "Google cannot be reached");
                    At::Unknown
                }
            },
            Way::Password { server, .. } => server.as_ref().map_or(At::Unknown, |reached| {
                At::Server(
                    Box::new((**reached).clone()),
                    AnyCredentials::new(self.clone()),
                )
            }),
        }
    }

    fn outgoing(&self) -> Option<Post> {
        let Way::Password {
            server: Some(server),
            ..
        } = &self.inner.way
        else {
            return None;
        };
        self.is_alive().then(|| {
            let credentials = AnyCredentials::new(Sending(self.clone()));
            Post::new(server.tls.clone(), server.outgoing.clone(), credentials)
        })
    }

    async fn imap_beside_graph(&self, address: &EmailAddress) -> Option<Beside> {
        let shared = &self.inner.shared;
        if !matches!(self.inner.way, Way::Browser { .. })
            || !self.is_alive()
            || self.is_old_mail_refused()
            || !shared.may_bring_old_mail(self.inner.account)
        {
            return None;
        }
        let tls = shared.tls.get_or_try_init(TlsClient::load).await;
        let tls = tls.inspect_err(|error| {
            tracing::warn!(%error, "no mail server can be reached safely");
        });
        Some(Beside {
            server: shared.outlook.get().cloned().or_else(outlook)?,
            tls: tls.ok()?.clone(),
            credentials: AnyCredentials::new(OldMail {
                service: self.clone(),
                address: address.as_str().to_owned(),
                given: Mutex::default(),
            }),
        })
    }

    async fn calendars_at(&self, server: Option<&DavServer>) -> Result<CalendarsAt, NoCalendars> {
        if !self.is_alive() {
            return Err(NoCalendars::Changing);
        }
        match &self.inner.way {
            Way::Browser { .. } => Ok(CalendarsAt::Microsoft),
            Way::Google { .. } => {
                let google = self.inner.shared.google();
                let google = google.map_err(|error| NoCalendars::Other(error.into()))?;
                let config = Box::new(google.calendar.clone());
                Ok(CalendarsAt::Google(config, AnyTokens::new(self.clone())))
            }
            Way::Password { identity, .. } => {
                let server = server.ok_or(NoCalendars::Nowhere)?;
                let kind = BesideKind::Calendars;
                let client = self.server_beside(identity, kind, server).await?;
                Ok(CalendarsAt::Server(Box::new(client)))
            }
            Way::Paused { .. } => Err(NoCalendars::Changing),
        }
    }

    async fn contacts_at(&self, server: Option<&DavServer>) -> Result<ContactsAt, NoContacts> {
        if !self.is_alive() {
            return Err(NoContacts::Changing);
        }
        match &self.inner.way {
            Way::Browser { .. } => Ok(ContactsAt::Microsoft),
            Way::Google { .. } => {
                let google = self.inner.shared.google();
                let google = google.map_err(|error| NoContacts::Other(error.into()))?;
                let config = Box::new(google.contacts.clone());
                Ok(ContactsAt::Google(config, AnyTokens::new(self.clone())))
            }
            Way::Password { identity, .. } => {
                let server = server.ok_or(NoContacts::Nowhere)?;
                let kind = BesideKind::Contacts;
                let client = self.server_beside(identity, kind, server).await?;
                Ok(ContactsAt::Server(Box::new(client)))
            }
            Way::Paused { .. } => Err(NoContacts::Changing),
        }
    }
}

impl<V: Vault> TokenService<V> {
    /// A client for the server of the account's calendars or contacts. The password is read from the keyring each time: this server can have got
    /// one of its own since the account's work began. Without one only these wait for the user, not the mail.
    async fn server_beside(
        &self,
        identity: &Identity,
        kind: BesideKind,
        server: &DavServer,
    ) -> Result<Dav, NoCalendars> {
        let shared = &self.inner.shared;
        let other = |error: Box<dyn std::error::Error + Send + Sync>| NoCalendars::Other(error);
        let kept = shared.vault.load_secret(identity).await;
        if let Some(seen @ (Seen::Locked | Seen::Missing)) = Seen::of(&kept) {
            self.tell(Told::Keyring(seen));
        }
        let secret = match kept {
            Ok(secret) => secret.unwrap_or_default(),
            Err(CredentialStoreError::Corrupt) => AccountSecret::default(),
            Err(CredentialStoreError::Locked | CredentialStoreError::Dismissed) => {
                return Err(NoCalendars::KeyringLocked);
            }
            Err(error) => return Err(other(error.into())),
        };
        let password = secret.for_dav(server).cloned();
        let password = password.ok_or(NoCalendars::SignInAgain)?;
        let credential = Credential::password(server.login(), password);
        let credential = credential.map_err(|error| other(error.into()))?;
        let service = service_of(kind, server);
        let service = service.ok_or_else(|| other("no server has this address".into()))?;
        let davs = shared.davs.get_or_try_init(Davs::load).await?;
        Ok(davs
            .client(service, credential, DavLimits::default())
            .await?)
    }
}

/// Outlook's mail server, for every account at Microsoft.
fn outlook() -> Option<ImapServer> {
    let host = Host::new("outlook.office365.com").ok()?;
    let mut server = ImapServer::new(host, 993, Security::Implicit);
    server.reach = Reach::Internet;
    Some(server)
}

/// What an account at Microsoft signs in with at Outlook's mail server.
struct OldMail<V> {
    service: TokenService<V>,
    address: String,
    /// The token that was given last, to be able to say that it was refused.
    given: Mutex<Option<AccessToken>>,
}

impl<V: Vault> Credentials for OldMail<V> {
    async fn credential(&self) -> Result<Credential, CredentialUnavailable> {
        let token = self.service.imap_token().await;
        let token = token.map_err(no_credential)?;
        let bearer = token.expose_secret().to_owned().into();
        *self.given.lock().await = Some(token);
        Credential::bearer(&self.address, bearer).map_err(|error| {
            CredentialUnavailable::new(CredentialProblem::Other, Some(Box::new(error)))
        })
    }

    async fn refused(&self, _: &Credential) -> bool {
        // Another connection may have been given a newer one since; renewing that too costs one request. The client asks once more and
        // no further.
        let Some(token) = self.given.lock().await.clone() else {
            return false;
        };
        self.service.reject(&token).await;
        true
    }
}

/// Why there is nothing to sign in with at a mail server. For a missing permission too only the user can help.
fn no_credential(error: TokenError) -> CredentialUnavailable {
    let problem = match &error {
        TokenError::SignInAgain | TokenError::NotAllowed => CredentialProblem::SignInAgain,
        TokenError::Keyring(CredentialStoreError::Locked | CredentialStoreError::Dismissed) => {
            CredentialProblem::KeyringLocked
        }
        TokenError::Auth(error) if error.kind() == AuthErrorKind::Offline => {
            CredentialProblem::Offline
        }
        // Not a wait without an end, as for a token: whoever changes the servers waits for all that was begun.
        TokenError::Retired
        | TokenError::Keyring(_)
        | TokenError::Auth(_)
        | TokenError::Google(_)
        | TokenError::OtherWay => CredentialProblem::Other,
    };
    CredentialUnavailable::new(problem, Some(Box::new(error)))
}

/// Where the account's mail server's client gets the password.
impl<V: Vault> Credentials for TokenService<V> {
    async fn credential(&self) -> Result<Credential, CredentialUnavailable> {
        let Way::Password {
            server: Some(server),
            ..
        } = &self.inner.way
        else {
            return Err(CredentialUnavailable::new(CredentialProblem::Other, None));
        };
        let error = match self.password().await {
            Ok(password) => {
                return Credential::password(server.kept.login(), password).map_err(|error| {
                    // Nothing else was ever saved.
                    CredentialUnavailable::new(CredentialProblem::Other, Some(Box::new(error)))
                });
            }
            Err(error) => error,
        };
        Err(no_credential(error))
    }

    fn refused(&self, _: &Credential) -> impl Future<Output = bool> + Send {
        // Only the user knows another one. That the account needs it says the sync, which hears whether it was the password.
        std::future::ready(false)
    }
}

/// What the account signs in with at its outgoing server.
struct Sending<V>(TokenService<V>);

impl<V: Vault> Credentials for Sending<V> {
    async fn credential(&self) -> Result<Credential, CredentialUnavailable> {
        let Way::Password {
            server: Some(server),
            ..
        } = &self.0.inner.way
        else {
            return Err(CredentialUnavailable::new(CredentialProblem::Other, None));
        };
        let password = self.0.outgoing_password().await.map_err(no_credential)?;
        Credential::password(server.outgoing_kept.login(), password).map_err(|error| {
            // Nothing else was ever saved.
            CredentialUnavailable::new(CredentialProblem::Other, Some(Box::new(error)))
        })
    }

    fn refused(&self, _: &Credential) -> impl Future<Output = bool> + Send {
        // Only the user knows another one.
        std::future::ready(false)
    }
}
