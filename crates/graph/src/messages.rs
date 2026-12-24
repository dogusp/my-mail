//! Messages as a list shows them: what `GET /me/mailFolders/{id}/messages/delta` returns with the
//! list's `$select`.
//!
//! The message resource (<https://learn.microsoft.com/graph/api/resources/message>) and the list
//! row of DESIGN §3.1: the sender (`from`, and `sender` when someone sent on another's behalf),
//! the recipients (Sent Items and Drafts show "To: name"; the "To me" filter needs To and Cc),
//! subject, `bodyPreview` ("the first 255 characters of the message body", as text), the times,
//! read, draft, flag, importance, attachments, the conversation (rows group by it), Focused or
//! Other (`inferenceClassification`) and the categories.
//!
//! **Meeting messages.** `meetingMessageType` belongs to `eventMessage`, a type derived from
//! `message`, and is not part of the list's `$select` (Microsoft documents `$select` of a
//! derived type's property on a message collection nowhere). The list's invitation icon comes
//! from the item's `@odata.type` instead: `eventMessageRequest` is an invitation,
//! `eventMessageResponse` an answer, and a plain `eventMessage` another meeting message (a
//! cancellation). Reading a message (M3) fetches the event message's own fields.

use std::fmt;

use my_mail_model::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::delta::RemovalReason;
use crate::folders::{FolderId, MAX_ID_LEN, boolean};
use crate::text;
use crate::wall_time::WallTime;

/// The properties a message delta asks for (`$select`); `id` always comes.
pub(crate) const MESSAGE_SELECT: &str = "subject,bodyPreview,from,sender,toRecipients,\
ccRecipients,receivedDateTime,sentDateTime,lastModifiedDateTime,isRead,isDraft,hasAttachments,\
flag,importance,inferenceClassification,conversationId,categories,parentFolderId";

/// The longest subject kept, in characters. Outlook keeps 255.
pub(crate) const MAX_SUBJECT_CHARS: usize = 1024;
/// The longest preview kept, in characters. Graph sends at most 255.
const MAX_PREVIEW_CHARS: usize = 1024;
/// The longest display name kept, in characters.
pub(crate) const MAX_NAME_CHARS: usize = 256;
/// The longest address kept, in bytes: RFC 5321 allows 254, Exchange's own forms are a little
/// longer. A longer one is not an address.
const MAX_ADDRESS_BYTES: usize = 512;
/// The longest category name kept, in characters (Outlook's limit is 255).
const MAX_CATEGORY_CHARS: usize = 255;
/// The most categories kept on one message.
const MAX_CATEGORIES: usize = 256;
/// The most To and the most Cc recipients kept on one message. Exchange Online itself sends to
/// at most 1 000 recipients per message (500 unless an administrator raises it); a message from
/// elsewhere with more keeps its first 1 000 of each. The list shows a few names and "To me"
/// looks for the account's own address, so nothing the list needs is lost in practice, and one
/// such message never stops a folder from syncing.
const MAX_RECIPIENTS: usize = 1_000;

/// A message's id: opaque, as Graph gives it. The client asks for immutable ids
/// (`Prefer: IdType="ImmutableId"`), so a message keeps its id when it moves to another folder
/// of the mailbox.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MessageId(String);

impl MessageId {
    /// An id stored earlier with [`MessageId::as_str`]. `None` unless it is a non-empty id of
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

/// A conversation's id (`conversationId`): the messages of one thread share it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ConversationId(String);

impl ConversationId {
    /// An id stored earlier with [`ConversationId::as_str`].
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

/// A sender or recipient (`recipient.emailAddress`).
///
/// `Debug` shows neither the name nor the address.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mailbox {
    /// The display name, cleaned for one line; empty when there is none.
    pub name: String,
    /// The address as Microsoft sent it, trimmed: not checked to be deliverable (it can be an
    /// Exchange-internal form). Check it with my-mail-model's `EmailAddress` before treating it
    /// as one. Empty when there is none, or it was too long, or held a control character or an
    /// invisible one (Unicode's default-ignorable code points, the bidirectional controls among
    /// them): such an address can look like another one, so it is not kept at all.
    pub address: String,
}

impl fmt::Debug for Mailbox {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Mailbox([redacted])")
    }
}

/// What kind of item it is, from its `@odata.type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ItemKind {
    /// A message (`microsoft.graph.message`).
    Message,
    /// A meeting invitation (`microsoft.graph.eventMessageRequest`).
    MeetingRequest,
    /// An answer to a meeting invitation (`microsoft.graph.eventMessageResponse`).
    MeetingResponse,
    /// Another meeting message (`microsoft.graph.eventMessage`, such as a cancellation).
    MeetingMessage,
}

/// The follow-up flag (`flag.flagStatus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FlagStatus {
    /// `notFlagged`.
    NotFlagged,
    /// `flagged`.
    Flagged,
    /// `complete`.
    Complete,
}

/// `importance`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum Importance {
    /// `low`.
    Low,
    /// `normal`.
    Normal,
    /// `high`.
    High,
}

/// Focused or Other (`inferenceClassification`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Inference {
    /// `focused`.
    Focused,
    /// `other`.
    Other,
}

/// A message as Graph describes it in a delta answer: what the list needs.
///
/// Microsoft says an updated item is represented "by its id with at least the updated
/// properties": a field Graph left out is not in [`MessageRecord::fields`], holds its default
/// here, and the stored value stays as it was. A JSON `null` is a value (an empty subject, no
/// sender). A value of the wrong form is left out the same way, so one odd field never loses a
/// message.
///
/// `Debug` shows ids, states and times, never the subject, preview, people or categories.
#[derive(Clone, PartialEq, Eq)]
pub struct MessageRecord {
    /// The message's id.
    pub id: MessageId,
    /// The folder it is in (`parentFolderId`).
    pub folder_id: Option<FolderId>,
    /// Message, invitation, …
    pub kind: ItemKind,
    /// The subject, cleaned for one line.
    pub subject: String,
    /// The start of the body as text, cleaned for one line.
    pub preview: String,
    /// `from`: who it is from.
    pub from: Option<Mailbox>,
    /// `sender`: who sent it, when someone sent on behalf of `from`.
    pub sender: Option<Mailbox>,
    /// The To recipients.
    pub to: Vec<Mailbox>,
    /// The Cc recipients.
    pub cc: Vec<Mailbox>,
    /// When it was received.
    pub received_at: Option<Timestamp>,
    /// When it was sent (none for a draft).
    pub sent_at: Option<Timestamp>,
    /// When it last changed.
    pub modified_at: Option<Timestamp>,
    /// Read.
    pub is_read: bool,
    /// A draft, not sent yet.
    pub is_draft: bool,
    /// Has attachments that are not inline (Microsoft: inline attachments do not count).
    pub has_attachments: bool,
    /// The follow-up flag.
    pub flag: FlagStatus,
    /// The days the flag is about: when to begin, and when it is due. Outlook keeps both or none.
    pub flag_dates: Option<(WallTime, WallTime)>,
    /// The importance.
    pub importance: Importance,
    /// Focused or Other.
    pub inference: Inference,
    /// The conversation it belongs to.
    pub conversation_id: Option<ConversationId>,
    /// The categories, by name, cleaned for one line.
    pub categories: Vec<String>,
    /// Which of the fields above the answer carried.
    pub fields: MessageFields,
}

impl fmt::Debug for MessageRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MessageRecord")
            .field("id", &self.id)
            .field("folder_id", &self.folder_id)
            .field("kind", &self.kind)
            .field("received_at", &self.received_at)
            .field("sent_at", &self.sent_at)
            .field("modified_at", &self.modified_at)
            .field("is_read", &self.is_read)
            .field("is_draft", &self.is_draft)
            .field("has_attachments", &self.has_attachments)
            .field("flag", &self.flag)
            .field("flag_dates", &self.flag_dates)
            .field("importance", &self.importance)
            .field("inference", &self.inference)
            .field("conversation_id", &self.conversation_id)
            .field("to", &self.to.len())
            .field("cc", &self.cc.len())
            .field("categories", &self.categories.len())
            .field("fields", &self.fields)
            .finish_non_exhaustive()
    }
}

/// One field of a [`MessageRecord`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum MessageField {
    /// `parentFolderId`.
    Folder,
    /// `@odata.type`.
    Kind,
    /// `subject`.
    Subject,
    /// `bodyPreview`.
    Preview,
    /// `from`.
    From,
    /// `sender`.
    Sender,
    /// `toRecipients`.
    To,
    /// `ccRecipients`.
    Cc,
    /// `receivedDateTime`.
    Received,
    /// `sentDateTime`.
    Sent,
    /// `lastModifiedDateTime`.
    Modified,
    /// `isRead`.
    IsRead,
    /// `isDraft`.
    IsDraft,
    /// `hasAttachments`.
    HasAttachments,
    /// `flag`.
    Flag,
    /// `importance`.
    Importance,
    /// `inferenceClassification`.
    Inference,
    /// `conversationId`.
    Conversation,
    /// `categories`.
    Categories,
}

impl MessageField {
    const ALL: [Self; 19] = [
        Self::Folder,
        Self::Kind,
        Self::Subject,
        Self::Preview,
        Self::From,
        Self::Sender,
        Self::To,
        Self::Cc,
        Self::Received,
        Self::Sent,
        Self::Modified,
        Self::IsRead,
        Self::IsDraft,
        Self::HasAttachments,
        Self::Flag,
        Self::Importance,
        Self::Inference,
        Self::Conversation,
        Self::Categories,
    ];

    fn bit(self) -> u32 {
        1 << (self as u32)
    }
}

/// The fields of a [`MessageRecord`] Graph sent (a set).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MessageFields(u32);

impl MessageFields {
    /// Whether the answer carried `field`.
    #[must_use]
    pub fn contains(self, field: MessageField) -> bool {
        self.0 & field.bit() != 0
    }

    /// Whether the answer carried every field asked for. `@odata.type` is not asked for:
    /// Graph adds it, and without it the item is a plain message.
    #[must_use]
    pub fn is_complete(self) -> bool {
        MessageField::ALL
            .iter()
            .filter(|field| **field != MessageField::Kind)
            .all(|field| self.contains(*field))
    }

    fn insert(&mut self, field: MessageField) {
        self.0 |= field.bit();
    }
}

/// One change of a message delta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessageChange {
    /// A message that is new in the folder, or changed.
    ///
    /// An update may carry only what changed ([`MessageRecord::fields`]): write those fields
    /// over the stored message. A record that is not [complete](MessageFields::is_complete) for
    /// a message the store does not know must never be inserted as one (its subject, people and
    /// times would be blanks): fetch it whole with
    /// [`GraphClient::fetch_message`](crate::GraphClient::fetch_message), or skip it.
    Upsert(Box<MessageRecord>),
    /// A message that left the folder: deleted, or moved to another folder (where it arrives
    /// with the same id, as ids are immutable).
    Removed {
        /// Its id.
        id: MessageId,
        /// Why, as Graph said.
        reason: RemovalReason,
    },
}

/// Reads one item of a message delta answer. An item without a usable id is not a message.
pub(crate) fn parse_message(item: &Value) -> Result<MessageChange, &'static str> {
    let Some(object) = item.as_object() else {
        return Err("a message in the answer is not a JSON object");
    };
    let id = object
        .get("id")
        .and_then(Value::as_str)
        .and_then(MessageId::from_stored)
        .ok_or("a message in the answer has no usable id")?;
    if let Some(removed) = object.get("@removed") {
        return Ok(MessageChange::Removed {
            id,
            reason: RemovalReason::from_annotation(removed),
        });
    }
    let mut reader = Reader {
        object,
        fields: MessageFields::default(),
    };
    let People {
        from,
        sender,
        to,
        cc,
    } = reader.people();
    let record = MessageRecord {
        folder_id: reader
            .nullable("parentFolderId", MessageField::Folder, |value| {
                value.as_str().and_then(FolderId::from_stored)
            })
            .value(),
        kind: reader.kind(),
        subject: reader
            .nullable("subject", MessageField::Subject, |value| {
                value
                    .as_str()
                    .map(|subject| text::one_line(subject, MAX_SUBJECT_CHARS))
            })
            .value()
            .unwrap_or_default(),
        preview: reader
            .nullable("bodyPreview", MessageField::Preview, |value| {
                value
                    .as_str()
                    .map(|preview| text::one_line(preview, MAX_PREVIEW_CHARS))
            })
            .value()
            .unwrap_or_default(),
        from,
        sender,
        to,
        cc,
        received_at: reader
            .nullable("receivedDateTime", MessageField::Received, time)
            .value(),
        sent_at: reader
            .nullable("sentDateTime", MessageField::Sent, time)
            .value(),
        modified_at: reader
            .nullable("lastModifiedDateTime", MessageField::Modified, time)
            .value(),
        is_read: reader
            .value("isRead", MessageField::IsRead, boolean)
            .unwrap_or(false),
        is_draft: reader
            .value("isDraft", MessageField::IsDraft, boolean)
            .unwrap_or(false),
        has_attachments: reader
            .value("hasAttachments", MessageField::HasAttachments, boolean)
            .unwrap_or(false),
        flag: reader
            .nullable("flag", MessageField::Flag, flag)
            .value()
            .unwrap_or(FlagStatus::NotFlagged),
        flag_dates: object.get("flag").and_then(flag_dates),
        importance: reader
            .value("importance", MessageField::Importance, importance)
            .unwrap_or(Importance::Normal),
        inference: reader
            .value(
                "inferenceClassification",
                MessageField::Inference,
                inference,
            )
            .unwrap_or(Inference::Focused),
        conversation_id: reader
            .nullable("conversationId", MessageField::Conversation, |value| {
                value.as_str().and_then(ConversationId::from_stored)
            })
            .value(),
        categories: reader
            .nullable("categories", MessageField::Categories, categories)
            .value()
            .unwrap_or_default(),
        id,
        fields: MessageFields::default(),
    };
    Ok(MessageChange::Upsert(Box::new(MessageRecord {
        fields: reader.fields,
        ..record
    })))
}

/// A field of the answer whose `null` means something.
enum Field<T> {
    /// Left out, or of a form that could not be read.
    Absent,
    /// `null`.
    Null,
    /// A value.
    Value(T),
}

impl<T> Field<T> {
    /// The value; `None` for `null` and for a field left out (which [`MessageFields`] tells
    /// apart).
    fn value(self) -> Option<T> {
        match self {
            Self::Value(value) => Some(value),
            Self::Absent | Self::Null => None,
        }
    }
}

/// Reads fields and notes which ones the answer carried.
struct Reader<'a> {
    object: &'a Map<String, Value>,
    fields: MessageFields,
}

impl Reader<'_> {
    /// A field that cannot be null: present and readable, or left out.
    fn value<T>(
        &mut self,
        name: &str,
        field: MessageField,
        read: impl FnOnce(&Value) -> Option<T>,
    ) -> Option<T> {
        let value = read(self.object.get(name)?)?;
        self.fields.insert(field);
        Some(value)
    }

    /// A field whose `null` is a value. `read` answers `None` for a value it cannot read; the
    /// field then counts as left out.
    fn nullable<T>(
        &mut self,
        name: &str,
        field: MessageField,
        read: impl FnOnce(&Value) -> Option<T>,
    ) -> Field<T> {
        match self.object.get(name) {
            None => Field::Absent,
            Some(Value::Null) => {
                self.fields.insert(field);
                Field::Null
            }
            Some(value) => match read(value) {
                Some(value) => {
                    self.fields.insert(field);
                    Field::Value(value)
                }
                None => Field::Absent,
            },
        }
    }

    /// `from`, `sender`, `toRecipients` and `ccRecipients`.
    fn people(&mut self) -> People {
        People {
            from: self
                .nullable("from", MessageField::From, sender)
                .value()
                .and_then(Person::flatten),
            sender: self
                .nullable("sender", MessageField::Sender, sender)
                .value()
                .and_then(Person::flatten),
            to: self
                .nullable("toRecipients", MessageField::To, recipients)
                .value()
                .unwrap_or_default(),
            cc: self
                .nullable("ccRecipients", MessageField::Cc, recipients)
                .value()
                .unwrap_or_default(),
        }
    }

    fn kind(&mut self) -> ItemKind {
        self.value("@odata.type", MessageField::Kind, item_kind)
            .unwrap_or(ItemKind::Message)
    }
}

fn item_kind(value: &Value) -> Option<ItemKind> {
    let name = value.as_str()?.trim_start_matches('#');
    let is = |expected: &str| name.eq_ignore_ascii_case(expected);
    if is("microsoft.graph.message") {
        Some(ItemKind::Message)
    } else if is("microsoft.graph.eventMessageRequest") {
        Some(ItemKind::MeetingRequest)
    } else if is("microsoft.graph.eventMessageResponse") {
        Some(ItemKind::MeetingResponse)
    } else if is("microsoft.graph.eventMessage") {
        Some(ItemKind::MeetingMessage)
    } else {
        // Another type derived from message that this version does not know: still a message.
        Some(ItemKind::Message)
    }
}

/// A `recipient`: `{"emailAddress": {"name", "address"}}`. `None` when it names nobody.
pub(crate) fn mailbox(value: &Value) -> Option<Mailbox> {
    let email = value.get("emailAddress")?.as_object()?;
    let name = email
        .get("name")
        .and_then(Value::as_str)
        .map(|name| text::one_line(name, MAX_NAME_CHARS))
        .unwrap_or_default();
    let address = email
        .get("address")
        .and_then(Value::as_str)
        .and_then(|address| text::address(address, MAX_ADDRESS_BYTES))
        .map(str::to_owned)
        .unwrap_or_default();
    (!name.is_empty() || !address.is_empty()).then_some(Mailbox { name, address })
}

/// The people of a message.
struct People {
    from: Option<Mailbox>,
    sender: Option<Mailbox>,
    to: Vec<Mailbox>,
    cc: Vec<Mailbox>,
}

/// What `from` or `sender` holds.
enum Person {
    /// A recipient object that names somebody.
    Somebody(Mailbox),
    /// A recipient object that names nobody.
    Nobody,
}

impl Person {
    fn flatten(self) -> Option<Mailbox> {
        match self {
            Self::Somebody(mailbox) => Some(mailbox),
            Self::Nobody => None,
        }
    }
}

/// `from` or `sender`: a recipient object, or not readable (left out).
fn sender(value: &Value) -> Option<Person> {
    value
        .as_object()
        .map(|_| mailbox(value).map_or(Person::Nobody, Person::Somebody))
}

/// A recipient list; entries that name nobody are skipped, and at most [`MAX_RECIPIENTS`] kept.
pub(crate) fn recipients(value: &Value) -> Option<Vec<Mailbox>> {
    Some(
        value
            .as_array()?
            .iter()
            .filter_map(mailbox)
            .take(MAX_RECIPIENTS)
            .collect(),
    )
}

pub(crate) fn time(value: &Value) -> Option<Timestamp> {
    value.as_str().and_then(text::parse_timestamp)
}

/// `followupFlag`: its `flagStatus`. A flag object without a status is not flagged.
fn flag(value: &Value) -> Option<FlagStatus> {
    let object = value.as_object()?;
    match object.get("flagStatus") {
        None | Some(Value::Null) => Some(FlagStatus::NotFlagged),
        Some(Value::String(status)) => {
            let is = |expected: &str| status.eq_ignore_ascii_case(expected);
            if is("notFlagged") {
                Some(FlagStatus::NotFlagged)
            } else if is("flagged") {
                Some(FlagStatus::Flagged)
            } else if is("complete") {
                Some(FlagStatus::Complete)
            } else {
                None
            }
        }
        Some(_) => None,
    }
}

/// `followupFlag`: `startDateTime` and `dueDateTime`. A day without the other one, or that cannot
/// be read, is none.
fn flag_dates(value: &Value) -> Option<(WallTime, WallTime)> {
    let day = |name| value.get(name).and_then(WallTime::from_json);
    day("startDateTime").zip(day("dueDateTime"))
}

pub(crate) fn importance(value: &Value) -> Option<Importance> {
    let value = value.as_str()?;
    if value.eq_ignore_ascii_case("low") {
        Some(Importance::Low)
    } else if value.eq_ignore_ascii_case("normal") {
        Some(Importance::Normal)
    } else if value.eq_ignore_ascii_case("high") {
        Some(Importance::High)
    } else {
        None
    }
}

pub(crate) fn inference(value: &Value) -> Option<Inference> {
    let value = value.as_str()?;
    if value.eq_ignore_ascii_case("focused") {
        Some(Inference::Focused)
    } else if value.eq_ignore_ascii_case("other") {
        Some(Inference::Other)
    } else {
        None
    }
}

pub(crate) fn categories(value: &Value) -> Option<Vec<String>> {
    Some(
        value
            .as_array()?
            .iter()
            .filter_map(Value::as_str)
            .map(|name| text::one_line(name, MAX_CATEGORY_CHARS))
            .filter(|name| !name.is_empty())
            .take(MAX_CATEGORIES)
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn upsert(value: &Value) -> MessageRecord {
        match parse_message(value).unwrap() {
            MessageChange::Upsert(record) => *record,
            MessageChange::Removed { .. } => panic!("not an upsert"),
        }
    }

    fn full() -> Value {
        json!({
            "@odata.type": "#microsoft.graph.message",
            "@odata.etag": "W/\"CQAAABYAAAAR\"",
            "id": "AAkALgAA-msg-1=",
            "parentFolderId": "AAMkAD-inbox=",
            "subject": "Quarterly numbers",
            "bodyPreview": "Hi,\r\nthe numbers are in.",
            "from": {"emailAddress": {"name": "Sam Lee", "address": "sam@example.com"}},
            "sender": {"emailAddress": {"name": "Sam Lee", "address": "sam@example.com"}},
            "toRecipients": [
                {"emailAddress": {"name": "Alex Doe", "address": "alex@example.com"}},
                {"emailAddress": {"address": "team@example.com"}}
            ],
            "ccRecipients": [],
            "receivedDateTime": "2026-12-15T09:58:00Z",
            "sentDateTime": "2026-12-15T09:57:30Z",
            "lastModifiedDateTime": "2026-12-15T10:00:00Z",
            "isRead": false,
            "isDraft": false,
            "hasAttachments": true,
            "flag": {"flagStatus": "flagged"},
            "importance": "high",
            "inferenceClassification": "focused",
            "conversationId": "AAQkAD-conv-1=",
            "categories": ["Blue category", "Work"]
        })
    }

    #[test]
    fn a_flag_has_both_its_days_or_none() {
        let day = |day: u8| json!({"dateTime": format!("2026-12-{day}T00:00:00.0000000"), "timeZone": "UTC"});
        let dates = |flag: Value| {
            let mut message = full();
            message["flag"] = flag;
            upsert(&message).flag_dates
        };
        let wall = |day| WallTime::midnight((2026, 12, day), "UTC").unwrap();
        assert_eq!(
            dates(
                json!({"flagStatus": "flagged", "startDateTime": day(23), "dueDateTime": day(24)})
            ),
            Some((wall(23), wall(24)))
        );
        for flag in [
            json!({"flagStatus": "flagged"}),
            json!({"flagStatus": "flagged", "dueDateTime": day(24)}),
            json!({"flagStatus": "flagged", "startDateTime": day(23), "dueDateTime": day(99)}),
            json!({"flagStatus": "flagged", "startDateTime": 5, "dueDateTime": null}),
            json!(null),
        ] {
            assert_eq!(dates(flag.clone()), None, "{flag}");
        }
    }

    #[test]
    fn a_message_is_read_with_every_field() {
        let record = upsert(&full());
        assert_eq!(record.id.as_str(), "AAkALgAA-msg-1=");
        assert_eq!(record.folder_id, FolderId::from_stored("AAMkAD-inbox="));
        assert_eq!(record.kind, ItemKind::Message);
        assert_eq!(record.subject, "Quarterly numbers");
        assert_eq!(record.preview, "Hi, the numbers are in.");
        let from = record.from.as_ref().unwrap();
        assert_eq!(
            (from.name.as_str(), from.address.as_str()),
            ("Sam Lee", "sam@example.com")
        );
        assert_eq!(record.sender, record.from);
        assert_eq!(record.to.len(), 2);
        assert_eq!(record.to[1].name, "");
        assert_eq!(record.to[1].address, "team@example.com");
        assert_eq!(record.cc, Vec::<Mailbox>::new());
        assert_eq!(
            record.received_at,
            Some(Timestamp::from_unix_millis(1_797_328_680_000))
        );
        assert_eq!(
            record.sent_at,
            Some(Timestamp::from_unix_millis(1_797_328_650_000))
        );
        assert!(record.modified_at.is_some());
        assert!(!record.is_read && !record.is_draft && record.has_attachments);
        assert_eq!(record.flag, FlagStatus::Flagged);
        assert_eq!(record.importance, Importance::High);
        assert_eq!(record.inference, Inference::Focused);
        assert_eq!(
            record.conversation_id,
            ConversationId::from_stored("AAQkAD-conv-1=")
        );
        assert_eq!(record.categories, ["Blue category", "Work"]);
        assert!(record.fields.is_complete());
        for field in MessageField::ALL {
            assert!(record.fields.contains(field), "{field:?}");
        }
    }

    #[test]
    fn debug_shows_no_text_or_people() {
        let debug = format!("{:?}", upsert(&full()));
        for secret in ["Quarterly", "numbers", "Sam", "example.com", "Alex", "Blue"] {
            assert!(!debug.contains(secret), "{secret} in {debug}");
        }
        assert!(debug.contains("AAkALgAA-msg-1="));
        assert_eq!(
            format!(
                "{:?}",
                mailbox(&json!({"emailAddress": {"name": "N", "address": "a@b"}}))
            ),
            "Some(Mailbox([redacted]))"
        );
    }

    #[test]
    fn nulls_are_values() {
        let record = upsert(&json!({
            "id": "m1",
            "parentFolderId": null,
            "subject": null,
            "bodyPreview": null,
            "from": null,
            "sender": null,
            "toRecipients": null,
            "ccRecipients": null,
            "receivedDateTime": null,
            "sentDateTime": null,
            "lastModifiedDateTime": null,
            "flag": null,
            "conversationId": null,
            "categories": null
        }));
        for field in [
            MessageField::Folder,
            MessageField::Subject,
            MessageField::Preview,
            MessageField::From,
            MessageField::Sender,
            MessageField::To,
            MessageField::Cc,
            MessageField::Received,
            MessageField::Sent,
            MessageField::Modified,
            MessageField::Flag,
            MessageField::Conversation,
            MessageField::Categories,
        ] {
            assert!(record.fields.contains(field), "{field:?}");
        }
        assert_eq!(record.subject, "");
        assert_eq!(record.from, None);
        assert_eq!(record.sent_at, None);
        assert_eq!(record.flag, FlagStatus::NotFlagged);
        // Booleans and enums have no null: left out.
        let record = upsert(
            &json!({"id": "m1", "isRead": null, "importance": null, "inferenceClassification": null}),
        );
        assert!(!record.fields.contains(MessageField::IsRead));
        assert!(!record.fields.contains(MessageField::Importance));
        assert!(!record.fields.contains(MessageField::Inference));
    }

    #[test]
    fn a_partial_update_says_what_it_carried() {
        // Microsoft's own example of a second round writes the boolean as text.
        let record = upsert(&json!({"id": "m1", "isRead": "true"}));
        assert!(record.is_read);
        assert!(record.fields.contains(MessageField::IsRead));
        assert!(!record.fields.contains(MessageField::Subject));
        assert!(!record.fields.contains(MessageField::Kind));
        assert_eq!(record.kind, ItemKind::Message);
        assert!(!record.fields.is_complete());
    }

    #[test]
    fn odd_values_are_left_out_not_guessed() {
        let record = upsert(&json!({
            "id": "m1",
            "parentFolderId": "not an id",
            "subject": 5,
            "bodyPreview": [],
            "from": "sam@example.com",
            "toRecipients": {"emailAddress": {}},
            "receivedDateTime": "yesterday",
            "sentDateTime": 1_797_328_680,
            "isRead": 1,
            "isDraft": "maybe",
            "hasAttachments": null,
            "flag": {"flagStatus": "pinned"},
            "importance": "urgent",
            "inferenceClassification": "important",
            "conversationId": "",
            "categories": "Work"
        }));
        for field in MessageField::ALL {
            if field != MessageField::Kind {
                assert!(!record.fields.contains(field), "{field:?}");
            }
        }
        // A sender object that names nobody is "no sender".
        let record =
            upsert(&json!({"id": "m1", "from": {"emailAddress": {"name": " ", "address": ""}}}));
        assert!(record.fields.contains(MessageField::From));
        assert_eq!(record.from, None);
        let record = upsert(&json!({"id": "m1", "from": {}}));
        assert!(record.fields.contains(MessageField::From));
        assert_eq!(record.from, None);
        // A flag object without a status is not flagged; with a non-text status it is left out.
        let record = upsert(&json!({"id": "m1", "flag": {}}));
        assert_eq!(record.flag, FlagStatus::NotFlagged);
        assert!(record.fields.contains(MessageField::Flag));
        let record = upsert(&json!({"id": "m1", "flag": {"flagStatus": 1}}));
        assert!(!record.fields.contains(MessageField::Flag));
        let record = upsert(&json!({"id": "m1", "flag": "flagged"}));
        assert!(!record.fields.contains(MessageField::Flag));
    }

    #[test]
    fn every_enum_value_is_read() {
        let read = |field: &str, value: &str| upsert(&json!({"id": "m", field: value}));
        assert_eq!(read("importance", "low").importance, Importance::Low);
        assert_eq!(read("importance", "Normal").importance, Importance::Normal);
        assert_eq!(read("importance", "HIGH").importance, Importance::High);
        assert_eq!(
            read("inferenceClassification", "other").inference,
            Inference::Other
        );
        assert_eq!(
            read("inferenceClassification", "Focused").inference,
            Inference::Focused
        );
        let flag = |status: &str| upsert(&json!({"id": "m", "flag": {"flagStatus": status}})).flag;
        assert_eq!(flag("notFlagged"), FlagStatus::NotFlagged);
        assert_eq!(flag("complete"), FlagStatus::Complete);
        assert_eq!(flag("Flagged"), FlagStatus::Flagged);
        let kind = |name: &str| upsert(&json!({"id": "m", "@odata.type": name})).kind;
        assert_eq!(
            kind("#microsoft.graph.eventMessageRequest"),
            ItemKind::MeetingRequest
        );
        assert_eq!(
            kind("#microsoft.graph.eventMessageResponse"),
            ItemKind::MeetingResponse
        );
        assert_eq!(
            kind("#microsoft.graph.eventMessage"),
            ItemKind::MeetingMessage
        );
        assert_eq!(kind("microsoft.graph.message"), ItemKind::Message);
        assert_eq!(
            kind("#microsoft.graph.calendarSharingMessage"),
            ItemKind::Message
        );
        let record = upsert(&json!({"id": "m", "@odata.type": 3}));
        assert!(!record.fields.contains(MessageField::Kind));
    }

    #[test]
    fn text_is_cleaned_and_cut() {
        let record = upsert(&json!({
            "id": "m1",
            "subject": "Invoice \u{202E}fdp.exe\n",
            "bodyPreview": "x".repeat(5000),
            "from": {"emailAddress": {"name": "\u{2067}Bank\u{2069}\tSupport", "address": "  bank@example.com "}},
            "toRecipients": [
                {"emailAddress": {"name": "", "address": "a\nb@example.com"}},
                {"emailAddress": {"name": "Long", "address": "x".repeat(MAX_ADDRESS_BYTES + 1)}},
                {"emailAddress": {"name": "", "address": ""}},
                {"emailAddress": null},
                "garbage"
            ],
            "categories": ["  Red\u{202E} ", "", 5, "\n"]
        }));
        assert_eq!(record.subject, "Invoice fdp.exe");
        assert_eq!(record.preview.chars().count(), MAX_PREVIEW_CHARS);
        let from = record.from.unwrap();
        assert_eq!(from.name, "Bank Support");
        assert_eq!(from.address, "bank@example.com");
        // Unusable addresses are dropped; entries that name nobody are skipped.
        assert_eq!(record.to.len(), 1);
        assert_eq!(record.to[0].name, "Long");
        assert_eq!(record.to[0].address, "");
        assert_eq!(record.categories, ["Red"]);
        let many: Vec<String> = (0..1000).map(|n| format!("c{n}")).collect();
        let record = upsert(&json!({"id": "m1", "categories": many}));
        assert_eq!(record.categories.len(), MAX_CATEGORIES);
        // An address with an invisible character is dropped: it could pass for another one. The
        // name stays.
        for invisible in [
            '\u{200B}',
            '\u{202E}',
            '\u{2066}',
            '\u{00AD}',
            '\u{FEFF}',
            '\u{E0041}',
        ] {
            let record = upsert(&json!({"id": "m1", "from": {"emailAddress": {
                "name": "Bank",
                "address": format!("pay{invisible}@example.com")
            }}}));
            let from = record.from.unwrap();
            assert_eq!(from.address, "", "{invisible:?}");
            assert_eq!(from.name, "Bank");
        }
        // Without a name either, nobody is left.
        let record = upsert(
            &json!({"id": "m1", "toRecipients": [{"emailAddress": {"address": "a\u{200B}@example.com"}}]}),
        );
        assert_eq!(record.to, Vec::new());
        // Recipients are bounded.
        let many: Vec<Value> = (0..1500)
            .map(|n| json!({"emailAddress": {"address": format!("r{n}@example.com")}}))
            .collect();
        let record = upsert(&json!({"id": "m1", "toRecipients": many, "ccRecipients": many}));
        assert_eq!(record.to.len(), MAX_RECIPIENTS);
        assert_eq!(record.cc.len(), MAX_RECIPIENTS);
        assert_eq!(record.to[0].address, "r0@example.com");
    }

    #[test]
    fn removals_are_read() {
        assert_eq!(
            parse_message(&json!({"@odata.type": "#microsoft.graph.message", "id": "m1", "@removed": {"reason": "deleted"}})).unwrap(),
            MessageChange::Removed {
                id: MessageId::from_stored("m1").unwrap(),
                reason: RemovalReason::Deleted
            }
        );
    }

    #[test]
    fn an_item_without_a_usable_id_is_refused() {
        for item in [
            json!(null),
            json!({}),
            json!({"id": null}),
            json!({"id": ""}),
            json!({"id": "a\tb"}),
            json!({"@removed": {}}),
        ] {
            assert!(parse_message(&item).is_err(), "{item}");
        }
    }

    #[test]
    fn ids_round_trip_through_storage() {
        let id = MessageId::from_stored("AAkALgAA=").unwrap();
        assert_eq!(MessageId::from_stored(id.as_str()), Some(id));
        let id = ConversationId::from_stored("AAQk=").unwrap();
        assert_eq!(ConversationId::from_stored(id.as_str()), Some(id));
        assert_eq!(MessageId::from_stored(""), None);
        assert_eq!(ConversationId::from_stored("a b"), None);
    }
}
