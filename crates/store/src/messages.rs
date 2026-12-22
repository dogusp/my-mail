//! The `messages` and `recipients` tables: a folder's messages, written from the server's message
//! delta and read back for the list, on the store's thread.
//!
//! A page of a folder's delta is applied in one transaction with the cursor it ends at (see
//! `sync.rs`). A message is found again by its server id within its account, wherever it is: a
//! message the server moved keeps its id there (Microsoft Graph's immutable ids), so its row moves
//! with it and keeps its [`MessageId`]. When the server gives a moved message a new id, the old
//! folder's delta removes it and the new folder's adds it, which is just as correct.
//!
//! How the columns encode the model's enumerations (the migration's comment points here):
//! `flag` 0 not flagged, 1 flagged, 2 complete; `importance` 0 low, 1 normal, 2 high;
//! `classification` 0 Focused, 1 Other; `meeting` NULL for none, 0 request, 1 response,
//! 2 another notice; `size` -1 when unknown;
//! `recipients.kind` 0 To, 1 Cc.

use std::collections::BTreeSet;
use std::path::Path;

use my_mail_model::{
    AccountId, ClaimedAddress, Classification, DeltaCursor, DisplayName, FlagStatus, FolderId,
    FolderRole, Importance, MAX_RECIPIENTS, Mailbox, MeetingMessage, MessageId, MessagePatch,
    MessageSummary, Preview, RemoteMessage, SUMMARY_RECIPIENTS, ServerId, Subject, Timestamp,
};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use tracing::debug;

use crate::StoreError;
use crate::folders;
use crate::missing;
use crate::sync::{self, Scope, SyncState};

const TABLE: &str = "messages";

/// The columns a [`MessageSummary`] is read from, in [`RawRow::read`]'s order.
pub(crate) const SUMMARY_COLUMNS: &str = "m.id, m.account_id, m.folder_id, m.server_id, \
     m.conversation_id, m.from_name, m.from_address, m.sender_name, m.sender_address, m.subject, \
     m.preview, m.received_at, m.sent_at, m.is_read, m.is_draft, m.flag, m.importance, \
     m.has_attachments, m.meeting, m.classification, m.size";

/// One change in a page of a folder's message delta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessageChange {
    /// The message is new in the folder, or changed: it is written as given (and moved here if
    /// the account held it in another folder).
    Upsert(RemoteMessage),
    /// The message changed: the fields the patch carries are written over the stored ones. Only
    /// for a message stored in this folder. Any other is skipped ([`MessagesApplied::skipped`]):
    /// a patch is never a whole message, and it does not move one either, because what changed
    /// in the message in its other folder is not in the patch.
    Update {
        /// The server's id of the message.
        server_id: ServerId,
        /// What changed.
        patch: MessagePatch,
    },
    /// The message left the folder (deleted, or moved away): its row in this folder is removed.
    Remove(ServerId),
    /// The message is in the folder, and the server fails to give it. It is noted, and
    /// [`Store::missing_messages`](crate::Store::missing_messages) names it from `retry_at` on,
    /// until it is written or removed. If the account has it in another folder it stays there
    /// meanwhile.
    Missing {
        /// The server's id of the message.
        server_id: ServerId,
        /// When to ask for it again.
        retry_at: Timestamp,
    },
}

/// A page of a folder's message delta, in the server's order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessagePage {
    /// The changes, applied in this order.
    pub changes: Vec<MessageChange>,
    /// Where the sync goes on from after this page.
    pub cursor: DeltaCursor,
}

/// What applying a page of a folder's message delta changed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MessagesApplied {
    /// Messages that were not there before.
    pub added: Vec<MessageId>,
    /// Messages that were there (in this folder or another) and were written again.
    pub changed: Vec<MessageId>,
    /// Messages removed from the folder, by the page or by the end of a full pass.
    pub removed: Vec<MessageId>,
    /// Other folders that lost messages to this one (moved on the server).
    pub moved_from: Vec<FolderId>,
    /// Updates of messages the account does not hold, which were skipped.
    pub skipped: usize,
    /// Whether the page ended a full pass (see [`SyncState::full_pass`]).
    pub completed_full_pass: bool,
}

fn flag_to_column(flag: FlagStatus) -> i64 {
    match flag {
        FlagStatus::NotFlagged => 0,
        FlagStatus::Flagged => 1,
        FlagStatus::Complete => 2,
    }
}

fn flag_from_column(value: i64) -> Option<FlagStatus> {
    Some(match value {
        0 => FlagStatus::NotFlagged,
        1 => FlagStatus::Flagged,
        2 => FlagStatus::Complete,
        _ => return None,
    })
}

fn importance_to_column(importance: Importance) -> i64 {
    match importance {
        Importance::Low => 0,
        Importance::Normal => 1,
        Importance::High => 2,
    }
}

fn importance_from_column(value: i64) -> Option<Importance> {
    Some(match value {
        0 => Importance::Low,
        1 => Importance::Normal,
        2 => Importance::High,
        _ => return None,
    })
}

pub(crate) fn classification_to_column(classification: Classification) -> i64 {
    match classification {
        Classification::Focused => 0,
        Classification::Other => 1,
    }
}

fn classification_from_column(value: i64) -> Option<Classification> {
    Some(match value {
        0 => Classification::Focused,
        1 => Classification::Other,
        _ => return None,
    })
}

fn meeting_to_column(meeting: MeetingMessage) -> i64 {
    match meeting {
        MeetingMessage::Request => 0,
        MeetingMessage::Response => 1,
        MeetingMessage::Notice => 2,
    }
}

fn meeting_from_column(value: i64) -> Option<MeetingMessage> {
    Some(match value {
        0 => MeetingMessage::Request,
        1 => MeetingMessage::Response,
        2 => MeetingMessage::Notice,
        _ => return None,
    })
}

fn bool_from_column(value: i64) -> Option<bool> {
    match value {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// The key a message is put in "From" order by in a folder with `role`: the first To
/// recipient's in Sent Items and Drafts (the row shows "To: …" there), the sender's elsewhere.
fn correspondent_key(message: &RemoteMessage, role: FolderRole) -> String {
    let shown = if matches!(role, FolderRole::SentItems | FolderRole::Drafts) {
        message.to.first()
    } else {
        message.from.as_ref().or(message.sender.as_ref())
    };
    shown.map(Mailbox::sort_key).unwrap_or_default()
}

/// A `messages` row as SQLite returns it, before its values are checked.
pub(crate) struct RawRow {
    id: i64,
    account_id: String,
    folder_id: i64,
    server_id: String,
    conversation_id: Option<String>,
    from_name: Option<String>,
    from_address: Option<String>,
    sender_name: Option<String>,
    sender_address: Option<String>,
    subject: String,
    preview: String,
    received_at: i64,
    sent_at: Option<i64>,
    is_read: i64,
    is_draft: i64,
    flag: i64,
    importance: i64,
    has_attachments: i64,
    meeting: Option<i64>,
    classification: i64,
    size: i64,
}

impl RawRow {
    /// Reads the [`SUMMARY_COLUMNS`] of a row.
    pub(crate) fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            account_id: row.get(1)?,
            folder_id: row.get(2)?,
            server_id: row.get(3)?,
            conversation_id: row.get(4)?,
            from_name: row.get(5)?,
            from_address: row.get(6)?,
            sender_name: row.get(7)?,
            sender_address: row.get(8)?,
            subject: row.get(9)?,
            preview: row.get(10)?,
            received_at: row.get(11)?,
            sent_at: row.get(12)?,
            is_read: row.get(13)?,
            is_draft: row.get(14)?,
            flag: row.get(15)?,
            importance: row.get(16)?,
            has_attachments: row.get(17)?,
            meeting: row.get(18)?,
            classification: row.get(19)?,
            size: row.get(20)?,
        })
    }

    fn into_summary(
        self,
        path: &Path,
        to: Vec<Mailbox>,
        to_count: u32,
    ) -> Result<MessageSummary, StoreError> {
        let invalid = |column| StoreError::InvalidRow {
            path: path.to_path_buf(),
            table: TABLE,
            column,
        };
        let mailbox = |name: Option<String>, address: Option<String>, column| match (name, address)
        {
            (None, None) => Ok(None),
            (Some(name), Some(address)) => Ok(Some(Mailbox {
                name: DisplayName::new(&name),
                address: ClaimedAddress::new(&address),
            })),
            _ => Err(invalid(column)),
        };
        Ok(MessageSummary {
            id: MessageId::from_raw(self.id).ok_or_else(|| invalid("id"))?,
            account: self
                .account_id
                .parse::<AccountId>()
                .map_err(|_| invalid("account_id"))?,
            folder: FolderId::from_raw(self.folder_id).ok_or_else(|| invalid("folder_id"))?,
            server_id: self.server_id.parse().map_err(|_| invalid("server_id"))?,
            conversation: self
                .conversation_id
                .map(|id| id.parse())
                .transpose()
                .map_err(|_| invalid("conversation_id"))?,
            from: mailbox(self.from_name, self.from_address, "from_address")?,
            sender: mailbox(self.sender_name, self.sender_address, "sender_address")?,
            to,
            to_count,
            subject: Subject::new(&self.subject),
            preview: Preview::new(&self.preview),
            received_at: Timestamp::from_unix_millis(self.received_at),
            sent_at: self.sent_at.map(Timestamp::from_unix_millis),
            read: bool_from_column(self.is_read).ok_or_else(|| invalid("is_read"))?,
            draft: bool_from_column(self.is_draft).ok_or_else(|| invalid("is_draft"))?,
            flag: flag_from_column(self.flag).ok_or_else(|| invalid("flag"))?,
            importance: importance_from_column(self.importance)
                .ok_or_else(|| invalid("importance"))?,
            has_attachments: bool_from_column(self.has_attachments)
                .ok_or_else(|| invalid("has_attachments"))?,
            meeting: self
                .meeting
                .map(|value| meeting_from_column(value).ok_or_else(|| invalid("meeting")))
                .transpose()?,
            classification: classification_from_column(self.classification)
                .ok_or_else(|| invalid("classification"))?,
            size: match self.size {
                -1 => None,
                size => Some(u64::try_from(size).map_err(|_| invalid("size"))?),
            },
        })
    }
}

/// The message with `id` as the list shows it, if there is one.
pub(crate) fn summary(
    connection: &Connection,
    path: &Path,
    id: MessageId,
) -> Result<Option<MessageSummary>, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let raw = connection
        .prepare_cached(&format!(
            "SELECT {SUMMARY_COLUMNS} FROM messages m WHERE m.id = ?1"
        ))
        .map_err(sqlite)?
        .query_row([id.raw()], RawRow::read)
        .optional()
        .map_err(sqlite)?;
    let Some(raw) = raw else {
        return Ok(None);
    };
    let to = connection
        .prepare_cached(
            "SELECT name, address FROM recipients WHERE message_id = ?1 AND kind = 0 \
             ORDER BY position LIMIT ?2",
        )
        .map_err(sqlite)?
        .query_map(
            params![
                id.raw(),
                i64::try_from(SUMMARY_RECIPIENTS).unwrap_or(i64::MAX)
            ],
            |row| {
                Ok(Mailbox {
                    name: DisplayName::new(&row.get::<_, String>(0)?),
                    address: ClaimedAddress::new(&row.get::<_, String>(1)?),
                })
            },
        )
        .map_err(sqlite)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sqlite)?;
    let to_count: i64 = connection
        .prepare_cached("SELECT count(*) FROM recipients WHERE message_id = ?1 AND kind = 0")
        .map_err(sqlite)?
        .query_row([id.raw()], |row| row.get(0))
        .map_err(sqlite)?;
    // A count of rows in one table always fits: SQLite cannot hold 2^32 recipients of a message
    // the store writes at most MAX_RECIPIENTS of; saturating keeps it total anyway.
    let to_count = u32::try_from(to_count).unwrap_or(u32::MAX);
    raw.into_summary(path, to, to_count).map(Some)
}

/// The message `server_id` of the account keyed `account` as the server last described it,
/// with every stored recipient; `None` when it is not in `folder`.
fn stored_remote(
    connection: &Connection,
    path: &Path,
    account: &str,
    folder: FolderId,
    server_id: &ServerId,
) -> Result<Option<RemoteMessage>, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let raw = connection
        .prepare_cached(&format!(
            "SELECT {SUMMARY_COLUMNS} FROM messages m \
             WHERE m.account_id = ?1 AND m.server_id = ?2 AND m.folder_id = ?3"
        ))
        .map_err(sqlite)?
        .query_row(
            params![account, server_id.as_str(), folder.raw()],
            RawRow::read,
        )
        .optional()
        .map_err(sqlite)?;
    let Some(raw) = raw else {
        return Ok(None);
    };
    let stored = raw.into_summary(path, Vec::new(), 0)?;
    let mut to = Vec::new();
    let mut cc = Vec::new();
    let mut statement = connection
        .prepare_cached(
            "SELECT kind, name, address FROM recipients WHERE message_id = ?1 \
             ORDER BY kind, position",
        )
        .map_err(sqlite)?;
    let rows = statement
        .query_map([stored.id.raw()], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(sqlite)?;
    for row in rows {
        let (kind, name, address) = row.map_err(sqlite)?;
        let mailbox = Mailbox {
            name: DisplayName::new(&name),
            address: ClaimedAddress::new(&address),
        };
        match kind {
            0 => to.push(mailbox),
            1 => cc.push(mailbox),
            _ => {
                return Err(StoreError::InvalidRow {
                    path: path.to_path_buf(),
                    table: "recipients",
                    column: "kind",
                });
            }
        }
    }
    Ok(Some(RemoteMessage {
        server_id: stored.server_id,
        conversation: stored.conversation,
        from: stored.from,
        sender: stored.sender,
        to,
        cc,
        subject: stored.subject,
        preview: stored.preview,
        received_at: stored.received_at,
        sent_at: stored.sent_at,
        read: stored.read,
        draft: stored.draft,
        flag: stored.flag,
        importance: stored.importance,
        has_attachments: stored.has_attachments,
        meeting: stored.meeting,
        classification: stored.classification,
        size: stored.size,
    }))
}

/// Which of `server_ids` are in `folder`.
pub(crate) fn known(
    connection: &Connection,
    path: &Path,
    folder: FolderId,
    server_ids: &[ServerId],
) -> Result<Vec<ServerId>, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let mut statement = connection
        .prepare_cached(
            "SELECT 1 FROM messages \
             WHERE account_id = (SELECT account_id FROM folders WHERE id = ?1) \
               AND server_id = ?2 AND folder_id = ?1",
        )
        .map_err(sqlite)?;
    let mut found = Vec::new();
    for server_id in server_ids {
        if statement
            .exists(params![folder.raw(), server_id.as_str()])
            .map_err(sqlite)?
        {
            found.push(server_id.clone());
        }
    }
    Ok(found)
}

/// Takes `server_id` out of `folder`, if it is there.
fn remove(
    connection: &Connection,
    path: &Path,
    folder: FolderId,
    server_id: &ServerId,
) -> Result<Option<MessageId>, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let removed: Option<i64> = connection
        .prepare_cached("DELETE FROM messages WHERE folder_id = ?1 AND server_id = ?2 RETURNING id")
        .map_err(sqlite)?
        .query_row(params![folder.raw(), server_id.as_str()], |row| row.get(0))
        .optional()
        .map_err(sqlite)?;
    Ok(removed.and_then(MessageId::from_raw))
}

/// Where the message sync of `folder` stands.
pub(crate) fn sync_state(
    connection: &Connection,
    path: &Path,
    folder: FolderId,
) -> Result<SyncState, StoreError> {
    Ok(
        sync::read(connection, path, Scope::Messages, &folder.raw())?
            .map(|row| row.state)
            .unwrap_or_default(),
    )
}

/// Starts the message sync of `folder` over (see `sync.rs`).
pub(crate) fn restart_sync(
    connection: &mut Connection,
    path: &Path,
    folder: FolderId,
) -> Result<(), StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(sqlite)?;
    folders::require(&transaction, path, folder)?;
    sync::restart(&transaction, path, Scope::Messages, &folder.raw())?;
    transaction.commit().map_err(sqlite)
}

/// Applies a page of the message delta of `folder` in one transaction.
pub(crate) fn apply(
    connection: &mut Connection,
    path: &Path,
    folder_id: FolderId,
    page: MessagePage,
    now: Timestamp,
) -> Result<MessagesApplied, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(sqlite)?;
    let folder = folders::require(&transaction, path, folder_id)?;
    let state = sync::begin_page(&transaction, path, Scope::Messages, &folder_id.raw())?;
    let pass = state.pass;
    let mut applied = MessagesApplied::default();
    let mut moved_from = BTreeSet::new();
    let account = folder.account.to_string();
    for change in page.changes {
        match change {
            MessageChange::Upsert(message) => {
                missing::forget(&transaction, path, folder_id, &message.server_id)?;
                let written = upsert(&transaction, path, &account, &folder, &message, pass)?;
                match written {
                    Written::Added(id) => applied.added.push(id),
                    Written::Changed(id, from) => {
                        applied.changed.push(id);
                        if let Some(from) = from {
                            moved_from.insert(from);
                        }
                    }
                }
            }
            MessageChange::Update { server_id, patch } => {
                let stored = stored_remote(&transaction, path, &account, folder_id, &server_id)?;
                let Some(mut message) = stored else {
                    applied.skipped += 1;
                    continue;
                };
                patch.apply_to(&mut message);
                let written = upsert(&transaction, path, &account, &folder, &message, pass)?;
                let (Written::Added(id) | Written::Changed(id, _)) = written;
                applied.changed.push(id);
            }
            MessageChange::Missing {
                server_id,
                retry_at,
            } => missing::note(&transaction, path, folder_id, &server_id, retry_at)?,
            MessageChange::Remove(server_id) => {
                missing::forget(&transaction, path, folder_id, &server_id)?;
                applied
                    .removed
                    .extend(remove(&transaction, path, folder_id, &server_id)?);
            }
        }
    }
    applied.completed_full_pass = sync::end_page(
        &transaction,
        path,
        Scope::Messages,
        &folder_id.raw(),
        state,
        page.cursor,
        now,
    )?;
    if applied.completed_full_pass {
        // M4: a message with a local change still queued for the server is kept here (see
        // `sync.rs`); before M4 nothing is ever queued.
        let mut statement = transaction
            .prepare_cached(
                "DELETE FROM messages WHERE folder_id = ?1 AND sync_mark < ?2 RETURNING id",
            )
            .map_err(sqlite)?;
        let unseen = statement
            .query_map(params![folder_id.raw(), pass], |row| row.get::<_, i64>(0))
            .map_err(sqlite)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sqlite)?;
        drop(statement);
        applied
            .removed
            .extend(unseen.into_iter().filter_map(MessageId::from_raw));
    }
    moved_from.remove(&folder_id);
    applied.moved_from = moved_from.into_iter().collect();
    transaction.commit().map_err(sqlite)?;
    debug!(
        added = applied.added.len(),
        changed = applied.changed.len(),
        removed = applied.removed.len(),
        moved_from = applied.moved_from.len(),
        skipped = applied.skipped,
        completed = applied.completed_full_pass,
        "message changes applied"
    );
    Ok(applied)
}

/// What an upsert did.
enum Written {
    Added(MessageId),
    /// Written over an existing row, which was in the given other folder before.
    Changed(MessageId, Option<FolderId>),
}

/// Writes `message` into `folder` of the account keyed `account`, as of full pass `pass`.
fn upsert(
    connection: &Connection,
    path: &Path,
    account: &str,
    folder: &my_mail_model::Folder,
    message: &RemoteMessage,
    pass: i64,
) -> Result<Written, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let invalid_id = || StoreError::InvalidRow {
        path: path.to_path_buf(),
        table: TABLE,
        column: "id",
    };
    let existing: Option<(i64, i64)> = connection
        .prepare_cached(
            "SELECT id, folder_id FROM messages WHERE account_id = ?1 AND server_id = ?2",
        )
        .map_err(sqlite)?
        .query_row(params![account, message.server_id.as_str()], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .optional()
        .map_err(sqlite)?;
    let (from_name, from_address) = mailbox_columns(message.from.as_ref());
    let (sender_name, sender_address) = mailbox_columns(message.sender.as_ref());
    // Sizes beyond i64::MAX bytes do not exist; clamping keeps the column's range.
    let size = message
        .size
        .map_or(-1, |size| i64::try_from(size).unwrap_or(i64::MAX));
    let values = params![
        account,
        folder.id.raw(),
        message.server_id.as_str(),
        message
            .conversation
            .as_ref()
            .map(my_mail_model::ConversationId::as_str),
        from_name,
        from_address,
        sender_name,
        sender_address,
        message.subject.as_str(),
        message.preview.as_str(),
        correspondent_key(message, folder.role),
        message.subject.sort_key(),
        message.received_at.unix_millis(),
        message.sent_at.map(Timestamp::unix_millis),
        i64::from(message.read),
        i64::from(message.draft),
        flag_to_column(message.flag),
        importance_to_column(message.importance),
        i64::from(message.has_attachments),
        message.meeting.map(meeting_to_column),
        classification_to_column(message.classification),
        size,
        pass,
    ];
    let written = if let Some((id, old_folder)) = existing {
        // M4: a field with a local change still queued for the server keeps the local value
        // here (see `sync.rs`); before M4 nothing is ever queued.
        connection
            .prepare_cached(
                "UPDATE messages SET folder_id = ?2, conversation_id = ?4, from_name = ?5, \
                 from_address = ?6, sender_name = ?7, sender_address = ?8, subject = ?9, \
                 preview = ?10, correspondent_key = ?11, subject_key = ?12, received_at = ?13, \
                 sent_at = ?14, is_read = ?15, is_draft = ?16, flag = ?17, importance = ?18, \
                 has_attachments = ?19, meeting = ?20, classification = ?21, size = ?22, \
                 sync_mark = ?23 WHERE account_id = ?1 AND server_id = ?3",
            )
            .map_err(sqlite)?
            .execute(values)
            .map_err(sqlite)?;
        connection
            .prepare_cached("DELETE FROM recipients WHERE message_id = ?1")
            .map_err(sqlite)?
            .execute([id])
            .map_err(sqlite)?;
        let id = MessageId::from_raw(id).ok_or_else(invalid_id)?;
        let moved = (old_folder != folder.id.raw())
            .then(|| FolderId::from_raw(old_folder))
            .flatten();
        Written::Changed(id, moved)
    } else {
        let id: i64 = connection
            .prepare_cached(
                "INSERT INTO messages (account_id, folder_id, server_id, conversation_id, \
                 from_name, from_address, sender_name, sender_address, subject, preview, \
                 correspondent_key, subject_key, received_at, sent_at, is_read, is_draft, flag, \
                 importance, has_attachments, meeting, classification, size, sync_mark) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, \
                 ?17, ?18, ?19, ?20, ?21, ?22, ?23) RETURNING id",
            )
            .map_err(sqlite)?
            .query_row(values, |row| row.get(0))
            .map_err(sqlite)?;
        Written::Added(MessageId::from_raw(id).ok_or_else(invalid_id)?)
    };
    let id = match written {
        Written::Added(id) | Written::Changed(id, _) => id,
    };
    write_recipients(connection, path, id, message)?;
    Ok(written)
}

/// Writes the To and Cc lines of `message` as the recipients of `id` (at most
/// [`MAX_RECIPIENTS`] of each), which has none.
fn write_recipients(
    connection: &Connection,
    path: &Path,
    id: MessageId,
    message: &RemoteMessage,
) -> Result<(), StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let mut insert = connection
        .prepare_cached(
            "INSERT INTO recipients (message_id, kind, position, name, address, address_key) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )
        .map_err(sqlite)?;
    for (kind, list) in [(0_i64, &message.to), (1, &message.cc)] {
        for (position, mailbox) in (0_i64..).zip(list.iter().take(MAX_RECIPIENTS)) {
            insert
                .execute(params![
                    id.raw(),
                    kind,
                    position,
                    mailbox.name.as_str(),
                    mailbox.address.as_str(),
                    mailbox.address.key()
                ])
                .map_err(sqlite)?;
        }
    }
    Ok(())
}

fn mailbox_columns(mailbox: Option<&Mailbox>) -> (Option<&str>, Option<&str>) {
    match mailbox {
        Some(mailbox) => (Some(mailbox.name.as_str()), Some(mailbox.address.as_str())),
        None => (None, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{
        add_account, add_folders, add_messages, database, path, remote_folder, remote_message,
    };

    fn one_message() -> (Connection, MessageId) {
        let mut connection = database();
        let account = add_account(&mut connection, 1);
        let folder = add_folders(
            &mut connection,
            account.id,
            vec![remote_folder("inbox", FolderRole::Inbox)],
        )[0];
        let id = add_messages(&mut connection, folder, vec![remote_message("m", 1)]).added[0];
        (connection, id)
    }

    #[test]
    fn values_my_mail_never_writes_are_invalid_rows() {
        let cases: [(&str, &str, &dyn rusqlite::ToSql); 15] = [
            ("account_id", "account_id", &"not-a-guid"),
            ("folder_id", "folder_id", &0_i64),
            ("server_id", "server_id", &"has space"),
            ("conversation_id", "conversation_id", &"has space"),
            ("from_name", "from_address", &rusqlite::types::Null),
            ("sender_address", "sender_address", &"someone@example.com"),
            ("is_read", "is_read", &2_i64),
            ("is_draft", "is_draft", &-1_i64),
            ("flag", "flag", &3_i64),
            ("importance", "importance", &3_i64),
            ("has_attachments", "has_attachments", &2_i64),
            ("meeting", "meeting", &5_i64),
            ("classification", "classification", &2_i64),
            ("size", "size", &-2_i64),
            ("id", "id", &-4_i64),
        ];
        for (column, reported, value) in cases {
            let (connection, id) = one_message();
            connection
                .execute_batch("PRAGMA ignore_check_constraints = ON; PRAGMA foreign_keys = OFF;")
                .unwrap();
            connection
                .execute(&format!("UPDATE messages SET {column} = ?1"), [value])
                .unwrap();
            let id = if column == "id" {
                MessageId::from_raw(1).unwrap()
            } else {
                id
            };
            let result = if column == "id" {
                // The row is read as a window would find it: by its stored id.
                let raw = connection
                    .query_row(
                        &format!("SELECT {SUMMARY_COLUMNS} FROM messages m"),
                        [],
                        RawRow::read,
                    )
                    .unwrap();
                raw.into_summary(path(), Vec::new(), 0).map(|_| ())
            } else {
                summary(&connection, path(), id).map(|_| ())
            };
            let error = result.unwrap_err();
            assert!(
                matches!(error, StoreError::InvalidRow { table: "messages", column: c, .. } if c == reported),
                "{column}: {error:?}"
            );
        }
    }

    #[test]
    fn stored_texts_are_cleaned_when_read() {
        let (connection, id) = one_message();
        connection
            .execute(
                "UPDATE messages SET subject = ' Re:\n\u{202E}x ', preview = 'a\tb', \
                 from_name = 'N\u{200B}ame', from_address = ' a@b '",
                [],
            )
            .unwrap();
        connection
            .execute("UPDATE recipients SET name = 'To\nName'", [])
            .unwrap();
        let read = summary(&connection, path(), id).unwrap().unwrap();
        assert_eq!(read.subject.as_str(), "Re: x");
        assert_eq!(read.preview.as_str(), "a b");
        let from = read.from.unwrap();
        assert_eq!(from.name.as_str(), "Name");
        assert_eq!(from.address.as_str(), "a@b");
        assert_eq!(read.to[0].name.as_str(), "To Name");
        assert_eq!(read.size, Some(1000));
        assert!(
            summary(&connection, path(), MessageId::from_raw(99).unwrap())
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn the_from_order_uses_the_recipient_in_sent_items_and_drafts() {
        let mut message = remote_message("m", 1);
        message.from = Some(crate::testing::person("Zed"));
        message.to = vec![crate::testing::person("Amy"), crate::testing::person("Bob")];
        assert_eq!(correspondent_key(&message, FolderRole::Inbox), "zed");
        assert_eq!(correspondent_key(&message, FolderRole::Regular), "zed");
        assert_eq!(correspondent_key(&message, FolderRole::SentItems), "amy");
        assert_eq!(correspondent_key(&message, FolderRole::Drafts), "amy");
        message.from = None;
        message.sender = Some(crate::testing::person("Delegate"));
        assert_eq!(correspondent_key(&message, FolderRole::Inbox), "delegate");
        message.sender = None;
        message.to.clear();
        assert_eq!(correspondent_key(&message, FolderRole::Inbox), "");
        assert_eq!(correspondent_key(&message, FolderRole::Drafts), "");
    }

    #[test]
    fn enumerations_have_stable_numbers() {
        for flag in [
            FlagStatus::NotFlagged,
            FlagStatus::Flagged,
            FlagStatus::Complete,
        ] {
            assert_eq!(flag_from_column(flag_to_column(flag)), Some(flag));
        }
        for importance in [Importance::Low, Importance::Normal, Importance::High] {
            assert_eq!(
                importance_from_column(importance_to_column(importance)),
                Some(importance)
            );
        }
        for classification in [Classification::Focused, Classification::Other] {
            assert_eq!(
                classification_from_column(classification_to_column(classification)),
                Some(classification)
            );
        }
        for meeting in [
            MeetingMessage::Request,
            MeetingMessage::Response,
            MeetingMessage::Notice,
        ] {
            assert_eq!(
                meeting_from_column(meeting_to_column(meeting)),
                Some(meeting)
            );
        }
        assert_eq!(flag_from_column(3), None);
        assert_eq!(importance_from_column(-1), None);
        assert_eq!(classification_from_column(2), None);
        assert_eq!(meeting_from_column(5), None);
        assert_eq!(bool_from_column(2), None);
        assert_eq!(bool_from_column(1), Some(true));
        assert_eq!(bool_from_column(0), Some(false));
    }
}
