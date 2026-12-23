//! What can go wrong, sorted by the one question that matters: may the message have been sent?
//!
//! [`NotSent`] and [`Unknown`] are types of their own, so that nobody takes one for the other. No
//! text here names a server, a person or what a server said.

use std::error::Error;
use std::io;

use my_mail_model::EmailAddress;
use my_mail_net::NetError;
use my_mail_net::sasl::SaslError;

use crate::content::BadMessage;
use crate::reply::Reply;

/// A step of the conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Step {
    /// The server's first words.
    Greeting,
    /// `EHLO`.
    Hello,
    /// `STARTTLS`.
    StartTls,
    /// `AUTH`.
    SignIn,
    /// `MAIL FROM`: who the message is from, how large it is.
    Sender,
    /// `RCPT TO`.
    Recipient,
    /// `DATA`: whether the message may come.
    Data,
    /// The message itself: what the server says to the whole of it.
    Message,
}

/// An answer that breaks the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum BadAnswer {
    /// It does not begin with three digits.
    #[error("the server's answer is not one of a mail server")]
    NotAnAnswer,
    /// Its lines have different codes.
    #[error("the server's answer contradicts itself")]
    MixedCodes,
    /// It is longer than any real answer.
    #[error("the server's answer is too long")]
    TooLong,
    /// It is well-formed, but not one to what was asked, or nothing was asked.
    #[error("the server's answer does not fit the question")]
    OutOfTurn,
}

/// How a conversation ended before its time.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Broken {
    /// The server closed the connection.
    #[error("the server closed the connection")]
    Closed,
    /// The connection failed.
    #[error("the connection to the server failed")]
    Failed(#[source] io::Error),
    /// The server did not answer, or did not take what was sent, in the time RFC 5321 gives it.
    #[error("the server did not answer in time")]
    Timeout,
    /// The server ended the conversation without being asked anything, and said why.
    #[error("the server ended the conversation ({0})")]
    Goodbye(Reply),
    /// The server broke the protocol.
    #[error(transparent)]
    BadAnswer(#[from] BadAnswer),
}

impl Broken {
    fn is_temporary(&self) -> bool {
        match self {
            Self::Closed | Self::Failed(_) | Self::Timeout => true,
            Self::Goodbye(reply) => reply.is_temporary(),
            Self::BadAnswer(_) => false,
        }
    }
}

/// Why there is no connection to a server.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum OpenError {
    /// The way there: name, network, TLS. [`NetError::NoStartTls`] when the server offers no
    /// encryption.
    #[error(transparent)]
    Net(#[from] NetError),
    /// The server does not want to talk.
    #[error("the server refused the connection ({reply})")]
    Refused {
        /// At which step.
        step: Step,
        /// What it said.
        reply: Reply,
    },
    /// The conversation broke off.
    #[error(transparent)]
    Broken(#[from] Broken),
}

impl OpenError {
    /// Whether the server's name, found on the network and not typed by the user, leads into their own
    /// network ([`NetError::NotPublic`]). They can type the server in, which allows it.
    #[must_use]
    pub fn is_private_server(&self) -> bool {
        matches!(self, Self::Net(NetError::NotPublic))
    }

    /// Whether trying again later can help by itself.
    #[must_use]
    pub fn is_temporary(&self) -> bool {
        match self {
            // A private address can be a hotel's network for a while, so the message waits; it can be
            // a company's own server too, so the caller tells the user (`is_private_server`).
            Self::Net(error) => error.is_offline() || self.is_private_server(),
            Self::Refused { reply, .. } => reply.is_temporary(),
            Self::Broken(broken) => broken.is_temporary(),
        }
    }
}

/// Why the sign-in failed. It is never tried again here: servers lock accounts.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SignInError {
    /// The server offers no way to sign in that fits the credential.
    #[error("the server offers no way to sign in that my-mail knows")]
    NoMechanism,
    /// The server refused. `535` says that the user name, password or token is wrong; a temporary
    /// code ([`Reply::is_temporary`]) says nothing about them.
    #[error("the server refused the sign-in ({0})")]
    Refused(Reply),
    /// The exchange went wrong, or the server could not prove that it knows the password.
    #[error(transparent)]
    Sasl(#[from] SaslError),
    /// The conversation broke off.
    #[error(transparent)]
    Broken(#[from] Broken),
}

impl SignInError {
    /// Whether trying again later can help by itself, without asking the user for anything.
    #[must_use]
    pub fn is_temporary(&self) -> bool {
        match self {
            Self::Refused(reply) => reply.is_temporary(),
            Self::Broken(broken) => broken.is_temporary(),
            Self::Sasl(error) => matches!(error, SaslError::Interrupted | SaslError::NoRandomness),
            Self::NoMechanism => false,
        }
    }
}

/// A recipient the server does not take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedRecipient {
    /// Who.
    pub address: EmailAddress,
    /// What the server said.
    pub reply: Reply,
}

/// The message was **not sent**, to nobody, and that is as certain as a server's word: a no to the
/// whole message is believed only when the server takes nothing back until it has answered the next
/// question. (One that says no by itself while the message's end is under way, takes the message
/// and closes the connection without a word cannot be found out.)
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum NotSent {
    /// The server refused the sender, the message before it came ([`Step::Data`]), or the whole
    /// message ([`Step::Message`]).
    #[error("the server refused the message ({reply})")]
    Refused {
        /// At which step.
        step: Step,
        /// What it said.
        reply: Reply,
    },
    /// The server refused some of the recipients, or all. Nobody gets the message.
    #[error("the server refused {} of the recipients", refused.len())]
    Recipients {
        /// Those it refused.
        refused: Vec<RefusedRecipient>,
        /// How many it would have taken.
        accepted: usize,
    },
    /// The message is larger than the server's limit. Nothing was asked.
    #[error("the message is larger than the server allows")]
    TooLarge {
        /// The limit in bytes.
        limit: u64,
    },
    /// An address (this one, or one in the header) needs `SMTPUTF8`, which the server lacks. Nothing
    /// was asked.
    #[error("an address needs a server that takes international addresses")]
    NeedsInternational(Option<EmailAddress>),
    /// The message has bytes outside ASCII and the server lacks `8BITMIME`. Nothing was asked.
    #[error("the message needs a server that takes 8-bit text")]
    Needs8Bit,
    /// The bytes are not those of a sealed message.
    #[error(transparent)]
    BadMessage(#[from] BadMessage),
    /// The message could not be read on this computer.
    #[error("the message could not be read")]
    Unreadable(#[source] io::Error),
    /// The caller could not write down that the message is about to leave, so it did not leave.
    #[error("it could not be written down that the message is about to leave")]
    NotMarked(#[source] Box<dyn Error + Send + Sync>),
    /// The caller stopped it in time.
    #[error("sending was stopped")]
    Stopped,
    /// The connection, or the server, takes less than 1 KB a second. Not temporary: this message would
    /// hardly get through the next time either. Whether to try again, when there is a better
    /// connection, is for the user to say.
    #[error("the connection is too slow for a message of this size")]
    TooSlow,
    /// The conversation broke off before the end of the message left.
    #[error(transparent)]
    Broken(#[from] Broken),
}

impl NotSent {
    /// Whether the same bytes may be sent again later without asking the user: the server said "not
    /// now", or the connection broke.
    #[must_use]
    pub fn is_temporary(&self) -> bool {
        match self {
            Self::Refused { reply, .. } => reply.is_temporary(),
            Self::Recipients { refused, .. } => refused.iter().all(|r| r.reply.is_temporary()),
            Self::Broken(broken) => broken.is_temporary(),
            _ => false,
        }
    }
}

/// **Nobody knows** whether the message was sent: its end may have left, and no answer that can be
/// believed came back. Sending it again can deliver it twice; only the copy in Sent or the user can
/// settle it.
#[derive(Debug, thiserror::Error)]
#[error("it is not known whether the message was sent")]
pub struct Unknown {
    /// What happened, or nothing when the caller stopped waiting.
    #[source]
    pub cause: Option<Broken>,
}

/// Why there is no yes from the server.
#[derive(Debug, thiserror::Error)]
pub enum SendError {
    /// Certainly not sent.
    #[error(transparent)]
    NotSent(#[from] NotSent),
    /// Perhaps sent.
    #[error(transparent)]
    Unknown(#[from] Unknown),
}
