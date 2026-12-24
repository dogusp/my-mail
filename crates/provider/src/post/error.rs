//! Why a message was not sent, and what is done about it.

use my_mail_imap::{CredentialProblem, CredentialUnavailable};
use my_mail_net::sasl::SaslError;
use my_mail_net::{NetError, ServerText};
use my_mail_smtp::{Broken, NotSent, OpenError, RefusedRecipient, Reply, SignInError, Step};

use crate::error::ErrorKind;

/// A message that was **not sent**: whatever stands here, nobody gets it. `Display` names no server and no person, and can be
/// logged.
#[derive(Debug, thiserror::Error)]
pub enum PostError {
    /// There was nothing to sign in with.
    #[error(transparent)]
    Credential(#[from] CredentialUnavailable),
    /// There was no connection.
    #[error(transparent)]
    Open(#[from] OpenError),
    /// The server did not let the account in.
    #[error(transparent)]
    SignIn(#[from] SignInError),
    /// The message itself did not go.
    #[error(transparent)]
    NotSent(#[from] NotSent),
    /// The header of the bytes says who is in Bcc, which everybody would read. Nothing was said to the server.
    #[error("the message names those in Bcc")]
    NamesBcc,
    /// The bytes could not be read.
    #[error("the message could not be read")]
    Unreadable(#[source] std::io::Error),
}

/// What is done about a message that was not sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Next {
    /// The same bytes can go in a while; it counts as a try.
    Later,
    /// The server was not reached. The same bytes can go when there is a connection. It does not count as a try.
    WhenOnline,
    /// The server was reached and ended the conversation before the message was handed over. The same bytes go again for as long as it
    /// takes: it does not count as a try, but the pauses grow, and the message is shown as waiting, with this as the reason.
    Again,
    /// The user has to sign in, or to type the password again.
    SignIn,
    /// Trying again does not help; the user has to do something.
    Never(Refusal),
}

/// What stands against a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Refusal {
    /// The server does not take one of the recipients ([`PostError::refused_recipients`]).
    Recipients,
    /// The server does not take this sender from this account.
    Sender,
    /// The account may not send, or has sent as much as it may.
    Account,
    /// The message is larger than the server takes ([`PostError::size_limit`]).
    TooLarge,
    /// An address has letters outside ASCII and the server cannot send to such ones
    /// ([`PostError::international_address`]).
    International,
    /// A message attached to this one has text outside ASCII and the server does not take it. As a file it can go.
    EightBit,
    /// The connection is too slow for something of this size.
    TooSlow,
    /// The stored bytes cannot be read, or are no message. The fault is on this side.
    Damaged,
    /// Anything else; what the server said is in [`PostError::server_text`].
    Other,
}

impl PostError {
    /// What is done about it.
    #[must_use]
    pub fn next(&self) -> Next {
        match self {
            Self::Credential(error) => match error.problem() {
                CredentialProblem::SignInAgain => Next::SignIn,
                CredentialProblem::Offline => Next::WhenOnline,
                _ => Next::Later,
            },
            Self::Open(error) => match error {
                // A certificate that is not in order, too: the network may be a hotel's, for a while.
                OpenError::Net(_) => Next::WhenOnline,
                OpenError::Refused { reply, .. } if reply.is_temporary() => Next::Later,
                OpenError::Broken(broken) => after(broken),
                _ => Next::Never(Refusal::Other),
            },
            Self::SignIn(error) => match error {
                SignInError::Refused(reply) if reply.is_temporary() => Next::Later,
                SignInError::Refused(_) => Next::SignIn,
                SignInError::Broken(broken) => after(broken),
                SignInError::Sasl(SaslError::ServerNotProven) => Next::WhenOnline,
                error if error.is_temporary() => Next::Later,
                _ => Next::Never(Refusal::Other),
            },
            Self::NotSent(error) => not_sent(error),
            Self::NamesBcc | Self::Unreadable(_) => Next::Never(Refusal::Damaged),
        }
    }

    /// The kind that means the same at every provider, for the account's own status.
    #[must_use]
    pub fn kind(&self) -> ErrorKind {
        match self {
            Self::Open(OpenError::Net(NetError::NotPublic)) => return ErrorKind::PrivateServer,
            Self::Open(OpenError::Net(error)) if !error.is_offline() => {
                return ErrorKind::NotSecure;
            }
            Self::SignIn(SignInError::Sasl(SaslError::ServerNotProven)) => {
                return ErrorKind::NotSecure;
            }
            Self::SignIn(SignInError::NoMechanism) => return ErrorKind::Unsupported,
            Self::NotSent(NotSent::Stopped) => return ErrorKind::Cancelled,
            Self::Credential(error)
                if !matches!(
                    error.problem(),
                    CredentialProblem::SignInAgain | CredentialProblem::Offline
                ) =>
            {
                return ErrorKind::Other;
            }
            _ => {}
        }
        match self.next() {
            Next::Later | Next::Again => ErrorKind::ServiceUnavailable,
            Next::WhenOnline => ErrorKind::Offline,
            Next::SignIn => ErrorKind::SignInAgain,
            Next::Never(refusal) => match refusal {
                Refusal::Recipients => ErrorKind::InvalidRecipients,
                Refusal::Sender => ErrorKind::AccessDenied,
                Refusal::Account => ErrorKind::SendingLimit,
                Refusal::TooLarge => ErrorKind::TooLarge,
                Refusal::International | Refusal::EightBit => ErrorKind::Unsupported,
                Refusal::TooSlow => ErrorKind::TooSlow,
                Refusal::Damaged | Refusal::Other => ErrorKind::Other,
            },
        }
    }

    /// Whether the keyring stayed locked.
    #[must_use]
    pub fn is_keyring_locked(&self) -> bool {
        matches!(self, Self::Credential(error) if error.problem() == CredentialProblem::KeyringLocked)
    }

    /// Whether it did not go because the caller could not write down that it goes: the server had nothing against it.
    #[must_use]
    pub const fn is_not_marked(&self) -> bool {
        matches!(self, Self::NotSent(NotSent::NotMarked(_)))
    }

    /// Those the user has to be told of: refused for good, or for now when that is all there is. Not those of whom the server only said
    /// that the account may not send any more.
    #[must_use]
    pub fn refused_recipients(&self) -> Vec<&RefusedRecipient> {
        let Self::NotSent(NotSent::Recipients { refused, .. }) = self else {
            return Vec::new();
        };
        let for_good: Vec<_> = refused
            .iter()
            .filter(|one| !one.reply.is_temporary())
            .collect();
        if for_good.is_empty() {
            return refused.iter().collect();
        }
        for_good
            .into_iter()
            .filter(|one| !is_about_the_account(&one.reply))
            .collect()
    }

    /// The largest message the server takes, when this one was larger and the server had said so.
    #[must_use]
    pub const fn size_limit(&self) -> Option<u64> {
        match self {
            Self::NotSent(NotSent::TooLarge { limit }) => Some(*limit),
            _ => None,
        }
    }

    /// The address the server has no way to send to.
    #[must_use]
    pub const fn international_address(&self) -> Option<&my_mail_model::EmailAddress> {
        match self {
            Self::NotSent(NotSent::NeedsInternational(address)) => address.as_ref(),
            _ => None,
        }
    }

    /// The server's own words, for "Details". They can hold an address or a subject: never for a log. Those about recipients
    /// are with them.
    #[must_use]
    pub fn server_text(&self) -> Option<&ServerText> {
        if let Self::NotSent(NotSent::Recipients { refused, .. }) = self
            && self.refused_recipients().is_empty()
        {
            let mut about_us = refused.iter().map(|one| &one.reply);
            return about_us
                .find(|reply| is_about_the_account(reply))
                .map(Reply::text);
        }
        let (Self::Open(
            OpenError::Refused { reply, .. } | OpenError::Broken(Broken::Goodbye(reply)),
        )
        | Self::SignIn(
            SignInError::Refused(reply) | SignInError::Broken(Broken::Goodbye(reply)),
        )
        | Self::NotSent(
            NotSent::Refused { reply, .. } | NotSent::Broken(Broken::Goodbye(reply)),
        )) = self
        else {
            return None;
        };
        Some(reply.text())
    }
}

/// After a conversation that broke off.
fn after(broken: &Broken) -> Next {
    match broken {
        // Some servers do this every time. It may still pass, and may not pass in silence.
        Broken::Closed | Broken::Failed(_) | Broken::Timeout => Next::Again,
        Broken::Goodbye(reply) if reply.is_temporary() => Next::Later,
        // It speaks another language than SMTP, or does not want to talk to us.
        _ => Next::Never(Refusal::Other),
    }
}

fn not_sent(error: &NotSent) -> Next {
    match error {
        NotSent::Refused { reply, .. } if reply.is_temporary() => Next::Later,
        NotSent::Refused { step, reply } => Next::Never(refusal(*step, reply)),
        NotSent::Recipients { .. } if error.is_temporary() => Next::Later,
        NotSent::Recipients { refused, .. } => {
            let mut for_good = refused.iter().filter(|one| !one.reply.is_temporary());
            Next::Never(if for_good.all(|one| is_about_the_account(&one.reply)) {
                Refusal::Account
            } else {
                Refusal::Recipients
            })
        }
        NotSent::TooLarge { .. } => Next::Never(Refusal::TooLarge),
        NotSent::NeedsInternational(_) => Next::Never(Refusal::International),
        NotSent::Needs8Bit => Next::Never(Refusal::EightBit),
        NotSent::BadMessage(_) | NotSent::Unreadable(_) => Next::Never(Refusal::Damaged),
        // This computer's disk had no room, or my-mail is ending.
        NotSent::NotMarked(_) | NotSent::Stopped => Next::Later,
        NotSent::TooSlow => Next::Never(Refusal::TooSlow),
        NotSent::Broken(broken) => after(broken),
        _ => Next::Never(Refusal::Other),
    }
}

/// Whether a no for good says that the account may not send now, at whatever step: Gmail's "daily sending limit exceeded", or a
/// server that suddenly wants a sign-in for sending.
fn is_about_the_account(reply: &Reply) -> bool {
    let detail = reply.enhanced().map(|code| (code.subject, code.detail));
    !reply.is_temporary() && (detail == Some((4, 5)) || reply.code() == 530)
}

/// What a no for good to the sender or to the whole message is about. The enhanced code (RFC 3463) says it when there is one.
fn refusal(step: Step, reply: &Reply) -> Refusal {
    if reply.is_too_large() {
        return Refusal::TooLarge;
    }
    if is_about_the_account(reply) {
        return Refusal::Account;
    }
    let detail = reply.enhanced().map(|code| (code.subject, code.detail));
    match (detail, reply.code()) {
        // Exchange's "no permission to send as this sender" comes at any step.
        (Some((7, 60)), _) => Refusal::Sender,
        (Some((1, 7 | 8) | (7, 1)), _) | (None, 553) if step == Step::Sender => Refusal::Sender,
        _ => Refusal::Other,
    }
}
