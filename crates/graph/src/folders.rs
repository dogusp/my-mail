//! Mail folders: what `GET /me/mailFolders/delta` returns, and the well-known folders.
//!
//! The mailFolder resource (<https://learn.microsoft.com/graph/api/resources/mailfolder>):
//! `id`, `displayName`, `parentFolderId`, `childFolderCount`, `unreadItemCount`,
//! `totalItemCount` and `isHidden`; a search folder is a `mailSearchFolder`, which derives from
//! it and is told apart by its `@odata.type`.

use std::fmt;

use serde_json::{Map, Value};

use crate::delta::RemovalReason;
use crate::text;

/// The longest folder or message id accepted. Graph's ids are about 150 characters.
pub(crate) const MAX_ID_LEN: usize = 1024;
/// The longest folder name kept, in characters.
const MAX_FOLDER_NAME_CHARS: usize = 512;

/// The properties a folder delta asks for (`$select`); `id` always comes.
pub(crate) const FOLDER_SELECT: &str =
    "displayName,parentFolderId,childFolderCount,unreadItemCount,totalItemCount,isHidden";

/// A mail folder's id: opaque, as Graph gives it. Folder ids do not change when a folder is
/// moved (Microsoft: container ids "were already constant").
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FolderId(String);

impl FolderId {
    /// An id stored earlier with [`FolderId::as_str`]. `None` unless it is a non-empty id of
    /// visible ASCII characters, as Graph's are.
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

/// The folders Outlook creates by itself, by the names Graph gives them
/// (<https://learn.microsoft.com/graph/api/resources/mailfolder>, "Well-known folder names").
/// They work in any language: `inbox` is the Inbox whatever the mailbox calls it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum WellKnownFolder {
    /// `msgfolderroot`: "Top of Information Store", the parent of the folders a mail client
    /// shows. Its children are the top level of the folder tree.
    Root,
    /// `inbox`.
    Inbox,
    /// `drafts`.
    Drafts,
    /// `sentitems`.
    SentItems,
    /// `deleteditems`.
    DeletedItems,
    /// `junkemail`.
    JunkEmail,
    /// `archive`: where Outlook's one-click Archive sends mail (not Exchange's archive mailbox).
    Archive,
    /// `outbox`.
    Outbox,
    /// `clutter`: the Clutter feature's folder.
    Clutter,
    /// `conflicts`.
    Conflicts,
    /// `conversationhistory`: where Skype saved conversations.
    ConversationHistory,
    /// `localfailures`.
    LocalFailures,
    /// `recoverableitemsdeletions`: soft-deleted items, not shown by Outlook.
    RecoverableItemsDeletions,
    /// `scheduled`: Outlook for iOS's Schedule feature.
    Scheduled,
    /// `searchfolders`: the parent of the search folders.
    SearchFolders,
    /// `serverfailures`.
    ServerFailures,
    /// `syncissues`: Outlook's synchronisation logs.
    SyncIssues,
}

impl WellKnownFolder {
    /// Every well-known folder Microsoft documents.
    pub const ALL: [Self; 17] = [
        Self::Root,
        Self::Inbox,
        Self::Drafts,
        Self::SentItems,
        Self::DeletedItems,
        Self::JunkEmail,
        Self::Archive,
        Self::Outbox,
        Self::Clutter,
        Self::Conflicts,
        Self::ConversationHistory,
        Self::LocalFailures,
        Self::RecoverableItemsDeletions,
        Self::Scheduled,
        Self::SearchFolders,
        Self::ServerFailures,
        Self::SyncIssues,
    ];

    /// The folders the folder pane needs (DESIGN §3.1: the root of the tree, then Inbox,
    /// Drafts, Sent Items, Archive, Deleted Items and Junk Email first, in Outlook's order).
    pub const FOLDER_PANE: [Self; 7] = [
        Self::Root,
        Self::Inbox,
        Self::Drafts,
        Self::SentItems,
        Self::Archive,
        Self::DeletedItems,
        Self::JunkEmail,
    ];

    /// The name Graph knows it by.
    #[must_use]
    pub fn graph_name(self) -> &'static str {
        match self {
            Self::Root => "msgfolderroot",
            Self::Inbox => "inbox",
            Self::Drafts => "drafts",
            Self::SentItems => "sentitems",
            Self::DeletedItems => "deleteditems",
            Self::JunkEmail => "junkemail",
            Self::Archive => "archive",
            Self::Outbox => "outbox",
            Self::Clutter => "clutter",
            Self::Conflicts => "conflicts",
            Self::ConversationHistory => "conversationhistory",
            Self::LocalFailures => "localfailures",
            Self::RecoverableItemsDeletions => "recoverableitemsdeletions",
            Self::Scheduled => "scheduled",
            Self::SearchFolders => "searchfolders",
            Self::ServerFailures => "serverfailures",
            Self::SyncIssues => "syncissues",
        }
    }
}

/// What kind of folder it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FolderKind {
    /// A folder that holds messages.
    Mail,
    /// A search folder (`mailSearchFolder`): a saved search shown as a folder; its messages live
    /// in other folders.
    Search,
}

/// A folder as Graph describes it in a delta answer.
///
/// Microsoft says an updated item is represented "by its id with at least the updated
/// properties": a field Graph left out is not in [`FolderRecord::fields`], holds its default here,
/// and the stored value stays as it was. A new folder comes with every property asked for.
///
/// `Debug` does not show the folder's name: a name can be personal.
#[derive(Clone, PartialEq, Eq)]
pub struct FolderRecord {
    /// The folder's id.
    pub id: FolderId,
    /// The folder above it. The top level's parent is the root (`msgfolderroot`).
    pub parent_id: Option<FolderId>,
    /// The name, as the server has it (cleaned for one line).
    pub display_name: String,
    /// How many folders are directly under it.
    pub child_folder_count: u32,
    /// How many items in it are unread (messages and other items, such as meeting requests).
    pub unread_count: u32,
    /// How many items are in it.
    pub total_count: u32,
    /// Created hidden (`isHidden`); mail clients do not show it.
    pub hidden: bool,
    /// A mail folder or a search folder.
    pub kind: FolderKind,
    /// Which of the fields above the answer carried.
    pub fields: FolderFields,
}

impl fmt::Debug for FolderRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FolderRecord")
            .field("id", &self.id)
            .field("parent_id", &self.parent_id)
            .field("display_name", &"[redacted]")
            .field("child_folder_count", &self.child_folder_count)
            .field("unread_count", &self.unread_count)
            .field("total_count", &self.total_count)
            .field("hidden", &self.hidden)
            .field("kind", &self.kind)
            .field("fields", &self.fields)
            .finish()
    }
}

/// The fields of a [`FolderRecord`] Graph sent (a set).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FolderFields(u8);

/// One field of a [`FolderRecord`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FolderField {
    /// `parentFolderId`.
    Parent,
    /// `displayName`.
    DisplayName,
    /// `childFolderCount`.
    ChildFolderCount,
    /// `unreadItemCount`.
    UnreadCount,
    /// `totalItemCount`.
    TotalCount,
    /// `isHidden`.
    Hidden,
}

impl FolderField {
    const ALL: [Self; 6] = [
        Self::Parent,
        Self::DisplayName,
        Self::ChildFolderCount,
        Self::UnreadCount,
        Self::TotalCount,
        Self::Hidden,
    ];

    fn bit(self) -> u8 {
        1 << (self as u8)
    }
}

impl FolderFields {
    /// Whether the answer carried `field`.
    #[must_use]
    pub fn contains(self, field: FolderField) -> bool {
        self.0 & field.bit() != 0
    }

    /// Whether the answer carried every field asked for.
    #[must_use]
    pub fn is_complete(self) -> bool {
        FolderField::ALL.iter().all(|field| self.contains(*field))
    }

    fn insert(&mut self, field: FolderField) {
        self.0 |= field.bit();
    }
}

/// One change of a folder delta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderChange {
    /// A folder that is new or changed.
    ///
    /// An update may carry only what changed ([`FolderRecord::fields`]): write those fields over
    /// the stored folder. A record that is not [complete](FolderFields::is_complete) for a folder
    /// the store does not know must never be inserted as one: fetch it whole with
    /// [`GraphClient::fetch_folder`](crate::GraphClient::fetch_folder), or skip it.
    Upsert(FolderRecord),
    /// A folder that was deleted for good. Microsoft does not document whether the folders under
    /// it get removals of their own, so the sync engine removes the stored descendants itself.
    /// (A folder deleted in Outlook usually moves to Deleted Items instead: that is an upsert
    /// with a new parent.)
    Removed {
        /// Its id.
        id: FolderId,
        /// Why, as Graph said.
        reason: RemovalReason,
    },
}

/// Reads one item of a folder delta answer. An item without a usable id is not a folder.
pub(crate) fn parse_folder(item: &Value) -> Result<FolderChange, &'static str> {
    let Some(object) = item.as_object() else {
        return Err("a folder in the answer is not a JSON object");
    };
    let id = object
        .get("id")
        .and_then(Value::as_str)
        .and_then(FolderId::from_stored)
        .ok_or("a folder in the answer has no usable id")?;
    if let Some(removed) = object.get("@removed") {
        return Ok(FolderChange::Removed {
            id,
            reason: RemovalReason::from_annotation(removed),
        });
    }
    let mut fields = FolderFields::default();
    let mut record = FolderRecord {
        id,
        parent_id: None,
        display_name: String::new(),
        child_folder_count: 0,
        unread_count: 0,
        total_count: 0,
        hidden: false,
        kind: folder_kind(object),
        fields,
    };
    match object.get("parentFolderId") {
        Some(Value::String(parent)) => {
            if let Some(parent) = FolderId::from_stored(parent) {
                record.parent_id = Some(parent);
                fields.insert(FolderField::Parent);
            }
        }
        Some(Value::Null) => fields.insert(FolderField::Parent),
        _ => {}
    }
    match object.get("displayName") {
        Some(Value::String(name)) => {
            record.display_name = text::one_line(name, MAX_FOLDER_NAME_CHARS);
            fields.insert(FolderField::DisplayName);
        }
        Some(Value::Null) => fields.insert(FolderField::DisplayName),
        _ => {}
    }
    for (name, field, slot) in [
        (
            "childFolderCount",
            FolderField::ChildFolderCount,
            &mut record.child_folder_count,
        ),
        (
            "unreadItemCount",
            FolderField::UnreadCount,
            &mut record.unread_count,
        ),
        (
            "totalItemCount",
            FolderField::TotalCount,
            &mut record.total_count,
        ),
    ] {
        if let Some(count) = object.get(name).and_then(count) {
            *slot = count;
            fields.insert(field);
        }
    }
    if let Some(hidden) = object.get("isHidden").and_then(boolean) {
        record.hidden = hidden;
        fields.insert(FolderField::Hidden);
    }
    record.fields = fields;
    Ok(FolderChange::Upsert(record))
}

fn folder_kind(object: &Map<String, Value>) -> FolderKind {
    match object.get("@odata.type").and_then(Value::as_str) {
        Some(kind)
            if kind
                .trim_start_matches('#')
                .eq_ignore_ascii_case("microsoft.graph.mailSearchFolder") =>
        {
            FolderKind::Search
        }
        _ => FolderKind::Mail,
    }
}

/// A count (`Int32`): a whole number from 0, as a number or, leniently, as text.
pub(crate) fn count(value: &Value) -> Option<u32> {
    match value {
        Value::Number(number) => number.as_u64().and_then(|n| u32::try_from(n).ok()),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

/// A boolean, or `"true"`/`"false"` as text (one of Microsoft's own delta examples writes
/// `"isRead": "true"`).
pub(crate) fn boolean(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(flag) => Some(*flag),
        Value::String(text) if text.eq_ignore_ascii_case("true") => Some(true),
        Value::String(text) if text.eq_ignore_ascii_case("false") => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn upsert(value: &Value) -> FolderRecord {
        match parse_folder(value).unwrap() {
            FolderChange::Upsert(record) => record,
            FolderChange::Removed { .. } => panic!("not an upsert"),
        }
    }

    #[test]
    fn a_folder_is_read_with_every_field() {
        let record = upsert(&json!({
            "@odata.type": "#microsoft.graph.mailFolder",
            "id": "AAMkAD-inbox=",
            "displayName": "Inbox",
            "parentFolderId": "AAMkAD-root=",
            "childFolderCount": 2,
            "unreadItemCount": 7,
            "totalItemCount": 214,
            "isHidden": false
        }));
        assert_eq!(record.id.as_str(), "AAMkAD-inbox=");
        assert_eq!(record.parent_id, FolderId::from_stored("AAMkAD-root="));
        assert_eq!(record.display_name, "Inbox");
        assert_eq!(
            (
                record.child_folder_count,
                record.unread_count,
                record.total_count
            ),
            (2, 7, 214)
        );
        assert!(!record.hidden);
        assert_eq!(record.kind, FolderKind::Mail);
        assert!(record.fields.is_complete());
        let debug = format!("{record:?}");
        assert!(!debug.contains("Inbox"), "{debug}");
        assert!(debug.contains("AAMkAD-inbox="), "{debug}");
    }

    #[test]
    fn a_partial_update_says_what_it_carried() {
        let record = upsert(&json!({"id": "f1", "unreadItemCount": 3}));
        assert!(record.fields.contains(FolderField::UnreadCount));
        for field in [
            FolderField::Parent,
            FolderField::DisplayName,
            FolderField::ChildFolderCount,
            FolderField::TotalCount,
            FolderField::Hidden,
        ] {
            assert!(!record.fields.contains(field), "{field:?}");
        }
        assert!(!record.fields.is_complete());
        assert_eq!(record.unread_count, 3);
    }

    #[test]
    fn nulls_are_values_and_odd_values_are_left_out() {
        let record = upsert(&json!({
            "id": "f1",
            "displayName": null,
            "parentFolderId": null,
            "childFolderCount": -1,
            "unreadItemCount": "5",
            "totalItemCount": 4_294_967_296_u64,
            "isHidden": "TRUE"
        }));
        assert!(record.fields.contains(FolderField::DisplayName));
        assert!(record.fields.contains(FolderField::Parent));
        assert_eq!(record.parent_id, None);
        assert_eq!(record.display_name, "");
        assert!(!record.fields.contains(FolderField::ChildFolderCount));
        assert!(record.fields.contains(FolderField::UnreadCount));
        assert_eq!(record.unread_count, 5);
        assert!(!record.fields.contains(FolderField::TotalCount));
        assert!(record.hidden);
        // A parent id that is not an id is left out, not taken as "no parent".
        let record = upsert(&json!({"id": "f1", "parentFolderId": "has space", "isHidden": 1}));
        assert!(!record.fields.contains(FolderField::Parent));
        assert!(!record.fields.contains(FolderField::Hidden));
        let record = upsert(&json!({"id": "f1", "displayName": 5}));
        assert!(!record.fields.contains(FolderField::DisplayName));
    }

    #[test]
    fn names_are_cleaned() {
        let record = upsert(&json!({"id": "f1", "displayName": "  Bills\n\u{202E}2026\t "}));
        assert_eq!(record.display_name, "Bills 2026");
        let long = "x".repeat(2000);
        let record = upsert(&json!({"id": "f1", "displayName": long}));
        assert_eq!(record.display_name.chars().count(), MAX_FOLDER_NAME_CHARS);
    }

    #[test]
    fn search_folders_are_told_apart() {
        for kind in [
            "#microsoft.graph.mailSearchFolder",
            "microsoft.graph.mailSearchFolder",
            "#Microsoft.Graph.MailSearchFolder",
        ] {
            assert_eq!(
                upsert(&json!({"id": "s", "@odata.type": kind})).kind,
                FolderKind::Search
            );
        }
        for kind in [json!("#microsoft.graph.mailFolder"), json!(3), json!(null)] {
            assert_eq!(
                upsert(&json!({"id": "s", "@odata.type": kind})).kind,
                FolderKind::Mail
            );
        }
    }

    #[test]
    fn removals_are_read() {
        assert_eq!(
            parse_folder(&json!({"id": "f1", "@removed": {"reason": "deleted"}})).unwrap(),
            FolderChange::Removed {
                id: FolderId::from_stored("f1").unwrap(),
                reason: RemovalReason::Deleted
            }
        );
        assert_eq!(
            parse_folder(&json!({"id": "f1", "@removed": {}})).unwrap(),
            FolderChange::Removed {
                id: FolderId::from_stored("f1").unwrap(),
                reason: RemovalReason::Unknown
            }
        );
    }

    #[test]
    fn an_item_without_a_usable_id_is_refused() {
        for item in [
            json!([]),
            json!("x"),
            json!({}),
            json!({"id": ""}),
            json!({"id": 5}),
            json!({"id": "a b"}),
            json!({"id": "x".repeat(MAX_ID_LEN + 1)}),
            json!({"@removed": {"reason": "deleted"}}),
        ] {
            assert!(parse_folder(&item).is_err(), "{item}");
        }
    }

    #[test]
    fn well_known_names_are_microsofts() {
        let names: Vec<&str> = WellKnownFolder::ALL
            .iter()
            .map(|folder| folder.graph_name())
            .collect();
        assert_eq!(
            names,
            [
                "msgfolderroot",
                "inbox",
                "drafts",
                "sentitems",
                "deleteditems",
                "junkemail",
                "archive",
                "outbox",
                "clutter",
                "conflicts",
                "conversationhistory",
                "localfailures",
                "recoverableitemsdeletions",
                "scheduled",
                "searchfolders",
                "serverfailures",
                "syncissues"
            ]
        );
        for folder in WellKnownFolder::FOLDER_PANE {
            assert!(WellKnownFolder::ALL.contains(&folder));
        }
    }

    #[test]
    fn counts_and_booleans_are_lenient_only_with_text() {
        assert_eq!(count(&json!(0)), Some(0));
        assert_eq!(count(&json!(u32::MAX)), Some(u32::MAX));
        assert_eq!(count(&json!(" 12 ")), Some(12));
        for bad in [json!(-1), json!(1.5), json!("x"), json!(null), json!(true)] {
            assert_eq!(count(&bad), None, "{bad}");
        }
        assert_eq!(boolean(&json!(true)), Some(true));
        assert_eq!(boolean(&json!("False")), Some(false));
        for bad in [json!(1), json!("yes"), json!(null)] {
            assert_eq!(boolean(&bad), None, "{bad}");
        }
    }
}
