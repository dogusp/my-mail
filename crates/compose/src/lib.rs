//! Writing mail: everything between the editor and the provider (ARCHITECTURE §8).
//!
//! This crate is rules only: no network, no storage, no clock, no Qt. It owns
//! - the [`Draft`] and what changed in it since it was saved ([`SavedState`]);
//! - who it goes to: reading typed and pasted addresses ([`parse_address_list`]), the recipient
//!   fields ([`RecipientList`]), and who an answer goes to ([`Original`]);
//! - its text: what the editor (`QTextDocument`) holds as clean, compact HTML and as plain text
//!   ([`Fragment`]), the quoted original ([`Quote`]), and the whole ([`Body`]);
//! - what is looked at before sending ([`check`]);
//! - the way out ([`OutboxItem`]): undo, waiting, sending, and never sending twice.
//!
//! No type here shows a name, an address, a subject, a file name or text in its `Debug` output.
//! Reading HTML is work that follows its size and sanitises what strangers wrote: call it on a
//! blocking thread (`tokio::task::spawn_blocking`), never on the interface's.

mod address_list;
mod body;
mod check;
mod date;
mod document;
mod draft;
mod fragment;
mod link;
mod mail_link;
mod markup;
mod media;
mod original;
mod outbox;
mod picture;
mod quote;
mod recipient;
mod scope;
mod selector;
mod sheet;
mod sight;
mod style;
mod thread;
mod write_html;
mod write_text;

pub use address_list::{AddressList, MAX_ADDRESS_LIST_BYTES, is_complete, parse_address_list};
pub use body::{Body, SavedBody};
pub use check::{
    AttachmentWords, Blocker, Checked, Field, MANY_PEOPLE, Mention, Warning, check, large_audience,
};
pub use date::SentAt;
pub use draft::{
    Answering, Attachment, AttachmentId, Changes, Draft, DraftSignature, Envelope, Parts, Save,
    SavedState, Sender, SignatureId,
};
pub use fragment::{
    Converted, Fragment, MAX_EDITOR_BYTES, MAX_EDITOR_TAGS, MAX_KEPT_BYTES, MAX_PICTURE_WIDTH,
    TextTooLong,
};
pub use link::link_target;
pub use mail_link::{MAX_MAIL_LINK_BYTES, MAX_MAIL_LINK_RECIPIENTS, MailLink, MailLinkError};
pub use original::{AnswerKind, AnswerRecipients, Original, OriginalBody, OwnAddresses};
pub use outbox::{
    AttemptId, Evidence, FailureReason, MAX_ATTEMPTS, NotNow, OutboxItem, Outcome, Record, State,
    UndoWindow, Wait,
};
pub use picture::{EmbeddedPicture, PictureSource, new_content_id};
pub use quote::Quote;
pub use recipient::{
    Added, AddressKey, InvalidRecipient, Recipient, RecipientEntry, RecipientGroup, RecipientList,
    RecipientProblem,
};
pub use thread::{MessageIdHeader, ParseMessageIdError, ThreadHeaders};
