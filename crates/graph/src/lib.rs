//! Microsoft Graph for my-mail: a mailbox's folders and message lists, kept current by delta
//! queries.
//!
//! One [`GraphClient`] per account, cloned where it is needed. It takes its access tokens from an
//! [`AccessTokens`] source (auth's [`Session`](my_mail_auth::Session), or the core's token
//! service) and follows auth's contract when Graph refuses one: reject it, take a new one, send
//! once more, report a second refusal.
//!
//! - **Folders**: [`GraphClient::folder_round`] reads `GET /me/mailFolders/delta` to its end and
//!   returns every change and the [`DeltaLink`] for the next round;
//!   [`GraphClient::well_known_folders`] finds Inbox, Drafts and the rest by their well-known
//!   names, whatever the mailbox's language calls them.
//! - **Messages**: [`GraphClient::message_delta`] reads one page of
//!   `GET /me/mailFolders/{id}/messages/delta` with the list's fields, newest first, with
//!   immutable ids; the caller stores each page and follows [`PageNext::More`] until
//!   [`PageNext::Done`] hands it the link of the next round.
//! - **The user's addresses**: [`GraphClient::mailbox_addresses`], for the "To me" filter.
//! - **Throttling** is normal: `429` and `503` are retried after their `Retry-After` (never
//!   sooner), other transient failures after a back-off with jitter, at most four requests run
//!   at once per mailbox, and a throttled answer holds the whole mailbox back.
//! - **Errors** are typed and sorted by what to do ([`GraphError::kind`]): sign in again, offline,
//!   throttled, start the delta round again, … Microsoft's own message is never kept or shown;
//!   its codes and request id are.
//!
//! The records ([`FolderRecord`], [`MessageRecord`]) are this crate's own: what Graph said,
//! cleaned. Nothing in them has been checked against the store; the sync engine maps them onto
//! my-mail-model's types. Text from a message is untrusted: it is cut to length and stripped of
//! control and bidirectional characters here, an address holding a control or invisible
//! character is dropped, and `Debug` never prints a subject, a name or an address.
//!
//! ```no_run
//! use my_mail_graph::{AccessTokens, GraphClient, GraphConfig, MessageDelta, MessageWindow, PageNext, WellKnownFolder};
//!
//! # async fn example(tokens: impl AccessTokens) -> Result<(), my_mail_graph::GraphError> {
//! let graph = GraphClient::new(GraphConfig::default(), tokens)?;
//! let folders = graph.folder_round(None).await?;
//! let known = graph.well_known_folders(&WellKnownFolder::FOLDER_PANE).await?;
//! if let Some(inbox) = known.get(WellKnownFolder::Inbox) {
//!     let mut page = graph
//!         .message_delta(MessageDelta::Start { folder: inbox, window: MessageWindow::All })
//!         .await?;
//!     loop {
//!         // Store page.changes here.
//!         match page.next {
//!             PageNext::More(next) => page = graph.message_delta(MessageDelta::Next(&next)).await?,
//!             PageNext::Done(delta_link) => {
//!                 // Keep delta_link.as_str() for the next round.
//!                 break;
//!             }
//!         }
//!     }
//! }
//! # let _ = folders;
//! # Ok(())
//! # }
//! ```

mod challenge;
mod client;
mod delta;
mod endpoint;
mod error;
mod folders;
mod limiter;
mod messages;
mod profile;
mod retry;
mod text;
mod tokens;

#[cfg(feature = "fuzzing")]
#[doc(hidden)]
pub mod fuzzing;

pub use client::{
    FolderDelta, GraphClient, GraphConfig, MessageDelta, MessageWindow, WellKnownFolders,
};
pub use delta::{DeltaLink, NextLink, Page, PageNext, RemovalReason, Round};
pub use endpoint::GraphEndpoint;
pub use error::{ErrorKind, GraphError, ServiceError};
pub use folders::{
    FolderChange, FolderField, FolderFields, FolderId, FolderKind, FolderRecord, WellKnownFolder,
};
pub use messages::{
    ConversationId, FlagStatus, Importance, Inference, ItemKind, Mailbox, MessageChange,
    MessageField, MessageFields, MessageId, MessageRecord,
};
pub use retry::RetryPolicy;
pub use tokens::{AccessTokens, TokenProblem, TokenUnavailable};
