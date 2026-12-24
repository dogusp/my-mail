//! What can go wrong with a mailbox on an IMAP server, sorted by what the sync engine does about it.
//!
//! A server explains itself in its own words, which can quote an address or a subject. They are kept
//! as [`ServerText`], for the "Details" the user opens, and are in no `Display` or `Debug`. What is
//! decided on is the code in brackets (RFC 5530).

use std::error::Error as StdError;
use std::fmt;
use std::io;
use std::sync::Arc;

use my_mail_net::sasl::SaslError;
use my_mail_net::{NetError, ServerText, UnusableCredential};

use crate::capability::Feature;
use crate::command::InvalidValue;
use crate::lexer::Malformed;
use crate::mutf7::InvalidName;
use crate::response::{Code, Status, StatusLine};
use crate::uids::UidValidity;

/// How a server refused a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerReply {
    command: &'static str,
    status: Status,
    code: Option<String>,
    text: ServerText,
}

impl ServerReply {
    pub(crate) fn new(command: &'static str, line: &StatusLine) -> Self {
        let code = match &line.code {
            Some(Code::Word(word)) => Some(word.clone()),
            Some(Code::TryCreate) => Some("TRYCREATE".to_owned()),
            Some(Code::ReadOnly) => Some("READ-ONLY".to_owned()),
            _ => None,
        };
        Self {
            command,
            status: line.status,
            code,
            text: line.text.clone(),
        }
    }

    /// The command it answered.
    #[must_use]
    pub fn command(&self) -> &'static str {
        self.command
    }

    /// `NO`, `BAD` or `BYE`.
    #[must_use]
    pub fn status(&self) -> Status {
        self.status
    }

    /// The code in capitals, such as `OVERQUOTA`.
    #[must_use]
    pub fn code(&self) -> Option<&str> {
        self.code.as_deref()
    }

    /// The server's words, for the user's eyes only.
    #[must_use]
    pub fn text(&self) -> &ServerText {
        &self.text
    }

    pub(crate) fn has(&self, codes: &[&str]) -> bool {
        self.code
            .as_deref()
            .is_some_and(|code| codes.contains(&code))
    }

    /// Whether the server is away or busy, which says nothing about what it was asked. A failure of its own (`SERVERBUG`,
    /// `CORRUPTION`) or a limit can be about the one thing it was asked, and stay.
    #[must_use]
    pub fn means_later(&self) -> bool {
        if self.has(&["UNAVAILABLE", "INUSE"]) {
            return true;
        }
        // `ALERT` only says that the user should read it. Any other code says more than the words do.
        if self.code.is_some() && !self.has(&["ALERT"]) {
            return false;
        }
        let text = self.text.for_user().to_ascii_lowercase();
        let later = [
            "try again later",
            "try later",
            "retry later",
            "temporarily unavailable",
            "temporary failure",
            "server unavailable",
            "server is unavailable",
            "service unavailable",
            "server busy",
            "server is busy",
            "throttled",
            // Exchange, while the mailbox behind it is away.
            "authenticated but not connected",
        ];
        // A full mailbox does not pass by itself.
        let stays = ["quota", "too large", "too big", "full"];
        later.iter().any(|words| text.contains(words))
            && !stays.iter().any(|word| text.contains(word))
    }

    /// Whether the server has enough connections of this user. Few servers use the codes; what the
    /// others write is known well enough (Dovecot, Gmail, Exchange, Cyrus).
    pub(crate) fn means_too_many_connections(&self) -> bool {
        if self.has(&["LIMIT", "INUSE"]) {
            return true;
        }
        let text = self.text.for_user().to_ascii_lowercase();
        // "Too many failed logins from this connection" is about the password.
        let about_the_password = [
            "login",
            "logon",
            "password",
            "passphrase",
            "attempt",
            "credential",
            "invalid",
            "incorrect",
            "denied",
            "failed",
        ];
        let too_many = [
            "too many",
            "maximum",
            "limit",
            "exceed",
            "simultaneous",
            "concurrent",
        ];
        text.contains("connection")
            && too_many.iter().any(|word| text.contains(word))
            && !about_the_password.iter().any(|word| text.contains(word))
            && ["too many", "maximum number", "limit", "exceeded"]
                .iter()
                .any(|words| text.contains(words))
    }
}

impl fmt::Display for ServerReply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let status = match self.status {
            Status::Ok => "OK",
            Status::No => "NO",
            Status::Bad => "BAD",
            Status::Bye => "BYE",
            Status::PreAuth => "PREAUTH",
        };
        write!(f, "{status} to {}", self.command)?;
        if let Some(code) = &self.code {
            write!(f, ", {code}")?;
        }
        Ok(())
    }
}

/// Why there is nothing to sign in with, sorted by what the sync engine does about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CredentialProblem {
    /// The user has to sign in or type the password again.
    SignInAgain,
    /// The service that gives tokens could not be reached.
    Offline,
    /// The keyring stayed locked.
    KeyringLocked,
    /// Anything else.
    Other,
}

/// There is nothing to sign in with: the source of the credential said why.
#[derive(Debug, thiserror::Error)]
#[error("nothing to sign in with ({problem:?})")]
pub struct CredentialUnavailable {
    problem: CredentialProblem,
    #[source]
    source: Option<Box<dyn StdError + Send + Sync>>,
}

impl CredentialUnavailable {
    /// A failure with its cause, if there is one to keep.
    #[must_use]
    pub fn new(
        problem: CredentialProblem,
        source: Option<Box<dyn StdError + Send + Sync>>,
    ) -> Self {
        Self { problem, source }
    }

    /// What kind of failure it is.
    #[must_use]
    pub fn problem(&self) -> CredentialProblem {
        self.problem
    }
}

/// What the sync engine does about an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ErrorKind {
    /// The user has to sign in again. Never tried again by itself: servers lock accounts.
    SignInAgain,
    /// No connection: work from the cache, try again when online.
    Offline,
    /// No connection that is secure: the server's certificate, or a server without encryption.
    /// Trying again does not help.
    NotSecure,
    /// The server's name was found on the network, not typed by the user, and leads into their own
    /// network ([`NetError::NotPublic`]). Try again later, as when offline: a hotel's network does this
    /// for a while. But it can be a company's own server, so offer to type the server in.
    PrivateServer,
    /// The server is busy or failing for now, or has too many connections: try again later.
    ServiceUnavailable,
    /// The folder's UIDs were given out anew: read the folder from the start.
    FolderRenumbered,
    /// The folder is gone.
    NotFound,
    /// The account may not do this.
    AccessDenied,
    /// The mailbox is full.
    QuotaExceeded,
    /// Nobody knows whether it was done: look first, then decide.
    OutcomeUnknown,
    /// Larger than the server takes.
    TooLarge,
    /// The connection is too slow for something of this size. The next time would hardly be better:
    /// repeat it only when the user says so.
    TooSlow,
    /// A folder of that name is already there.
    AlreadyExists,
    /// The server cannot do this.
    Unsupported,
    /// Anything else.
    Other,
}

/// Everything that can go wrong with a mailbox on an IMAP server.
///
/// `Display` and `Debug` hold no address, folder name, subject or word of the server, so an error
/// can be logged.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ImapError {
    /// No secure connection.
    #[error(transparent)]
    Net(#[from] NetError),

    /// Nothing to sign in with.
    #[error(transparent)]
    Credential(#[from] CredentialUnavailable),

    /// The user name or password has characters that no sign-in can carry.
    #[error(transparent)]
    UnusableCredential(#[from] UnusableCredential),

    /// The server refused the user name or the password, or access by IMAP is switched off.
    #[error("the server refused the sign-in ({0})")]
    SignInRefused(ServerReply),

    /// An earlier sign-in was refused; it is not tried again until there is something new to sign in
    /// with.
    #[error("the sign-in was refused before and is not repeated")]
    SignInNeeded,

    /// The server offers no way to sign in that my-mail uses.
    #[error("the server offers no sign-in method that can be used")]
    NoMechanism,

    /// The sign-in went wrong on the server's side.
    #[error(transparent)]
    Sasl(#[from] SaslError),

    /// The server has enough connections of this user.
    #[error("the server takes no more connections ({0})")]
    TooManyConnections(ServerReply),

    /// The server is failing or busy for now.
    #[error("the server is unavailable ({0})")]
    Unavailable(ServerReply),

    /// The server closed the connection.
    #[error("the server closed the connection{}", .0.as_ref().map(|reply| format!(" ({reply})")).unwrap_or_default())]
    Closed(Option<ServerReply>),

    /// The connection broke.
    #[error("the connection to the server failed")]
    Broken(#[source] io::Error),

    /// The server did not answer in time.
    #[error("the server did not answer in time")]
    Timeout,

    /// The connection, or the server, takes less than 1 KB a second of an upload. The message was not
    /// added.
    #[error("the connection is too slow for a message of this size")]
    TooSlow,

    /// The server broke the protocol.
    #[error(transparent)]
    Protocol(#[from] Malformed),

    /// The server speaks no IMAP that my-mail knows.
    #[error("the server is no IMAP server my-mail can use")]
    NotImap,

    /// A command that changes something was given and no result came: the connection broke, or the
    /// answer was unreadable. It may have been done.
    #[error("it is not known whether the server did what it was asked ({0})")]
    OutcomeUnknown(#[source] Arc<ImapError>),

    /// The folder's UIDs were given out anew; those known mean nothing any more. Whatever had been
    /// done before that was noticed is in the result it comes with.
    #[error("the server numbered the messages of the folder anew")]
    Renumbered {
        /// The new generation.
        now: UidValidity,
    },

    /// What was kept of the folder from the last time cannot be used: read it from the start.
    #[error("what is known of the folder cannot be used any more")]
    StartOver,

    /// The caller does not know the folder yet. That says nothing about whether it is there: try again later.
    #[error("the folder is not known here yet")]
    NotReady,

    /// The folder's messages have no lasting numbers, so nothing can be kept in step with it.
    #[error("the server gives the messages of the folder no lasting numbers")]
    NoUids,

    /// What the server lists is not what it counts, or it stopped in the middle without saying where.
    /// Nothing can be concluded from it, least of all that something is gone. Try again later.
    #[error("the server's list of messages is not complete")]
    Incomplete,

    /// The folder does not exist.
    #[error("the folder does not exist ({0})")]
    NotFound(ServerReply),

    /// The account may not do this.
    #[error("access denied ({0})")]
    AccessDenied(ServerReply),

    /// The folder can only be read.
    #[error("the folder can only be read")]
    ReadOnly,

    /// The mailbox is full.
    #[error("the mailbox is full ({0})")]
    QuotaExceeded(ServerReply),

    /// The server says the message is too large.
    #[error("too large for the server ({0})")]
    TooLarge(ServerReply),

    /// The message is larger than the server takes; nothing was sent.
    #[error("a message of {size} bytes is over the server's limit of {limit} bytes")]
    OverLimit {
        /// The message's size in bytes.
        size: u64,
        /// The server's limit in bytes.
        limit: u64,
    },

    /// A folder of that name is already there.
    #[error("a folder of that name already exists ({0})")]
    AlreadyExists(ServerReply),

    /// The server cannot do this; nothing was sent.
    #[error("the server cannot do this ({0:?})")]
    Unsupported(Feature),

    /// The folder takes no keywords of its own.
    #[error("the folder keeps no keywords")]
    NoKeywords,

    /// Any other refusal.
    #[error("the server refused ({0})")]
    Refused(ServerReply),

    /// Something that cannot be asked for; nothing was sent.
    #[error("not a usable request: {0}")]
    InvalidInput(&'static str),

    /// The content is larger than the caller allowed.
    #[error("the content is larger than {limit} bytes")]
    ContentTooLarge {
        /// The caller's limit.
        limit: u64,
    },

    /// The server has no such content.
    #[error("the message or the part is not there any more")]
    NoContent,

    /// The message to upload could not be read, or its size changed meanwhile.
    #[error("the message could not be read")]
    Source(#[source] io::Error),

    /// The content could not be written where it should go.
    #[error("the content could not be saved")]
    Destination(#[source] io::Error),

    /// The connection was left in the middle of a command and cannot be used any more.
    #[error("the connection was left in the middle of a command")]
    Interrupted,
}

impl ImapError {
    /// Sorts a refusal by its code.
    pub(crate) fn refused(command: &'static str, line: &StatusLine) -> Self {
        let reply = ServerReply::new(command, line);
        if reply.means_later() || reply.has(&["SERVERBUG", "CORRUPTION", "LIMIT"]) {
            Self::Unavailable(reply)
        } else if reply.has(&["NONEXISTENT", "TRYCREATE"]) {
            Self::NotFound(reply)
        } else if reply.has(&["NOPERM", "PRIVACYREQUIRED"]) {
            Self::AccessDenied(reply)
        } else if reply.has(&["READ-ONLY"]) {
            Self::ReadOnly
        } else if reply.has(&["OVERQUOTA"]) {
            Self::QuotaExceeded(reply)
        } else if reply.has(&["TOOBIG"]) {
            Self::TooLarge(reply)
        } else if reply.has(&["ALREADYEXISTS"]) {
            Self::AlreadyExists(reply)
        } else {
            Self::Refused(reply)
        }
    }

    /// Sorts a refused sign-in. `BAD` is no verdict on the password.
    pub(crate) fn sign_in(command: &'static str, line: &StatusLine) -> Self {
        let reply = ServerReply::new(command, line);
        if reply.has(&[
            "AUTHENTICATIONFAILED",
            "AUTHORIZATIONFAILED",
            "EXPIRED",
            "CONTACTADMIN",
        ]) {
            Self::SignInRefused(reply)
        } else if reply.means_too_many_connections() {
            Self::TooManyConnections(reply)
        } else if reply.has(&["UNAVAILABLE", "SERVERBUG", "CORRUPTION"]) {
            Self::Unavailable(reply)
        } else if line.status == Status::No {
            Self::SignInRefused(reply)
        } else {
            Self::Refused(reply)
        }
    }

    /// What to do about it.
    #[must_use]
    pub fn kind(&self) -> ErrorKind {
        match self {
            Self::Net(error) if error.is_offline() => ErrorKind::Offline,
            Self::Net(NetError::NotPublic) => ErrorKind::PrivateServer,
            Self::Net(_) | Self::Sasl(SaslError::ServerNotProven) => ErrorKind::NotSecure,
            Self::Credential(error) => match error.problem() {
                CredentialProblem::SignInAgain => ErrorKind::SignInAgain,
                CredentialProblem::Offline => ErrorKind::Offline,
                _ => ErrorKind::Other,
            },
            Self::SignInRefused(_) | Self::SignInNeeded | Self::UnusableCredential(_) => {
                ErrorKind::SignInAgain
            }
            Self::TooSlow => ErrorKind::TooSlow,
            Self::Closed(_) | Self::Broken(_) | Self::Timeout | Self::Interrupted => {
                ErrorKind::Offline
            }
            Self::TooManyConnections(_)
            | Self::Unavailable(_)
            | Self::Incomplete
            | Self::NotReady => ErrorKind::ServiceUnavailable,
            Self::Renumbered { .. } | Self::StartOver => ErrorKind::FolderRenumbered,
            Self::NotFound(_) | Self::NoContent => ErrorKind::NotFound,
            Self::AccessDenied(_) | Self::ReadOnly => ErrorKind::AccessDenied,
            Self::QuotaExceeded(_) => ErrorKind::QuotaExceeded,
            Self::OutcomeUnknown(_) => ErrorKind::OutcomeUnknown,
            Self::TooLarge(_) | Self::OverLimit { .. } | Self::ContentTooLarge { .. } => {
                ErrorKind::TooLarge
            }
            Self::AlreadyExists(_) => ErrorKind::AlreadyExists,
            Self::Unsupported(_)
            | Self::NoKeywords
            | Self::NoMechanism
            | Self::NotImap
            | Self::NoUids => ErrorKind::Unsupported,
            Self::Refused(_)
            | Self::Protocol(_)
            | Self::Sasl(_)
            | Self::InvalidInput(_)
            | Self::Source(_)
            | Self::Destination(_) => ErrorKind::Other,
        }
    }
}

impl From<InvalidValue> for ImapError {
    fn from(_: InvalidValue) -> Self {
        Self::InvalidInput("a value with a line break in it, or one that is too long")
    }
}

impl From<InvalidName> for ImapError {
    fn from(_: InvalidName) -> Self {
        Self::InvalidInput("not a usable folder name")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(status: Status, code: Option<&str>, text: &str) -> StatusLine {
        StatusLine {
            status,
            code: code.map(|code| Code::Word(code.to_owned())),
            text: ServerText::new(text.as_bytes()),
        }
    }

    #[test]
    fn refusals_are_sorted_by_their_code() {
        for (code, kind) in [
            ("NONEXISTENT", ErrorKind::NotFound),
            ("NOPERM", ErrorKind::AccessDenied),
            ("OVERQUOTA", ErrorKind::QuotaExceeded),
            ("TOOBIG", ErrorKind::TooLarge),
            ("ALREADYEXISTS", ErrorKind::AlreadyExists),
            ("UNAVAILABLE", ErrorKind::ServiceUnavailable),
            ("CANNOT", ErrorKind::Other),
        ] {
            let error = ImapError::refused("X", &line(Status::No, Some(code), "ann@example.org"));
            assert_eq!(error.kind(), kind, "{code}");
            let shown = format!("{error} {error:?}");
            assert!(shown.contains(code) && !shown.contains("ann@"), "{shown}");
        }
        let create = StatusLine {
            code: Some(Code::TryCreate),
            ..line(Status::No, None, "")
        };
        assert_eq!(ImapError::refused("X", &create).kind(), ErrorKind::NotFound);
        let read = StatusLine {
            code: Some(Code::ReadOnly),
            ..line(Status::No, None, "")
        };
        assert_eq!(
            ImapError::refused("X", &read).kind(),
            ErrorKind::AccessDenied
        );
    }

    #[test]
    fn a_refused_sign_in_is_told_from_a_full_server() {
        let kind =
            |status, code, text| ImapError::sign_in("LOGIN", &line(status, code, text)).kind();
        let no = Status::No;
        assert_eq!(kind(no, None, "LOGIN failed."), ErrorKind::SignInAgain);
        assert_eq!(
            kind(no, Some("AUTHENTICATIONFAILED"), "too many connections"),
            ErrorKind::SignInAgain
        );
        assert_eq!(
            kind(
                no,
                Some("ALERT"),
                "Too many simultaneous connections. (Failure)"
            ),
            ErrorKind::ServiceUnavailable
        );
        for text in [
            "Too many failed logins from this connection",
            "Login failed, connection limit for bad passwords",
            "Too many authentication attempts, connection limit exceeded",
        ] {
            assert_eq!(kind(no, None, text), ErrorKind::SignInAgain, "{text}");
        }
        assert_eq!(kind(no, Some("LIMIT"), ""), ErrorKind::ServiceUnavailable);
        assert_eq!(
            kind(no, Some("UNAVAILABLE"), "Internal error"),
            ErrorKind::ServiceUnavailable
        );
        assert_eq!(kind(Status::Bad, None, "Unknown command"), ErrorKind::Other);
        assert_eq!(
            kind(
                Status::Bye,
                None,
                "Maximum number of connections from user+IP exceeded"
            ),
            ErrorKind::ServiceUnavailable
        );
    }

    #[test]
    fn a_busy_server_is_known_by_its_code_or_its_words() {
        let later =
            |code, text| ServerReply::new("UID STORE", &line(Status::No, code, text)).means_later();
        assert!(later(Some("UNAVAILABLE"), "") && later(Some("INUSE"), ""));
        for text in [
            "Please try again later.",
            "Server Unavailable. 15",
            "Request is throttled. Suggested Backoff Time: 9000 milliseconds",
            "User is authenticated but not connected.",
        ] {
            assert!(later(None, text) && later(Some("ALERT"), text), "{text}");
            let error = ImapError::refused("X", &line(Status::No, None, text));
            assert_eq!(error.kind(), ErrorKind::ServiceUnavailable, "{text}");
            assert!(!later(Some("CANNOT"), text), "{text}");
        }
        for code in ["SERVERBUG", "CORRUPTION", "LIMIT", "OVERQUOTA"] {
            assert!(!later(Some(code), "try again later"), "{code}");
        }
        assert!(!later(None, "Not allowed"));
        assert!(!later(None, "Mailbox is full, try again later"));
        assert!(!later(None, "Quota exceeded, try again later"));
    }

    #[test]
    fn errors_have_words_and_kinds() {
        let unknown = ImapError::OutcomeUnknown(Arc::new(ImapError::Timeout));
        assert_eq!(unknown.kind(), ErrorKind::OutcomeUnknown);
        assert_eq!(
            unknown.to_string(),
            "it is not known whether the server did what it was asked (the server did not answer in time)"
        );
        assert_eq!(
            ImapError::Closed(None).to_string(),
            "the server closed the connection"
        );
        let bye = ServerReply::new("NOOP", &line(Status::Bye, None, "x"));
        assert_eq!(
            ImapError::Closed(Some(bye)).to_string(),
            "the server closed the connection (BYE to NOOP)"
        );
        let locked = CredentialUnavailable::new(CredentialProblem::KeyringLocked, None);
        assert_eq!(locked.problem(), CredentialProblem::KeyringLocked);
        assert_eq!(ImapError::from(locked).kind(), ErrorKind::Other);
        assert_eq!(
            ImapError::Net(NetError::NoStartTls).kind(),
            ErrorKind::NotSecure
        );
        assert_eq!(ImapError::Net(NetError::Timeout).kind(), ErrorKind::Offline);
        assert_eq!(ImapError::from(InvalidName).kind(), ErrorKind::Other);
        // Neither may look like a folder that is gone.
        assert_eq!(ImapError::StartOver.kind(), ErrorKind::FolderRenumbered);
        assert_eq!(ImapError::NotReady.kind(), ErrorKind::ServiceUnavailable);
    }
}
