//! The sign-in: authorisation code with PKCE through the system browser and a loopback redirect,
//! and the refresh that keeps an account signed in.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use my_mail_model::{AppRegistration, IdentityKey};
use my_mail_web::{Answer, AnswerError, Loopback, LoopbackHost, Pkce, RetryPolicy, State};
use secrecy::ExposeSecret as _;
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::AuthError;
use crate::error::{Endpoint, RawServerError, ServerError, Stage};
use crate::id_token;
use crate::ids::{self, AccountIdentity, SignInRegistration};
use crate::platform::{
    self, AuthorizeRequest, IMAP_PERMISSION, IdentityPlatform, graph_scope_line,
};
use crate::secret::{AccessToken, RefreshToken};
use crate::token::TokenEndpoint;

/// How the [`Authenticator`] reaches the identity platform.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct AuthConfig {
    /// The identity platform: Microsoft's global one by default.
    pub platform: IdentityPlatform,
    /// How long making a connection may take.
    pub connect_timeout: Duration,
    /// How long one request may take from start to the end of the answer.
    pub request_timeout: Duration,
    /// How throttling and transient failures are retried: `429`, `500`, `502`, `503` and `504` after the `Retry-After` the
    /// answer gives, or after a back-off, never longer than `max_delay`. Network failures are not retried: they are reported at
    /// once, so the interface can say the computer is offline.
    pub retry: RetryPolicy,
}

impl Default for AuthConfig {
    /// Microsoft's platform, 15 seconds to connect, 30 seconds per request; two retries, starting at one second, waiting
    /// at most a minute.
    fn default() -> Self {
        Self {
            platform: IdentityPlatform::microsoft(),
            connect_timeout: Duration::from_secs(15),
            request_timeout: Duration::from_secs(30),
            retry: RetryPolicy::new(2, Duration::from_secs(1), Duration::from_secs(60)),
        }
    }
}

impl AuthConfig {
    /// The same configuration for another identity platform.
    #[must_use]
    pub fn with_platform(mut self, platform: IdentityPlatform) -> Self {
        self.platform = platform;
        self
    }

    /// The same configuration with other timeouts.
    #[must_use]
    pub fn with_timeouts(mut self, connect: Duration, request: Duration) -> Self {
        self.connect_timeout = connect;
        self.request_timeout = request;
        self
    }

    /// The same configuration with another retry policy.
    #[must_use]
    pub fn with_retry(mut self, retry: RetryPolicy) -> Self {
        self.retry = retry;
        self
    }
}

/// The tokens of a signed-in account.
#[derive(Debug, Clone)]
pub struct Tokens {
    /// The access token for Microsoft Graph.
    pub access: AccessToken,
    /// The refresh token, for the credential store.
    pub refresh: RefreshToken,
    /// The scopes Microsoft granted, as it listed them.
    pub granted_scopes: Vec<String>,
}

/// A finished sign-in.
///
/// `Debug` shows who signed in by identity only (see [`AccountIdentity`]) and never a token.
#[derive(Clone)]
pub struct SignedIn {
    /// Who signed in. Compare [`AccountIdentity::id`] with the accounts already added to tell
    /// "This account is already in my-mail".
    pub account: AccountIdentity,
    /// The registration the account signed in with, as refreshes use it: an organisation's
    /// registration names the directory the account signed in to ([`Tenant::Id`](crate::Tenant)),
    /// even when the user typed one of its domains.
    pub registration: SignInRegistration,
    /// The account's tokens.
    pub tokens: Tokens,
}

impl SignedIn {
    /// The registration to keep with the account (my-mail-model's [`AppRegistration`]).
    #[must_use]
    pub fn app_registration(&self) -> AppRegistration {
        self.registration
            .app_registration()
            .unwrap_or(AppRegistration::Organisation {
                client_id: self.registration.client_id(),
                tenant_id: self.account.id.tenant_id,
            })
    }
}

impl fmt::Debug for SignedIn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignedIn")
            .field("account", &self.account)
            .field("registration", &self.registration)
            .field("tokens", &self.tokens)
            .finish()
    }
}

/// What to sign in with.
///
/// `Debug` does not show the login hint: it is the account's address.
#[derive(Clone)]
pub struct SignInRequest {
    registration: SignInRegistration,
    login_hint: Option<String>,
    claims: Option<String>,
    further: Vec<String>,
}

impl fmt::Debug for SignInRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignInRequest")
            .field("registration", &self.registration)
            .field(
                "login_hint",
                &format_args!("{}", ids::redacted(self.login_hint.as_deref())),
            )
            .field("claims", &self.claims.is_some())
            .field("further", &self.further)
            .finish()
    }
}

impl SignInRequest {
    /// A sign-in with this registration; Microsoft shows its account picker.
    #[must_use]
    pub fn new(registration: SignInRegistration) -> Self {
        Self {
            registration,
            login_hint: None,
            claims: None,
            further: Vec::new(),
        }
    }

    /// Signs a known account in again: Microsoft goes straight to it.
    #[must_use]
    pub fn with_login_hint(mut self, username: impl Into<String>) -> Self {
        self.login_hint = Some(username.into());
        self
    }

    /// Asks for what a claims challenge wants (Conditional Access; the `claims` of the
    /// `WWW-Authenticate` header, base64 as Microsoft sent it), so the tokens of this sign-in are
    /// not refused for the same reason. A value that cannot be read is left out.
    #[must_use]
    pub fn with_claims(mut self, challenge: impl Into<String>) -> Self {
        self.claims = Some(challenge.into());
        self
    }

    /// Asks for these permissions beside [`SCOPES`](crate::SCOPES): what the user wants to use now for the first time, and
    /// what the account was allowed before. Microsoft shows a page only when one of them is new.
    #[must_use]
    pub fn with_further(mut self, scopes: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.further = scopes.into_iter().map(Into::into).collect();
        self
    }
}

/// Signs accounts in and keeps them signed in. Cheap to clone; clones share one HTTP client.
#[derive(Clone)]
pub struct Authenticator {
    tokens: Arc<TokenEndpoint>,
}

impl fmt::Debug for Authenticator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Authenticator")
            .field("platform", self.tokens.platform())
            .finish_non_exhaustive()
    }
}

impl Authenticator {
    /// An authenticator with this configuration.
    ///
    /// # Errors
    ///
    /// [`AuthError::HttpClient`] if the HTTP client cannot be created (no TLS roots).
    pub fn new(config: &AuthConfig) -> Result<Self, AuthError> {
        Ok(Self {
            tokens: Arc::new(TokenEndpoint::new(config)?),
        })
    }

    /// Starts a sign-in: opens the loopback listener and builds the address the browser must
    /// open. The caller opens it (the `OpenURI` portal) and then waits with
    /// [`PendingSignIn::finish`].
    ///
    /// # Errors
    ///
    /// [`AuthError::Listener`] if no loopback port can be opened, [`AuthError::Randomness`] if
    /// the operating system has no randomness to give.
    pub async fn start_sign_in(&self, request: SignInRequest) -> Result<PendingSignIn, AuthError> {
        let pkce = Pkce::generate().map_err(AuthError::Randomness)?;
        let state = State::generate().map_err(AuthError::Randomness)?;
        let state_value = state.as_str().to_owned();
        let loopback = Loopback::open(LoopbackHost::Localhost, state)
            .await
            .map_err(AuthError::Listener)?;
        let redirect_uri = loopback.redirect_uri();
        let url = platform::authorization_url(
            self.tokens.platform(),
            &AuthorizeRequest {
                registration: &request.registration,
                redirect_uri: &redirect_uri,
                state: &state_value,
                code_challenge: pkce.challenge(),
                login_hint: request.login_hint.as_deref(),
                claims: request.claims.as_deref(),
                further: &request.further,
            },
        )?;
        tracing::debug!(port = loopback.port(), "waiting for the browser's answer");
        Ok(PendingSignIn {
            url,
            redirect_uri,
            registration: request.registration,
            further: request.further,
            pkce,
            loopback,
            stop: CancellationToken::new(),
            tokens: Arc::clone(&self.tokens),
        })
    }

    /// New tokens for a signed-in account from its refresh token. Microsoft usually sends a new
    /// refresh token too, which replaces the old one; when it does not, the old one is kept
    /// (RFC 6749 §6).
    ///
    /// # Errors
    ///
    /// [`AuthError::SignInAgain`] when the refresh token no longer works, [`AuthError::Offline`]
    /// without a network, [`AuthError::AccountMismatch`] if the answer is for another account, and
    /// the other errors of a token request.
    pub async fn refresh(
        &self,
        registration: &SignInRegistration,
        account: &IdentityKey,
        refresh_token: &RefreshToken,
    ) -> Result<Tokens, AuthError> {
        self.refresh_with(registration, account, refresh_token, &[])
            .await
    }

    /// [`Self::refresh`] for a token that also carries these permissions, which the account was allowed.
    ///
    /// # Errors
    ///
    /// Those of [`Self::refresh`]; [`AuthError::SignInAgain`] also when one of `further` was taken back.
    pub async fn refresh_with(
        &self,
        registration: &SignInRegistration,
        account: &IdentityKey,
        refresh_token: &RefreshToken,
        further: &[String],
    ) -> Result<Tokens, AuthError> {
        let scope = graph_scope_line(further);
        let stage = Stage::Refresh;
        renew(
            &self.tokens,
            registration,
            account,
            refresh_token,
            &scope,
            stage,
        )
        .await
    }

    /// An access token for Outlook's mail server, for an account that allowed [`IMAP_PERMISSION`]. The refresh token is the
    /// account's one ("bound to a combination of user and client, but aren't tied to a resource"), and what comes back replaces it as after
    /// any refresh: no other may run at the same time.
    ///
    /// # Errors
    ///
    /// Those of [`Self::refresh`]. With [`AuthError::needs_permission`] only this permission is missing, and the account is as good as
    /// before.
    pub async fn imap_token(
        &self,
        registration: &SignInRegistration,
        account: &IdentityKey,
        refresh_token: &RefreshToken,
    ) -> Result<Tokens, AuthError> {
        let stage = Stage::Refresh;
        renew_for_imap(&self.tokens, registration, account, refresh_token, stage).await
    }
}

async fn renew_for_imap(
    tokens: &TokenEndpoint,
    registration: &SignInRegistration,
    account: &IdentityKey,
    refresh_token: &RefreshToken,
    stage: Stage,
) -> Result<Tokens, AuthError> {
    let scope = format!("{IMAP_PERMISSION} offline_access");
    renew(tokens, registration, account, refresh_token, &scope, stage).await
}

/// New tokens from a refresh token.
async fn renew(
    tokens: &TokenEndpoint,
    registration: &SignInRegistration,
    account: &IdentityKey,
    refresh_token: &RefreshToken,
    scope: &str,
    stage: Stage,
) -> Result<Tokens, AuthError> {
    let client_id = registration.client_id().to_string();
    let response = tokens
        .request(
            registration,
            &[
                ("client_id", &client_id),
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh_token.expose_secret()),
                ("scope", scope),
            ],
            stage,
        )
        .await?;
    if let Some(id_token) = &response.id_token {
        let identity = id_token::identity(id_token, registration)?;
        if identity.id != *account {
            return Err(AuthError::AccountMismatch);
        }
    }
    Ok(Tokens {
        access: response.access,
        refresh: response.refresh.unwrap_or_else(|| refresh_token.clone()),
        granted_scopes: response.scopes,
    })
}

/// What the sign-in page said through the browser, in Microsoft's fields.
pub(crate) fn page_error(said: AnswerError) -> ServerError {
    let raw = RawServerError {
        error: said.error,
        description: said.description,
        suberror: said.subcode,
        ..RawServerError::default()
    };
    ServerError::new(Endpoint::Authorize, None, raw)
}

/// A sign-in waiting for the browser.
pub struct PendingSignIn {
    url: Url,
    redirect_uri: String,
    registration: SignInRegistration,
    further: Vec<String>,
    pkce: Pkce,
    loopback: Loopback,
    stop: CancellationToken,
    tokens: Arc<TokenEndpoint>,
}

impl fmt::Debug for PendingSignIn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PendingSignIn")
            .field("redirect_uri", &self.redirect_uri)
            .field("registration", &self.registration)
            .finish_non_exhaustive()
    }
}

/// Stops a [`PendingSignIn`] from another task (the interface's Cancel). Cheap to clone.
#[derive(Debug, Clone)]
pub struct SignInStopper(CancellationToken);

impl SignInStopper {
    /// Stops the sign-in: [`PendingSignIn::finish`] returns [`AuthError::Stopped`] and the
    /// loopback listener closes.
    pub fn stop(&self) {
        self.0.cancel();
    }
}

impl PendingSignIn {
    /// The address the browser opens. The interface also offers it to copy into another browser
    /// (`docs/DESIGN.md` §3.3); it carries no secret (only the PKCE challenge).
    #[must_use]
    pub fn authorization_url(&self) -> &Url {
        &self.url
    }

    /// The redirect URI the browser comes back to, `http://localhost:<port>`.
    #[must_use]
    pub fn redirect_uri(&self) -> &str {
        &self.redirect_uri
    }

    /// A handle that stops this sign-in.
    #[must_use]
    pub fn stopper(&self) -> SignInStopper {
        SignInStopper(self.stop.clone())
    }

    /// Waits for the browser's answer, as long as it takes, then redeems the code.
    ///
    /// Dropping the future also stops the sign-in and closes the listener.
    ///
    /// # Errors
    ///
    /// [`AuthError::Stopped`] if [`SignInStopper::stop`] was called; the states of
    /// `docs/DESIGN.md` §3.3 for Microsoft's answers ([`AuthError::kind`]); and
    /// [`AuthError::InvalidIdToken`] if the answer does not name an account of this sign-in.
    pub async fn finish(self) -> Result<SignedIn, AuthError> {
        let Self {
            url: _,
            redirect_uri,
            registration,
            further,
            pkce,
            loopback,
            stop,
            tokens,
        } = self;
        let answer = loopback
            .answer(&stop)
            .await
            .map_err(AuthError::Listener)?
            .ok_or(AuthError::Stopped)?;
        let code = match answer {
            Answer::Error(said) => {
                return Err(AuthError::from_server(
                    page_error(said),
                    Stage::Authorize,
                    registration.client_id(),
                ));
            }
            Answer::Code(code) => code,
        };
        let client_id = registration.client_id().to_string();
        let scope = graph_scope_line(&further);
        let form = [
            ("client_id", client_id.as_str()),
            ("grant_type", "authorization_code"),
            ("code", code.expose_secret()),
            ("redirect_uri", redirect_uri.as_str()),
            ("code_verifier", pkce.verifier()),
            ("scope", scope.as_str()),
        ];
        let response = tokio::select! {
            biased;
            () = stop.cancelled() => return Err(AuthError::Stopped),
            response = tokens.request(&registration, &form, Stage::Redeem) => response?,
        };
        let id_token = response
            .id_token
            .as_deref()
            .ok_or(AuthError::InvalidIdToken("the answer has no ID token"))?;
        let account = id_token::identity(id_token, &registration)?;
        let refresh = response.refresh.ok_or(AuthError::UnexpectedResponse {
            status: 200,
            problem: "the answer has no refresh token",
        })?;
        let registration = registration.resolved(account.id.tenant_id);
        let mut signed_in = Tokens {
            access: response.access,
            refresh,
            // An answer that leaves them out grants what was asked for (RFC 6749 §5.1).
            granted_scopes: if response.scopes.is_empty() {
                scope.split(' ').map(str::to_owned).collect()
            } else {
                response.scopes
            },
        };
        if further.iter().any(|one| one == IMAP_PERMISSION) {
            // The answer speaks of Graph alone. Whether the other was granted too is known once there is a token for it.
            let refresh = &signed_in.refresh;
            let renewed = tokio::select! {
                biased;
                () = stop.cancelled() => return Err(AuthError::Stopped),
                // Still the sign-in: a refusal is told as one of the page, not as "sign in again".
                renewed = renew_for_imap(&tokens, &registration, &account.id, refresh, Stage::Redeem) => renewed?,
            };
            signed_in.refresh = renewed.refresh;
            signed_in.granted_scopes.push(IMAP_PERMISSION.to_owned());
        }
        Ok(SignedIn {
            registration,
            account,
            tokens: signed_in,
        })
    }
}
