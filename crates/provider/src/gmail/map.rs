//! From what Gmail says of a message to what my-mail keeps.
//!
//! | Missing or odd | What is kept |
//! |---|---|
//! | no moment of arrival | the date the sender wrote, else the Unix epoch: the message is at the end of the list, never lost |
//! | headers nobody can read | a message without sender and subject |
//! | an id my-mail cannot keep | no message; Gmail's never are |
//!
//! The list's form of a message names no parts, so whether there are files is told by its type (`multipart/mixed`), and that it is an
//! invitation is known once it is opened.

use my_mail_gmail::{Message, SystemLabel};
use my_mail_mime::{MessageView, Mime};
use my_mail_model::{
    Classification, FlagStatus, Importance, MessageProtection, Preview, References, RemoteMessage,
    Subject, Timestamp,
};

use super::labels::Labels;
use crate::reading::protection_of;
use crate::sync::{Placed, Whereabouts};

/// The date of a message nobody gives one for.
const NO_DATE: Timestamp = Timestamp::from_unix_millis(0);

/// What the kind of the whole message says.
fn protection(message: &MessageView<'_>) -> Option<MessageProtection> {
    // Only the header came: a multipart without its parts is read as a text.
    let kind = message.header("content-type")?;
    let (media, subtype) = kind.split(';').next()?.trim().split_once('/')?;
    protection_of(
        media.trim(),
        subtype.trim(),
        message.parameter("smime-type"),
    )
}

/// A message with where it is; `None` when my-mail cannot keep its id.
pub(super) fn placed(message: &Message, labels: &Labels) -> Option<Placed> {
    let mime = Mime::read(message.headers.to_message_header()).ok();
    let view = mime.as_ref().map(Mime::message);
    let view = view.as_ref();
    let marks = labels.marks(&message.labels);
    let draft = message.has(SystemLabel::Draft);
    let written_at = view.and_then(MessageView::date);
    let kind = view.and_then(|view| view.header("content-type"));
    Some(Placed {
        message: RemoteMessage {
            server_id: message.id.as_str().parse().ok()?,
            conversation: message
                .thread_id
                .as_ref()
                .and_then(|id| id.as_str().parse().ok()),
            from: view.and_then(MessageView::from),
            sender: view.and_then(MessageView::sender),
            to: view.map(|view| view.to().mailboxes).unwrap_or_default(),
            cc: view.map(|view| view.cc().mailboxes).unwrap_or_default(),
            subject: view.map_or_else(|| Subject::new(""), MessageView::subject),
            preview: Preview::new(&message.snippet),
            received_at: message.received_at.or(written_at).unwrap_or(NO_DATE),
            sent_at: written_at.filter(|_| !draft),
            read: !marks.unread,
            draft,
            flag: if marks.flagged {
                FlagStatus::Flagged
            } else {
                FlagStatus::NotFlagged
            },
            flag_dates: None,
            categories: marks.categories,
            importance: view.map_or(Importance::Normal, MessageView::importance),
            has_attachments: kind.is_some_and(|kind| {
                kind.trim_start()
                    .to_ascii_lowercase()
                    .starts_with("multipart/mixed")
            }),
            meeting: None,
            classification: Classification::Focused,
            size: message.size,
            protection: view.and_then(protection),
        },
        place: Some(Whereabouts::Places(marks.places)),
        // An id never changes here, and Gmail says which conversation it is.
        internet_id: None,
        references: References::default(),
    })
}
