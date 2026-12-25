//! Opening messages, fetching what is in them, and finding them at the server.

use std::fmt;

use my_mail_mime::MessageView;
use my_mail_model::{InternetId, Mailbox, MeetingMessage, MessageProtection, Timestamp};
use my_mail_search::{Calendar, Places, Query};
use my_mail_store::{AttachmentRecord, BodyKind};

use crate::error::ProviderError;
use crate::imap::reading::{File, Shown};
use crate::sender_check::SenderCheck;
use crate::sync::Placed;
use crate::{gmail, imap};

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
    /// What names it and what it answers, to write a draft on. `None` where its server knows a draft by its own id (Graph), and
    /// where its header could not be read to the end: such a draft is not opened for writing, as what it answers and who is in Bcc
    /// would be lost.
    pub names: Option<Names>,
    /// The message in the provider's web mail.
    pub web_link: Option<String>,
    /// What it has to do with a meeting, where the list of messages could not say it and the text does (Gmail); `None` says
    /// nothing against what the list said.
    pub meeting: Option<MeetingMessage>,
    /// The invitation in it, or the answer to one, for whoever judges it here. `None` without one, and at Microsoft, where Exchange
    /// judges.
    pub invitation: Option<MailInvitation>,
    /// Whether the text is all there. A server can end too early, however often it is asked: then what came is here. It must not
    /// be kept, and the user has to be told.
    pub is_whole: bool,
    /// Whether something in it is signed or encrypted, as far as the text's way here shows it. Then only the whole message as it
    /// came ([`Client::download`](crate::Client::download)) says what.
    pub is_protected: bool,
}

/// What a reader is shown of a message, or of what came out of one that was signed or encrypted.
#[derive(Clone, PartialEq, Eq)]
pub struct Readable {
    /// What the text is written in.
    pub kind: BodyKind,
    /// The text, whole.
    pub content: String,
    /// The files. The id of each is the number of its part in the message that was read.
    pub files: Vec<AttachmentRecord>,
    /// The numbers of the encrypted parts, as they stand in the text. They are among the files too.
    pub encrypted: Vec<String>,
}

impl fmt::Debug for Readable {
    /// Sizes only.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Readable")
            .field("kind", &self.kind)
            .field("bytes", &self.content.len())
            .field("files", &self.files.len())
            .field("encrypted", &self.encrypted.len())
            .finish()
    }
}

impl Readable {
    /// Reads what is shown of `message`, by the same rules as every text of a mail server. It takes time in proportion to its size.
    #[must_use]
    pub fn of(message: MessageView<'_>) -> Self {
        let mut shown = Shown::default();
        shown.add(message, None);
        let encrypted = std::mem::take(&mut shown.encrypted);
        let files = std::mem::take(&mut shown.files);
        let (kind, content) = shown.body();
        Self {
            kind,
            content,
            files: files.into_iter().filter_map(File::record).collect(),
            encrypted,
        }
    }
}

/// What the kind of a whole message says about its protection, in the list. `None` when it says nothing: a part of it can be
/// encrypted all the same.
pub(crate) fn protection_of(
    media: &str,
    subtype: &str,
    smime_type: Option<&str>,
) -> Option<MessageProtection> {
    let is = |one: &str, other: &str| one.eq_ignore_ascii_case(other);
    if is(media, "multipart") {
        return match () {
            () if is(subtype, "signed") => Some(MessageProtection::Signed),
            () if is(subtype, "encrypted") => Some(MessageProtection::Encrypted),
            () => None,
        };
    }
    let is_smime =
        is(media, "application") && (is(subtype, "pkcs7-mime") || is(subtype, "x-pkcs7-mime"));
    is_smime.then(|| {
        if smime_type.is_some_and(|kind| is(kind, "signed-data")) {
            MessageProtection::Signed
        } else {
            MessageProtection::Encrypted
        }
    })
}

/// The most that is read of all calendar texts of a message together, in bytes as they are sent. What is larger is a file.
pub(crate) const MAX_CALENDARS: u64 = 4 * 1024 * 1024;
/// How many calendar texts of a message are read. The rest are files.
pub(crate) const MOST_CALENDARS: usize = 20;

/// The calendar texts of a message that say what they are for (RFC 6047), as they came: a stranger's. `Debug` shows none of it.
#[derive(Clone, PartialEq, Eq)]
pub struct MailInvitation {
    /// The texts. Many programs send the same twice.
    pub parts: Vec<CalendarText>,
    /// What the message itself proves of who sent it. Whether the name shows another address is for the caller to look at.
    pub sender: SenderCheck,
    /// Whether nothing is missing that could be had. If not, the message must not be kept as read to the end.
    pub is_whole: bool,
}

/// One calendar text of a message.
#[derive(Clone, PartialEq, Eq)]
pub struct CalendarText {
    /// The method its `Content-Type` names.
    pub method: String,
    /// The text.
    pub text: String,
    /// The part as a file. The list of files leaves it out when it is no more than another form of the message's text.
    pub file: AttachmentRecord,
}

impl fmt::Debug for MailInvitation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MailInvitation")
            .field("parts", &self.parts)
            .field("sender", &self.sender)
            .field("is_whole", &self.is_whole)
            .finish()
    }
}

impl fmt::Debug for CalendarText {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CalendarText")
            .field("bytes", &self.text.len())
            .finish_non_exhaustive()
    }
}

/// How a message is known, and which it answers, as its header says it: untrusted.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Names {
    /// Its `Message-ID`.
    pub internet_id: Option<InternetId>,
    /// What it answers (`In-Reply-To`).
    pub in_reply_to: Vec<InternetId>,
    /// What came before it in the conversation (`References`), the oldest first.
    pub references: Vec<InternetId>,
    /// Its exact size in bytes, when the server says it.
    pub size: Option<u64>,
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
    /// There may be more that nobody can have.
    pub is_cut: bool,
    /// Where the rest begins, when there is more to be had.
    pub next: Option<SearchOn>,
    /// With a rest: what was received after this has been given, as far as anybody can tell. `None` when nothing is known of the
    /// rest, and then it may be newer than everything here.
    pub reached: Option<Timestamp>,
}

/// Where a search goes on: for the same query in the same place, and only while my-mail runs.
#[derive(Clone, PartialEq, Eq)]
pub struct SearchOn(pub(crate) Rest);

/// What each kind of mailbox remembers of a search.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Rest {
    Gmail(gmail::SearchRest),
    Imap(imap::SearchRest),
}

impl fmt::Debug for SearchOn {
    /// Without the names of folders.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self.0 {
            Rest::Gmail(_) => "SearchOn(Gmail)",
            Rest::Imap(_) => "SearchOn(Imap)",
        })
    }
}
