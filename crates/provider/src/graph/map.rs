//! From what Microsoft Graph says ([`my_mail_graph`]'s records) to what my-mail keeps
//! ([`my_mail_model`]'s types), with a defined answer for every value that is missing or odd.
//!
//! | Missing or odd | What is kept |
//! |---|---|
//! | no received time | when it was sent, else when it last changed, else the Unix epoch: the message is shown (at the end of the list), never lost |
//! | an update whose received time is `null` | the stored time |
//! | no subject, preview, name or address | an empty one |
//! | no conversation id | the message is a conversation of its own |
//! | an item type, flag, importance or inbox class this version does not know | plain message, not flagged, normal, Focused |
//! | the folder an item says it is in is another one | not in this folder: that folder's own delta brings it ([`is_elsewhere`](crate::is_elsewhere)) |
//! | a folder without a name | an empty name |
//! | a parent that is not among the folders | kept as sent; the folder pane shows the folder at the top |
//!
//! A record that carries only some fields becomes a [`MessagePatch`] of exactly those, or a
//! folder merged over the stored one: a field Graph left out never overwrites a stored value.

use jiff::tz::TimeZone;
use my_mail_graph as graph;
use my_mail_graph::{FolderField, FolderRecord, MessageField, MessageRecord, WellKnownFolder};
use my_mail_model::{
    CategoryName, ClaimedAddress, Classification, ConversationId, DisplayName, FlagDates,
    FlagStatus, Folder, FolderName, FolderRole, Importance, Mailbox, MeetingMessage, MessagePatch,
    Preview, RemoteFolder, RemoteMessage, ServerId, Subject, Timestamp,
};

use super::days;

/// The date of a message the server gives no time at all for.
const NO_DATE: Timestamp = Timestamp::from_unix_millis(0);

/// The well-known folders whose ids give folders their role, with that role.
pub(super) const ROLES: [(WellKnownFolder, FolderRole); 6] = [
    (WellKnownFolder::Inbox, FolderRole::Inbox),
    (WellKnownFolder::Drafts, FolderRole::Drafts),
    (WellKnownFolder::SentItems, FolderRole::SentItems),
    (WellKnownFolder::Archive, FolderRole::Archive),
    (WellKnownFolder::DeletedItems, FolderRole::DeletedItems),
    (WellKnownFolder::JunkEmail, FolderRole::JunkEmail),
];

/// The server's id of a message, as my-mail keeps it. Both types accept the same ids (visible
/// ASCII, at most 1024 bytes), so `None` does not happen; a caller that sees it leaves the item
/// out.
pub(super) fn message_id(id: &graph::MessageId) -> Option<ServerId> {
    id.as_str().parse().ok()
}

/// The server's id of a folder, as my-mail keeps it (see [`message_id`]).
pub(super) fn folder_id(id: &graph::FolderId) -> Option<ServerId> {
    id.as_str().parse().ok()
}

fn mailbox(mailbox: &graph::Mailbox) -> Mailbox {
    Mailbox {
        name: DisplayName::new(&mailbox.name),
        address: ClaimedAddress::new(&mailbox.address),
    }
}

pub(super) fn mailboxes(list: &[graph::Mailbox]) -> Vec<Mailbox> {
    list.iter().map(mailbox).collect()
}

fn conversation(record: &MessageRecord) -> Option<ConversationId> {
    record.conversation_id.as_ref()?.as_str().parse().ok()
}

fn flag(flag: graph::FlagStatus) -> FlagStatus {
    match flag {
        graph::FlagStatus::Flagged => FlagStatus::Flagged,
        graph::FlagStatus::Complete => FlagStatus::Complete,
        _ => FlagStatus::NotFlagged,
    }
}

/// The days of a flag: none for a message that is not flagged now.
fn flag_dates(record: &MessageRecord) -> Option<FlagDates> {
    if record.flag != graph::FlagStatus::Flagged {
        return None;
    }
    days::dates(record.flag_dates.as_ref()?, &TimeZone::system())
}

fn categories(names: &[String]) -> Vec<CategoryName> {
    names
        .iter()
        .filter_map(|name| CategoryName::new(name))
        .collect()
}

fn importance(importance: graph::Importance) -> Importance {
    match importance {
        graph::Importance::Low => Importance::Low,
        graph::Importance::High => Importance::High,
        _ => Importance::Normal,
    }
}

fn classification(inference: graph::Inference) -> Classification {
    match inference {
        graph::Inference::Other => Classification::Other,
        _ => Classification::Focused,
    }
}

fn meeting(kind: graph::ItemKind) -> Option<MeetingMessage> {
    match kind {
        graph::ItemKind::MeetingRequest => Some(MeetingMessage::Request),
        graph::ItemKind::MeetingResponse => Some(MeetingMessage::Response),
        graph::ItemKind::MeetingMessage => Some(MeetingMessage::Notice),
        _ => None,
    }
}

/// The whole message a record describes. For records that carry every field, or that were fetched
/// whole: what such a record lacks, the message lacks.
#[must_use]
pub(super) fn message(record: &MessageRecord) -> Option<RemoteMessage> {
    Some(RemoteMessage {
        server_id: message_id(&record.id)?,
        conversation: conversation(record),
        from: record.from.as_ref().map(mailbox),
        sender: record.sender.as_ref().map(mailbox),
        to: mailboxes(&record.to),
        cc: mailboxes(&record.cc),
        subject: Subject::new(&record.subject),
        preview: Preview::new(&record.preview),
        received_at: record
            .received_at
            .or(record.sent_at)
            .or(record.modified_at)
            .unwrap_or(NO_DATE),
        sent_at: record.sent_at,
        read: record.is_read,
        draft: record.is_draft,
        flag: flag(record.flag),
        flag_dates: flag_dates(record),
        categories: categories(&record.categories),
        importance: importance(record.importance),
        has_attachments: record.has_attachments,
        meeting: meeting(record.kind),
        classification: classification(record.inference),
        // Graph's message resource has no size.
        size: None,
        protection: None,
    })
}

/// The change a record describes: the fields it carries and nothing else.
pub(super) fn patch(record: &MessageRecord) -> MessagePatch {
    let has = |field| record.fields.contains(field);
    MessagePatch {
        conversation: has(MessageField::Conversation).then(|| conversation(record)),
        from: has(MessageField::From).then(|| record.from.as_ref().map(mailbox)),
        sender: has(MessageField::Sender).then(|| record.sender.as_ref().map(mailbox)),
        to: has(MessageField::To).then(|| mailboxes(&record.to)),
        cc: has(MessageField::Cc).then(|| mailboxes(&record.cc)),
        subject: has(MessageField::Subject).then(|| Subject::new(&record.subject)),
        preview: has(MessageField::Preview).then(|| Preview::new(&record.preview)),
        received_at: record.received_at,
        sent_at: has(MessageField::Sent).then_some(record.sent_at),
        read: has(MessageField::IsRead).then_some(record.is_read),
        draft: has(MessageField::IsDraft).then_some(record.is_draft),
        flag: has(MessageField::Flag).then(|| flag(record.flag)),
        flag_dates: has(MessageField::Flag).then(|| flag_dates(record)),
        categories: has(MessageField::Categories).then(|| categories(&record.categories)),
        importance: has(MessageField::Importance).then(|| importance(record.importance)),
        has_attachments: has(MessageField::HasAttachments).then_some(record.has_attachments),
        meeting: has(MessageField::Kind).then(|| meeting(record.kind)),
        classification: has(MessageField::Inference).then(|| classification(record.inference)),
    }
}

/// Whether a record carries enough to be stored as a whole message: every field the store keeps.
/// The fields it may lack are those nothing is lost without: the categories (none then), the
/// time of the last change (only a fallback date), the time it was sent (absent means none), and
/// the folder (the folder's own delta reported it) and the item type (absent means a message).
pub(super) fn is_whole(record: &MessageRecord) -> bool {
    [
        MessageField::Subject,
        MessageField::Preview,
        MessageField::From,
        MessageField::Sender,
        MessageField::To,
        MessageField::Cc,
        MessageField::Received,
        MessageField::IsRead,
        MessageField::IsDraft,
        MessageField::HasAttachments,
        MessageField::Flag,
        MessageField::Importance,
        MessageField::Inference,
        MessageField::Conversation,
    ]
    .into_iter()
    .all(|field| record.fields.contains(field))
}

/// The folder a record says the message is in, when it says so.
pub(super) fn place(record: &MessageRecord) -> Option<ServerId> {
    record.folder_id.as_ref().and_then(folder_id)
}

/// A stored folder as the server described it, to merge an update over.
pub(super) fn stored_folder(folder: &Folder) -> RemoteFolder {
    RemoteFolder {
        server_id: folder.server_id.clone(),
        parent: folder.parent.clone(),
        name: folder.name.clone(),
        role: folder.role,
        unread: folder.unread,
        total: folder.total,
        hidden: folder.hidden,
    }
}

/// The folder a record describes: the fields it carries over `base` (the folder as it was).
/// Without a base, for records that carry every field or were fetched whole.
pub(super) fn folder(
    record: &FolderRecord,
    base: Option<&RemoteFolder>,
    role: FolderRole,
) -> Option<RemoteFolder> {
    let has = |field| record.fields.contains(field);
    let mut folder = match base {
        Some(base) => base.clone(),
        None => RemoteFolder {
            server_id: folder_id(&record.id)?,
            parent: None,
            name: FolderName::default(),
            role,
            unread: 0,
            total: 0,
            hidden: false,
        },
    };
    folder.role = role;
    if has(FolderField::Parent) {
        folder.parent = record.parent_id.as_ref().and_then(folder_id);
    }
    if has(FolderField::DisplayName) {
        folder.name = FolderName::new(&record.display_name);
    }
    if has(FolderField::UnreadCount) {
        folder.unread = record.unread_count;
    }
    if has(FolderField::TotalCount) {
        folder.total = record.total_count;
    }
    if has(FolderField::Hidden) {
        folder.hidden = record.hidden;
    }
    Some(folder)
}

#[cfg(test)]
#[path = "map_tests.rs"]
mod tests;
