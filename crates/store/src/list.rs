//! The message list's queries: counting a [`ListView`] and reading it in windows, and the counts
//! the folder pane shows; on the store's thread.
//!
//! **Windows, not folders.** The list model holds the rows the view shows plus a margin and asks
//! for more as the user scrolls (ARCHITECTURE §4). A window starts at an offset from either end
//! (a jump: the scroll bar dragged, Home, End) or right after or before a row already shown
//! (scrolling on). The second is the common case and the cheap one: a [`RowKey`] is the row's
//! place in the list's order, and the next window is a seek in an index to that place followed
//! by reading `limit` rows (keyset pagination), whatever the distance from the top. An offset has
//! to step over every row before it, so it costs more the deeper it goes; offsets from the end
//! read the list backwards, so no jump steps over more than half the list.
//!
//! **One query per window, every index walked in order.** A list over several folders (All
//! inboxes, Drafts) is one `SELECT` per folder joined with `UNION ALL` under one `ORDER BY`:
//! SQLite merges the folders' ordered streams and stops at the limit, instead of sorting them.
//! Filters and Focused/Other are columns of the date index, so filtering a window reads that
//! index alone. The tests check each query's plan (`EXPLAIN QUERY PLAN`): no list query sorts in
//! a temporary B-tree.
//!
//! **Conversations.** A conversation's row is its newest message among those the list holds
//! (after the filter and Focused/Other): a message is a row when no newer message of its
//! conversation is in the same folder and matches the same filter, which the conversation index
//! answers with one seek. Counts, participants and marks are read for the rows of a window only.
//! A message without a conversation id is a conversation of its own.
//!
//! **A label's list** has the messages with the label from every folder, and a conversation in it is all of them, whichever folder each is in.
//! By date it walks the index of the labels; by sender or subject, and to count its conversations, it sorts what the label has.

use std::collections::{BTreeSet, HashSet};
use std::fmt::{self, Write as _};
use std::path::Path;

use my_mail_model::{
    CONVERSATION_PARTICIPANTS, ClaimedAddress, ConversationId, ConversationKey, ConversationPlace,
    ConversationSummary, DisplayName, Folder, FolderId, FolderRole, Grouping, LabelId, ListFilter,
    ListScope, ListView, Mailbox, MessageId, MessageSummary, SortBy,
};
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, params_from_iter};

use crate::StoreError;
use crate::db::Db;
use crate::draft_rows::ROWS_HERE;
use crate::messages::{self, classification_to_column};
use crate::{folders, labels, sync};

/// The most rows one window holds.
pub const MAX_WINDOW: usize = 1000;

/// How many of a conversation's newest messages are read to name its participants.
const PARTICIPANT_SCAN: i64 = 200;

/// Where a window of the list starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowStart {
    /// After skipping this many rows from the top.
    Offset(u32),
    /// Ending this many rows before the bottom: `OffsetFromEnd(0)` is the last rows. The rows
    /// still come in the list's order.
    OffsetFromEnd(u32),
    /// Right after this row, which was read from the same list.
    After(RowKey),
    /// Right before this row, which was read from the same list.
    Before(RowKey),
}

/// What a row is sorted by besides its date.
#[derive(Clone, PartialEq, Eq, Hash)]
enum SortValue {
    None,
    /// The day it is due, for the Flagged favourite; [`NO_DAY`] for none.
    Due(i64),
    Text(String),
}

/// The day of what has none, after every other.
const NO_DAY: i64 = i64::MAX;

/// What the Flagged favourite is sorted by. The index `messages_flagged` is on the same expression.
const DUE: &str = "coalesce(m.flag_due, 9223372036854775807)";

/// A row's place in its list: what the list is sorted by, its date and its id. Rows are read on
/// from it with [`WindowStart::After`] and [`WindowStart::Before`]; it stays valid when rows
/// before or after it change, and even when its own message is gone (the window starts where it
/// was).
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct RowKey {
    sort: SortBy,
    value: SortValue,
    received_at: i64,
    id: i64,
}

impl RowKey {
    /// The place of `message` in a list sorted by date, as a window reads it: for whoever has to
    /// make up windows of their own (the interface's tests).
    #[must_use]
    pub fn by_date(message: &MessageSummary) -> Self {
        Self {
            sort: SortBy::Date,
            value: SortValue::None,
            received_at: message.listed_at().unix_millis(),
            id: message.id.raw(),
        }
    }

    /// The same in the Flagged favourite, where what is due first comes first.
    #[must_use]
    pub fn by_due(message: &MessageSummary) -> Self {
        let due = message.flag_dates.map(|dates| dates.due.epoch_days());
        Self {
            value: SortValue::Due(due.map_or(NO_DAY, i64::from)),
            ..Self::by_date(message)
        }
    }

    /// What the list the row was read from is sorted by.
    #[must_use]
    pub fn sort(&self) -> SortBy {
        self.sort
    }

    /// The row's message (a conversation's newest one).
    #[must_use]
    pub fn message(&self) -> Option<MessageId> {
        MessageId::from_raw(self.id)
    }
}

impl fmt::Debug for RowKey {
    /// Without the sender or subject the key may hold.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RowKey")
            .field("sort", &self.sort)
            .field("received_at", &self.received_at)
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// One row of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListRow {
    /// Its place in the list.
    pub key: RowKey,
    /// Its message: in a list of conversations, the conversation's newest message the list holds.
    pub message: MessageSummary,
    /// In a list of conversations, what the conversation's other messages add; `None` in a list
    /// of messages.
    pub conversation: Option<ConversationSummary>,
}

/// A window of the list.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Window {
    /// The rows, in the list's order.
    pub rows: Vec<ListRow>,
    /// Whether rows come before the first one.
    pub more_before: bool,
    /// Whether rows come after the last one.
    pub more_after: bool,
}

/// One message of a conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationRow {
    /// Its place in the conversation.
    pub key: RowKey,
    /// The message.
    pub message: MessageSummary,
    /// Whether it is from the account itself, by one of its own addresses.
    pub own: bool,
}

/// A window of a conversation's messages.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConversationWindow {
    /// The messages, in the list's order.
    pub rows: Vec<ConversationRow>,
    /// Whether messages come before the first one.
    pub more_before: bool,
    /// Whether messages come after the last one.
    pub more_after: bool,
}

/// A folder's counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FolderCounts {
    /// The folder.
    pub folder: FolderId,
    /// Its unread messages.
    pub unread: u32,
    /// All its messages.
    pub total: u32,
    /// Whether the counts are the server's, because the folder's messages have not been synced
    /// in full yet, and then never less than what the list has; otherwise they are counted from
    /// the messages kept here, so they always agree with the list.
    pub from_server: bool,
}

/// The counts of an account's folders.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AccountCounts {
    /// Each folder's, in the order of [`Store::folders`](crate::Store::folders).
    pub folders: Vec<FolderCounts>,
    /// What the account's row shows when it is collapsed: the unread messages of its Inbox.
    pub collapsed_unread: u32,
}

/// The counts of the favourites, across every account that is not being removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FavouriteCounts {
    /// All inboxes: unread messages of every Inbox.
    pub all_inboxes_unread: u32,
    /// Flagged: every flagged message (see [`ListScope::Flagged`]).
    pub flagged: u32,
    /// Drafts: every draft in a Drafts folder.
    pub drafts: u32,
}

/// The order of a list: an optional sort column with its direction, then the date and the id,
/// which share a direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Order {
    /// The sort column and whether it is descending.
    primary: Option<(Column, bool)>,
    /// Whether the date (and the id) are descending.
    date_descending: bool,
}

/// What a list is sorted by before the date.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Column {
    Due,
    Correspondent,
    Subject,
}

impl Column {
    /// As a query of the messages `m` writes it.
    fn sql(self) -> &'static str {
        match self {
            Self::Due => DUE,
            Self::Correspondent => "m.correspondent_key",
            Self::Subject => "m.subject_key",
        }
    }

    fn read(self, row: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<SortValue> {
        Ok(match self {
            Self::Due => SortValue::Due(row.get(at)?),
            Self::Correspondent | Self::Subject => SortValue::Text(row.get(at)?),
        })
    }
}

impl Order {
    fn of(view: &ListView) -> Self {
        let primary = match view.sort {
            // What is due is what a flag is for: the first to do comes first.
            SortBy::Date if view.scope == ListScope::Flagged => Some((Column::Due, false)),
            SortBy::Date => None,
            SortBy::From => Some((Column::Correspondent, false)),
            SortBy::Subject => Some((Column::Subject, false)),
        };
        let natural = Self {
            primary,
            date_descending: true,
        };
        if view.reversed {
            natural.reversed()
        } else {
            natural
        }
    }

    fn reversed(self) -> Self {
        Self {
            primary: self
                .primary
                .map(|(column, descending)| (column, !descending)),
            date_descending: !self.date_descending,
        }
    }

    /// The `ORDER BY` terms, on the window query's result columns.
    fn order_by(self) -> String {
        let direction = |descending| if descending { "DESC" } else { "ASC" };
        let date = direction(self.date_descending);
        match self.primary {
            Some((_, descending)) => format!(
                "sort_value {}, received_at {date}, id {date}",
                direction(descending)
            ),
            None => format!("received_at {date}, id {date}"),
        }
    }

    /// The condition on `m` for "comes after `key` in this order", with its values. `row` is the date and the id of a message, as the
    /// query reads them.
    fn after(self, key: &RowKey, row: &str, values: &mut Vec<Value>) -> String {
        let later = if self.date_descending { "<" } else { ">" };
        let value = match &key.value {
            SortValue::None => None,
            SortValue::Due(day) => Some(Value::Integer(*day)),
            SortValue::Text(text) => Some(Value::Text(text.clone())),
        };
        if let (Some((column, descending)), Some(value)) = (self.primary, value) {
            // The sort column and the date run in opposite directions, which one row value cannot
            // say. The first term is the range the index seeks to; the second skips the rows of
            // the key's own value that come before it.
            let beyond = if descending { "<" } else { ">" };
            let column = column.sql();
            values.extend([value.clone(), value, key.received_at.into(), key.id.into()]);
            format!(
                "{column} {beyond}= ? AND ({column} {beyond} ? OR \
                 ({row}) {later} (?, ?))"
            )
        } else {
            values.extend([key.received_at.into(), key.id.into()]);
            format!("({row}) {later} (?, ?)")
        }
    }
}

/// Where one `SELECT` of a list reads from.
#[derive(Debug, Clone, Copy)]
enum Arm<'a> {
    /// One folder.
    Folder(FolderId, Sorted),
    /// One conversation in a folder.
    Conversation(FolderId, Sorted, &'a ConversationId),
    /// The messages with a label.
    Label(LabelId),
    /// Those of one conversation.
    Labelled(LabelId, &'a ConversationId),
    /// Every flagged message (the Flagged favourite).
    Flagged,
}

impl Arm<'_> {
    /// What it reads from, and the date and the id of a message there. The messages of a label are walked in the order of their dates, along
    /// the index of the labels.
    fn source(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Label(_) => (
                "message_categories AS x CROSS JOIN messages AS m ON m.id = x.message_id",
                "x.received_at",
                "x.message_id",
            ),
            _ => ("messages AS m", "m.received_at", "m.id"),
        }
    }
}

/// The folders whose messages a list over all folders has: what is in the bin or is junk is not in it.
const KEPT_FOLDERS: &str = "SELECT f.id FROM folders AS f JOIN accounts AS a ON a.id = f.account_id \
     WHERE a.removal_pending = 0 AND f.role NOT IN ('deleted_items', 'junk_email')";

/// The conditions for the message `alias` to be listed under `label`. The id is a number of ours, so it stands in the text.
fn has_label(label: LabelId, alias: &str) -> String {
    let of = |column| format!("(SELECT {column} FROM labels WHERE id = {label})");
    format!(
        "{alias}.folder_id IN ({KEPT_FOLDERS} AND f.account_id = {}) AND EXISTS (SELECT 1 \
         FROM message_categories AS y WHERE y.message_id = {alias}.id AND y.name_key = {})",
        of("account_id"),
        of("name_key")
    )
}

/// Whether a folder's account sorts its mail into Focused and Other. All mail of one that does not
/// is Focused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sorted {
    Yes,
    No,
}

impl Sorted {
    fn of(sorts: bool) -> Self {
        if sorts { Self::Yes } else { Self::No }
    }

    /// `view` as it is read in such a folder.
    fn view(self, view: &ListView) -> ListView {
        ListView {
            focus: view.focus.filter(|_| self == Self::Yes),
            ..*view
        }
    }

    /// Whether such a folder can hold anything of `view`.
    fn has(self, view: &ListView) -> bool {
        self == Self::Yes || view.focus != Some(my_mail_model::Classification::Other)
    }
}

/// The folders of `role` of every account that is not being removed, in the accounts' order.
fn folders_with_role(
    connection: &Connection,
    path: &Path,
    role: FolderRole,
) -> Result<Vec<(FolderId, Sorted)>, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let mut statement = connection
        .prepare_cached(
            "SELECT f.id, a.sorts_focused FROM folders AS f \
             JOIN accounts AS a ON a.id = f.account_id WHERE a.removal_pending = 0 AND f.role = ?1 ORDER BY a.position, f.id",
        )
        .map_err(sqlite)?;
    let ids = statement
        .query_map([folders::role_to_column(role)], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, bool>(1)?))
        })
        .map_err(sqlite)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sqlite)?;
    Ok(ids
        .into_iter()
        .filter_map(|(id, sorts)| Some((FolderId::from_raw(id)?, Sorted::of(sorts))))
        .collect())
}

/// Whether the account of `folder` sorts its mail.
fn sorted(connection: &Connection, path: &Path, folder: FolderId) -> Result<Sorted, StoreError> {
    let sorts = Db::new(connection, path).first(
        "SELECT a.sorts_focused FROM folders AS f JOIN accounts AS a ON a.id = f.account_id \
         WHERE f.id = ?1",
        [folder.raw()],
        |row| row.get(0),
    )?;
    Ok(Sorted::of(sorts.unwrap_or(true)))
}

/// What `view` reads.
fn arms(
    connection: &Connection,
    path: &Path,
    view: &ListView,
) -> Result<Vec<Arm<'static>>, StoreError> {
    let mut arms = match view.scope {
        ListScope::Folder(folder) => {
            folders::require(connection, path, folder)?;
            // Where it makes no difference it is not looked up.
            let sorted = match view.focus {
                Some(_) => sorted(connection, path, folder)?,
                None => Sorted::Yes,
            };
            vec![Arm::Folder(folder, sorted)]
        }
        ListScope::AllInboxes => folders_with_role(connection, path, FolderRole::Inbox)?
            .into_iter()
            .map(|(folder, sorted)| Arm::Folder(folder, sorted))
            .collect(),
        ListScope::Drafts => folders_with_role(connection, path, FolderRole::Drafts)?
            .into_iter()
            .map(|(folder, sorted)| Arm::Folder(folder, sorted))
            .collect(),
        ListScope::Label(label) => {
            labels::require(Db::new(connection, path), label)?;
            vec![Arm::Label(label)]
        }
        ListScope::Flagged => vec![Arm::Flagged],
    };
    arms.retain(|arm| match arm {
        Arm::Folder(_, sorted) | Arm::Conversation(_, sorted, _) => sorted.has(view),
        Arm::Label(_) | Arm::Labelled(..) | Arm::Flagged => true,
    });
    Ok(arms)
}

/// The drafts the user threw away, by the ids of their messages: they are out of Drafts at once, and back
/// when that is undone, though the server has them until the time to undo it is over. One list for a whole
/// query, and by the id alone, so that every index still covers what it covered.
const THROWN_AWAY: &str = "SELECT x.id FROM drafts AS d \
     JOIN messages AS x ON x.account_id = d.account_id \
       AND x.server_id = coalesce(d.server_id, 'my-mail:draft:' || d.id) \
     JOIN folders AS y ON y.id = x.folder_id AND y.role = 'drafts' WHERE d.dropped = 1";

/// The messages of [`THROWN_AWAY`], which no search finds either.
pub(crate) fn thrown_away(db: Db<'_>) -> Result<HashSet<MessageId>, StoreError> {
    let ids = db.all(THROWN_AWAY, [], |row| row.get(0))?;
    Ok(ids.into_iter().filter_map(MessageId::from_raw).collect())
}

/// The conditions of the filter and of Focused/Other on the message `alias`. They are written as
/// constants, never parameters, so SQLite can pick the partial indexes they match.
fn selection(view: &ListView, alias: &str) -> String {
    let mut terms = vec![format!("{alias}.id NOT IN ({THROWN_AWAY})")];
    if let Some(focus) = view.focus {
        terms.push(format!(
            "{alias}.classification = {}",
            classification_to_column(focus)
        ));
    }
    match view.filter {
        ListFilter::All => {}
        ListFilter::Unread => terms.push(format!("{alias}.is_read = 0")),
        ListFilter::Flagged => terms.push(format!("{alias}.flag = 1")),
        ListFilter::HasFiles => terms.push(format!("{alias}.has_attachments = 1")),
        ListFilter::ToMe => terms.push(format!(
            "EXISTS (SELECT 1 FROM recipients AS r WHERE r.message_id = {alias}.id AND \
             address_key(r.address_key) IN (SELECT address_key(x.address_key) FROM account_addresses AS x \
             WHERE x.account_id = {alias}.account_id))"
        )),
    }
    terms.iter().fold(String::new(), |mut all, term| {
        all.push_str(" AND ");
        all.push_str(term);
        all
    })
}

/// The conditions of one arm on `m`, with its values: where it reads from, the selection, and
/// for a list of conversations that `m` is its conversation's newest message there.
fn arm_conditions(arm: Arm<'_>, view: &ListView, grouped: bool, values: &mut Vec<Value>) -> String {
    let sorted = match arm {
        Arm::Folder(_, sorted) | Arm::Conversation(_, sorted, _) => sorted,
        Arm::Label(_) | Arm::Labelled(..) | Arm::Flagged => Sorted::Yes,
    };
    let view = &sorted.view(view);
    let source = match arm {
        Arm::Folder(folder, _) => {
            values.push(folder.raw().into());
            "m.folder_id = ?".to_owned()
        }
        Arm::Conversation(folder, _, conversation) => {
            values.extend([
                folder.raw().into(),
                Value::Text(conversation.as_str().to_owned()),
            ]);
            "m.folder_id = ? AND m.conversation_id = ?".to_owned()
        }
        // The unary `+` keeps SQLite from looking the folders up in an index, so it walks the
        // flagged messages' own index in its order instead of sorting what the folders hold.
        Arm::Flagged => format!("m.flag = 1 AND +m.folder_id IN ({KEPT_FOLDERS})"),
        // The same for a label, whose messages are walked by their dates too.
        Arm::Label(label) => format!(
            "x.account_id = (SELECT account_id FROM labels WHERE id = {label}) \
             AND x.name_key = (SELECT name_key FROM labels WHERE id = {label}) \
             AND +m.folder_id IN ({KEPT_FOLDERS})"
        ),
        Arm::Labelled(label, conversation) => {
            values.push(Value::Text(conversation.as_str().to_owned()));
            format!("m.conversation_id = ? AND {}", has_label(label, "m"))
        }
    };
    let mut conditions = source + &selection(view, "m");
    if grouped {
        let place = match arm {
            Arm::Label(label) | Arm::Labelled(label, _) => has_label(label, "n"),
            _ => "n.folder_id = m.folder_id".to_owned(),
        };
        let _ = write!(
            conditions,
            " AND NOT EXISTS (SELECT 1 FROM messages AS n WHERE {place} \
             AND n.conversation_id = m.conversation_id \
             AND (n.received_at, n.id) > (m.received_at, m.id)"
        );
        conditions.push_str(&selection(view, "n"));
        conditions.push(')');
    }
    conditions
}

/// The window query: every arm's rows after `key` (if given) in `order`, at most `limit` of them
/// after skipping `offset`.
fn window_query(
    arms: &[Arm<'_>],
    view: &ListView,
    order: Order,
    key: Option<&RowKey>,
    limit: usize,
    offset: u32,
) -> (String, Vec<Value>) {
    let grouped = view.groups_conversations();
    let sort_value = order
        .primary
        .map(|(column, _)| format!(", {} AS sort_value", column.sql()))
        .unwrap_or_default();
    let mut values = Vec::new();
    let selects: Vec<String> = arms
        .iter()
        .map(|&arm| {
            let (from, received_at, id) = arm.source();
            let mut conditions = arm_conditions(arm, view, grouped, &mut values);
            if let Some(key) = key {
                conditions.push_str(" AND ");
                let row = format!("{received_at}, {id}");
                conditions.push_str(&order.after(key, &row, &mut values));
            }
            format!(
                "SELECT {id} AS id, {received_at} AS received_at{sort_value} \
                 FROM {from} WHERE {conditions}"
            )
        })
        .collect();
    // A window is at most MAX_WINDOW + 1 rows, far inside i64.
    values.push(i64::try_from(limit).unwrap_or(i64::MAX).into());
    values.push(i64::from(offset).into());
    let sql = format!(
        "{} ORDER BY {} LIMIT ? OFFSET ?",
        selects.join(" UNION ALL "),
        order.order_by()
    );
    (sql, values)
}

/// The count query: how many rows the list has.
fn count_query(arms: &[Arm<'_>], view: &ListView) -> (String, Vec<Value>) {
    let grouped = view.groups_conversations();
    let mut values = Vec::new();
    let mut parts = Vec::new();
    for &arm in arms {
        let (from, ..) = arm.source();
        let conditions = arm_conditions(arm, view, false, &mut values);
        if grouped {
            // One row per conversation id, and one per message without one. `SELECT DISTINCT`
            // walks the conversation index in order; `count(DISTINCT …)` would sort the ids in
            // a temporary B-tree first.
            parts.push(format!(
                "(SELECT count(*) FROM (SELECT DISTINCT m.conversation_id FROM {from} \
                 WHERE {conditions} AND m.conversation_id IS NOT NULL))"
            ));
            let conditions = arm_conditions(arm, view, false, &mut values);
            parts.push(format!(
                "(SELECT count(*) FROM {from} WHERE {conditions} \
                 AND m.conversation_id IS NULL)"
            ));
        } else {
            parts.push(format!("(SELECT count(*) FROM {from} WHERE {conditions})"));
        }
    }
    (format!("SELECT {}", parts.join(" + ")), values)
}

/// Puts the messages `view` holds, up to the id `up_to`, into the table `chosen`.
pub(crate) fn choose_all(db: Db<'_>, view: &ListView, up_to: i64) -> Result<(), StoreError> {
    for arm in arms(db.connection, db.path, view)? {
        let mut values = Vec::new();
        let conditions = arm_conditions(arm, view, false, &mut values);
        values.push(up_to.into());
        db.run(
            &format!(
                "INSERT OR IGNORE INTO chosen SELECT m.id FROM {} \
                 WHERE {conditions} AND m.id <= ?",
                arm.source().0
            ),
            params_from_iter(values),
        )?;
    }
    Ok(())
}

/// The messages the row of `view` stands for whose message is `row`, up to the id `up_to`: in a
/// list of conversations, those of its conversation in its folder (or with the label) that the list holds. None when
/// the message has left the list's folders.
pub(crate) fn behind_row(
    db: Db<'_>,
    view: &ListView,
    row: MessageId,
    up_to: i64,
) -> Result<Vec<i64>, StoreError> {
    let place: Option<(i64, Option<String>)> = db.first(
        "SELECT folder_id, conversation_id FROM messages WHERE id = ?1",
        [row.raw()],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let Some((folder, conversation)) = place else {
        return Ok(Vec::new());
    };
    let folder = FolderId::from_raw(folder).ok_or_else(|| db.invalid("messages", "folder_id"))?;
    let listed = arms(db.connection, db.path, view)?
        .iter()
        .find_map(|arm| match arm {
            Arm::Folder(id, sorted) => (*id == folder).then_some(*sorted),
            Arm::Label(_) | Arm::Flagged => Some(Sorted::Yes),
            Arm::Conversation(..) | Arm::Labelled(..) => None,
        });
    let Some(sorted) = listed else {
        return Ok(Vec::new());
    };
    // The row itself, even when it no longer matches the filter: it is what the user picked.
    let mut ids = vec![row.raw()];
    if let Some(conversation) = conversation.filter(|_| view.groups_conversations()) {
        let conversation = conversation
            .parse()
            .map_err(|_| db.invalid("messages", "conversation_id"))?;
        let mut values = Vec::new();
        let arm = match view.scope {
            ListScope::Label(label) => Arm::Labelled(label, &conversation),
            _ => Arm::Conversation(folder, sorted, &conversation),
        };
        let conditions = arm_conditions(arm, view, false, &mut values);
        values.push(up_to.into());
        let others = db.all(
            &format!("SELECT m.id FROM messages AS m WHERE {conditions} AND m.id <= ?"),
            params_from_iter(values),
            |row| row.get::<_, i64>(0),
        )?;
        ids.extend(others.into_iter().filter(|id| *id != row.raw()));
    }
    Ok(ids)
}

/// The folders `scope` stands for, whole; none where a message is in the list for something else than its folder.
pub(crate) fn folders_of(db: Db<'_>, scope: ListScope) -> Result<Vec<i64>, StoreError> {
    Ok(arms(db.connection, db.path, &ListView::new(scope))?
        .iter()
        .filter_map(|arm| match arm {
            Arm::Folder(id, _) => Some(id.raw()),
            _ => None,
        })
        .collect())
}

/// How many rows `view` has.
pub(crate) fn count(
    connection: &Connection,
    path: &Path,
    view: &ListView,
) -> Result<u32, StoreError> {
    let arms = arms(connection, path, view)?;
    if arms.is_empty() {
        return Ok(0);
    }
    let (sql, values) = count_query(&arms, view);
    let count: i64 = connection
        .prepare_cached(&sql)
        .and_then(|mut statement| statement.query_row(params_from_iter(values), |row| row.get(0)))
        .map_err(|error| StoreError::from_sqlite(path, error))?;
    // A count is never negative; a mailbox of 2^32 messages does not fit SQLite's pages first.
    Ok(u32::try_from(count).unwrap_or(u32::MAX))
}

/// The places of a window's rows, and whether rows come before and after them.
struct Places {
    keys: Vec<RowKey>,
    more_before: bool,
    more_after: bool,
}

/// Checks what a window was asked for with.
fn check_window(sort: SortBy, start: &WindowStart, limit: usize) -> Result<(), StoreError> {
    if limit > MAX_WINDOW {
        return Err(StoreError::WindowTooLarge {
            asked: limit,
            max: MAX_WINDOW,
        });
    }
    if let WindowStart::After(key) | WindowStart::Before(key) = start
        && key.sort != sort
    {
        return Err(StoreError::RowKeyMismatch {
            key: key.sort,
            list: sort,
        });
    }
    Ok(())
}

/// Finds the rows of a window of `view` over `arms`.
fn places(
    connection: &Connection,
    path: &Path,
    arms: &[Arm<'_>],
    view: &ListView,
    start: &WindowStart,
    limit: usize,
) -> Result<Places, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let natural = Order::of(view);
    let (order, key, offset, backwards) = match start {
        WindowStart::Offset(offset) => (natural, None, *offset, false),
        WindowStart::OffsetFromEnd(offset) => (natural.reversed(), None, *offset, true),
        WindowStart::After(key) => (natural, Some(key), 0, false),
        WindowStart::Before(key) => (natural.reversed(), Some(key), 0, true),
    };
    let mut keys = if arms.is_empty() {
        // Nothing sorts its mail, or there is no account.
        Vec::new()
    } else {
        let (sql, values) = window_query(arms, view, order, key, limit + 1, offset);
        let mut statement = connection.prepare_cached(&sql).map_err(sqlite)?;
        statement
            .query_map(params_from_iter(values), |row| {
                let value = match order.primary {
                    None => SortValue::None,
                    Some((column, _)) => column.read(row, 2)?,
                };
                Ok(RowKey {
                    sort: view.sort,
                    value,
                    received_at: row.get(1)?,
                    id: row.get(0)?,
                })
            })
            .map_err(sqlite)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sqlite)?
    };
    let more = keys.len() > limit;
    keys.truncate(limit);
    if backwards {
        keys.reverse();
    }
    let (more_before, more_after) = match start {
        WindowStart::Offset(offset) => (*offset > 0, more),
        WindowStart::OffsetFromEnd(offset) => (more, *offset > 0),
        WindowStart::After(_) => (true, more),
        WindowStart::Before(_) => (more, true),
    };
    Ok(Places {
        keys,
        more_before,
        more_after,
    })
}

/// The message a row stands for; `None` cannot happen in the transaction its key was read in.
fn message_at(
    connection: &Connection,
    path: &Path,
    key: &RowKey,
) -> Result<Option<MessageSummary>, StoreError> {
    let id = key.message().ok_or_else(|| StoreError::InvalidRow {
        path: path.to_path_buf(),
        table: "messages",
        column: "id",
    })?;
    messages::summary(connection, path, id)
}

/// A window of `view`, starting at `start`, of at most `limit` rows.
pub(crate) fn window(
    connection: &mut Connection,
    path: &Path,
    view: &ListView,
    start: &WindowStart,
    limit: usize,
) -> Result<Window, StoreError> {
    check_window(view.sort, start, limit)?;
    let sqlite = |error| StoreError::from_sqlite(path, error);
    // One read transaction, so the window and the rows it loads see the same database.
    let transaction = connection.transaction().map_err(sqlite)?;
    let arms = arms(&transaction, path, view)?;
    let places = places(&transaction, path, &arms, view, start, limit)?;
    let grouped = view.groups_conversations();
    let mut rows = Vec::with_capacity(places.keys.len());
    for key in places.keys {
        let Some(message) = message_at(&transaction, path, &key)? else {
            continue;
        };
        let conversation = if grouped {
            let unsorted = arms
                .iter()
                .any(|arm| matches!(arm, Arm::Folder(id, Sorted::No) if *id == message.folder));
            let view = Sorted::of(!unsorted).view(view);
            Some(conversation(&transaction, path, &view, &message)?)
        } else {
            None
        };
        rows.push(ListRow {
            key,
            message,
            conversation,
        });
    }
    transaction.commit().map_err(sqlite)?;
    Ok(Window {
        rows,
        more_before: places.more_before,
        more_after: places.more_after,
    })
}

/// A window of the messages behind one row of `view`: those of `conversation` that the list
/// holds, in the list's order. Empty when the conversation is not (or no longer) in the list, and
/// in a list that shows messages.
pub(crate) fn conversation_window(
    connection: &mut Connection,
    path: &Path,
    view: &ListView,
    conversation: &ConversationKey,
    start: &WindowStart,
    limit: usize,
) -> Result<ConversationWindow, StoreError> {
    check_window(view.sort, start, limit)?;
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let transaction = connection.transaction().map_err(sqlite)?;
    let id = &conversation.conversation;
    let arm = arms(&transaction, path, view)?
        .iter()
        .find_map(|arm| match (*arm, conversation.place) {
            (Arm::Folder(listed, sorted), ConversationPlace::Folder(folder)) => {
                (listed == folder).then_some(Arm::Conversation(folder, sorted, id))
            }
            (Arm::Label(listed), ConversationPlace::Label(label)) => {
                (listed == label).then_some(Arm::Labelled(label, id))
            }
            _ => None,
        })
        .filter(|_| view.groups_conversations());
    let Some(arm) = arm else {
        return Ok(ConversationWindow::default());
    };
    let messages = ListView {
        grouping: Grouping::Messages,
        ..*view
    };
    let places = places(&transaction, path, &[arm], &messages, start, limit)?;
    let mut rows = Vec::with_capacity(places.keys.len());
    for key in places.keys {
        let Some(message) = message_at(&transaction, path, &key)? else {
            continue;
        };
        let own = is_own(&transaction, path, &message)?;
        rows.push(ConversationRow { key, message, own });
    }
    transaction.commit().map_err(sqlite)?;
    Ok(ConversationWindow {
        rows,
        more_before: places.more_before,
        more_after: places.more_after,
    })
}

/// Whether `message` is from one of its account's own addresses.
fn is_own(
    connection: &Connection,
    path: &Path,
    message: &MessageSummary,
) -> Result<bool, StoreError> {
    let Some(from) = &message.from else {
        return Ok(false);
    };
    connection
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM account_addresses \
             WHERE account_id = ?1 AND address_key(address_key) = ?2)",
        )
        .and_then(|mut statement| {
            statement.query_row((message.account.to_string(), from.address.key()), |row| {
                row.get(0)
            })
        })
        .map_err(|error| StoreError::from_sqlite(path, error))
}

/// The conversations `messages` are in now, as `scope` shows them, each once. Messages that are gone, or in none, add
/// nothing. Under a label also those of messages that don't have it: they may have had it a moment ago.
pub(crate) fn conversations_of(
    connection: &Connection,
    path: &Path,
    scope: ListScope,
    messages: &[MessageId],
) -> Result<Vec<ConversationKey>, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let invalid = |column| StoreError::InvalidRow {
        path: path.to_path_buf(),
        table: "messages",
        column,
    };
    let mut statement = connection
        .prepare_cached(
            "SELECT folder_id, conversation_id FROM messages \
             WHERE id = ?1 AND conversation_id IS NOT NULL",
        )
        .map_err(sqlite)?;
    let mut found = BTreeSet::new();
    for message in messages {
        let row: Option<(i64, String)> = statement
            .query_row([message.raw()], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()
            .map_err(sqlite)?;
        let Some((folder, conversation)) = row else {
            continue;
        };
        let folder = FolderId::from_raw(folder).ok_or_else(|| invalid("folder_id"))?;
        found.insert(ConversationKey {
            place: scope.place(folder),
            conversation: conversation
                .parse()
                .map_err(|_| invalid("conversation_id"))?,
        });
    }
    Ok(found.into_iter().collect())
}

/// What the messages of `head`'s conversation in its folder, or with the label of `view`, that `view` selects add to its row.
fn conversation(
    connection: &Connection,
    path: &Path,
    view: &ListView,
    head: &MessageSummary,
) -> Result<ConversationSummary, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let Some(conversation) = &head.conversation else {
        return Ok(ConversationSummary {
            count: 1,
            unread: u32::from(!head.read),
            participants: head.from.iter().cloned().collect(),
            flagged: head.flag == my_mail_model::FlagStatus::Flagged,
            has_attachments: head.has_attachments,
            high_importance: head.importance == my_mail_model::Importance::High,
        });
    };
    let selection = selection(view, "n");
    let place = match view.scope {
        ListScope::Label(label) => has_label(label, "n"),
        _ => format!("n.folder_id = {}", head.folder),
    };
    let (count, unread, flagged, attachments, high): (i64, i64, i64, i64, i64) = connection
        .prepare_cached(&format!(
            "SELECT count(*), coalesce(sum(n.is_read = 0), 0), coalesce(max(n.flag = 1), 0), \
             coalesce(max(n.has_attachments), 0), coalesce(max(n.importance = 2), 0) \
             FROM messages AS n WHERE {place} AND n.conversation_id = ?1{selection}"
        ))
        .map_err(sqlite)?
        .query_row([conversation.as_str()], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })
        .map_err(sqlite)?;
    let mut statement = connection
        .prepare_cached(&format!(
            "SELECT n.from_name, n.from_address FROM messages AS n \
             WHERE {place} AND n.conversation_id = ?1 AND n.from_address IS NOT NULL\
             {selection} ORDER BY n.received_at DESC, n.id DESC LIMIT ?2"
        ))
        .map_err(sqlite)?;
    let senders = statement
        .query_map((conversation.as_str(), PARTICIPANT_SCAN), |row| {
            Ok(Mailbox {
                name: DisplayName::new(&row.get::<_, String>(0)?),
                address: ClaimedAddress::new(&row.get::<_, String>(1)?),
            })
        })
        .map_err(sqlite)?;
    let mut seen = HashSet::new();
    let mut participants = Vec::new();
    for sender in senders {
        let sender = sender.map_err(sqlite)?;
        let identity = if sender.address.is_empty() {
            sender.name.as_str().to_lowercase()
        } else {
            sender.address.key()
        };
        if seen.insert(identity) {
            participants.push(sender);
            if participants.len() == CONVERSATION_PARTICIPANTS {
                break;
            }
        }
    }
    // Counts of one conversation's rows fit a u32 by far; saturating keeps it total.
    let small = |value: i64| u32::try_from(value).unwrap_or(u32::MAX);
    Ok(ConversationSummary {
        count: small(count),
        unread: small(unread),
        participants,
        flagged: flagged != 0,
        has_attachments: attachments != 0,
        high_importance: high != 0,
    })
}

/// The counts of `folder`: counted from its messages when they are synced in full. Before, the
/// server's, but never less than what is kept here: a message moved here, or read ahead of the
/// folder list, is in the list already. What counts is what the list shows ([`selection`]).
fn folder_counts(
    connection: &Connection,
    path: &Path,
    folder: &Folder,
) -> Result<FolderCounts, StoreError> {
    let complete = sync::read(connection, path, sync::Scope::Messages, &folder.id.raw())?
        .is_some_and(|row| row.state.is_complete());
    let all = ListView {
        grouping: Grouping::Messages,
        ..ListView::new(ListScope::Folder(folder.id))
    };
    let unread = ListView {
        filter: ListFilter::Unread,
        ..all
    };
    let (unread, total) = (
        count(connection, path, &unread)?,
        count(connection, path, &all)?,
    );
    // The server does not count the drafts it does not have.
    let here = if complete || folder.role != FolderRole::Drafts {
        0
    } else {
        Db::new(connection, path).count(
            &format!(
                "SELECT count(*) FROM messages AS m WHERE m.folder_id = ?1 \
                 AND m.id IN ({ROWS_HERE}) AND m.id NOT IN ({THROWN_AWAY})"
            ),
            [folder.id.raw()],
        )?
    };
    Ok(FolderCounts {
        folder: folder.id,
        unread: if complete {
            unread
        } else {
            unread.max(folder.unread)
        },
        total: if complete {
            total
        } else {
            total.max(folder.total.saturating_add(here))
        },
        from_server: !complete,
    })
}

/// The counts of every folder of `account`.
pub(crate) fn account_counts(
    connection: &mut Connection,
    path: &Path,
    account: my_mail_model::AccountId,
) -> Result<AccountCounts, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let transaction = connection.transaction().map_err(sqlite)?;
    let folders = folders::list(&transaction, path, account)?;
    let mut counts = AccountCounts::default();
    for folder in &folders {
        let folder_counts = folder_counts(&transaction, path, folder)?;
        if folder.role == FolderRole::Inbox {
            counts.collapsed_unread = folder_counts.unread;
        }
        counts.folders.push(folder_counts);
    }
    transaction.commit().map_err(sqlite)?;
    Ok(counts)
}

/// The counts of the favourites.
pub(crate) fn favourite_counts(
    connection: &mut Connection,
    path: &Path,
) -> Result<FavouriteCounts, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let transaction = connection.transaction().map_err(sqlite)?;
    let mut counts = FavouriteCounts::default();
    for (inbox, _) in folders_with_role(&transaction, path, FolderRole::Inbox)? {
        let folder = folders::require(&transaction, path, inbox)?;
        let unread = folder_counts(&transaction, path, &folder)?.unread;
        counts.all_inboxes_unread = counts.all_inboxes_unread.saturating_add(unread);
    }
    for (drafts, _) in folders_with_role(&transaction, path, FolderRole::Drafts)? {
        let folder = folders::require(&transaction, path, drafts)?;
        let total = folder_counts(&transaction, path, &folder)?.total;
        counts.drafts = counts.drafts.saturating_add(total);
    }
    let flagged = ListView {
        grouping: Grouping::Messages,
        ..ListView::new(ListScope::Flagged)
    };
    counts.flagged = count(&transaction, path, &flagged)?;
    transaction.commit().map_err(sqlite)?;
    Ok(counts)
}

#[cfg(test)]
#[path = "list_tests.rs"]
mod model_tests;

#[cfg(test)]
pub(crate) mod plans {
    //! The query plans of the list's queries, for the tests that check no query sorts.

    use super::*;

    /// The `EXPLAIN QUERY PLAN` lines of the window query of `view` from `start`.
    pub(crate) fn window_plan(
        connection: &Connection,
        view: &ListView,
        start: &WindowStart,
    ) -> Vec<String> {
        let path = Path::new("/plan");
        let arms = arms(connection, path, view).unwrap();
        let natural = Order::of(view);
        let (order, key) = match start {
            WindowStart::Offset(_) => (natural, None),
            WindowStart::OffsetFromEnd(_) => (natural.reversed(), None),
            WindowStart::After(key) => (natural, Some(key)),
            WindowStart::Before(key) => (natural.reversed(), Some(key)),
        };
        let (sql, values) = window_query(&arms, view, order, key, 101, 0);
        explain(connection, &sql, values)
    }

    /// The `EXPLAIN QUERY PLAN` lines of the window query of a conversation's messages.
    pub(crate) fn conversation_plan(
        connection: &Connection,
        view: &ListView,
        conversation: &ConversationKey,
    ) -> Vec<String> {
        let arm = match conversation.place {
            ConversationPlace::Folder(folder) => {
                Arm::Conversation(folder, Sorted::Yes, &conversation.conversation)
            }
            ConversationPlace::Label(label) => Arm::Labelled(label, &conversation.conversation),
        };
        let order = Order::of(view);
        let view = ListView {
            grouping: Grouping::Messages,
            ..*view
        };
        let (sql, values) = window_query(&[arm], &view, order, None, 101, 0);
        explain(connection, &sql, values)
    }

    /// The `EXPLAIN QUERY PLAN` lines of the count query of `view`.
    pub(crate) fn count_plan(connection: &Connection, view: &ListView) -> Vec<String> {
        let arms = arms(connection, Path::new("/plan"), view).unwrap();
        let (sql, values) = count_query(&arms, view);
        explain(connection, &sql, values)
    }

    fn explain(connection: &Connection, sql: &str, values: Vec<Value>) -> Vec<String> {
        let mut statement = connection
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap();
        statement
            .query_map(params_from_iter(values), |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    /// A key for a row with these values, as a window would have read it.
    pub(crate) fn key(sort: SortBy, text: &str, received_at: i64, id: i64) -> RowKey {
        RowKey {
            sort,
            value: match sort {
                SortBy::Date => SortValue::None,
                SortBy::From | SortBy::Subject => SortValue::Text(text.to_owned()),
            },
            received_at,
            id,
        }
    }
}

#[cfg(test)]
mod tests {
    use my_mail_model::Classification;

    use super::*;

    /// A database with two accounts' Inbox and Drafts, a few messages in each.
    fn planned() -> (Connection, Vec<FolderId>) {
        use crate::testing::{
            add_account, add_folders, add_messages, database, in_conversation, remote_folder,
            remote_message,
        };
        let mut connection = database();
        let mut folders = Vec::new();
        for number in 1..=2 {
            let account = add_account(&mut connection, number);
            let ids = add_folders(
                &mut connection,
                account.id,
                vec![
                    remote_folder("inbox", FolderRole::Inbox),
                    remote_folder("drafts", FolderRole::Drafts),
                    remote_folder("deleted", FolderRole::DeletedItems),
                ],
            );
            for &folder in &ids {
                add_messages(
                    &mut connection,
                    folder,
                    (0..20)
                        .map(|n| {
                            in_conversation(
                                remote_message(&format!("m{folder}-{n}"), n),
                                &format!("c{}", n % 3),
                            )
                        })
                        .collect(),
                );
            }
            folders.extend(ids);
            connection
                .execute(
                    "INSERT INTO categories (account_id, name_key, name, wanted) VALUES (?1, 'green', 'Green', 1)",
                    [account.id.to_string()],
                )
                .unwrap();
        }
        connection
            .execute(
                "INSERT INTO message_categories (message_id, position, name, name_key, account_id, received_at) \
                 SELECT id, 0, 'Green', 'green', account_id, received_at FROM messages WHERE id % 2 = 0",
                [],
            )
            .unwrap();
        (connection, folders)
    }

    fn every_view(folder: FolderId) -> Vec<ListView> {
        let mut views = Vec::new();
        for scope in [
            ListScope::Folder(folder),
            ListScope::Label(LabelId::from_raw(1).unwrap()),
            ListScope::AllInboxes,
            ListScope::Drafts,
            ListScope::Flagged,
        ] {
            for filter in [
                ListFilter::All,
                ListFilter::Unread,
                ListFilter::Flagged,
                ListFilter::ToMe,
                ListFilter::HasFiles,
            ] {
                for focus in [
                    None,
                    Some(Classification::Focused),
                    Some(Classification::Other),
                ] {
                    for sort in [SortBy::Date, SortBy::From, SortBy::Subject] {
                        for reversed in [false, true] {
                            for grouping in [Grouping::Conversations, Grouping::Messages] {
                                views.push(ListView {
                                    scope,
                                    filter,
                                    focus,
                                    sort,
                                    reversed,
                                    grouping,
                                });
                            }
                        }
                    }
                }
            }
        }
        views
    }

    fn starts(sort: SortBy) -> [WindowStart; 4] {
        [
            WindowStart::Offset(10),
            WindowStart::OffsetFromEnd(10),
            WindowStart::After(plans::key(sort, "sender", 5, 5)),
            WindowStart::Before(plans::key(sort, "sender", 5, 5)),
        ]
    }

    #[test]
    fn no_window_sorts_in_a_temporary_tree() {
        let (connection, folders) = planned();
        let mut checked = 0;
        for view in every_view(folders[0]) {
            // The Flagged favourite is sorted by date along its own index; sorted otherwise it is
            // as small as the user's flagged messages, and sorting it costs nothing. A label is the same.
            if matches!(view.scope, ListScope::Flagged | ListScope::Label(_))
                && view.sort != SortBy::Date
            {
                continue;
            }
            for start in starts(view.sort) {
                let plan = plans::window_plan(&connection, &view, &start);
                assert!(
                    !plan.iter().any(|line| line.contains("TEMP B-TREE")),
                    "{view:?} from {start:?}: {plan:#?}"
                );
                checked += 1;
            }
        }
        assert_eq!(checked, (3 * 5 * 3 * 3 * 2 * 2 + 2 * 5 * 3 * 2 * 2) * 4);
    }

    #[test]
    fn a_conversation_is_read_along_its_own_index() {
        let (connection, folders) = planned();
        let conversation = ConversationKey {
            place: folders[0].into(),
            conversation: "c1".parse().unwrap(),
        };
        for view in every_view(folders[0]) {
            // That of a label is gathered from every folder, by the same index, and sorted.
            if !view.groups_conversations() || matches!(view.scope, ListScope::Label(_)) {
                continue;
            }
            let plan = plans::conversation_plan(&connection, &view, &conversation).join("\n");
            assert!(!plan.contains("TEMP B-TREE"), "{view:?}:\n{plan}");
            assert!(
                plan.contains("messages_by_conversation"),
                "{view:?}:\n{plan}"
            );
        }
    }

    #[test]
    fn windows_seek_in_the_index_of_their_order() {
        let (connection, folders) = planned();
        let folder = ListView::new(ListScope::Folder(folders[0]));
        let expect = |view: ListView, start: WindowStart, wanted: &[&str]| {
            let plan = plans::window_plan(&connection, &view, &start).join("\n");
            for part in wanted {
                assert!(
                    plan.contains(part),
                    "{view:?} from {start:?} lacks {part}:\n{plan}"
                );
            }
        };
        let after = |sort| WindowStart::After(plans::key(sort, "sender", 5, 5));
        expect(
            ListView {
                grouping: Grouping::Messages,
                ..folder
            },
            after(SortBy::Date),
            &["USING COVERING INDEX messages_by_date (folder_id=? AND received_at<?)"],
        );
        expect(
            folder,
            after(SortBy::Date),
            &[
                "USING COVERING INDEX messages_by_date (folder_id=? AND received_at<?)",
                "SEARCH n USING COVERING INDEX messages_by_conversation \
                 (folder_id=? AND conversation_id=? AND received_at>?)",
            ],
        );
        expect(
            ListView {
                sort: SortBy::From,
                ..folder
            },
            after(SortBy::From),
            &[
                "USING COVERING INDEX messages_by_correspondent (folder_id=? AND correspondent_key>?)",
            ],
        );
        expect(
            ListView {
                sort: SortBy::From,
                reversed: true,
                ..folder
            },
            after(SortBy::From),
            &[
                "USING COVERING INDEX messages_by_correspondent (folder_id=? AND correspondent_key<?)",
            ],
        );
        expect(
            ListView {
                sort: SortBy::Subject,
                ..folder
            },
            after(SortBy::Subject),
            &["USING COVERING INDEX messages_by_subject (folder_id=? AND subject_key>?)"],
        );
        expect(
            ListView::new(ListScope::AllInboxes),
            after(SortBy::Date),
            &[
                "MERGE (UNION ALL)",
                "messages_by_date (folder_id=? AND received_at<?)",
            ],
        );
        expect(
            ListView::new(ListScope::Drafts),
            WindowStart::Offset(0),
            &["MERGE (UNION ALL)", "messages_by_date (folder_id=?)"],
        );
        expect(
            ListView::new(ListScope::Flagged),
            after(SortBy::Date),
            &["COVERING INDEX messages_flagged"],
        );
        expect(
            ListView {
                filter: ListFilter::Unread,
                ..folder
            },
            WindowStart::Offset(0),
            &["COVERING INDEX messages_unread (folder_id=?)"],
        );
    }

    #[test]
    fn counts_of_whole_lists_read_one_index_in_order() {
        let (connection, folders) = planned();
        for view in every_view(folders[0]) {
            let plan = plans::count_plan(&connection, &view);
            // The conversations of a label are in no index: they are gathered from its messages.
            let gathers = matches!(view.scope, ListScope::Label(_)) && view.groups_conversations();
            if view.filter == ListFilter::All && !gathers {
                assert!(
                    !plan.iter().any(|line| line.contains("TEMP B-TREE")),
                    "{view:?}: {plan:#?}"
                );
            }
            // Only the flagged messages' partial index, which holds nothing else, is scanned
            // whole; every other count seeks its folders.
            assert!(
                plan.iter()
                    .all(|line| !line.starts_with("SCAN m")
                        || line.ends_with("INDEX messages_flagged")),
                "{view:?} reads more than its folders: {plan:#?}"
            );
        }
    }

    fn order(sort: SortBy, reversed: bool) -> Order {
        Order::of(&ListView {
            sort,
            reversed,
            ..ListView::new(ListScope::AllInboxes)
        })
    }

    #[test]
    fn every_sort_has_a_natural_order_and_its_exact_reverse() {
        assert_eq!(
            order(SortBy::Date, false).order_by(),
            "received_at DESC, id DESC"
        );
        assert_eq!(
            order(SortBy::Date, true).order_by(),
            "received_at ASC, id ASC"
        );
        assert_eq!(
            order(SortBy::From, false).order_by(),
            "sort_value ASC, received_at DESC, id DESC"
        );
        assert_eq!(
            order(SortBy::Subject, true).order_by(),
            "sort_value DESC, received_at ASC, id ASC"
        );
        for sort in [SortBy::Date, SortBy::From, SortBy::Subject] {
            assert_eq!(order(sort, true), order(sort, false).reversed());
            assert_eq!(order(sort, false).reversed().reversed(), order(sort, false));
        }
    }

    #[test]
    fn keys_turn_into_seeks() {
        let mut values = Vec::new();
        let date = plans::key(SortBy::Date, "", 5, 9);
        assert_eq!(
            order(SortBy::Date, false).after(&date, "m.received_at, m.id", &mut values),
            "(m.received_at, m.id) < (?, ?)"
        );
        assert_eq!(values, [Value::Integer(5), Value::Integer(9)]);
        values.clear();
        assert_eq!(
            order(SortBy::Date, true).after(&date, "m.received_at, m.id", &mut values),
            "(m.received_at, m.id) > (?, ?)"
        );
        values.clear();
        let from = plans::key(SortBy::From, "mara", 5, 9);
        assert_eq!(
            order(SortBy::From, false).after(&from, "m.received_at, m.id", &mut values),
            "m.correspondent_key >= ? AND (m.correspondent_key > ? OR (m.received_at, m.id) < (?, ?))"
        );
        assert_eq!(values.len(), 4);
        values.clear();
        assert_eq!(
            order(SortBy::From, true).after(&from, "m.received_at, m.id", &mut values),
            "m.correspondent_key <= ? AND (m.correspondent_key < ? OR (m.received_at, m.id) > (?, ?))"
        );
    }

    #[test]
    fn row_keys_do_not_show_what_they_sort_by() {
        let key = plans::key(SortBy::From, "private person", 5, 9);
        let shown = format!("{key:?}");
        assert!(!shown.contains("private"), "{shown}");
        assert!(shown.contains("From"));
        assert_eq!(key.sort(), SortBy::From);
        assert_eq!(key.message(), MessageId::from_raw(9));
    }

    #[test]
    fn selections_are_constants() {
        // Every one starts with leaving out what was thrown away.
        let selection = |view: &ListView, alias: &str| {
            let all = selection(view, alias);
            let hidden = format!(" AND {alias}.id NOT IN ({THROWN_AWAY})");
            all.strip_prefix(&hidden).unwrap().to_owned()
        };
        let mut view = ListView::new(ListScope::AllInboxes);
        assert_eq!(selection(&view, "m"), "");
        view.focus = Some(Classification::Other);
        view.filter = ListFilter::Unread;
        assert_eq!(
            selection(&view, "n"),
            " AND n.classification = 1 AND n.is_read = 0"
        );
        view.focus = Some(Classification::Focused);
        view.filter = ListFilter::HasFiles;
        assert_eq!(
            selection(&view, "m"),
            " AND m.classification = 0 AND m.has_attachments = 1"
        );
        view.focus = None;
        view.filter = ListFilter::Flagged;
        assert_eq!(selection(&view, "m"), " AND m.flag = 1");
        view.filter = ListFilter::ToMe;
        assert!(selection(&view, "m").contains("m.account_id"));
    }
}
