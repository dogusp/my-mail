//! Where the client gets its access tokens, and the contract when Microsoft Graph refuses one.

use std::error::Error as StdError;
use std::fmt;
use std::future::Future;
use std::sync::Arc;

use my_mail_auth::{AccessToken, AuthError, AuthErrorKind, RefreshTokenStore, Session};

/// Why no access token could be had, sorted by what the sync engine does about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum TokenProblem {
    /// The account has to sign in again in the browser.
    SignInAgain,
    /// Microsoft's identity platform could not be reached: try again when online.
    Offline,
    /// The keyring stayed locked. Asking again would show the user its unlock prompt again, so
    /// it is left until the user asks for something.
    KeyringLocked,
    /// Anything else (no keyring, a throttled identity platform): try again later.
    Other,
}

/// No access token: the [`AccessTokens`] source said why.
#[derive(Debug, thiserror::Error)]
#[error("no access token for Microsoft Graph ({problem:?})")]
pub struct TokenUnavailable {
    problem: TokenProblem,
    #[source]
    source: Option<Box<dyn StdError + Send + Sync>>,
}

impl TokenUnavailable {
    /// A token source's failure, with its cause.
    #[must_use]
    pub fn new(problem: TokenProblem, source: impl Into<Box<dyn StdError + Send + Sync>>) -> Self {
        Self {
            problem,
            source: Some(source.into()),
        }
    }

    /// A token source's failure without a cause to keep.
    #[must_use]
    pub fn bare(problem: TokenProblem) -> Self {
        Self {
            problem,
            source: None,
        }
    }

    /// What kind of failure it is.
    #[must_use]
    pub fn problem(&self) -> TokenProblem {
        self.problem
    }
}

impl From<AuthError> for TokenUnavailable {
    fn from(error: AuthError) -> Self {
        let problem = match error.kind() {
            AuthErrorKind::SignInAgain => TokenProblem::SignInAgain,
            AuthErrorKind::Offline => TokenProblem::Offline,
            _ if matches!(error, AuthError::AccountMismatch) => TokenProblem::SignInAgain,
            _ => TokenProblem::Other,
        };
        Self::new(problem, error)
    }
}

/// The access tokens of one account, for the client of its mailbox.
///
/// The client follows auth's contract for a token Microsoft Graph refuses (`401`): it calls
/// [`AccessTokens::reject`] with that token, takes a new one with [`AccessTokens::access_token`]
/// and sends the request **once** more; a second refusal is reported, never retried again.
///
/// auth's [`Session`] is one (the live tests use it directly); the core's token service, which
/// also marks an account "needs sign-in again", is the app's.
pub trait AccessTokens: Send + Sync + 'static {
    /// A token good for at least a few more minutes.
    fn access_token(&self) -> impl Future<Output = Result<AccessToken, TokenUnavailable>> + Send;

    /// Forgets a token Microsoft Graph refused, so the next [`AccessTokens::access_token`]
    /// fetches a new one.
    fn reject(&self, refused: &AccessToken) -> impl Future<Output = ()> + Send;
}

impl<S: RefreshTokenStore> AccessTokens for Session<S> {
    async fn access_token(&self) -> Result<AccessToken, TokenUnavailable> {
        Session::access_token(self)
            .await
            .map_err(TokenUnavailable::from)
    }

    async fn reject(&self, refused: &AccessToken) {
        Session::reject(self, refused).await;
    }
}

impl<T: AccessTokens> AccessTokens for Arc<T> {
    fn access_token(&self) -> impl Future<Output = Result<AccessToken, TokenUnavailable>> + Send {
        T::access_token(self)
    }

    fn reject(&self, refused: &AccessToken) -> impl Future<Output = ()> + Send {
        T::reject(self, refused)
    }
}

/// The token source in a client's `Debug`: never a token.
pub(crate) struct Redacted;

impl fmt::Debug for Redacted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[token source]")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auth_errors_become_problems() {
        let offline = TokenUnavailable::from(AuthError::InvalidEndpoint("x"));
        assert_eq!(offline.problem(), TokenProblem::Other);
        let mismatch = TokenUnavailable::from(AuthError::AccountMismatch);
        assert_eq!(mismatch.problem(), TokenProblem::SignInAgain);
        assert!(StdError::source(&mismatch).is_some());
        let bare = TokenUnavailable::bare(TokenProblem::Offline);
        assert_eq!(bare.problem(), TokenProblem::Offline);
        assert!(StdError::source(&bare).is_none());
        assert_eq!(
            bare.to_string(),
            "no access token for Microsoft Graph (Offline)"
        );
    }
}
