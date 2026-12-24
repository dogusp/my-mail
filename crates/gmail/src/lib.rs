//! Gmail for my-mail: Google's sign-in and the Gmail API, for one mailbox at a time.
//!
//! The user brings an OAuth client of their own ([`sign_in::GoogleClient`]): my-mail ships none.
//! [`sign_in::GoogleAuthenticator`] signs in with it, [`sign_in::GoogleSession`] keeps the access
//! token fresh, and [`GmailClient`] talks to `https://gmail.googleapis.com/`
//! (<https://developers.google.com/workspace/gmail/api/reference/rest>):
//!
//! - **Reading.** Lists of ids ([`GmailClient::message_page`]), rows in batches
//!   ([`GmailClient::message_summaries`]), one message with its parts
//!   ([`GmailClient::full_message`]) or byte for byte ([`GmailClient::raw_message`]), files as they
//!   arrive ([`GmailClient::download_attachment`]), conversations, labels with their counts.
//! - **What changed.** One cursor for the whole mailbox ([`GmailClient::changes_since`]). When Gmail
//!   no longer knows it ([`ErrorKind::HistoryExpired`]), an [`Inventory`] of ids and labels finds
//!   what is new, and [`GmailClient::look_at`] asks about every message that seems gone: a list
//!   alone never removes one.
//! - **Changing.** Labels, the bin and back ([`LabelChange`], [`GmailClient::trash`]). Nothing here
//!   deletes for good: that needs a permission my-mail does not ask for.
//! - **Writing.** Drafts, and sending them by their id alone, so that a lost answer can be settled
//!   ([`GmailClient::send_draft`], [`GmailClient::settle_send`]); old mail put in
//!   ([`GmailClient::insert_message`], [`GmailClient::insert_file`]).
//! - **Settings.** The automatic reply, filters, and the addresses to send from.
//!
//! Every request stays within the quota Google gives an account, waits when Google says so, and is
//! sent again only when that cannot do anything twice. Every error is a [`GmailError`] whose
//! [`GmailError::kind`] says what to do about it.
//!
//! What Gmail answers is untrusted: sizes, counts and depths are limited, ids are checked, and text
//! for the interface is cleaned. No log, error or `Debug` output holds a token, an address, a
//! subject or Google's message.
//!
//! The crate knows nothing of the rest of my-mail: headers and whole messages are given as bytes
//! for crates/mime, and the calendar and contacts have a crate of their own (`crates/google`), which
//! takes the same [`sign_in::GoogleSession`] and the same transport ([`service`]).
//!
//! ```no_run
//! use my_mail_gmail::sign_in::{GoogleAuthenticator, GoogleClient, SignInConfig, SignInRequest};
//!
//! # async fn example() -> Result<(), Box<dyn std::error::Error>> {
//! let client = GoogleClient::from_json(&std::fs::read("client_secret.json")?)?;
//! let authenticator = GoogleAuthenticator::new(SignInConfig::default())?;
//! let pending = authenticator
//!     .start_sign_in(SignInRequest::mail(client))
//!     .await?;
//! // Open `pending.authorization_url()` in the browser, then:
//! let signed_in = pending.finish().await?;
//! tracing::info!(account = ?signed_in.account, "signed in");
//! # Ok(())
//! # }
//! ```

mod budget;
mod client;
mod drafts;
mod endpoint;
mod error;
#[cfg(feature = "test-endpoints")]
pub mod fake;
#[cfg(feature = "fuzzing")]
#[doc(hidden)]
pub mod fuzzing;
mod history;
mod ids;
mod labels;
mod large_field;
mod lists;
mod marks;
mod messages;
mod multipart;
mod retry;
pub mod service;
mod settings;
pub mod sign_in;
mod text;
mod tokens;
mod uploads;

pub use budget::{Priority, QuotaBudget};
pub use client::{CHECK_HOLDS, GmailClient, GmailConfig};
pub use drafts::{Draft, Insertion, SendAttempt, Sent, Settled};
pub use endpoint::GmailEndpoint;
pub use error::{ErrorKind, GmailError, Limit, ServiceError};
pub use history::{Changes, HistoryEvent, HistoryPage, HistoryRecord, MessageChange};
pub use ids::{
    AttachmentId, DraftId, FilterId, HistoryId, LabelId, MessageId, PageToken, SystemLabel,
    ThreadId,
};
pub use labels::{
    LABEL_COLORS, Label, LabelColor, LabelCounts, LabelEdit, LabelVisibility, Profile,
};
pub use lists::{Difference, Doubtful, Inventory, ListPage, ListQuery, Listed, Looked};
pub use marks::{LabelChange, Marked};
pub use messages::{
    FullMessage, Headers, LIST_HEADERS, Message, Part, PartBody, RawMessage, Thread,
};
pub use my_mail_web::RetryPolicy;
pub use settings::{Filter, FilterAction, FilterCriteria, FilterSize, SendAs, Vacation};
pub use tokens::{AccessTokens, TokenProblem, TokenUnavailable};
pub use uploads::{MAX_DRAFT_BYTES, MAX_INSERT_BYTES, MessageFile};
