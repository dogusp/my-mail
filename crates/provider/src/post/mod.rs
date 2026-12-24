//! Sending through an account's own outgoing server (SMTP): a sealed message is handed over once, and what is known afterwards
//! is told as one of three things that cannot be mistaken for each other ([`Delivery`]).
//!
//! - **The bytes are the caller's.** They were made and stored before, and are the same at every attempt. Nothing here changes them.
//! - **Nobody learns who is in Bcc.** Whoever made the bytes: with a `Bcc` in their header they do not go ([`PostError::NamesBcc`]).
//! - **Nothing is tried again**, with one exception: a token the server refused is replaced once, before anything of the message
//!   was said. A password is shown once, since servers lock accounts.
//! - **What is to be done next** is said by [`PostError::next`] in few words, so that nobody above has to know codes of SMTP.
//!
//! Whether a message whose answer was lost was sent, only the mailbox can tell
//! ([`ImapMailbox::was_sent`](crate::imap::ImapMailbox::was_sent)).

mod error;
mod header;

use std::fmt;
use std::future::Future;

use my_mail_imap::Credentials as _;
use my_mail_net::TlsClient;
use my_mail_smtp::{Connection, NotSent, SendError, Sender, Server, SignInError};
use tokio::io::{AsyncRead, AsyncReadExt as _};

pub use error::{Next, PostError, Refusal};
/// What a message needs to travel: who gets it, and what its bytes are.
pub use my_mail_smtp::{BadMessage, Envelope, EnvelopeError, MessageFacts, RefusedRecipient};

use crate::imap::AnyCredentials;

/// The error of a caller that could not write something down.
pub type MarkError = Box<dyn std::error::Error + Send + Sync>;

/// The outgoing server of one account. Cheap to clone.
#[derive(Clone)]
pub struct Post {
    tls: TlsClient,
    server: Server,
    credentials: AnyCredentials,
}

impl fmt::Debug for Post {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Post")
    }
}

/// What a server takes, as it said itself. To be kept with the account: it tells the user what does not fit while they still
/// write. At the attempt the server is asked anew.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PostLimits {
    /// The largest message in bytes, when the server names one.
    pub max_size: Option<u64>,
    /// Text outside ASCII may stay as it is, as in a message attached to another.
    pub takes_8bit: bool,
    /// Addresses may have letters outside ASCII before the `@`.
    pub takes_international: bool,
}

/// One message, ready to go.
pub struct Sealed<'a, R> {
    /// From whom and to whom. Nobody else learns of a recipient that is only here (Bcc).
    pub envelope: &'a Envelope,
    /// What was found out about exactly these bytes.
    pub facts: MessageFacts,
    /// The bytes.
    pub source: R,
}

/// What is known of a message after an attempt. There is no fourth.
#[must_use]
#[derive(Debug)]
pub enum Delivery {
    /// The server took it and is responsible for it now. That is not yet "delivered".
    Accepted,
    /// Nobody gets it, for certain, also when it was marked before.
    NotSent(PostError),
    /// Nobody knows. Sending it again can deliver it twice.
    Unknown,
}

impl Post {
    /// The server, and what signs in to it: the account's secret for *sending*, which can be another than for reading.
    #[must_use]
    pub const fn new(tls: TlsClient, server: Server, credentials: AnyCredentials) -> Self {
        Self {
            tls,
            server,
            credentials,
        }
    }

    /// Connects and signs in. Nothing about a message was said by then, so dropping this is safe at any time.
    ///
    /// # Errors
    ///
    /// Any [`PostError`].
    pub async fn connect(&self) -> Result<PostConnection, PostError> {
        let mut was_renewed = false;
        loop {
            let credential = self.credentials.credential().await?;
            let connection = Connection::open(&self.tls, &self.server).await?;
            match connection.sign_in(credential.clone()).await {
                Ok(sender) => return Ok(PostConnection { sender }),
                Err(SignInError::Refused(reply))
                    if !reply.is_temporary()
                        && !was_renewed
                        && self.credentials.refused(&credential).await =>
                {
                    tracing::debug!(%reply, "a token was refused for sending; trying a new one");
                    was_renewed = true;
                }
                Err(error) => return Err(error.into()),
            }
        }
    }
}

/// A connection that sends one message after the other.
pub struct PostConnection {
    sender: Sender,
}

impl fmt::Debug for PostConnection {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("PostConnection")
    }
}

impl PostConnection {
    /// What the server takes.
    #[must_use]
    pub fn limits(&self) -> PostLimits {
        let can = self.sender.capabilities();
        PostLimits {
            max_size: can.max_message_len(),
            takes_8bit: can.takes_8bit(),
            takes_international: can.takes_international(),
        }
    }

    /// Whether another message can go this way.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.sender.is_open()
    }

    /// Hands one message over, to all of its recipients or to nobody.
    ///
    /// `mark` is asked once, when everything but the end of the message has left. It writes down durably that nobody can know
    /// from now on whether the message was sent; when it fails, the end does not leave. So after a crash a message without the
    /// mark was not sent.
    ///
    /// When `stop` completes it ends at once, with whichever is true. While `mark` is still writing it is "not sent": the end does not
    /// leave, though the mark can be written afterwards; whoever stores this end takes it away again. Without a wish to stop it is
    /// [`pending`](std::future::pending).
    pub async fn send<R, M, F>(
        &mut self,
        message: Sealed<'_, R>,
        mark: M,
        stop: impl Future<Output = ()>,
    ) -> Delivery
    where
        R: AsyncRead + Unpin,
        M: FnOnce() -> F,
        F: Future<Output = Result<(), MarkError>>,
    {
        let Sealed {
            envelope,
            facts,
            mut source,
        } = message;
        let mut stop = std::pin::pin!(stop);
        let header = tokio::select! {
            biased;
            () = &mut stop => return Delivery::NotSent(NotSent::Stopped.into()),
            header = header::read(&mut source) => header,
        };
        let header = match header {
            Ok(header) if header::names_bcc(&header) => {
                tracing::error!("a message that names its Bcc was not sent");
                return Delivery::NotSent(PostError::NamesBcc);
            }
            Ok(header) => header,
            Err(error) => return Delivery::NotSent(PostError::Unreadable(error)),
        };
        let source = header.as_slice().chain(source);
        match self.sender.send(envelope, facts, source, mark, stop).await {
            Ok(accepted) => {
                tracing::debug!(reply = %accepted.reply, "a message was taken");
                Delivery::Accepted
            }
            Err(SendError::NotSent(error)) => {
                tracing::debug!(%error, "a message was not sent");
                Delivery::NotSent(error.into())
            }
            Err(SendError::Unknown(unknown)) => {
                let cause = unknown.cause.map(tracing::field::display);
                tracing::warn!(cause, "nobody knows whether a message was sent");
                Delivery::Unknown
            }
        }
    }

    /// Says goodbye. It takes a few seconds at most and changes nothing about what was sent.
    pub async fn quit(self) {
        self.sender.quit().await;
    }
}

#[cfg(test)]
mod tests;
