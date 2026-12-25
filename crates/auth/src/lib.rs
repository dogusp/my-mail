//! Sign-in for my-mail: Microsoft accounts through the Microsoft identity platform (v2).
//!
//! my-mail is a **public client**: it has no client secret and needs none. A sign-in is the OAuth
//! 2.0 authorisation code flow with PKCE (`S256`) and a loopback redirect (RFC 8252):
//!
//! 1. [`Authenticator::start_sign_in`] opens a listener on `127.0.0.1` (and `[::1]`) at a free
//!    port and builds the address of Microsoft's sign-in page, with a fresh PKCE challenge and
//!    `state`.
//! 2. The caller opens that address in the system browser (the app uses the `OpenURI` portal; this
//!    crate never starts a process) and waits with [`PendingSignIn::finish`], as long as the user
//!    takes. The interface's Cancel calls [`SignInStopper::stop`].
//! 3. Microsoft sends the browser back to `http://localhost:<port>/?code=…&state=…`; the listener
//!    takes that one answer, shows a small static page, and closes.
//! 4. The code is redeemed at the token endpoint with the PKCE verifier; the ID token names the
//!    account ([`AccountIdentity`], unique by its [`IdentityKey`](my_mail_model::IdentityKey):
//!    tenant and object id).
//!
//! The refresh token goes to the system's credential store ([`CredentialStore`]); a [`Session`] keeps the
//! account's access token fresh and saves every refresh token Microsoft rotates. Every failure is
//! an [`AuthError`] whose [`AuthError::kind`] is one of the sign-in states the interface shows
//! (`docs/DESIGN.md` §3.3).
//!
//! ```no_run
//! use my_mail_auth::{AuthConfig, Authenticator, SignInRegistration, SignInRequest, Tenant};
//! use my_mail_model::ClientId;
//!
//! # async fn example() -> Result<(), Box<dyn std::error::Error>> {
//! let client_id: ClientId = "00001111-aaaa-2222-bbbb-3333cccc4444".parse()?;
//! let tenant: Tenant = "contoso.onmicrosoft.com".parse()?;
//! let authenticator = Authenticator::new(&AuthConfig::default())?;
//! let pending = authenticator
//!     .start_sign_in(SignInRequest::new(SignInRegistration::organisation(client_id, tenant)))
//!     .await?;
//! // Open `pending.authorization_url()` in the browser, then:
//! let signed_in = pending.finish().await?;
//! // Log the account by its identity, never by its address or name.
//! tracing::info!(account = ?signed_in.account.id, "signed in");
//! # Ok(())
//! # }
//! ```

mod aadsts;
mod account_secret;
mod error;
#[cfg(feature = "test-endpoints")]
pub mod guard;
mod id_token;
mod ids;
mod keyring;
mod platform;
mod secret;
mod session;
mod sign_in;
mod token;

#[cfg(feature = "fuzzing")]
#[doc(hidden)]
pub mod fuzzing;

pub use account_secret::{AccountSecret, GoogleClientSecret};
pub use error::{AuthError, AuthErrorKind, Endpoint, ServerError};
pub use ids::{
    AccountIdentity, InvalidId, OUR_CLIENT_ID, SignInRegistration, Tenant, TenantDomain,
};
pub use keyring::{
    APP_ID, Ask, CredentialStore, CredentialStoreError, KeyEntry, LiveTestSlot, SystemError,
    UnknownSlot,
};
#[cfg(windows)]
pub use keyring::{WhichSecrets, remove_all_secrets};
pub use my_mail_web::RetryPolicy;
pub use platform::{IMAP_PERMISSION, IdentityPlatform, SCOPES, is_granted};
pub use secret::{AccessToken, RefreshToken};
pub use session::{EXPIRY_MARGIN, RefreshTokenStore, Session};
pub use sign_in::{
    AuthConfig, Authenticator, PendingSignIn, SignInRequest, SignInStopper, SignedIn, Tokens,
};
