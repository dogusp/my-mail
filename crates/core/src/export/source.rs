//! Where the messages come from: the account's server, which alone has them as they were sent. Traits, as the tests bring a server of their
//! own that fails at will.

use std::io;
use std::time::Duration;

use my_mail_model::{AccountId, ServerId};
use my_mail_provider::{Client, DownloadError, ErrorKind, ProviderError};
use tokio::sync::watch;

use crate::accounts::tokens::Mailboxes;
use crate::mail::Mailbox;
use crate::mail::clients::Clients;

/// The accounts, as places messages come from.
pub(crate) trait Sources: Send + Sync + 'static {
    /// The way to the messages of one.
    type Source: Source;

    /// The way to the messages of `account`.
    fn source(&self, account: AccountId) -> Result<Self::Source, Unfetched>;
}

/// The messages of one account.
pub(crate) trait Source: Clone + Send + Sync + 'static {
    /// Writes a whole message to `to`, which may have a part of it when that fails.
    fn fetch(
        &self,
        message: &ServerId,
        to: &mut tokio::fs::File,
        limit: u64,
    ) -> impl Future<Output = Result<(), Unfetched>> + Send;
}

/// Why a message could not be fetched.
#[derive(Debug)]
pub(crate) enum Unfetched {
    /// The server did not give it.
    Server {
        /// What that means.
        kind: ErrorKind,
        /// When it wants to be asked again.
        after: Option<Duration>,
    },
    /// It is larger than the limit.
    TooLarge,
    /// It could not be written on this computer.
    Write(io::Error),
}

impl From<ErrorKind> for Unfetched {
    fn from(kind: ErrorKind) -> Self {
        Self::Server { kind, after: None }
    }
}

impl From<ProviderError> for Unfetched {
    fn from(error: ProviderError) -> Self {
        tracing::debug!(%error, "a server did not give a message that is to be saved");
        Self::Server {
            kind: error.underlying_kind(),
            after: error.retry_after(),
        }
    }
}

impl From<DownloadError> for Unfetched {
    fn from(error: DownloadError) -> Self {
        match error {
            DownloadError::Provider(error) => error.into(),
            DownloadError::TooLarge { .. } => Self::TooLarge,
            DownloadError::Write(error) => Self::Write(error),
        }
    }
}

/// The real ones.
pub(crate) struct RealSources<M> {
    pub(crate) clients: Clients<M>,
    pub(crate) mailboxes: watch::Receiver<Mailboxes<M>>,
}

impl<M: Mailbox> Sources for RealSources<M> {
    type Source = Client<M>;

    fn source(&self, account: AccountId) -> Result<Client<M>, Unfetched> {
        let mailboxes = self.mailboxes.borrow();
        let own = mailboxes.iter().find(|(own, _)| *own == account);
        // The hub hears of an account that goes; until then nobody can sign in.
        let (_, mailbox) = own.ok_or(ErrorKind::SignInAgain)?;
        Ok(self.clients.mailbox(account, mailbox)?)
    }
}

impl<M: Mailbox> Source for Client<M> {
    async fn fetch(
        &self,
        message: &ServerId,
        to: &mut tokio::fs::File,
        limit: u64,
    ) -> Result<(), Unfetched> {
        // In the background: whoever reads a message comes first.
        self.source(message, to, limit).await?;
        Ok(())
    }
}
