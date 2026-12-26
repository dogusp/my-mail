//! The `messages` and `recipients` tables: a folder's messages, written from the server's message
//! delta and read back for the list, on the store's thread.
//!
//! A page of a folder's delta is applied in one transaction with the cursor it ends at (see
//! `sync.rs`). A message is found again by its server id within its account, wherever it is: a
//! message the server moved keeps its id there (Microsoft Graph's immutable ids), so its row moves
//! with it and keeps its [`MessageId`]. When the server gives a moved message a new id and my-mail moved it, the row gets that
//! id (`ids.rs`); when somebody else did, the old folder's delta removes it and the new folder's adds it.
//!
//! How the columns encode the model's enumerations (the migration's comment points here):
//! `flag` 0 not flagged, 1 flagged, 2 complete; `importance` 0 low, 1 normal, 2 high;
//! `classification` 0 Focused, 1 Other; `meeting` NULL for none, 0 request, 1 response,
//! 2 another notice; `size` -1 when unknown;
//! `recipients.kind` 0 To, 1 Cc. `flag_start` and `flag_due` are days since 1970-01-01.
//!
//! `received_at` is where a message stands in a list by date: when it was received, or `stands_at`
//! for one that is or was snoozed, whose `arrived_at` then has the time it was received.
//!
//! A message the user is changing is written through its overlay (`actions/overlay.rs`): the server's
//! word goes to its shadow, and what is shown under a change stays.

use std::collections::BTreeSet;
use std::path::Path;

use my_mail_model::{
    AccountId, CategoryName, ClaimedAddress, Classification, DeltaCursor, DisplayName, FlagStatus,
    FolderId, FolderRole, Importance, MAX_RECIPIENTS, Mailbox, MeetingMessage, MessageId,
    MessagePatch, MessageProtection, MessageSummary, Places, Preview, RemoteMessage,
    SUMMARY_RECIPIENTS, ServerId, Subject, Timestamp,
};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use tracing::debug;

use crate::StoreError;
use crate::actions::labels::Labels;
use crate::actions::value::{Flag, State, Value};
use crate::actions::{self, overlay, pace};
use crate::actions::{deletions, snooze};
use crate::db::Db;
use crate::folders;
use crate::mailbox_sync;
use crate::missing;
use crate::protected;
use crate::sync::{self, Scope, SyncState};
use crate::threads::{self, MailNames};

const TABLE: &str = "messages";

/// The columns a [`MessageSummary`] is read from, in [`RawRow::read`]'s order.
pub(crate) const SUMMARY_COLUMNS: &str = "m.id, m.account_id, m.folder_id, m.server_id, \
     m.conversation_id, m.from_name, m.from_address, m.sender_name, m.sender_address, m.subject, \
     m.preview, m.received_at, m.sent_at, m.is_read, m.is_draft, m.flag, m.importance, \
     m.has_attachments, m.meeting, m.classification, m.size, m.flag_start, m.flag_due, \
     m.stands_at, m.arrived_at, m.protection, \
     EXISTS (SELECT 1 FROM opened_messages o \
     WHERE o.message_id = m.id AND o.subject IS NOT NULL AND o.is_hidden = 1)";

/// One change in a page of a folder's message delta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessageChange {
    /// The message is new in the folder, or changed: it is written as given (and moved here if
    /// the account held it in another folder).
    Upsert(RemoteMessage),
    /// As [`Self::Upsert`], from a server that gives a message another id when it is moved, or does not say which conversation it is of: with the
    /// ids it carries, by which it is found again and joined to the others.
    UpsertNamed(RemoteMessage, MailNames),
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
    /// Other folders whose lists show something else: they lost messages to this one (moved on the server), or messages in them are of another
    /// conversation since one came that answers them.
    pub moved_from: Vec<FolderId>,
    /// Updates of messages the account does not hold, which were skipped.
    pub skipped: usize,
    /// Whether the page was of a full pass, the first load among them: then what is new here may be
    /// old mail (see [`SyncState::full_pass`]).
    pub in_full_pass: bool,
    /// Whether the page ended a full pass (see [`SyncState::full_pass`]).
    pub completed_full_pass: bool,
    /// Whether the page left messages the server has to be asked for
    /// ([`Work::Ask`](crate::Work::Ask)).
    pub asks: bool,
}

impl MessagesApplied {
    /// Counts what became of a message a page has whole; `moved_from` gets the folder it was in.
    fn count(&mut self, written: &Written, moved_from: &mut BTreeSet<FolderId>) {
        match written {
            Written::Added(id) => self.added.push(*id),
            Written::Changed(id, from) => {
                self.changed.push(*id);
                moved_from.extend(*from);
            }
            Written::Deleted => {}
        }
    }
}

pub(crate) fn flag_to_column(flag: FlagStatus) -> i64 {
    match flag {
        FlagStatus::NotFlagged => 0,
        FlagStatus::Flagged => 1,
        FlagStatus::Complete => 2,
    }
}

pub(crate) fn flag_from_column(value: i64) -> Option<FlagStatus> {
    Some(match value {
        0 => FlagStatus::NotFlagged,
        1 => FlagStatus::Flagged,
        2 => FlagStatus::Complete,
        _ => return None,
    })
}

pub(crate) fn importance_to_column(importance: Importance) -> i64 {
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

pub(crate) fn classification_from_column(value: i64) -> Option<Classification> {
    Some(match value {
        0 => Classification::Focused,
        1 => Classification::Other,
        _ => return None,
    })
}

pub(crate) fn meeting_to_column(meeting: MeetingMessage) -> i64 {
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
    flag_start: Option<i64>,
    flag_due: Option<i64>,
    stands_at: Option<i64>,
    arrived_at: Option<i64>,
    protection: Option<i64>,
    hides_subject: bool,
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
            flag_start: row.get(21)?,
            flag_due: row.get(22)?,
            stands_at: row.get(23)?,
            arrived_at: row.get(24)?,
            protection: row.get(25)?,
            hides_subject: row.get(26)?,
        })
    }

    fn into_summary(
        self,
        path: &Path,
        to: Vec<Mailbox>,
        to_count: u32,
        categories: Vec<CategoryName>,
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
        let protection = self
            .protection
            .map(|value| protected::from_column(value).ok_or_else(|| invalid("protection")))
            .transpose()?;
        // What a server makes a preview of is the closed form.
        let is_closed = protection == Some(MessageProtection::Encrypted);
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
            preview: Preview::new(if is_closed { "" } else { &self.preview }),
            received_at: Timestamp::from_unix_millis(self.arrived_at.unwrap_or(self.received_at)),
            sent_at: self.sent_at.map(Timestamp::from_unix_millis),
            read: bool_from_column(self.is_read).ok_or_else(|| invalid("is_read"))?,
            draft: bool_from_column(self.is_draft).ok_or_else(|| invalid("is_draft"))?,
            flag: flag_from_column(self.flag).ok_or_else(|| invalid("flag"))?,
            flag_dates: Flag {
                status: self.flag,
                start: self.flag_start,
                due: self.flag_due,
            }
            .dates(),
            categories,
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
            snoozed_until: None,
            woken_at: self.stands_at.map(Timestamp::from_unix_millis),
            protection,
            hides_subject: self.hides_subject,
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
    let db = Db::new(connection, path);
    let mut summary = raw.into_summary(path, to, to_count, category_names(db, id.raw())?)?;
    if summary.woken_at.is_some()
        && let Some(until) = snooze::time_of(db, id.raw())?
    {
        summary.snoozed_until = Some(until);
        summary.woken_at = None;
    }
    Ok(Some(summary))
}

/// The categories of message `id`.
fn category_names(db: Db<'_>, id: i64) -> Result<Vec<CategoryName>, StoreError> {
    let names = overlay::categories(db, id)?;
    Ok(names
        .iter()
        .filter_map(|name| CategoryName::new(name))
        .collect())
}

/// The message `server_id` of the account keyed `account` as the server last described it,
/// with every stored recipient; `None` when it is not in `folder`.
fn stored_remote(
    db: Db<'_>,
    account: &str,
    folder: FolderId,
    server_id: &ServerId,
) -> Result<Option<RemoteMessage>, StoreError> {
    let Some(id) = overlay::find(db, account, server_id.as_str())? else {
        return Ok(None);
    };
    Ok(as_the_server_has_it(db, id)?
        .filter(|there| there.folder == Some(folder))
        .map(|there| there.message))
}

/// A message as the server last described it.
pub(crate) struct AtServer {
    /// With every stored recipient.
    pub(crate) message: RemoteMessage,
    /// The folder it has it in, when that is known.
    pub(crate) folder: Option<FolderId>,
    /// Its places, in a mailbox that has labels.
    pub(crate) places: Option<Places>,
}

/// Where the server has a message.
#[derive(Debug, Clone, Copy)]
pub(crate) struct At<'a> {
    /// The folder that shows it.
    pub(crate) folder: &'a my_mail_model::Folder,
    /// Its places, in a mailbox that has labels.
    pub(crate) places: Option<Places>,
}

impl<'a> From<&'a my_mail_model::Folder> for At<'a> {
    fn from(folder: &'a my_mail_model::Folder) -> Self {
        Self {
            folder,
            places: None,
        }
    }
}

/// To and Cc of message `id`.
fn to_and_cc(db: Db<'_>, id: i64) -> Result<(Vec<Mailbox>, Vec<Mailbox>), StoreError> {
    let rows = db.all(
        "SELECT kind, name, address FROM recipients WHERE message_id = ?1 ORDER BY kind, position",
        [id],
        |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        },
    )?;
    let (mut to, mut cc) = (Vec::new(), Vec::new());
    for (kind, name, address) in rows {
        let mailbox = Mailbox {
            name: DisplayName::new(&name),
            address: ClaimedAddress::new(&address),
        };
        match kind {
            0 => to.push(mailbox),
            1 => cc.push(mailbox),
            _ => return Err(db.invalid("recipients", "kind")),
        }
    }
    Ok((to, cc))
}

/// Message `id` as the server last described it.
pub(crate) fn as_the_server_has_it(db: Db<'_>, id: i64) -> Result<Option<AtServer>, StoreError> {
    let path = db.path;
    let raw = db.first(
        &format!("SELECT {SUMMARY_COLUMNS} FROM messages m WHERE m.id = ?1"),
        [id],
        RawRow::read,
    )?;
    let Some(raw) = raw else {
        return Ok(None);
    };
    let categories = category_names(db, raw.id)?;
    let shadow = overlay::shadow(db, raw.id)?;
    let mut labels = match shadow {
        Some(_) => None,
        None => overlay::shown(db, raw.id)?.and_then(|state| state.labels),
    };
    let mut stored = raw.into_summary(path, Vec::new(), 0, categories)?;
    let mut there = Some(stored.folder);
    if let Some(shadow) = shadow {
        // Its last word, without what the user changed since.
        let State {
            read,
            flag,
            focus,
            categories,
            folder,
            labels: places,
        } = shadow.state;
        labels = places;
        there = folder.and_then(FolderId::from_raw);
        let invalid = |column| db.invalid("message_shadows", column);
        stored.read = read;
        stored.flag = flag.status().ok_or_else(|| invalid("flag"))?;
        stored.flag_dates = flag.dates();
        stored.classification =
            Value::classification(focus).ok_or_else(|| invalid("classification"))?;
        stored.categories = categories
            .iter()
            .filter_map(|name| CategoryName::new(name))
            .collect();
    }
    let (to, cc) = to_and_cc(db, stored.id.raw())?;
    let message = RemoteMessage {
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
        flag_dates: stored.flag_dates,
        categories: stored.categories,
        importance: stored.importance,
        has_attachments: stored.has_attachments,
        meeting: stored.meeting,
        classification: stored.classification,
        size: stored.size,
        protection: None,
    };
    Ok(Some(AtServer {
        message,
        folder: there,
        places: labels.map(|labels| labels.places),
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
        .prepare_cached(&format!(
            "SELECT 1 FROM messages AS m \
             WHERE m.account_id = (SELECT account_id FROM folders WHERE id = ?1) \
               AND m.server_id = ?2 AND {} = ?1",
            overlay::SERVER_FOLDER
        ))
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

/// The server says that `server_id` left `folder`. Its row goes, unless the user is changing it: then
/// it stays until the server has said where it is now.
fn remove(
    db: Db<'_>,
    account: &str,
    folder: FolderId,
    server_id: &ServerId,
) -> Result<Option<MessageId>, StoreError> {
    let id: Option<i64> = db.first(
        &format!(
            "SELECT m.id FROM messages AS m \
             WHERE m.account_id = ?1 AND m.server_id = ?2 AND {} = ?3",
            overlay::SERVER_FOLDER
        ),
        params![account, server_id.as_str(), folder.raw()],
        |row| row.get(0),
    )?;
    let Some(id) = id else {
        return Ok(None);
    };
    if overlay::arriving(db, id)?.is_some() {
        // It is here because the server said that it moved it, and no page has: this can be about the time before, or the move was not
        // done. No other folder would name it again.
        overlay::doubt(db, id)?;
    }
    if overlay::left_its_folder(db, id)? {
        return Ok(None);
    }
    delete(db, id)
}

/// Deletes the row of message `id`.
pub(crate) fn delete(db: Db<'_>, id: i64) -> Result<Option<MessageId>, StoreError> {
    let deleted = db.run("DELETE FROM messages WHERE id = ?1", [id])?;
    Ok((deleted > 0).then(|| MessageId::from_raw(id)).flatten())
}

/// Where the message sync of `folder` stands: where its mailbox does, when that is followed as a whole.
pub(crate) fn sync_state(
    connection: &Connection,
    path: &Path,
    folder: FolderId,
) -> Result<SyncState, StoreError> {
    let account: Option<String> = Db::new(connection, path).first(
        "SELECT account_id FROM folders WHERE id = ?1",
        [folder.raw()],
        |row| row.get(0),
    )?;
    let of_mailbox = match account {
        Some(account) => sync::read(connection, path, Scope::Mailbox, &account)?,
        None => None,
    };
    let row = match of_mailbox {
        Some(row) => Some(row),
        None => sync::read(connection, path, Scope::Messages, &folder.raw())?,
    };
    Ok(row.map(|row| row.state).unwrap_or_default())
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
    let account = folders::require(&transaction, path, folder)?.account;
    mailbox_sync::forget(Db::new(&transaction, path), &account.to_string())?;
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
    pace::heard(Db::new(&transaction, path), &folder.account.to_string())?;
    let state = sync::begin_page(&transaction, path, Scope::Messages, &folder_id.raw())?;
    let pass = state.pass;
    let mut applied = MessagesApplied {
        in_full_pass: state.state.full_pass,
        ..MessagesApplied::default()
    };
    let mut moved_from = BTreeSet::new();
    let account = folder.account.to_string();
    mailbox_sync::forget(Db::new(&transaction, path), &account)?;
    for change in page.changes {
        match change {
            change @ (MessageChange::Upsert(_) | MessageChange::UpsertNamed(..)) => {
                let (message, names) = match change {
                    MessageChange::UpsertNamed(message, names) => (message, names),
                    MessageChange::Upsert(message) => (message, MailNames::default()),
                    _ => continue,
                };
                let db = Db::new(&transaction, path);
                let (written, joined) = write_whole(db, &account, &folder, &message, &names, pass)?;
                moved_from.extend(joined);
                if let Written::Changed(id, _) = &written {
                    overlay::stays(db, id.raw(), folder_id.raw())?;
                }
                applied.count(&written, &mut moved_from);
            }
            MessageChange::Update { server_id, patch } => {
                let db = Db::new(&transaction, path);
                match update(db, &account, &folder, &server_id, &patch, pass)? {
                    Some(Written::Added(id) | Written::Changed(id, _)) => applied.changed.push(id),
                    Some(Written::Deleted) => {}
                    None => applied.skipped += 1,
                }
            }
            MessageChange::Missing {
                server_id,
                retry_at,
            } => {
                let db = Db::new(&transaction, path);
                if !deletions::covers(db, &account, server_id.as_str(), folder_id.raw())? {
                    missing::note(&transaction, path, folder_id, &server_id, retry_at)?;
                }
            }
            MessageChange::Remove(server_id) => {
                missing::forget(&transaction, path, folder_id, &server_id)?;
                applied.removed.extend(remove(
                    Db::new(&transaction, path),
                    &account,
                    folder_id,
                    &server_id,
                )?);
            }
        }
    }
    let ends_round = page.cursor.is_done();
    applied.completed_full_pass = sync::end_page(
        &transaction,
        path,
        Scope::Messages,
        &folder_id.raw(),
        state,
        page.cursor,
        now,
    )?;
    let db = Db::new(&transaction, path);
    if ends_round {
        overlay::round_ended(db, folder_id.raw())?;
    }
    if applied.completed_full_pass {
        applied.removed.extend(end_full_pass(db, folder_id, pass)?);
        threads::sweep(db, &account, folder_id)?;
    }
    applied.asks = overlay::asks(db)?;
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

/// Writes what a page of `folder` says of a message that changed; `None` when it is not stored.
fn update(
    db: Db<'_>,
    account: &str,
    folder: &my_mail_model::Folder,
    server_id: &ServerId,
    patch: &MessagePatch,
    pass: i64,
) -> Result<Option<Written>, StoreError> {
    let Some(mut message) = stored_remote(db, account, folder.id, server_id)? else {
        return Ok(None);
    };
    patch.apply_to(&mut message);
    let is_arriving = match overlay::find(db, account, server_id.as_str())? {
        Some(id) => overlay::arriving(db, id)?.is_some(),
        None => false,
    };
    let written = upsert(db.connection, db.path, account, folder, &message, pass)?;
    if let Written::Added(id) | Written::Changed(id, _) = &written {
        if is_arriving {
            // It was moved here, and this is the first page to name it. What changed in it in its old folder, before the
            // cursor of this one, is in no page: it is asked for as a whole.
            overlay::doubt(db, id.raw())?;
        }
        overlay::stays(db, id.raw(), folder.id.raw())?;
    }
    Ok(Some(written))
}

/// Writes a message a page of `folder` has whole, with the ids it carries when the server said them. Answers too in which folders messages are of
/// another conversation since.
pub(crate) fn write_whole<'a>(
    db: Db<'_>,
    account: &str,
    at: impl Into<At<'a>>,
    message: &RemoteMessage,
    names: &MailNames,
    pass: i64,
) -> Result<(Written, BTreeSet<FolderId>), StoreError> {
    let at = at.into();
    missing::forget(db.connection, db.path, at.folder.id, &message.server_id)?;
    let written = upsert(db.connection, db.path, account, at, message, pass)?;
    let mut joined = BTreeSet::new();
    if let Written::Added(id) | Written::Changed(id, _) = &written {
        threads::note(db, id.raw(), names)?;
        if message.conversation.is_none() {
            joined = threads::join(db, account, id.raw())?;
        }
    }
    if let Written::Added(id) = &written {
        snooze::claim(db, id.raw())?;
        crate::rules::note_new(db, at.folder, *id)?;
    }
    Ok((written, joined))
}

/// A full pass of `folder` ended: what it did not see is not there any more. A message the user is
/// changing is asked for; the others go, and are answered.
fn end_full_pass(db: Db<'_>, folder: FolderId, pass: i64) -> Result<Vec<MessageId>, StoreError> {
    snooze::hand_over(db, folder.raw(), pass)?;
    // One that was moved here, as the server said, and is not here: no other folder would name it again.
    let not_arrived = db.all(
        "SELECT m.id FROM message_arrivals AS a JOIN messages AS m ON m.id = a.message_id \
         WHERE a.folder_id = ?1 AND m.sync_mark < ?2",
        params![folder.raw(), pass],
        |row| row.get::<_, i64>(0),
    )?;
    for id in not_arrived {
        overlay::doubt(db, id)?;
    }
    db.run(
        "UPDATE message_shadows SET folder_id = NULL, places = NULL, unsure = 1, looks = 0 WHERE folder_id = ?1 \
         AND message_id IN (SELECT id FROM messages WHERE sync_mark < ?2)",
        params![folder.raw(), pass],
    )?;
    let unseen = db.all(
        "DELETE FROM messages WHERE folder_id = ?1 AND sync_mark < ?2 \
         AND id NOT IN (SELECT message_id FROM message_shadows) RETURNING id",
        params![folder.raw(), pass],
        |row| row.get::<_, i64>(0),
    )?;
    // What came in while the folder was read is read; from here on, new mail is new.
    db.run(
        "DELETE FROM read_marks WHERE folder_id = ?1",
        [folder.raw()],
    )?;
    Ok(unseen.into_iter().filter_map(MessageId::from_raw).collect())
}

/// What an upsert did.
pub(crate) enum Written {
    Added(MessageId),
    /// Written over an existing row, which was in the given other folder before.
    Changed(MessageId, Option<FolderId>),
    /// Not written: the user deleted the message for good, and the server will hear of it.
    Deleted,
}

/// What of `message`, which the server has in `folder`, the user can change. Its places are for the caller to add.
pub(crate) fn state_of(message: &RemoteMessage, folder: Option<FolderId>) -> State {
    State {
        folder: folder.map(FolderId::raw),
        labels: None,
        read: message.read,
        flag: Flag::new(message.flag, message.flag_dates),
        focus: classification_to_column(message.classification),
        categories: message
            .categories
            .iter()
            .map(|name| name.as_str().to_owned())
            .collect(),
    }
}

/// Brings the key message `id` has in "From" order up to date after it moved to another folder.
pub(crate) fn write_correspondent(db: Db<'_>, id: i64) -> Result<(), StoreError> {
    let row = db.first(
        "SELECT f.role, m.from_name, m.from_address, m.sender_name, m.sender_address \
         FROM messages AS m JOIN folders AS f ON f.id = m.folder_id WHERE m.id = ?1",
        [id],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                (row.get(1)?, row.get(2)?),
                (row.get(3)?, row.get(4)?),
            ))
        },
    )?;
    let Some((role, from, sender)) = row else {
        return Ok(());
    };
    let mailbox = |(name, address): (Option<String>, Option<String>)| {
        Some(Mailbox {
            name: DisplayName::new(&name?),
            address: ClaimedAddress::new(&address?),
        })
    };
    let shown = if folders::shows_recipients(&role) {
        let first = db.first(
            "SELECT name, address FROM recipients WHERE message_id = ?1 AND kind = 0 \
             ORDER BY position LIMIT 1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        first.and_then(mailbox)
    } else {
        mailbox(from).or_else(|| mailbox(sender))
    };
    db.run(
        "UPDATE messages SET correspondent_key = ?2 WHERE id = ?1",
        params![
            id,
            shown.as_ref().map(Mailbox::sort_key).unwrap_or_default()
        ],
    )?;
    Ok(())
}

/// Writes a message over its row; the values of [`INSERT_ROW`] in the same order. A server that does not say the conversation takes none away.
const UPDATE_ROW: &str = "UPDATE messages SET folder_id = ?2, \
     conversation_id = coalesce(?4, conversation_id), from_name = ?5, \
     from_address = ?6, sender_name = ?7, sender_address = ?8, subject = ?9, \
     preview = ?10, correspondent_key = ?11, subject_key = ?12, \
     received_at = coalesce(stands_at, ?13), \
     arrived_at = CASE WHEN stands_at IS NULL THEN NULL ELSE ?13 END, \
     sent_at = ?14, is_read = ?15, is_draft = ?16, flag = ?17, importance = ?18, \
     has_attachments = ?19, meeting = coalesce(?20, meeting), classification = ?21, size = ?22, \
     sync_mark = ?23, flag_start = ?24, flag_due = ?25, places = ?26, \
     protection = coalesce(protection, ?27) WHERE account_id = ?1 AND server_id = ?3";

const INSERT_ROW: &str = "INSERT INTO messages (account_id, folder_id, server_id, conversation_id, \
     from_name, from_address, sender_name, sender_address, subject, preview, \
     correspondent_key, subject_key, received_at, sent_at, is_read, is_draft, flag, \
     importance, has_attachments, meeting, classification, size, sync_mark, \
     flag_start, flag_due, places, protection) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, \
     ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27) RETURNING id";

/// Writes `message` of the account keyed `account`, as of full pass `pass`: the server has it there (`at`).
pub(crate) fn upsert<'a>(
    connection: &Connection,
    path: &Path,
    account: &str,
    at: impl Into<At<'a>>,
    message: &RemoteMessage,
    pass: i64,
) -> Result<Written, StoreError> {
    let At { folder, places } = at.into();
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let invalid_id = || StoreError::InvalidRow {
        path: path.to_path_buf(),
        table: TABLE,
        column: "id",
    };
    let db = Db::new(connection, path);
    let existing: Option<(i64, i64)> = db.first(
        "SELECT id, folder_id FROM messages WHERE account_id = ?1 AND server_id = ?2",
        params![account, message.server_id.as_str()],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let state = State {
        labels: Labels::of(db, account, places)?,
        ..state_of(message, Some(folder.id))
    };
    let shown = match existing {
        Some((id, _)) => overlay::heard(db, id, &state)?,
        None if deletions::covers_or_ends(
            db,
            account,
            message.server_id.as_str(),
            folder.id.raw(),
        )? =>
        {
            return Ok(Written::Deleted);
        }
        None => state,
    };
    let shown_in = shown.folder.unwrap_or(folder.id.raw());
    let (from_name, from_address) = mailbox_columns(message.from.as_ref());
    let (sender_name, sender_address) = mailbox_columns(message.sender.as_ref());
    // Sizes beyond i64::MAX bytes do not exist; clamping keeps the column's range.
    let size = message
        .size
        .map_or(-1, |size| i64::try_from(size).unwrap_or(i64::MAX));
    let values = params![
        account,
        shown_in,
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
        i64::from(shown.read),
        i64::from(message.draft),
        shown.flag.status,
        importance_to_column(message.importance),
        i64::from(message.has_attachments),
        message.meeting.map(meeting_to_column),
        shown.focus,
        size,
        pass,
        shown.flag.start,
        shown.flag.due,
        shown.labels.map(|labels| labels.places.bits()),
        message.protection.map(protected::to_column),
    ];
    let written = if let Some((id, old_folder)) = existing {
        connection
            .prepare_cached(UPDATE_ROW)
            .map_err(sqlite)?
            .execute(values)
            .map_err(sqlite)?;
        connection
            .prepare_cached("DELETE FROM recipients WHERE message_id = ?1")
            .map_err(sqlite)?
            .execute([id])
            .map_err(sqlite)?;
        let id = MessageId::from_raw(id).ok_or_else(invalid_id)?;
        let moved = (old_folder != shown_in)
            .then(|| FolderId::from_raw(old_folder))
            .flatten();
        Written::Changed(id, moved)
    } else {
        let id: i64 = connection
            .prepare_cached(INSERT_ROW)
            .map_err(sqlite)?
            .query_row(values, |row| row.get(0))
            .map_err(sqlite)?;
        Written::Added(MessageId::from_raw(id).ok_or_else(invalid_id)?)
    };
    let (id, new) = match written {
        Written::Added(id) => (id, true),
        Written::Changed(id, _) => (id, false),
        Written::Deleted => return Ok(written),
    };
    write_recipients(connection, path, id, message)?;
    write_around(db, account, folder, message, (id, new), &shown)?;
    Ok(written)
}

/// The rest of what goes with message `id`, which has just been written (`new`: for the first time) and is
/// shown as `shown`.
fn write_around(
    db: Db<'_>,
    account: &str,
    folder: &my_mail_model::Folder,
    message: &RemoteMessage,
    (id, new): (MessageId, bool),
    shown: &State,
) -> Result<(), StoreError> {
    if (new && !shown.categories.is_empty())
        || (!new && overlay::categories(db, id.raw())? != shown.categories)
    {
        overlay::write_categories(db, id.raw(), &shown.categories)?;
    }
    if shown
        .folder
        .is_some_and(|shown_in| shown_in != folder.id.raw())
    {
        write_correspondent(db, id.raw())?;
    }
    if new {
        snooze::came_in(db, account, message.server_id.as_str(), id.raw())?;
        actions::mark_read_if_asked(db, id.raw(), folder.id.raw(), message)?;
    } else {
        overlay::named(db, id.raw(), folder.id.raw())?;
        overlay::settle(db, id.raw())?;
    }
    Ok(())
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
                raw.into_summary(path(), Vec::new(), 0, Vec::new())
                    .map(|_| ())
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
