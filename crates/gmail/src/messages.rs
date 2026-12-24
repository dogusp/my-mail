//! Messages: what Gmail says of them, one at a time or in batches, and their content.
//!
//! Gmail answers in four forms
//! (<https://developers.google.com/workspace/gmail/api/reference/rest/v1/Format>): `minimal` (id,
//! labels, snippet), `metadata` (and the headers), `full` (and the parts, files left out) and `raw`
//! (the message as it travelled). The first two cost 20 quota units, the others 60.

use std::fmt;
use std::time::Duration;

use base64::Engine as _;
use base64::alphabet::URL_SAFE;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use my_mail_model::Timestamp;
use serde_json::Value;
use tokio::io::AsyncWrite;

use crate::GmailEndpoint;
use crate::client::{Call, GmailClient};
use crate::error::GmailError;
use crate::ids::{AttachmentId, HistoryId, LabelId, MessageId, SystemLabel, ThreadId};
use crate::multipart::BatchRequest;
use crate::text;
use crate::tokens::AccessTokens;

/// The headers asked for with a list ([`GmailClient::message_summaries`]): what a row shows, what
/// an answer needs, and `Content-Type`, which alone says that there may be files
/// (`multipart/mixed`): the `metadata` form names no parts. For certain, Gmail is asked with
/// `has:attachment` ([`ListQuery::matching`](crate::ListQuery::matching)).
pub const LIST_HEADERS: &[&str] = &[
    "From",
    "Sender",
    "To",
    "Cc",
    "Subject",
    "Date",
    "Message-ID",
    "In-Reply-To",
    "References",
    "Importance",
    "X-Priority",
    "Content-Type",
];

/// The longest snippet kept, in characters. Gmail's are about two hundred.
const MAX_SNIPPET_CHARS: usize = 512;
/// The most labels of one message kept. A mailbox has at most five thousand.
const MAX_LABELS: usize = 5_000;
/// The most header fields kept of one part.
const MAX_HEADER_FIELDS: usize = 20_000;
/// The most parts read of one message, and how deep: crates/mime's limits.
const MAX_PARTS: usize = 10_000;
const MAX_DEPTH: usize = 64;
/// The longest file name or media type kept, in characters.
const MAX_NAME_CHARS: usize = 1_024;
/// The largest message read whole: what crates/mime takes.
const MAX_RAW_BYTES: u64 = 512 * 1024 * 1024;
/// The largest file fetched. Gmail takes messages of at most 150 MB (`messages.import`).
const MAX_ATTACHMENT_BYTES: u64 = MAX_RAW_BYTES;

/// The quota units of `messages.get`, by form.
const UNITS_SMALL: u32 = 20;
const UNITS_WHOLE: u32 = 60;

/// How Gmail writes bytes in JSON; padding is accepted, though it is not always there.
const BASE64: GeneralPurpose = GeneralPurpose::new(
    &URL_SAFE,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

/// Header fields as Gmail gives them, in order. The values are the sender's: untrusted, and
/// possibly encoded (RFC 2047); crates/mime reads them ([`Headers::to_message_header`]).
///
/// `Debug` shows only how many there are.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Headers(Vec<(String, String)>);

impl fmt::Debug for Headers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Headers({})", self.0.len())
    }
}

impl Headers {
    /// The first field of this name, whatever its case.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&str> {
        self.iter()
            .find(|(known, _)| known.eq_ignore_ascii_case(name))
            .map(|(_, value)| value)
    }

    /// Every field, in order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
    }

    /// The fields as the header of a message (RFC 5322), which crates/mime reads like any other. A
    /// line break inside a value becomes a space, so that a value stays one field; a name that is
    /// none is left out.
    #[must_use]
    pub fn to_message_header(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for (name, value) in self.iter() {
            // RFC 5322 §3.6.8: visible ASCII but the colon.
            if name.is_empty() || !name.bytes().all(|b| b.is_ascii_graphic() && b != b':') {
                continue;
            }
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(b": ");
            out.extend(value.bytes().map(|byte| {
                if matches!(byte, b'\r' | b'\n' | 0) {
                    b' '
                } else {
                    byte
                }
            }));
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(b"\r\n");
        out
    }

    fn parse(value: &Value) -> Self {
        Self(
            value
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|field| {
                    Some((
                        field["name"].as_str()?.to_owned(),
                        field["value"].as_str()?.to_owned(),
                    ))
                })
                .take(MAX_HEADER_FIELDS)
                .collect(),
        )
    }
}

/// A message as Gmail describes it, without its content.
///
/// A field that Gmail left out or wrote in an odd way is empty; only the id has to be there.
/// `Debug` shows ids, labels and times, never the snippet or a header.
#[derive(Clone, PartialEq, Eq)]
pub struct Message {
    /// Its id.
    pub id: MessageId,
    /// Its conversation.
    pub thread_id: Option<ThreadId>,
    /// Its labels: where it is, whether it was read, and the user's own.
    pub labels: Vec<LabelId>,
    /// The last change of it.
    pub history_id: Option<HistoryId>,
    /// When Gmail took it, "which determines ordering in the inbox".
    pub received_at: Option<Timestamp>,
    /// The start of its text, for one line. It is text, never HTML.
    pub snippet: String,
    /// About how many bytes it has.
    pub size: Option<u64>,
    /// Its headers: those asked for, or all, or none, by the form asked for.
    pub headers: Headers,
}

impl fmt::Debug for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Message")
            .field("id", &self.id)
            .field("thread_id", &self.thread_id)
            .field("labels", &self.labels)
            .field("history_id", &self.history_id)
            .field("received_at", &self.received_at)
            .field("size", &self.size)
            .field("headers", &self.headers)
            .finish_non_exhaustive()
    }
}

impl Message {
    /// Whether it has this system label.
    #[must_use]
    pub fn has(&self, label: SystemLabel) -> bool {
        self.labels
            .iter()
            .any(|known| known.as_str() == label.as_str())
    }

    pub(crate) fn parse(value: &Value) -> Result<Self, &'static str> {
        Ok(Self {
            id: message_id(value)?,
            thread_id: value["threadId"].as_str().and_then(ThreadId::new),
            labels: label_ids(&value["labelIds"]),
            history_id: number(&value["historyId"]).map(HistoryId::new),
            received_at: number(&value["internalDate"])
                .and_then(|millis| i64::try_from(millis).ok())
                .map(Timestamp::from_unix_millis),
            snippet: text::one_line(
                &text::unescape(value["snippet"].as_str().unwrap_or_default()),
                MAX_SNIPPET_CHARS,
            ),
            size: number(&value["sizeEstimate"]),
            headers: Headers::parse(&value["payload"]["headers"]),
        })
    }
}

pub(crate) fn message_id(value: &Value) -> Result<MessageId, &'static str> {
    value["id"]
        .as_str()
        .and_then(MessageId::new)
        .ok_or("a message in the answer has no usable id")
}

/// 64-bit numbers are texts in Google's JSON, smaller ones are numbers; both are read.
pub(crate) fn number(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
}

pub(crate) fn label_ids(value: &Value) -> Vec<LabelId> {
    let mut labels: Vec<LabelId> = Vec::new();
    for label in value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|label| label.as_str().and_then(LabelId::new))
        .take(MAX_LABELS)
    {
        if !labels.contains(&label) {
            labels.push(label);
        }
    }
    labels
}

/// A message with its content: the `full` form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FullMessage {
    /// What Gmail says of it, with all its headers.
    pub message: Message,
    /// Its content; the first part is the message itself.
    pub content: Option<Part>,
    /// Parts were left out: the message has more, or deeper ones, than are read.
    pub is_cut: bool,
}

/// One part of a message, as Gmail took it apart.
///
/// `Debug` shows its shape, never its file name, headers or text.
#[derive(Clone, PartialEq, Eq)]
pub struct Part {
    /// "The immutable ID of the message part": `0`, `1.2`, or nothing for the outermost. By it an
    /// attachment is found again.
    pub id: String,
    /// Its media type (`text/html`), as the sender wrote it, in lower case.
    pub media_type: String,
    /// The file name the sender gave, for one line; not a name to save under.
    pub file_name: Option<String>,
    /// Its headers; the outermost part's are the message's.
    pub headers: Headers,
    /// How many bytes its content has.
    pub size: u64,
    /// Its content.
    pub body: PartBody,
    /// The parts inside it.
    pub parts: Vec<Part>,
}

impl fmt::Debug for Part {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Part")
            .field("id", &self.id)
            .field("media_type", &self.media_type)
            .field("file_name", &self.file_name.is_some())
            .field("headers", &self.headers)
            .field("size", &self.size)
            .field("body", &self.body)
            .field("parts", &self.parts)
            .finish()
    }
}

/// The content of a part.
#[derive(Clone, PartialEq, Eq)]
pub enum PartBody {
    /// It has none: a container, or an empty text.
    Empty,
    /// Here it is, with its transfer encoding undone. Which charset a text is in, its
    /// `Content-Type` says; crates/mime decodes it.
    Here(Vec<u8>),
    /// To be fetched with [`GmailClient::download_attachment`].
    Apart(AttachmentId),
}

impl fmt::Debug for PartBody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("Empty"),
            Self::Here(bytes) => write!(f, "Here({} bytes)", bytes.len()),
            Self::Apart(_) => f.write_str("Apart"),
        }
    }
}

impl Part {
    /// Every part, this one first, in the order they are in the message.
    pub fn all(&self) -> impl Iterator<Item = &Self> {
        let mut open = vec![self];
        std::iter::from_fn(move || {
            let part = open.pop()?;
            open.extend(part.parts.iter().rev());
            Some(part)
        })
    }
}

/// How much of a message's structure is still read.
struct Room {
    parts: usize,
    cut: bool,
}

impl FullMessage {
    pub(crate) fn parse(value: &Value) -> Result<Self, &'static str> {
        let message = Message::parse(value)?;
        let mut room = Room {
            parts: MAX_PARTS,
            cut: false,
        };
        let content = value
            .get("payload")
            .filter(|payload| payload.is_object())
            .map(|payload| part(payload, 0, &mut room))
            .transpose()?
            .flatten();
        Ok(Self {
            message,
            content,
            is_cut: room.cut,
        })
    }
}

fn part(value: &Value, depth: usize, room: &mut Room) -> Result<Option<Part>, &'static str> {
    if depth >= MAX_DEPTH || room.parts == 0 {
        room.cut = true;
        return Ok(None);
    }
    room.parts -= 1;
    let body = &value["body"];
    let content = match (body["data"].as_str(), body["attachmentId"].as_str()) {
        (_, Some(id)) => PartBody::Apart(
            AttachmentId::new(id).ok_or("an attachment in the answer has no usable id")?,
        ),
        (Some(data), None) if !data.is_empty() => PartBody::Here(
            BASE64
                .decode(data)
                .map_err(|_| "a part in the answer is not base64url")?,
        ),
        _ => PartBody::Empty,
    };
    let mut parts = Vec::new();
    for inner in value["parts"].as_array().into_iter().flatten() {
        parts.extend(part(inner, depth + 1, room)?);
    }
    let line =
        |field: &str| text::one_line(value[field].as_str().unwrap_or_default(), MAX_NAME_CHARS);
    Ok(Some(Part {
        id: value["partId"]
            .as_str()
            .and_then(|id| text::identifier(id, MAX_NAME_CHARS))
            .unwrap_or_default(),
        media_type: line("mimeType").to_ascii_lowercase(),
        file_name: Some(line("filename")).filter(|name| !name.is_empty()),
        headers: Headers::parse(&value["headers"]),
        size: number(&body["size"]).unwrap_or(0),
        body: content,
        parts,
    }))
}

/// A message as it travelled, for crates/mime to read. `Debug` never shows it.
#[derive(Clone, PartialEq, Eq)]
pub struct RawMessage {
    /// What Gmail says of it, without headers.
    pub message: Message,
    /// The message (RFC 5322), byte for byte.
    pub bytes: Vec<u8>,
}

impl fmt::Debug for RawMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RawMessage")
            .field("message", &self.message)
            .field("bytes", &self.bytes.len())
            .finish()
    }
}

/// A conversation with its messages, the oldest first as Gmail orders them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thread {
    /// Its id.
    pub id: ThreadId,
    /// The last change of it.
    pub history_id: Option<HistoryId>,
    /// Its messages, with the headers of a list.
    pub messages: Vec<Message>,
}

impl Thread {
    fn parse(value: &Value) -> Result<Self, &'static str> {
        Ok(Self {
            id: value["id"]
                .as_str()
                .and_then(ThreadId::new)
                .ok_or("a conversation in the answer has no usable id")?,
            history_id: number(&value["historyId"]).map(HistoryId::new),
            messages: value["messages"]
                .as_array()
                .into_iter()
                .flatten()
                .map(Message::parse)
                .collect::<Result<_, _>>()?,
        })
    }
}

fn minimal_query(url: &mut url::Url) {
    url.query_pairs_mut().append_pair("format", "minimal");
}

/// `format=metadata` with the headers of a list.
fn metadata_query(url: &mut url::Url) {
    let mut query = url.query_pairs_mut();
    query.append_pair("format", "metadata");
    for header in LIST_HEADERS {
        query.append_pair("metadataHeaders", header);
    }
}

impl<T: AccessTokens> GmailClient<T> {
    /// The messages with these ids, with the headers of a list ([`LIST_HEADERS`]), in the order
    /// asked; `None` for one that is gone. Twenty quota units each, in batches.
    ///
    /// # Errors
    ///
    /// The first failure of a batch or of a message in it. Ask for few at a time (a hundred) and
    /// store what came: what follows a failure is lost with it.
    pub async fn message_summaries(
        &self,
        ids: &[MessageId],
    ) -> Result<Vec<Option<Message>>, GmailError> {
        self.many(ids, metadata_query).await
    }

    /// The labels and snippets of these messages, without headers: for messages whose rest is
    /// known. The price is the same.
    ///
    /// # Errors
    ///
    /// As [`GmailClient::message_summaries`].
    pub async fn message_labels(
        &self,
        ids: &[MessageId],
    ) -> Result<Vec<Option<Message>>, GmailError> {
        self.many(ids, minimal_query).await
    }

    /// As [`GmailClient::message_summaries`], but Gmail's failure at one message is that one's answer, and hides no other.
    ///
    /// # Errors
    ///
    /// A failure of a request as a whole.
    pub async fn message_summaries_each(
        &self,
        ids: &[MessageId],
    ) -> Result<Vec<Result<Option<Message>, GmailError>>, GmailError> {
        self.many_each(ids, metadata_query).await
    }

    /// As [`GmailClient::message_labels`], but Gmail's failure at one message is that one's answer, and hides no other.
    ///
    /// # Errors
    ///
    /// A failure of a request as a whole.
    pub async fn message_labels_each(
        &self,
        ids: &[MessageId],
    ) -> Result<Vec<Result<Option<Message>, GmailError>>, GmailError> {
        self.many_each(ids, minimal_query).await
    }

    async fn many(
        &self,
        ids: &[MessageId],
        query: impl Fn(&mut url::Url),
    ) -> Result<Vec<Option<Message>>, GmailError> {
        self.many_each(ids, query).await?.into_iter().collect()
    }

    async fn many_each(
        &self,
        ids: &[MessageId],
        query: impl Fn(&mut url::Url),
    ) -> Result<Vec<Result<Option<Message>, GmailError>>, GmailError> {
        let requests: Vec<BatchRequest> = ids
            .iter()
            .map(|id| {
                let mut url = self.me(["messages", id.as_str()]);
                query(&mut url);
                BatchRequest {
                    method: "GET",
                    path: GmailEndpoint::path_in_batch(&url),
                    json: None,
                }
            })
            .collect();
        let answers = self.batch(&requests, UNITS_SMALL).await?;
        Ok(answers
            .into_iter()
            .zip(ids)
            .map(|(answer, id)| match answer {
                Ok(answer) => answer
                    .read(|value| same(id, Message::parse(value)?))
                    .map(Some),
                Err(error) if error.is_not_found() => Ok(None),
                Err(error) => Err(error),
            })
            .collect())
    }

    /// One message with its content, files apart; `None` when it is gone. Sixty quota units.
    ///
    /// A message nested deeper than about sixty levels is more than JSON is read to here and ends
    /// in [`GmailError::UnexpectedResponse`]; [`GmailClient::raw_message`] still reads it.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`] but "not found".
    pub async fn full_message(&self, id: &MessageId) -> Result<Option<FullMessage>, GmailError> {
        let mut url = self.me(["messages", id.as_str()]);
        url.query_pairs_mut().append_pair("format", "full");
        let answer = self.json_if_there(&Call::get(url, UNITS_WHOLE)).await?;
        answer
            .map(|answer| answer.read(FullMessage::parse))
            .transpose()
    }

    /// One message as it travelled; `None` when it is gone. Sixty quota units, and every file is in
    /// it.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`] but "not found".
    pub async fn raw_message(&self, id: &MessageId) -> Result<Option<RawMessage>, GmailError> {
        let mut url = self.me(["messages", id.as_str()]);
        url.query_pairs_mut().append_pair("format", "raw");
        let mut bytes = Vec::new();
        let call = Call::download(url, UNITS_WHOLE);
        match self
            .large_field(&call, "raw", MAX_RAW_BYTES, &mut bytes)
            .await
        {
            Ok((answer, _)) => answer
                .read(Message::parse)
                .map(|message| Some(RawMessage { message, bytes })),
            Err(error) if error.is_not_found() => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Writes a message as it travelled to `out` as it arrives, and gives its size. Sixty quota units. For one that is kept as a
    /// file; [`GmailClient::raw_message`] holds it in memory.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`]; [`GmailError::Write`] when `out` fails. After an error a part of it may be written.
    pub async fn download_message(
        &self,
        id: &MessageId,
        out: &mut (impl AsyncWrite + Unpin + ?Sized),
    ) -> Result<u64, GmailError> {
        let mut url = self.me(["messages", id.as_str()]);
        url.query_pairs_mut().append_pair("format", "raw");
        let call = Call::download(url, UNITS_WHOLE);
        self.large_field(&call, "raw", MAX_RAW_BYTES, out)
            .await
            .map(|(_, length)| length)
    }

    /// Writes the content of an attachment to `out` as it arrives, and gives its size. Twenty quota
    /// units.
    ///
    /// The id must come from an answer of just now ([`AttachmentId`]). After an error a part of the
    /// file may be written: start again with an empty one.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`]; [`GmailError::Write`] when `out` fails.
    pub async fn download_attachment(
        &self,
        message: &MessageId,
        attachment: &AttachmentId,
        out: &mut (impl AsyncWrite + Unpin + ?Sized),
    ) -> Result<u64, GmailError> {
        let url = self.me([
            "messages",
            message.as_str(),
            "attachments",
            attachment.as_str(),
        ]);
        let call = Call::download(url, UNITS_SMALL);
        self.large_field(&call, "data", MAX_ATTACHMENT_BYTES, out)
            .await
            .map(|(_, length)| length)
    }

    /// A conversation with all its messages, with the headers of a list; `None` when it is gone.
    /// Forty quota units, however many messages it has: cheaper than its messages one by one from
    /// three on.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`] but "not found".
    pub async fn thread(&self, id: &ThreadId) -> Result<Option<Thread>, GmailError> {
        let mut url = self.me(["threads", id.as_str()]);
        metadata_query(&mut url);
        let answer = self.json_if_there(&Call::get(url, 40)).await?;
        answer.map(|answer| answer.read(Thread::parse)).transpose()
    }
}

/// The message asked for, or a refusal: an answer about another one is never stored as this one.
fn same(id: &MessageId, message: Message) -> Result<Message, &'static str> {
    if message.id == *id {
        Ok(message)
    } else {
        Err("the answer is about another message")
    }
}

/// How long ago a message may have been taken by Gmail and still count as sent after `at`: clocks
/// differ.
pub(crate) const CLOCK_ROOM: Duration = Duration::from_mins(2);

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use serde_json::json;

    use super::*;

    #[test]
    fn a_message_is_read_with_what_it_has() {
        let message = Message::parse(&json!({
            "id": "18c1", "threadId": "18c0", "labelIds": ["INBOX", "UNREAD", "INBOX", "Label_1", 7, "a b"],
            "snippet": "Ada &amp; Bob\nsay", "historyId": "9007199254740993", "internalDate": "1766484000000",
            "sizeEstimate": 1234,
            "payload": {"headers": [{"name": "Subject", "value": "Greetings"}, {"name": "X"}, 3]},
        }))
        .unwrap();
        assert_eq!(message.id.as_str(), "18c1");
        assert_eq!(message.labels.len(), 3);
        assert!(message.has(SystemLabel::Unread) && !message.has(SystemLabel::Trash));
        assert_eq!(message.history_id.unwrap().get(), 9_007_199_254_740_993);
        assert_eq!(
            message.received_at.unwrap().unix_millis(),
            1_766_484_000_000
        );
        assert_eq!(message.snippet, "Ada & Bob say");
        assert_eq!(message.size, Some(1234));
        assert_eq!(message.headers.get("subject"), Some("Greetings"));
        assert_eq!(message.headers.get("x"), None);
        let shown = format!("{message:?}");
        assert!(
            !shown.contains("Ada") && !shown.contains("Greet"),
            "{shown}"
        );

        let bare =
            Message::parse(&json!({"id": "x", "historyId": -1, "labelIds": "INBOX"})).unwrap();
        assert_eq!((bare.history_id, bare.labels.len()), (None, 0));
        for bad in [
            json!({}),
            json!({"id": ""}),
            json!({"id": 5}),
            json!([]),
            json!(null),
        ] {
            assert!(Message::parse(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn headers_become_the_header_of_a_message() {
        let headers = Headers::parse(&json!([
            {"name": "From", "value": "Ada <ada@example.com>"},
            {"name": "Subject", "value": "one\r\nBcc: forged@example.com"},
            {"name": "Bad name", "value": "x"},
            {"name": "Bad:name", "value": "x"},
            {"name": "", "value": "x"},
            {"name": "To", "value": "Jos\u{e9} <jose@example.com>"},
        ]));
        let bytes = headers.to_message_header();
        assert_eq!(
            String::from_utf8(bytes.clone()).unwrap(),
            "From: Ada <ada@example.com>\r\nSubject: one  Bcc: forged@example.com\r\n\
             To: Jos\u{e9} <jose@example.com>\r\n\r\n"
        );
        // crates/mime reads it as it reads the header of any message.
        let mime = my_mail_mime::Mime::read(bytes).unwrap();
        let mime = mime.message();
        assert_eq!(mime.from().unwrap().address.as_str(), "ada@example.com");
        assert_eq!(mime.header("Bcc"), None);
    }

    #[test]
    fn the_parts_are_read_in_order() {
        let full = FullMessage::parse(&json!({
            "id": "1",
            "payload": {
                "partId": "", "mimeType": "Multipart/Mixed", "filename": "",
                "headers": [{"name": "Subject", "value": "Hi"}], "body": {"size": 0},
                "parts": [
                    {"partId": "0", "mimeType": "text/plain", "filename": "", "body": {"size": 2, "data": "SGk="}},
                    {"partId": "1", "mimeType": "application/pdf", "filename": "plan\n.pdf",
                     "body": {"attachmentId": "ANGjdJ-_", "size": 5000}},
                    {"partId": "2", "mimeType": "text/plain", "body": {"size": 0, "data": ""}},
                ],
            },
        }))
        .unwrap();
        assert!(!full.is_cut);
        let content = full.content.as_ref().unwrap();
        let ids: Vec<&str> = content.all().map(|part| part.id.as_str()).collect();
        assert_eq!(ids, ["", "0", "1", "2"]);
        assert_eq!(content.media_type, "multipart/mixed");
        assert_eq!(content.parts[0].body, PartBody::Here(b"Hi".to_vec()));
        assert_eq!(content.parts[1].file_name.as_deref(), Some("plan .pdf"));
        assert!(matches!(content.parts[1].body, PartBody::Apart(_)));
        assert_eq!(content.parts[2].body, PartBody::Empty);
        let shown = format!("{full:?}");
        assert!(!shown.contains("plan") && !shown.contains("Hi"), "{shown}");
    }

    #[test]
    fn odd_content_is_refused_or_cut() {
        let with = |payload: Value| FullMessage::parse(&json!({"id": "1", "payload": payload}));
        assert!(with(json!({"body": {"data": "a b"}})).is_err());
        assert!(with(json!({"body": {"attachmentId": "a b"}})).is_err());
        assert_eq!(with(json!("x")).unwrap().content, None);
        let mut deep = json!({"mimeType": "text/plain"});
        for _ in 0..MAX_DEPTH + 5 {
            deep = json!({"mimeType": "multipart/mixed", "parts": [deep]});
        }
        let full = with(deep).unwrap();
        assert!(full.is_cut);
        assert_eq!(full.content.unwrap().all().count(), MAX_DEPTH);
        let wide = with(json!({"parts": vec![json!({}); MAX_PARTS + 1]})).unwrap();
        assert!(wide.is_cut);
        assert_eq!(wide.content.unwrap().all().count(), MAX_PARTS);
    }

    #[test]
    fn another_message_is_not_taken_for_the_one_asked() {
        let id = MessageId::new("a").unwrap();
        let other = Message::parse(&json!({"id": "b"})).unwrap();
        assert!(same(&id, other).is_err());
    }

    proptest! {
        #[test]
        fn a_header_never_gives_a_field_nobody_wrote(
            fields in prop::collection::vec(("\\PC{0,10}", any::<String>()), 0..6),
        ) {
            let headers = Headers(fields.clone());
            let block = headers.to_message_header();
            let lines = block.split(|byte| *byte == b'\n').filter(|line| line.len() > 1).count();
            prop_assert!(lines <= fields.len());
        }
    }
}
