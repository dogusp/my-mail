//! What can go wrong, in the words the interface needs. No text here names a server, a person or an event; what a
//! server said is a [`ServerText`].

use std::time::Duration;

use my_mail_net::{Host, ServerText};

/// Why the network did not do its part. Trying again later can help.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Network {
    /// The name was not found, or no name server answered.
    #[error("the server's name could not be looked up")]
    Lookup,
    /// No connection could be made.
    #[error("the server could not be reached")]
    Unreachable,
    /// The connection broke.
    #[error("the connection to the server failed")]
    Broken,
    /// Nothing came in time.
    #[error("the server did not answer in time")]
    Timeout,
}

/// Why nobody knows whether the server is the one it says it is. There is no way past it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Certificate {
    /// It is for another name.
    #[error("the server's certificate is for another name")]
    WrongName,
    /// It has expired or is not valid yet; a wrong clock looks the same.
    #[error("the server's certificate is not valid at this time")]
    Date,
    /// Nobody this computer trusts vouches for it.
    #[error("the server's certificate is not trusted")]
    Untrusted,
    /// The secure connection failed for another reason.
    #[error("a secure connection to the server could not be made")]
    Other,
}

/// A server that a confirmed one sent my-mail to, and that nobody confirmed. It has seen nothing.
///
/// Once the user agreed: [`Service::allowing`](crate::Service::allowing).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtherHost {
    pub(crate) host: Host,
    pub(crate) port: u16,
}

impl OtherHost {
    /// Its name, to be shown.
    #[must_use]
    pub fn host(&self) -> &Host {
        &self.host
    }

    /// Its port.
    #[must_use]
    pub const fn port(&self) -> u16 {
        self.port
    }
}

/// What made an answer unusable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum BadAnswer {
    /// It is no XML, or not whole.
    #[error("it is not well-formed")]
    Malformed,
    /// It is larger than anything my-mail reads.
    #[error("it is too large")]
    TooLarge,
    /// It is something else than what was asked for, a web page for instance.
    #[error("it is something else")]
    SomethingElse,
    /// It leaves out what it must say, so what is missing in it says nothing.
    #[error("it is not complete")]
    Incomplete,
    /// It sends from place to place without an end.
    #[error("it leads in a circle")]
    Circle,
}

/// Why something at a calendar or contacts server did not work.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum DavError {
    /// The network. Nothing was changed at the server.
    #[error(transparent)]
    Offline(#[from] Network),

    /// Only the public internet was allowed, and the name leads into the user's own network. The user can type the
    /// server in, which allows it.
    #[error("the server's name leads into this network and not to the internet")]
    NotPublic,

    /// The server could not prove who it is.
    #[error(transparent)]
    Certificate(#[from] Certificate),

    /// The server sends my-mail to one that nobody confirmed. Nothing was sent there.
    #[error("the server points to another server")]
    OtherHost(OtherHost),

    /// The user name or password was refused, now or before: it is not tried a second time until
    /// [`Dav::replace_credential`](crate::Dav::replace_credential). With a token: it has to be renewed.
    #[error("the sign-in was refused")]
    SignInRefused,

    /// The server takes no password, or only in a way my-mail doesn't know.
    #[error("the server offers no way to sign in that can be used")]
    NoWayToSignIn,

    /// The user may not do this.
    #[error("the server does not allow this")]
    Forbidden(ServerText),

    /// The calendar or address book is not there (any more).
    #[error("there is nothing at this address")]
    NotFound,

    /// The server asks for patience.
    #[error("the server is busy")]
    Busy {
        /// For how long, if it says.
        retry_after: Option<Duration>,
    },

    /// The account has no room left.
    #[error("there is no room left at the server")]
    Full,

    /// The event or contact is larger than the server takes.
    #[error("this is too large for the server")]
    TooLarge {
        /// How large it may be, in bytes, if the server says.
        limit: Option<u64>,
    },

    /// The server refused what was sent, for a reason of its own.
    #[error("the server refused this ({status})")]
    Refused {
        /// The HTTP status.
        status: u16,
        /// The conditions it names, such as `valid-calendar-data`.
        conditions: Vec<String>,
        /// What it says.
        text: ServerText,
    },

    /// Something is wrong at the server.
    #[error("the server failed ({0})")]
    Server(u16),

    /// What came can't be used.
    #[error("the server's answer can't be used: {0}")]
    BadAnswer(#[from] BadAnswer),

    /// The server says of no calendar and no address book where it is.
    #[error("the server names no calendars and contacts of this account")]
    NoHome,

    /// The change may have been made or not, and the server could not be asked. **The same call again finds out**: it
    /// does nothing twice.
    #[error("nobody knows whether the change was made")]
    OutcomeUnknown,

    /// The server would tell people about this, and the user did not ask for that. Nothing was done.
    #[error("the server would tell people about this")]
    WouldTell,

    /// Whether the server invites people by itself could not be found out, so nobody knows who would hear of this, once or
    /// twice. Nothing was done. [`Dav::homes`](crate::Dav::homes) asks again.
    #[error("the server does not say whether it invites people by itself")]
    InvitationsUnknown,

    /// The server was asked twice and doesn't say whether it invites people by itself: **the user has to say what is to
    /// happen**. Nothing was done; it is done with [`Telling::Chosen`](crate::Telling::Chosen), which the caller may
    /// remember for the account.
    #[error(
        "the server does not say whether it invites people by itself, and the user has to decide"
    )]
    InvitationsUndecided {
        /// People are in it at the server already. Whatever is chosen, the server may write to them as well, and the user
        /// has to be told so. `false`: the server is told to leave them alone.
        server_may_tell: bool,
    },

    /// The event or contact could not be read whole; writing it would lose the rest. Nothing was done.
    #[error("this could not be read whole and can't be changed")]
    NotReadWhole,

    /// The server gives no version of it, so nobody could tell whether somebody else changed it. Nothing was done.
    #[error("the server gives no version, so this can't be changed safely")]
    NoVersion,

    /// Another event or contact is at the address that was chosen for the new one. Nothing was changed; it works with
    /// another name.
    #[error("something else has the chosen name")]
    NameTaken,

    /// The server can't do this.
    #[error("the server can't do this")]
    Unsupported,

    /// The HTTP client could not be made.
    #[error("the web client could not be started")]
    NoClient,
}

impl DavError {
    /// Whether trying again later can help by itself. A change is tried again by the very same call: it first finds out
    /// whether it was done. [`InvitationsUnknown`](Self::InvitationsUnknown) needs new [`Homes`](crate::Homes) first.
    #[must_use]
    pub const fn is_temporary(&self) -> bool {
        matches!(
            self,
            Self::Offline(_)
                | Self::NotPublic
                | Self::Busy { .. }
                | Self::Server(_)
                // A page to sign in at, before a server that is there again later.
                | Self::BadAnswer(BadAnswer::SomethingElse)
                | Self::OutcomeUnknown
                | Self::InvitationsUnknown
        )
    }

    /// Whether the server, or this crate, refused this very request, so that sending it again brings the same answer. What is about the
    /// server, the way to it or the account is none, and neither is an outcome nobody knows.
    #[must_use]
    pub const fn is_final(&self) -> bool {
        !self.is_temporary()
            && !matches!(
                self,
                Self::Certificate(_)
                    | Self::SignInRefused
                    | Self::NoWayToSignIn
                    | Self::NoHome
                    | Self::BadAnswer(BadAnswer::Incomplete)
            )
    }
}

/// A result of this crate.
pub type Result<T> = std::result::Result<T, DavError>;
