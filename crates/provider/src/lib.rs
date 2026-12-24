//! One mailbox, whoever keeps it.
//!
//! The clients (`crates/graph`, `crates/gmail`, `crates/imap`, `crates/smtp`) know nothing of each other or of this crate. What is
//! above them asks a [`Client`], which speaks in my-mail's own types, and sees what went wrong as an [`ErrorKind`] that
//! means the same for every provider.
//!
//! The words for what is sent and what is kept are the store's (`MessageWork`, `Answer`, `AttachmentRecord`). Nothing here
//! opens or touches the store itself.
//!
//! Nothing here logs a name, an address, a subject or a token.

pub mod calendar;
mod changes;
mod client;
pub mod contacts;
mod error;
pub mod gmail;
mod graph;
pub mod imap;
mod paths;
pub mod post;
mod reading;
mod replies;
mod sync;

pub use changes::{CategorySent, Deleted, FolderSent, MessagesSent, Told};
pub use client::Client;
pub use error::{ErrorKind, ProviderError};
pub use paths::FolderPaths;
pub use reading::{Body, DownloadError, DownloadProgress, Found, Search};
pub use replies::{AutomaticReplies, AutomaticRepliesChange, ReplyPeriod};
pub use sync::{
    FolderChanges, FolderRound, Heard, MessageNews, NewsError, NewsPage, PageOf, Placed,
    RenumberedPart, Roles, Whereabouts, is_elsewhere,
};
