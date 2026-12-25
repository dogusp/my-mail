//! A sealed message, and what its header says, by which its copy is known again.

use std::collections::BTreeSet;
use std::fmt;

use bytes::Bytes;
use my_mail_gmail::{Headers, Message};
use my_mail_mime::{MessageView, Mime};
use my_mail_model::{EmailAddress, InternetId, Subject, Timestamp, address_key};

use super::GmailPostError;

/// A sealed message for Gmail: the same bytes at every attempt, whose header names exactly those it goes to. Cheap to clone.
#[derive(Clone)]
pub struct GmailLetter {
    bytes: Bytes,
    internet_id: InternetId,
    /// In seconds, which is all a header has.
    written_at: i64,
    subject: Subject,
    people: People,
}

/// Everybody who gets a message, by field, as addresses are compared ([`address_key`]).
#[derive(Clone, PartialEq, Eq)]
struct People {
    to: BTreeSet<String>,
    cc: BTreeSet<String>,
    bcc: BTreeSet<String>,
}

impl People {
    fn of(message: &MessageView<'_>) -> Self {
        let set = |all: my_mail_mime::Addresses| {
            all.mailboxes.iter().map(|one| one.address.key()).collect()
        };
        Self {
            to: set(message.to()),
            cc: set(message.cc()),
            bcc: set(message.bcc()),
        }
    }

    fn everybody(&self) -> BTreeSet<&str> {
        let all = self.to.iter().chain(&self.cc).chain(&self.bcc);
        all.map(String::as_str).collect()
    }

    /// Whether somebody in Bcc is named beside others.
    fn has_bcc_among_others(&self) -> bool {
        !self.bcc.is_empty() && self.everybody().len() > 1
    }
}

impl fmt::Debug for GmailLetter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "GmailLetter({} bytes)", self.bytes.len())
    }
}

impl GmailLetter {
    /// Takes the bytes of a sealed message for `recipients`, which are those of the envelope it would have elsewhere. Only its header is
    /// read.
    ///
    /// Gmail delivers to everybody the header names, so it has to name these and nobody else: a readable message all of them, with
    /// Bcc; an encrypted one To and Cc **without** Bcc, or one person of Bcc alone, who is in a message of his own.
    ///
    /// # Errors
    ///
    /// [`GmailPostError::Damaged`] when it has no `Message-ID`, no date or nobody to go to: my-mail made it, so it is not whole.
    /// [`GmailPostError::WrongPeople`] when it would go to others than `recipients`, or would tell who is in Bcc.
    pub fn read<'a>(
        bytes: impl Into<Bytes>,
        recipients: impl IntoIterator<Item = &'a EmailAddress>,
    ) -> Result<Self, GmailPostError> {
        let bytes = bytes.into();
        let end = bytes
            .windows(4)
            .position(|four| four == b"\r\n\r\n")
            .ok_or(GmailPostError::Damaged)?;
        let mime = Mime::read(bytes[..end + 4].to_vec()).map_err(|_| GmailPostError::Damaged)?;
        let message = mime.message();
        let people = People::of(&message);
        let (Some(id), Some(written_at), false) = (
            message.header("message-id"),
            message.date(),
            people.everybody().is_empty(),
        ) else {
            return Err(GmailPostError::Damaged);
        };
        let meant: BTreeSet<String> = recipients
            .into_iter()
            .map(|one| address_key(one.as_str()))
            .collect();
        let is_for_them = people.everybody() == meant.iter().map(String::as_str).collect();
        if !is_for_them || (is_encrypted(&message) && people.has_bcc_among_others()) {
            tracing::error!("a message for Gmail names the wrong people and was not sent");
            return Err(GmailPostError::WrongPeople);
        }
        Ok(Self {
            internet_id: InternetId::new(&id).ok_or(GmailPostError::Damaged)?,
            written_at: seconds(written_at),
            subject: message.subject(),
            people,
            bytes,
        })
    }

    /// Its `Message-ID`.
    #[must_use]
    pub const fn internet_id(&self) -> &InternetId {
        &self.internet_id
    }

    /// The bytes, which are not copied.
    pub(super) fn bytes(&self) -> Bytes {
        self.bytes.clone()
    }

    /// Whether a message Gmail describes may be this one: the same date, to the second, and subject.
    pub(super) fn is_like(&self, message: &Message) -> bool {
        let Ok(mime) = Mime::read(message.headers.to_message_header()) else {
            return false;
        };
        let view = mime.message();
        view.date().map(seconds) == Some(self.written_at) && view.subject() == self.subject
    }

    /// Whether these headers name the same people in the same places.
    pub(super) fn has_these_people(&self, headers: &Headers) -> bool {
        Mime::read(headers.to_message_header())
            .is_ok_and(|mime| People::of(&mime.message()) == self.people)
    }
}

/// Whether others than its readers see only the header. What is not certainly just signed counts as encrypted.
fn is_encrypted(message: &MessageView<'_>) -> bool {
    let kind = message.header("content-type").unwrap_or_default();
    let kind = kind.split(';').next().unwrap_or_default().trim();
    let is_smime = ["application/pkcs7-mime", "application/x-pkcs7-mime"]
        .iter()
        .any(|smime| kind.eq_ignore_ascii_case(smime));
    let is_signed_only = message
        .parameter("smime-type")
        .is_some_and(|smime| smime.eq_ignore_ascii_case("signed-data"));
    kind.eq_ignore_ascii_case("multipart/encrypted") || (is_smime && !is_signed_only)
}

/// The subject of a message as Gmail describes it.
pub(super) fn subject_of(message: &Message) -> Subject {
    Mime::read(message.headers.to_message_header())
        .map(|mime| mime.message().subject())
        .unwrap_or_default()
}

fn seconds(time: Timestamp) -> i64 {
    time.unix_millis().div_euclid(1000)
}
