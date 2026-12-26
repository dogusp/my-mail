//! An IMAP client for my-mail: any provider's mailbox, as far as its server goes.
//!
//! [`ImapClient`] keeps the connections of one mailbox and lends them out; a [`Connection`] does the
//! work: [`Connection::folders`], [`Connection::check_folder`] for what changed,
//! [`Connection::messages`] and [`Connection::download`] to read, [`Connection::change_flags`],
//! [`Connection::move_messages`] and [`Connection::delete_for_good`] to act,
//! [`Connection::append`], [`Connection::search`], and [`ImapClient::watch`] to wait for news. Every
//! operation uses the best the server offers and falls back to what every server can do.
//!
//! What it holds to:
//!
//! - **The server is untrusted input.** Lines, literals, nesting, numbers of answers, waits and memory
//!   have limits ([`Malformed`] ends a connection, a mail that is too large to describe is passed
//!   over), nothing recurses, and content is streamed in portions.
//! - **No password without verified encryption.** Only a [`my_mail_net::SecureStream`] signs in.
//! - **Never a plain `EXPUNGE` or `CLOSE`**: only the very messages named are ever removed.
//! - **What is not known is said to be unknown**: a change whose result was lost is
//!   [`ImapError::OutcomeUnknown`], or in the `unknown` set of an [`Acted`] or [`Moved`].
//! - **Nothing personal in logs or errors**: no address, folder, keyword, subject or word of the
//!   server; `Debug` leaves them out too.
//!
//! Headers and content are handed over raw, for the MIME reader. IMAP's own words stay in here.

mod act;
mod append;
mod capability;
mod changes;
mod client;
mod command;
mod connection;
mod copy;
mod error;
mod folders;
#[cfg(feature = "fuzzing")]
pub mod fuzzing;
mod gmail;
mod idle;
mod lexer;
mod marks;
mod mutf7;
mod response;
mod scan;
mod search;
mod session;
mod structure;
mod uids;

pub use act::{Acted, Flag, Moved, NewPlace};
pub use append::{NewMessage, OldMessage, Replaced};
pub use capability::{Capabilities, Feature};
pub use changes::{FolderChanges, FolderCheck, KnownFolder, SyncLevel};
pub use client::{Credentials, ImapClient, Lease, WatchEnd};
#[cfg(feature = "test-endpoints")]
pub use connection::Pipes;
pub use connection::{Connection, FolderRef, Greeted, ImapServer, OpenFolder, Security, Timeouts};
pub use error::{CredentialProblem, CredentialUnavailable, ErrorKind, ImapError, ServerReply};
pub use folders::{Role, ServerFolder};
pub use gmail::GmailLabel;
pub use idle::{Hints, IdleEnd, IdlePeriod};
pub use lexer::Malformed;
pub use mutf7::{InvalidName, MailboxName};
pub use response::{
    Flags, FolderStatus, GmailData, Keyword, ModSeq, ObjectId, PermanentFlags, Status,
};
pub use scan::{
    Content, FlagBatch, GmailIdBatch, GmailIds, HeaderBytes, MessageBatch, MessageFlags,
    MessageRecord, Preview,
};
pub use search::{Condition, Query, Term};
pub use structure::{Parameter, Part, PartKind, PartPath, Structure, UnreadableStructure};
pub use uids::{Uid, UidSet, UidValidity};
