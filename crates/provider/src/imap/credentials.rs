//! One type for whatever an account signs in with, so that the mailbox is one type too: a password from the keyring, or a
//! token.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use my_mail_imap::{CredentialUnavailable, Credentials};
use my_mail_net::Credential;

type Waiting<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

trait Erased: Send + Sync {
    fn credential(&self) -> Waiting<'_, Result<Credential, CredentialUnavailable>>;
    fn refused<'a>(&'a self, credential: &'a Credential) -> Waiting<'a, bool>;
}

impl<C: Credentials> Erased for C {
    fn credential(&self) -> Waiting<'_, Result<Credential, CredentialUnavailable>> {
        Box::pin(Credentials::credential(self))
    }

    fn refused<'a>(&'a self, credential: &'a Credential) -> Waiting<'a, bool> {
        Box::pin(Credentials::refused(self, credential))
    }
}

/// Any [`Credentials`]. Cheap to clone.
#[derive(Clone)]
pub struct AnyCredentials(Arc<dyn Erased>);

impl AnyCredentials {
    /// Takes `credentials`, whatever they are.
    #[must_use]
    pub fn new(credentials: impl Credentials) -> Self {
        Self(Arc::new(credentials))
    }
}

impl fmt::Debug for AnyCredentials {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("AnyCredentials")
    }
}

impl Credentials for AnyCredentials {
    async fn credential(&self) -> Result<Credential, CredentialUnavailable> {
        self.0.credential().await
    }

    async fn refused(&self, credential: &Credential) -> bool {
        self.0.refused(credential).await
    }
}
