//! Opening messages, fetching what is in them, and finding them at the server.

use std::fmt;

use my_mail_model::{Mailbox, MeetingMessage};
use my_mail_search::{Calendar, Places, Query};
use my_mail_store::BodyKind;

use crate::error::ProviderError;
use crate::sync::Placed;

/// The text of a message, not sanitised. `Debug` does not show it.
#[derive(Clone, PartialEq, Eq)]
pub struct Body {
    /// What it is written in.
    pub kind: BodyKind,
    /// The text.
    pub content: String,
    /// Where answers go, when the sender asked for another address than their own.
    pub reply_to: Vec<Mailbox>,
    /// The Bcc recipients: known only for mail the user sent or is writing.
    pub bcc: Vec<Mailbox>,
    /// The message in the provider's web mail.
    pub web_link: Option<String>,
    /// What it has to do with a meeting, where the list of messages could not say it and the text does (Gmail); `None` says
    /// nothing against what the list said.
    pub meeting: Option<MeetingMessage>,
    /// Whether the text is all there. A server can end too early, however often it is asked: then what came is here. It must not
    /// be kept, and the user has to be told.
    pub is_whole: bool,
}

impl fmt::Debug for Body {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Body")
            .field("kind", &self.kind)
            .field("bytes", &self.content.len())
            .finish_non_exhaustive()
    }
}

/// What a calendar sent with this method (RFC 5546) makes of the message it is in.
pub(crate) fn meeting_of(method: &[u8]) -> Option<MeetingMessage> {
    match method.to_ascii_lowercase().as_slice() {
        b"request" => Some(MeetingMessage::Request),
        b"reply" => Some(MeetingMessage::Response),
        // A calendar somebody sends along is a file, and nothing to answer.
        b"publish" => None,
        _ => Some(MeetingMessage::Notice),
    }
}

/// How far a download is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadProgress {
    /// The bytes that came.
    pub received: u64,
    /// The bytes in all, when the server says.
    pub total: Option<u64>,
}

/// Why a download ended early. What was written by then is a part of the file: it must be thrown away.
#[derive(Debug, thiserror::Error)]
pub enum DownloadError {
    /// The provider or the way there failed.
    #[error(transparent)]
    Provider(#[from] ProviderError),
    /// It is larger than the limit given.
    #[error("the file is larger than {limit} bytes")]
    TooLarge {
        /// The limit.
        limit: u64,
    },
    /// It could not be written.
    #[error("the file could not be written")]
    Write(#[source] std::io::Error),
}

/// What is searched for. Each client puts it in its server's own words.
#[derive(Debug, Clone, Copy)]
pub struct Search<'a> {
    /// What the user wrote.
    pub query: &'a Query,
    /// The accounts and folders it can name.
    pub places: &'a Places<'a>,
    /// The day it is, and what a week is.
    pub calendar: &'a Calendar,
}

/// What the server found.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Found {
    /// The messages, those sent last first.
    pub messages: Vec<Placed>,
    /// There may be more than the server gives.
    pub is_cut: bool,
}
