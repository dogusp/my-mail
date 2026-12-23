//! Where the client gets its access tokens, and the contract when Gmail refuses one. It is
//! crates/graph's contract; the two traits are to become one in crates/auth.

use std::error::Error as StdError;
use std::future::Future;
use std::sync::Arc;

use my_mail_auth::AccessToken;

/// Why no access token could be had, sorted by what the caller does about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum TokenProblem {
    /// The account has to sign in again in the browser.
    SignInAgain,
    /// Google could not be reached: try again when online.
    Offline,
    /// The organisation's administrator does not allow the app any more.
    BlockedByAdmin,
    /// The keyring stayed locked: left until the user asks for something.
    KeyringLocked,
    /// Anything else: try again later.
    Other,
}

/// No access token: the [`AccessTokens`] source said why.
#[derive(Debug, thiserror::Error)]
#[error("no access token for Google ({problem:?})")]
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

/// The access tokens of one account.
///
/// For a token Google refuses (`401`) the client calls [`AccessTokens::reject`] with it, takes a
/// new one and sends the request **once** more; a second refusal is reported.
pub trait AccessTokens: Send + Sync + 'static {
    /// A token good for at least a few more minutes.
    fn access_token(&self) -> impl Future<Output = Result<AccessToken, TokenUnavailable>> + Send;

    /// Forgets a token Google refused, so that the next [`AccessTokens::access_token`] fetches a
    /// new one.
    fn reject(&self, refused: &AccessToken) -> impl Future<Output = ()> + Send;
}

impl<T: AccessTokens> AccessTokens for Arc<T> {
    fn access_token(&self) -> impl Future<Output = Result<AccessToken, TokenUnavailable>> + Send {
        T::access_token(self)
    }

    fn reject(&self, refused: &AccessToken) -> impl Future<Output = ()> + Send {
        T::reject(self, refused)
    }
}
