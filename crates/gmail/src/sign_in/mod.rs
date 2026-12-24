//! Signing in to Google with the user's own client.
//!
//! The flow is the one for desktop apps
//! (<https://developers.google.com/identity/protocols/oauth2/native-app>): authorisation code with
//! PKCE in the system's browser, and the answer at a port of this computer.
//!
//! 1. [`GoogleAuthenticator::start_sign_in`] opens the port and builds the address of Google's
//!    page.
//! 2. The caller opens that address in the browser and waits with [`PendingSignIn::finish`]. Some
//!    of Google's refusals (an administrator's, a deleted client) are only shown on its own page
//!    and never come back: the interface has to offer a way out ([`SignInStopper`]) and say where
//!    to look.
//! 3. The code is redeemed, the granted permissions are checked (the user can untick single ones),
//!    and the ID token names the account.
//!
//! my-mail ships no client: the user makes one ([`GoogleClient`]). What Google calls its secret is
//! none for a desktop app, but it is the user's, so it is treated as one: in memory only, never in
//! a log, an error or a `Debug` output.

mod client_file;
mod error;
mod identity;
pub mod scope;
mod session;

use std::fmt;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use my_mail_auth::{AccessToken, RefreshToken};
use my_mail_web::{Answer, Jitter, Loopback, LoopbackHost, Pkce, RetryPolicy, State};
use reqwest::StatusCode;
use reqwest::header::ACCEPT;
use secrecy::ExposeSecret as _;
use secrecy::zeroize::Zeroizing;
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use url::Url;

pub use client_file::{ClientError, GoogleClient};
pub use error::{OAuthError, SignInError, SignInErrorKind};
pub use identity::GoogleAccount;
pub use session::{GoogleSession, GoogleTokenStore};

use crate::client::transport_error;
use crate::endpoint::{checked_base, under};
use crate::error::GmailError;
use crate::messages::number;
use crate::retry;
use scope::{GrantedScopes, Scope};

/// The largest answer read.
const MAX_ANSWER_BYTES: usize = 256 * 1024;
/// The longest life of an access token believed. Google's live an hour.
const MAX_LIFETIME: Duration = Duration::from_hours(48);
/// The longest hint sent.
const MAX_HINT_CHARS: usize = 320;

/// Google's three addresses for signing in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoogleAccounts {
    authorize: Url,
    token: Url,
    revoke: Url,
}

impl Default for GoogleAccounts {
    fn default() -> Self {
        Self::google()
    }
}

impl GoogleAccounts {
    /// Google's own.
    #[must_use]
    pub fn google() -> Self {
        let url =
            |text: &str| Url::parse(text).unwrap_or_else(|_| unreachable!("a valid constant"));
        Self {
            authorize: url("https://accounts.google.com/o/oauth2/v2/auth"),
            token: url("https://oauth2.googleapis.com/token"),
            revoke: url("https://oauth2.googleapis.com/revoke"),
        }
    }

    /// All three at another address, for the tests: `https`, or with the `test-endpoints` feature
    /// plain `http` on this computer.
    ///
    /// # Errors
    ///
    /// [`SignInError::InvalidEndpoint`].
    pub fn at(base: Url) -> Result<Self, SignInError> {
        let base = checked_base(base, cfg!(feature = "test-endpoints"))
            .map_err(SignInError::InvalidEndpoint)?;
        Ok(Self {
            authorize: under(&base, ["o", "oauth2", "v2", "auth"]),
            token: under(&base, ["token"]),
            revoke: under(&base, ["revoke"]),
        })
    }
}

/// How the sign-in reaches Google.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct SignInConfig {
    /// Google's addresses.
    pub accounts: GoogleAccounts,
    /// How long making a connection may take.
    pub connect_timeout: Duration,
    /// How long one request may take.
    pub request_timeout: Duration,
    /// How a busy or failing service is asked again.
    pub retry: RetryPolicy,
}

impl Default for SignInConfig {
    /// Google; 15 s to connect, 30 s a request, two retries from one second on: the user is
    /// waiting.
    fn default() -> Self {
        Self {
            accounts: GoogleAccounts::google(),
            connect_timeout: Duration::from_secs(15),
            request_timeout: Duration::from_secs(30),
            retry: RetryPolicy::new(2, Duration::from_secs(1), Duration::from_secs(10)),
        }
    }
}

impl SignInConfig {
    /// The same configuration for other addresses.
    #[must_use]
    pub fn with_accounts(mut self, accounts: GoogleAccounts) -> Self {
        self.accounts = accounts;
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

/// What a sign-in asks for.
#[derive(Clone)]
pub struct SignInRequest {
    client: GoogleClient,
    required: Vec<Scope>,
    optional: Vec<Scope>,
    hint: Option<String>,
    consent: bool,
}

impl fmt::Debug for SignInRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignInRequest")
            .field("client", &self.client)
            .field("required", &self.required)
            .field("optional", &self.optional)
            .field("hint", &self.hint.as_ref().map(|_| "[redacted]"))
            .field("consent", &self.consent)
            .finish()
    }
}

impl SignInRequest {
    /// A sign-in for mail: without [`scope::GMAIL`] it fails, without [`scope::GMAIL_SETTINGS`]
    /// only the automatic reply and the filters cannot be changed.
    #[must_use]
    pub fn mail(client: GoogleClient) -> Self {
        Self::for_scopes(client, [scope::GMAIL], [scope::GMAIL_SETTINGS])
    }

    /// A sign-in for these permissions; without one of `required` it fails. Who signed in is always
    /// asked for.
    ///
    /// A desktop app cannot add permissions to a sign-in later: ask for all the account is used
    /// for.
    #[must_use]
    pub fn for_scopes(
        client: GoogleClient,
        required: impl IntoIterator<Item = Scope>,
        optional: impl IntoIterator<Item = Scope>,
    ) -> Self {
        Self {
            client,
            required: required.into_iter().collect(),
            optional: optional.into_iter().collect(),
            hint: None,
            consent: false,
        }
    }

    /// Picks this account at Google, by its address or its `sub`: for signing in again. Compare
    /// [`SignedIn::account`] all the same: the user can choose another.
    #[must_use]
    pub fn with_hint(mut self, account: &str) -> Self {
        self.hint =
            Some(crate::text::one_line(account, MAX_HINT_CHARS)).filter(|hint| !hint.is_empty());
        self
    }

    /// Shows the page with the permissions again, though they were given before: after
    /// [`SignInError::PermissionMissing`].
    #[must_use]
    pub fn with_consent(mut self) -> Self {
        self.consent = true;
        self
    }

    fn scopes(&self) -> String {
        let mut all = vec![scope::OPENID, scope::EMAIL, scope::PROFILE];
        for scope in self.required.iter().chain(&self.optional) {
            if !all.contains(scope) {
                all.push(*scope);
            }
        }
        all.iter().map(Scope::as_str).collect::<Vec<_>>().join(" ")
    }
}

/// A finished sign-in. Its tokens are secret, and `Debug` does not show them.
#[derive(Clone)]
#[non_exhaustive]
pub struct SignedIn {
    /// Who signed in.
    pub account: GoogleAccount,
    /// What the user allowed.
    pub granted: GrantedScopes,
    /// The first access token.
    pub access: AccessToken,
    /// The refresh token, for the operating system's credential store.
    pub refresh: RefreshToken,
}

impl fmt::Debug for SignedIn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignedIn")
            .field("account", &self.account)
            .field("granted", &self.granted)
            .finish_non_exhaustive()
    }
}

/// New tokens from a refresh token.
#[non_exhaustive]
pub struct Refreshed {
    /// The new access token.
    pub access: AccessToken,
    /// A new refresh token that replaces the old one. Google does not usually give one.
    pub refresh: Option<RefreshToken>,
    /// What is allowed, when Google says.
    pub granted: Option<GrantedScopes>,
}

impl fmt::Debug for Refreshed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Refreshed")
            .field("granted", &self.granted)
            .finish_non_exhaustive()
    }
}

/// Signs accounts in, refreshes and revokes. Cheap to clone.
#[derive(Clone)]
pub struct GoogleAuthenticator {
    http: reqwest::Client,
    config: Arc<SignInConfig>,
}

impl fmt::Debug for GoogleAuthenticator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GoogleAuthenticator")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

/// A sign-in waiting for the browser.
pub struct PendingSignIn {
    url: Url,
    redirect_uri: String,
    request: SignInRequest,
    pkce: Pkce,
    loopback: Loopback,
    stop: CancellationToken,
    authenticator: GoogleAuthenticator,
}

impl fmt::Debug for PendingSignIn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PendingSignIn")
            .field("redirect_uri", &self.redirect_uri)
            .field("request", &self.request)
            .finish_non_exhaustive()
    }
}

/// Stops a [`PendingSignIn`] from elsewhere: the interface's Cancel.
#[derive(Debug, Clone)]
pub struct SignInStopper(CancellationToken);

impl SignInStopper {
    /// [`PendingSignIn::finish`] ends in [`SignInError::Stopped`], and the port closes.
    pub fn stop(&self) {
        self.0.cancel();
    }
}

impl GoogleAuthenticator {
    /// An authenticator.
    ///
    /// # Errors
    ///
    /// [`SignInError::HttpClient`].
    pub fn new(config: SignInConfig) -> Result<Self, SignInError> {
        let mut builder = reqwest::Client::builder()
            .user_agent(concat!("my-mail/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(config.connect_timeout)
            .timeout(config.request_timeout)
            .redirect(reqwest::redirect::Policy::none());
        builder = if config.accounts.token.scheme() == "http" {
            builder.no_proxy()
        } else {
            builder.https_only(true)
        };
        Ok(Self {
            http: builder.build().map_err(SignInError::HttpClient)?,
            config: Arc::new(config),
        })
    }

    /// Begins a sign-in: opens the port for the answer and builds the address for the browser. Must
    /// run inside a Tokio runtime.
    ///
    /// # Errors
    ///
    /// [`SignInError::Listener`] or [`SignInError::Randomness`].
    pub async fn start_sign_in(
        &self,
        request: SignInRequest,
    ) -> Result<PendingSignIn, SignInError> {
        let pkce = Pkce::generate().map_err(SignInError::Randomness)?;
        let state = State::generate().map_err(SignInError::Randomness)?;
        let state_value = state.as_str().to_owned();
        let loopback = Loopback::open(LoopbackHost::Ipv4, state)
            .await
            .map_err(SignInError::Listener)?;
        let redirect_uri = loopback.redirect_uri();
        let mut url = self.config.accounts.authorize.clone();
        {
            let mut query = url.query_pairs_mut();
            query
                .append_pair("client_id", request.client.id())
                .append_pair("redirect_uri", &redirect_uri)
                .append_pair("response_type", "code")
                .append_pair("scope", &request.scopes())
                .append_pair("state", &state_value)
                .append_pair("code_challenge", pkce.challenge())
                .append_pair("code_challenge_method", "S256");
            if let Some(hint) = &request.hint {
                query.append_pair("login_hint", hint);
            }
            // Without a hint the user chooses: the browser may be signed in to another account.
            let prompt = match (request.hint.is_some(), request.consent) {
                (true, false) => None,
                (true, true) => Some("consent"),
                (false, false) => Some("select_account"),
                (false, true) => Some("select_account consent"),
            };
            if let Some(prompt) = prompt {
                query.append_pair("prompt", prompt);
            }
        }
        Ok(PendingSignIn {
            url,
            redirect_uri,
            request,
            pkce,
            loopback,
            stop: CancellationToken::new(),
            authenticator: self.clone(),
        })
    }

    /// A new access token from a refresh token.
    ///
    /// # Errors
    ///
    /// [`SignInError::SignInAgain`] when the refresh token is no longer good: revoked, the password
    /// changed, unused for six months, or more than a hundred newer ones
    /// (<https://developers.google.com/identity/protocols/oauth2#expiration>);
    /// [`SignInError::BlockedByAdmin`], [`SignInError::AccountMismatch`], and any other.
    pub async fn refresh(
        &self,
        client: &GoogleClient,
        account: &GoogleAccount,
        refresh_token: &RefreshToken,
    ) -> Result<Refreshed, SignInError> {
        let answer = self
            .tokens(
                client,
                &[
                    ("grant_type", "refresh_token"),
                    ("refresh_token", refresh_token.expose_secret()),
                ],
            )
            .await?;
        if let Some(id_token) = &answer.id_token
            && identity::read(id_token, client)?.subject != account.subject
        {
            return Err(SignInError::AccountMismatch);
        }
        Ok(Refreshed {
            access: answer.access,
            refresh: answer.refresh,
            granted: answer.granted,
        })
    }

    /// Takes back at Google everything the account allowed this client, **on every computer**: it
    /// "removes all OAuth 2.0 scopes previously granted to a project". Removing an account from one
    /// computer is only forgetting its refresh token; offer this as a choice of its own. A token
    /// that is no longer good is no error.
    ///
    /// # Errors
    ///
    /// Any [`SignInError`].
    pub async fn revoke(&self, refresh_token: &RefreshToken) -> Result<(), SignInError> {
        let form = [("token", refresh_token.expose_secret())];
        match self.post(&self.config.accounts.revoke, &form).await {
            Ok(_) => Ok(()),
            Err(SignInError::Refused(error)) if error.error == "invalid_token" => Ok(()),
            Err(error) => Err(error),
        }
    }

    async fn tokens(
        &self,
        client: &GoogleClient,
        form: &[(&str, &str)],
    ) -> Result<TokenAnswer, SignInError> {
        let mut form = form.to_vec();
        form.push(("client_id", client.id()));
        // "Optional" by Google's page; sent when the client has one.
        if let Some(secret) = client.expose_secret() {
            form.push(("client_secret", secret));
        }
        let sent_at = SystemTime::now();
        let (status, body) = self.post(&self.config.accounts.token, &form).await?;
        TokenAnswer::parse(&body, sent_at).map_err(|problem| SignInError::UnexpectedResponse {
            status: status.as_u16(),
            problem,
        })
    }

    async fn post(
        &self,
        url: &Url,
        form: &[(&str, &str)],
    ) -> Result<(StatusCode, Zeroizing<Vec<u8>>), SignInError> {
        let policy = self.config.retry;
        let mut retry = 0;
        loop {
            #[cfg(feature = "test-endpoints")]
            my_mail_auth::guard::local_only(url);
            let response = self
                .http
                .post(url.clone())
                .header(ACCEPT, "application/json")
                .form(form)
                .send()
                .await
                .map_err(sort)?;
            let status = response.status();
            if matches!(status.as_u16(), 429 | 500 | 502 | 503 | 504) {
                let retry_after = retry::retry_after(response.headers(), SystemTime::now());
                let backoff = policy.backoff(retry, Jitter::Longer);
                let wait = retry_after.map_or(backoff, |asked| asked.max(backoff));
                if retry >= policy.max_retries || wait > policy.max_delay {
                    return Err(SignInError::Busy {
                        status: status.as_u16(),
                        retry_after,
                    });
                }
                tokio::time::sleep(wait).await;
                retry += 1;
                continue;
            }
            let body = secret_body(response).await?;
            if status.is_success() {
                return Ok((status, body));
            }
            return Err(match OAuthError::parse(status, &body) {
                Some(error) => SignInError::from_oauth(error),
                None => SignInError::UnexpectedResponse {
                    status: status.as_u16(),
                    problem: "the answer is no OAuth error",
                },
            });
        }
    }
}

impl PendingSignIn {
    /// The address for the browser. It holds no secret.
    #[must_use]
    pub fn authorization_url(&self) -> &Url {
        &self.url
    }

    /// A handle that stops this sign-in.
    #[must_use]
    pub fn stopper(&self) -> SignInStopper {
        SignInStopper(self.stop.clone())
    }

    /// Waits for the browser's answer, as long as it takes, and gives the account. Dropping the
    /// future stops the sign-in too.
    ///
    /// # Errors
    ///
    /// Any [`SignInError`]; [`SignInError::PermissionMissing`] when a required permission was not
    /// ticked: begin again [with the page that asks for them](SignInRequest::with_consent).
    pub async fn finish(self) -> Result<SignedIn, SignInError> {
        let answer = self
            .loopback
            .answer(&self.stop)
            .await
            .map_err(SignInError::Listener)?
            .ok_or(SignInError::Stopped)?;
        let code = match answer {
            Answer::Code(code) => code,
            Answer::Error(said) => {
                let error = OAuthError::new(None, &said.error, said.subtype.as_deref());
                return Err(SignInError::from_oauth(error));
            }
        };
        let form = [
            ("grant_type", "authorization_code"),
            ("code", code.expose_secret()),
            ("redirect_uri", self.redirect_uri.as_str()),
            ("code_verifier", self.pkce.verifier()),
        ];
        let client = &self.request.client;
        let answer = tokio::select! {
            biased;
            () = self.stop.cancelled() => return Err(SignInError::Stopped),
            answer = self.authenticator.tokens(client, &form) => match answer {
                // A code that is refused is not a sign-in that has grown old.
                Err(SignInError::SignInAgain(error)) => return Err(SignInError::Refused(error)),
                answer => answer?,
            },
        };
        let unexpected = |problem| SignInError::UnexpectedResponse {
            status: 200,
            problem,
        };
        let granted = answer
            .granted
            .ok_or(unexpected("the answer does not say what was granted"))?;
        let missing: Vec<Scope> = self
            .request
            .required
            .iter()
            .copied()
            .filter(|scope| !granted.has(*scope))
            .collect();
        if !missing.is_empty() {
            return Err(SignInError::PermissionMissing { missing });
        }
        let id_token = answer
            .id_token
            .ok_or(SignInError::InvalidIdToken("the answer has no ID token"))?;
        Ok(SignedIn {
            account: identity::read(&id_token, client)?,
            granted,
            access: answer.access,
            refresh: answer
                .refresh
                .ok_or(unexpected("the answer has no refresh token"))?,
        })
    }
}

/// A successful answer of the token endpoint.
struct TokenAnswer {
    access: AccessToken,
    refresh: Option<RefreshToken>,
    id_token: Option<String>,
    granted: Option<GrantedScopes>,
}

impl TokenAnswer {
    fn parse(body: &[u8], sent_at: SystemTime) -> Result<Self, &'static str> {
        let value: Value =
            serde_json::from_slice(body).map_err(|_| "the token answer is not JSON")?;
        let text = |field: &str| {
            value[field]
                .as_str()
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        };
        if !value["token_type"]
            .as_str()
            .is_some_and(|kind| kind.eq_ignore_ascii_case("bearer"))
        {
            return Err("the token type is not Bearer");
        }
        let access = text("access_token")
            // It goes into a header.
            .filter(|token| token.bytes().all(|byte| byte.is_ascii_graphic()))
            .ok_or("the answer has no usable access token")?;
        // The time counts from when the request left, so that a slow answer only shortens it.
        let expires_at = number(&value["expires_in"])
            .filter(|seconds| *seconds > 0)
            .map(Duration::from_secs)
            .filter(|life| *life <= MAX_LIFETIME)
            .and_then(|life| sent_at.checked_add(life))
            .ok_or("the life of the access token is missing or not believable")?;
        Ok(Self {
            access: AccessToken::new(access, expires_at),
            refresh: text("refresh_token").map(RefreshToken::new),
            id_token: text("id_token"),
            granted: text("scope").map(|scope| GrantedScopes::new(&scope)),
        })
    }
}

/// The body of an answer that may hold tokens, wiped when it is dropped.
async fn secret_body(mut response: reqwest::Response) -> Result<Zeroizing<Vec<u8>>, SignInError> {
    // Large enough that it never grows, which would leave copies behind.
    let mut body = Zeroizing::new(Vec::with_capacity(MAX_ANSWER_BYTES));
    while let Some(chunk) = response.chunk().await.map_err(sort)? {
        if body.len() + chunk.len() > MAX_ANSWER_BYTES {
            return Err(SignInError::UnexpectedResponse {
                status: response.status().as_u16(),
                problem: "the answer is too large",
            });
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// The rules of the Gmail client for a request without an answer.
fn sort(error: reqwest::Error) -> SignInError {
    match transport_error(error) {
        GmailError::Offline(error) => SignInError::Offline(error),
        GmailError::Tls(error) => SignInError::Tls(error),
        GmailError::Network(error) | GmailError::Decode(error) => SignInError::Network(error),
        _ => SignInError::Timeout,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_token_answer_is_read() {
        let now = SystemTime::now();
        let good = json!({
            "access_token": "made-up", "expires_in": 3599, "refresh_token": "made-up-too",
            "scope": "openid", "token_type": "Bearer", "id_token": "a.b.c",
        });
        let answer = TokenAnswer::parse(good.to_string().as_bytes(), now).unwrap();
        assert_eq!(answer.access.expires_at(), now + Duration::from_secs(3599));
        assert!(answer.refresh.is_some() && answer.id_token.is_some());
        for (field, value) in [
            ("access_token", json!("")),
            ("access_token", json!("a\nb")),
            ("token_type", json!("mac")),
            ("token_type", Value::Null),
            ("expires_in", json!(0)),
            ("expires_in", json!(-5)),
            ("expires_in", json!(999_999_999)),
            ("expires_in", Value::Null),
        ] {
            let mut bad = good.clone();
            bad[field] = value;
            assert!(TokenAnswer::parse(bad.to_string().as_bytes(), now).is_err());
        }
        assert!(TokenAnswer::parse(b"<html>", now).is_err());
    }

    #[test]
    fn addresses_are_googles_or_the_tests() {
        assert_eq!(GoogleAccounts::default(), GoogleAccounts::google());
        let fake = GoogleAccounts::at(Url::parse("http://127.0.0.1:9/").unwrap()).unwrap();
        assert_eq!(fake.revoke.as_str(), "http://127.0.0.1:9/revoke");
        assert!(matches!(
            GoogleAccounts::at(Url::parse("http://accounts.google.com/").unwrap()),
            Err(SignInError::InvalidEndpoint(_))
        ));
    }

    #[test]
    fn a_request_asks_for_each_permission_once() {
        let client = GoogleClient::pasted("1-a.apps.googleusercontent.com", "made-up").unwrap();
        let request =
            SignInRequest::for_scopes(client, [scope::GMAIL, scope::EMAIL], [scope::GMAIL]);
        assert_eq!(
            request.scopes(),
            "openid email profile https://www.googleapis.com/auth/gmail.modify"
        );
        let shown = format!("{:?}", request.with_hint("ada@example.com"));
        assert!(
            !shown.contains("ada") && !shown.contains("made-up"),
            "{shown}"
        );
    }
}
