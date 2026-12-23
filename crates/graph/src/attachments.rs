//! A message's attachments: what there is, and their content, streamed to wherever it goes.
//!
//! `GET /me/messages/{id}/attachments` (<https://learn.microsoft.com/graph/api/message-list-attachments>
//! and `attachment-get`, read 2026-12-22). Without a `$select` the list carries every file whole
//! (`contentBytes`, base64), so one is always sent. `contentId` belongs to the derived
//! `fileAttachment` and is selected through its type (`microsoft.graph.fileAttachment/contentId`,
//! `OData`'s form for it; Microsoft's pages show no example). The content comes from
//! `…/attachments/{id}/$value`: a file's own bytes, or an attached item as MIME (a message),
//! iCalendar (a meeting) or vCard (a contact). A link to a file in the cloud has no content
//! (`405`), and v1.0 does not say where it leads: the way there is the message in Outlook on the
//! web ([`MessageBody::web_link`]).

use std::fmt;

use my_mail_model::{SafeFileName, Timestamp};
use serde_json::{Map, Value};
use tokio::io::{AsyncWrite, AsyncWriteExt as _};
use url::Url;

use crate::bodies::{MessageBody, parse_body};
use crate::client::{GraphClient, IMMUTABLE_IDS, unexpected};
use crate::error::GraphError;
use crate::folders::{MAX_ID_LEN, boolean};
use crate::messages::{self, MAX_SUBJECT_CHARS, Mailbox, MessageId};
use crate::pages::{parse_object, string};
use crate::text;
use crate::tokens::AccessTokens;

/// The properties of an attachment asked for: everything but its content.
pub(crate) const ATTACHMENT_SELECT: &str =
    "id,name,contentType,size,isInline,microsoft.graph.fileAttachment/contentId";
/// `$expand`: the item an attachment is.
const EXPAND_ITEM: &str = "microsoft.graph.itemattachment/item";
/// The most attachments of one message. Exchange Online allows 250 on a message.
pub(crate) const MAX_ATTACHMENTS: usize = 1_000;
/// The longest name shown, in characters.
const MAX_SHOWN_NAME_CHARS: usize = 512;
/// The longest media type and the longest content id kept, in bytes (a header line's limit).
const MAX_HEADER_BYTES: usize = 998;

/// An attachment's id: opaque, as Graph gives it, and immutable
/// (`Prefer: IdType="ImmutableId"`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AttachmentId(String);

impl AttachmentId {
    /// An id stored earlier with [`AttachmentId::as_str`]. `None` unless it is a non-empty id of
    /// visible ASCII characters.
    #[must_use]
    pub fn from_stored(id: &str) -> Option<Self> {
        text::identifier(id, MAX_ID_LEN).map(Self)
    }

    /// The id as text, to store it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// What an attachment is, from its `@odata.type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachmentKind {
    /// A file.
    File,
    /// A message, meeting or contact of Outlook; which one, [`GraphClient::attached_item`] says.
    Item,
    /// A link to a file in the cloud. It cannot be downloaded.
    Link,
    /// A kind newer than this version.
    Other,
}

/// An attachment, without its content.
///
/// `Debug` shows neither its name nor its content id.
#[derive(Clone, PartialEq, Eq)]
pub struct Attachment {
    /// Its id.
    pub id: AttachmentId,
    /// What it is.
    pub kind: AttachmentKind,
    /// Its name as the sender wrote it, cleaned for one line, to show. Never a file name: use
    /// [`Attachment::file_name`].
    pub name: String,
    /// Its media type as the sender says it, in lower case (`application/pdf`); empty when not
    /// said. A claim, not a fact.
    pub media_type: String,
    /// Its size in bytes, as Exchange counts it: close to the file's, not equal to it. A link's
    /// is that of the link.
    pub size: u64,
    /// It is part of the body, such as a picture in the text.
    pub is_inline: bool,
    /// The name the body calls it by (`cid:…`), without the angle brackets.
    pub content_id: Option<String>,
}

impl fmt::Debug for Attachment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Attachment")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .field("size", &self.size)
            .field("is_inline", &self.is_inline)
            .finish_non_exhaustive()
    }
}

impl Attachment {
    /// The name to save it under. An attached item has a title and no file name: it gets the
    /// extension of a message; once the item is known, [`AttachedItem::file_name`] is right for
    /// every kind.
    #[must_use]
    pub fn file_name(&self) -> SafeFileName {
        match self.kind {
            AttachmentKind::Item => SafeFileName::with_extension(&self.name, "eml"),
            _ => SafeFileName::new(&self.name),
        }
    }
}

/// An item of Outlook attached to a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachedItem {
    /// A message.
    Message(Box<AttachedMessage>),
    /// A meeting: open it as a file (iCalendar).
    Event,
    /// A contact: open it as a file (vCard).
    Contact,
    /// Another kind.
    Other,
}

impl AttachedItem {
    /// The name to save the attachment under: its own, with the extension of what its content is.
    #[must_use]
    pub fn file_name(&self, attachment: &Attachment) -> SafeFileName {
        let extension = match self {
            Self::Message(_) => "eml",
            Self::Event => "ics",
            Self::Contact => "vcf",
            Self::Other => return SafeFileName::new(&attachment.name),
        };
        SafeFileName::with_extension(&attachment.name, extension)
    }
}

/// A message attached to a message, for reading in place. Its own attachments come only with the
/// whole of it ([`GraphClient::download_attachment`]).
///
/// `Debug` shows neither the subject nor the people.
#[derive(Clone, PartialEq, Eq)]
pub struct AttachedMessage {
    /// The subject, cleaned for one line.
    pub subject: String,
    /// Who it is from.
    pub from: Option<Mailbox>,
    /// The To recipients.
    pub to: Vec<Mailbox>,
    /// The Cc recipients.
    pub cc: Vec<Mailbox>,
    /// When it was sent.
    pub sent_at: Option<Timestamp>,
    /// Its body and the rest.
    pub body: MessageBody,
}

impl fmt::Debug for AttachedMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AttachedMessage")
            .field("sent_at", &self.sent_at)
            .field("body", &self.body)
            .finish_non_exhaustive()
    }
}

/// How far a download is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadProgress {
    /// The bytes written so far.
    pub received: u64,
    /// The bytes in all, when Graph says; [`Attachment::size`] is close otherwise.
    pub total: Option<u64>,
}

/// Why a download ended early. What was written by then is a part of the file: it must be thrown
/// away.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum DownloadError {
    /// Microsoft Graph or the way there failed.
    #[error(transparent)]
    Graph(#[from] GraphError),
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

impl<T: AccessTokens> GraphClient<T> {
    /// Everything attached to a message, inline parts included, without the content.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]; "not found" when the message does not exist (any more).
    pub async fn attachments(&self, message: &MessageId) -> Result<Vec<Attachment>, GraphError> {
        let mut url = self.me(["messages", message.as_str(), "attachments"]);
        url.query_pairs_mut()
            .append_pair("$select", ATTACHMENT_SELECT);
        self.whole_list(url, &[IMMUTABLE_IDS], MAX_ATTACHMENTS, parse_attachment)
            .await
    }

    /// What an attached item ([`AttachmentKind::Item`]) is, and an attached message's content;
    /// `None` when the message or the attachment does not exist (any more).
    ///
    /// # Errors
    ///
    /// Any [`GraphError`] but "not found".
    pub async fn attached_item(
        &self,
        message: &MessageId,
        attachment: &AttachmentId,
    ) -> Result<Option<AttachedItem>, GraphError> {
        let mut url = self.attachment_url(message, attachment, None);
        url.query_pairs_mut().append_pair("$expand", EXPAND_ITEM);
        let Some(answer) = self.get_item(url, &[IMMUTABLE_IDS]).await? else {
            return Ok(None);
        };
        parse_object(&answer.bytes)
            .and_then(|attachment| parse_item(&attachment))
            .map(Some)
            .map_err(|problem| unexpected(answer.status, problem))
    }

    /// Writes an attachment's content to `to` as it arrives, never holding it whole, and returns
    /// its length. `progress` is told after every piece written, and `to` is flushed at the end.
    ///
    /// More than `limit` bytes end it. **Dropping the future cancels it**: the connection is
    /// closed and nothing more is written. It is not taken up again where it stopped (Microsoft
    /// documents no ranges for it): after a failure, start over with an empty file.
    ///
    /// # Errors
    ///
    /// [`DownloadError`]; "not found" when the message or the attachment is gone.
    pub async fn download_attachment<W>(
        &self,
        message: &MessageId,
        attachment: &AttachmentId,
        to: &mut W,
        limit: u64,
        progress: impl FnMut(DownloadProgress) + Send,
    ) -> Result<u64, DownloadError>
    where
        W: AsyncWrite + Unpin + Send,
    {
        let url = self.attachment_url(message, attachment, Some("$value"));
        self.download(url, to, limit, progress).await
    }

    /// Writes a message as it is on the wire (`GET /me/messages/{id}/$value`, MIME) to `to`: for
    /// "Save as file (.eml)" and "View source". Everything else is as in
    /// [`GraphClient::download_attachment`].
    ///
    /// # Errors
    ///
    /// [`DownloadError`]; "not found" when the message is gone.
    pub async fn download_message<W>(
        &self,
        message: &MessageId,
        to: &mut W,
        limit: u64,
        progress: impl FnMut(DownloadProgress) + Send,
    ) -> Result<u64, DownloadError>
    where
        W: AsyncWrite + Unpin + Send,
    {
        let url = self.me(["messages", message.as_str(), "$value"]);
        self.download(url, to, limit, progress).await
    }

    fn attachment_url(
        &self,
        message: &MessageId,
        attachment: &AttachmentId,
        part: Option<&str>,
    ) -> Url {
        let path = [
            "messages",
            message.as_str(),
            "attachments",
            attachment.as_str(),
        ];
        self.me(path.into_iter().chain(part))
    }

    pub(crate) async fn download<W>(
        &self,
        url: Url,
        to: &mut W,
        limit: u64,
        mut progress: impl FnMut(DownloadProgress) + Send,
    ) -> Result<u64, DownloadError>
    where
        W: AsyncWrite + Unpin + Send,
    {
        let mut content = self.content(url).await?;
        let total = content.length();
        if total.is_some_and(|total| total > limit) {
            return Err(DownloadError::TooLarge { limit });
        }
        let mut received = 0_u64;
        while let Some(piece) = content.next().await? {
            let piece = piece.as_ref();
            received = received.saturating_add(u64::try_from(piece.len()).unwrap_or(u64::MAX));
            if received > limit {
                return Err(DownloadError::TooLarge { limit });
            }
            to.write_all(piece).await.map_err(DownloadError::Write)?;
            progress(DownloadProgress { received, total });
        }
        to.flush().await.map_err(DownloadError::Write)?;
        Ok(received)
    }
}

/// Reads an attachment of a list. Only its id must be there.
pub(crate) fn parse_attachment(value: &Value) -> Result<Attachment, &'static str> {
    let object = value.as_object().ok_or("an attachment is not an object")?;
    let header = |name: &str| {
        string(object, name)
            .map(str::trim)
            .filter(|value| {
                value.len() <= MAX_HEADER_BYTES
                    && value.bytes().all(|b| b.is_ascii_graphic() || b == b' ')
            })
            .unwrap_or_default()
    };
    Ok(Attachment {
        id: string(object, "id")
            .and_then(AttachmentId::from_stored)
            .ok_or("an attachment has no usable id")?,
        kind: match type_name(object) {
            Some("fileattachment") => AttachmentKind::File,
            Some("itemattachment") => AttachmentKind::Item,
            Some("referenceattachment") => AttachmentKind::Link,
            _ => AttachmentKind::Other,
        },
        name: string(object, "name")
            .map(|name| text::one_line(name, MAX_SHOWN_NAME_CHARS))
            .unwrap_or_default(),
        media_type: header("contentType")
            .split(';')
            .next()
            .unwrap_or_default()
            .trim_end()
            .to_ascii_lowercase(),
        size: object.get("size").and_then(Value::as_u64).unwrap_or(0),
        is_inline: object.get("isInline").and_then(boolean).unwrap_or(false),
        content_id: Some(header("contentId"))
            .map(|id| id.trim_start_matches('<').trim_end_matches('>'))
            .filter(|id| !id.is_empty())
            .map(str::to_owned),
    })
}

/// Reads an `itemAttachment` with its item.
pub(crate) fn parse_item(attachment: &Value) -> Result<AttachedItem, &'static str> {
    let value = attachment
        .get("item")
        .filter(|item| item.is_object())
        .ok_or("the attachment has no item")?;
    let item = value.as_object().ok_or("the attachment has no item")?;
    Ok(match type_name(item) {
        Some("event") => AttachedItem::Event,
        Some("contact") => AttachedItem::Contact,
        // An invitation is a message too.
        Some(name) if name == "message" || name.starts_with("eventmessage") => {
            let people = |name: &str| {
                item.get(name)
                    .and_then(messages::recipients)
                    .unwrap_or_default()
            };
            AttachedItem::Message(Box::new(AttachedMessage {
                subject: string(item, "subject")
                    .map(|subject| text::one_line(subject, MAX_SUBJECT_CHARS))
                    .unwrap_or_default(),
                from: item.get("from").and_then(messages::mailbox),
                to: people("toRecipients"),
                cc: people("ccRecipients"),
                sent_at: item.get("sentDateTime").and_then(messages::time),
                body: parse_body(value)?.body,
            }))
        }
        _ => AttachedItem::Other,
    })
}

/// The type a resource names itself with, without `#microsoft.graph.`, when it is one of those
/// known here.
fn type_name(object: &Map<String, Value>) -> Option<&'static str> {
    let name = string(object, "@odata.type")?;
    let name = name.trim_start_matches('#');
    [
        "fileattachment",
        "itemattachment",
        "referenceattachment",
        "message",
        "eventmessage",
        "eventmessagerequest",
        "eventmessageresponse",
        "event",
        "contact",
    ]
    .into_iter()
    .find(|known| {
        name.len() > PREFIX.len()
            && name.is_char_boundary(PREFIX.len())
            && name[..PREFIX.len()].eq_ignore_ascii_case(PREFIX)
            && name[PREFIX.len()..].eq_ignore_ascii_case(known)
    })
}

const PREFIX: &str = "microsoft.graph.";

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_kinds_are_told_apart() {
        let kind = |name: Value| {
            parse_attachment(&json!({"id": "a", "@odata.type": name}))
                .unwrap()
                .kind
        };
        assert_eq!(
            kind(json!("#microsoft.graph.fileAttachment")),
            AttachmentKind::File
        );
        // As the documentation's own example writes it.
        assert_eq!(
            kind(json!("microsoft.graph.fileAttachment")),
            AttachmentKind::File
        );
        assert_eq!(
            kind(json!("#microsoft.graph.itemAttachment")),
            AttachmentKind::Item
        );
        assert_eq!(
            kind(json!("#microsoft.graph.referenceAttachment")),
            AttachmentKind::Link
        );
        for other in [
            json!("#microsoft.graph.holoAttachment"),
            json!("fileAttachment"),
            json!("microsoft.graph.é"),
            json!(null),
        ] {
            assert_eq!(kind(other), AttachmentKind::Other);
        }
    }

    #[test]
    fn names_and_headers_are_not_trusted() {
        let attachment = parse_attachment(&json!({
            "id": "a",
            "@odata.type": "#microsoft.graph.fileAttachment",
            "name": "../invoice\u{202E}fdp.exe",
            "contentType": " Application/PDF; name=\"x\"",
            "size": 4096,
            "isInline": true,
            "contentId": "<image001.png@01D2>"
        }))
        .unwrap();
        assert_eq!(attachment.name, "../invoicefdp.exe");
        assert_eq!(attachment.file_name().as_str(), "_invoicefdp.exe");
        assert_eq!(attachment.media_type, "application/pdf");
        assert_eq!(attachment.size, 4096);
        assert!(attachment.is_inline);
        assert_eq!(attachment.content_id.as_deref(), Some("image001.png@01D2"));
        let shown = format!("{attachment:?}");
        assert!(!shown.contains("invoice") && !shown.contains("image001"));

        let odd = parse_attachment(&json!({
            "id": "a", "name": null, "contentType": "a\nb", "size": -4, "contentId": "é"
        }))
        .unwrap();
        assert_eq!(odd.name, "");
        assert_eq!(odd.file_name().as_str(), "attachment");
        assert_eq!(odd.media_type, "");
        assert_eq!(odd.size, 0);
        assert!(!odd.is_inline);
        assert_eq!(odd.content_id, None);
        // A device on Windows, and a letter as macOS writes it.
        for (name, expected) in [
            ("COM\u{b9}.txt", "_COM\u{b9}.txt"),
            ("CONIN$", "_CONIN$"),
            ("cafe\u{301}.pdf", "caf\u{e9}.pdf"),
        ] {
            let named = parse_attachment(&json!({"id": "a", "name": name})).unwrap();
            assert_eq!(named.file_name().as_str(), expected);
        }
        assert_eq!(
            parse_attachment(&json!({"name": "x"})).err(),
            Some("an attachment has no usable id")
        );
        assert_eq!(
            parse_attachment(&json!("x")).err(),
            Some("an attachment is not an object")
        );
    }

    #[test]
    fn an_attached_item_is_named_for_what_it_is() {
        let attachment = parse_attachment(&json!({
            "id": "a", "@odata.type": "#microsoft.graph.itemAttachment", "name": "Re: plans"
        }))
        .unwrap();
        assert_eq!(attachment.file_name().as_str(), "Re_ plans.eml");
        let item = |kind: &str| {
            parse_item(&json!({"item": {
                "@odata.type": kind,
                "subject": "Plans",
                "body": {"contentType": "text", "content": "Hi"}
            }}))
            .unwrap()
        };
        for (kind, name) in [
            ("#microsoft.graph.message", "Re_ plans.eml"),
            ("#microsoft.graph.eventMessageRequest", "Re_ plans.eml"),
            ("#microsoft.graph.event", "Re_ plans.ics"),
            ("#microsoft.graph.contact", "Re_ plans.vcf"),
            ("#microsoft.graph.newer", "Re_ plans"),
        ] {
            assert_eq!(item(kind).file_name(&attachment).as_str(), name, "{kind}");
        }
        let shown = format!("{:?}", item("#microsoft.graph.message"));
        assert!(!shown.contains("Plans"), "{shown}");
        for none in [json!({}), json!({"item": null}), json!({"item": 4})] {
            assert_eq!(parse_item(&none).err(), Some("the attachment has no item"));
        }
        assert!(parse_item(&json!({"item": {"@odata.type": "#microsoft.graph.message"}})).is_err());
    }
}
