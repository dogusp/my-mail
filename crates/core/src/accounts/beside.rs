//! What the interface says and is told about the calendars and contacts beside an account's mail server (`CalDAV`,
//! `CardDAV`). Each of the two has one [`BesideState`]; they come together, since a page shows both.
//!
//! Everything here carries names of servers or passwords, so `Debug` leaves them out.

use std::fmt;

use my_mail_model::AccountId;

use super::adding::{ServerName, TypedPassword};
use super::view::LocalProblem;

/// Which of the two.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BesideKind {
    /// The calendars.
    Calendars,
    /// The contacts.
    Contacts,
}

/// What the user does about them. One that doesn't belong to the state that is shown is ignored: it was pressed just before
/// that changed.
#[derive(Clone, PartialEq, Eq)]
pub enum BesideCommand {
    /// Say how it stands.
    Show {
        /// The account.
        account: AccountId,
    },
    /// Look for those the account has none of yet, as after it was added.
    Look {
        /// The account.
        account: AccountId,
    },
    /// The server that was named is the user's ([`BesideState::Confirm`]): the mail's password may go there.
    Use {
        /// The account.
        account: AccountId,
        /// Which.
        kind: BesideKind,
        /// The server the user was shown. Where another one is asked about by now, nothing is sent and the question comes again.
        server: ServerName,
    },
    /// The user names the server.
    Enter {
        /// The account.
        account: AccountId,
        /// Which.
        kind: BesideKind,
        /// Its name, or the address its page shows.
        address: String,
        /// The user name there; empty for the usual one.
        user: String,
        /// The password there; `None` for the mail's.
        password: Option<TypedPassword>,
    },
    /// A password of its own for the server, where the mail's was refused ([`BesideState::NeedsPassword`]) or the one before
    /// stopped working.
    SignIn {
        /// The account.
        account: AccountId,
        /// Which.
        kind: BesideKind,
        /// The server the user was shown, as in [`Self::Use`].
        server: ServerName,
        /// The user name there; empty for the usual one.
        user: String,
        /// The password.
        password: TypedPassword,
    },
    /// The password may go to the further server too ([`BesideState::OtherServer`]).
    Allow {
        /// The account.
        account: AccountId,
        /// Which.
        kind: BesideKind,
        /// The server the user was shown, as in [`Self::Use`].
        server: ServerName,
        /// Its port.
        port: u16,
    },
    /// Once more what did not work, with what was typed.
    TryAgain {
        /// The account.
        account: AccountId,
        /// Which.
        kind: BesideKind,
    },
    /// The account is to have none, or the named server is not the user's.
    Leave {
        /// The account.
        account: AccountId,
        /// Which.
        kind: BesideKind,
    },
}

impl fmt::Debug for BesideCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (name, kind) = match self {
            Self::Show { .. } => ("Show", None),
            Self::Look { .. } => ("Look", None),
            Self::Use { kind, .. } => ("Use", Some(kind)),
            Self::Enter { kind, .. } => ("Enter", Some(kind)),
            Self::SignIn { kind, .. } => ("SignIn", Some(kind)),
            Self::Allow { kind, .. } => ("Allow", Some(kind)),
            Self::TryAgain { kind, .. } => ("TryAgain", Some(kind)),
            Self::Leave { kind, .. } => ("Leave", Some(kind)),
        };
        match kind {
            Some(kind) => f.debug_tuple(name).field(kind).finish(),
            None => f.write_str(name),
        }
    }
}

/// How it stands with both.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Beside {
    /// The account.
    pub account: AccountId,
    /// Its calendars.
    pub calendars: BesideState,
    /// Its contacts.
    pub contacts: BesideState,
    /// The server that was asked last for the calendars, named or typed: whom [`BesideState::Failed`] is about. `None`
    /// before there is one.
    pub calendars_at: Option<ServerName>,
    /// The same for the contacts.
    pub contacts_at: Option<ServerName>,
}

/// How it stands with one of them.
#[derive(Clone, Default, PartialEq, Eq)]
pub enum BesideState {
    /// The account has none, and nobody looked in this run.
    #[default]
    Unknown,
    /// They are being looked for. Neither the address nor a password is sent for it.
    Looking,
    /// Nobody names any, or the server has none for this account.
    Nothing,
    /// The user wants none here ([`BesideCommand::Leave`]). Nothing is looked for until [`BesideCommand::Enter`].
    Declined,
    /// Somebody else than the user and my-mail named the server, which could be forged: [`BesideCommand::Use`] or
    /// [`BesideCommand::Leave`]. Nothing was sent there.
    Confirm {
        /// The server.
        server: ServerName,
        /// Whether it belongs to somebody else than the address does.
        is_elsewhere: bool,
    },
    /// The server is asked with the password.
    Checking {
        /// The server.
        server: ServerName,
    },
    /// The server did not take the password; it wants one of its own, or another than the one that was typed for it.
    NeedsPassword {
        /// The server.
        server: ServerName,
        /// The user name it was tried with.
        user: String,
        /// The password it refused was one of its own, not the mail's.
        refused_own: bool,
    },
    /// The server sends my-mail to another one, which has seen nothing: [`BesideCommand::Allow`] or
    /// [`BesideCommand::Leave`].
    OtherServer {
        /// The other server.
        server: ServerName,
        /// Its port.
        port: u16,
    },
    /// The account has them.
    There {
        /// Where.
        server: ServerName,
        /// With a password of its own, not that of the mail.
        own_password: bool,
    },
    /// It did not work. Nothing was changed.
    Failed(BesideProblem),
}

impl fmt::Debug for BesideState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unknown => "Unknown",
            Self::Looking => "Looking",
            Self::Nothing => "Nothing",
            Self::Declined => "Declined",
            Self::Confirm { .. } => "Confirm",
            Self::Checking { .. } => "Checking",
            Self::NeedsPassword { .. } => "NeedsPassword",
            Self::OtherServer { .. } => "OtherServer",
            Self::There { .. } => "There",
            Self::Failed(problem) => return f.debug_tuple("Failed").field(problem).finish(),
        })
    }
}

/// Why it did not work.
#[derive(Clone, PartialEq, Eq)]
pub enum BesideProblem {
    /// Nobody answered.
    Offline,
    /// The server is in the user's own network, and somebody else named it. The user can type it
    /// ([`BesideCommand::Enter`]).
    InsideNetwork,
    /// The server could not prove who it is. There is no way past it.
    Certificate {
        /// For "Details".
        details: String,
    },
    /// What was typed is no address of a server.
    BadAddress,
    /// What was typed begins with `http:`. Nothing is used without encryption.
    NoEncryption,
    /// The server takes no password, or only in a way my-mail doesn't know.
    NoWayToSignIn,
    /// The keyring is locked; [`BesideCommand::TryAgain`] asks the user to open it.
    KeyringLocked,
    /// There is no keyring.
    NoKeyring,
    /// The mail needs its password first.
    MailNeedsPassword,
    /// Something on this computer failed.
    Local {
        /// Which part.
        problem: LocalProblem,
        /// For "Details".
        details: String,
    },
    /// Anything else the server did.
    Other {
        /// For "Details".
        details: String,
    },
}

impl fmt::Debug for BesideProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Offline => "Offline",
            Self::InsideNetwork => "InsideNetwork",
            Self::Certificate { .. } => "Certificate",
            Self::BadAddress => "BadAddress",
            Self::NoEncryption => "NoEncryption",
            Self::NoWayToSignIn => "NoWayToSignIn",
            Self::KeyringLocked => "KeyringLocked",
            Self::NoKeyring => "NoKeyring",
            Self::MailNeedsPassword => "MailNeedsPassword",
            Self::Local { .. } => "Local",
            Self::Other { .. } => "Other",
        })
    }
}
