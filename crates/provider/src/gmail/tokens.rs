//! One type for whatever gives the access tokens of a Google account, so that the mailbox is one type too.

use std::fmt;
use std::pin::Pin;
use std::sync::Arc;

use my_mail_auth::AccessToken;
use my_mail_gmail::{AccessTokens, TokenUnavailable};

type Waiting<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

trait Erased: Send + Sync {
    fn access_token(&self) -> Waiting<'_, Result<AccessToken, TokenUnavailable>>;
    fn reject<'a>(&'a self, refused: &'a AccessToken) -> Waiting<'a, ()>;
}

impl<T: AccessTokens> Erased for T {
    fn access_token(&self) -> Waiting<'_, Result<AccessToken, TokenUnavailable>> {
        Box::pin(AccessTokens::access_token(self))
    }

    fn reject<'a>(&'a self, refused: &'a AccessToken) -> Waiting<'a, ()> {
        Box::pin(AccessTokens::reject(self, refused))
    }
}

/// Any [`AccessTokens`] of Google's. Cheap to clone.
#[derive(Clone)]
pub struct AnyTokens(Arc<dyn Erased>);

impl AnyTokens {
    /// Takes `tokens`, whatever they are.
    #[must_use]
    pub fn new(tokens: impl AccessTokens) -> Self {
        Self(Arc::new(tokens))
    }
}

impl fmt::Debug for AnyTokens {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("AnyTokens")
    }
}

impl AccessTokens for AnyTokens {
    async fn access_token(&self) -> Result<AccessToken, TokenUnavailable> {
        self.0.access_token().await
    }

    async fn reject(&self, refused: &AccessToken) {
        self.0.reject(refused).await;
    }
}
