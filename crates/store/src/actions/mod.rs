//! What the user does to mail: applied here at once, kept until the server has it, taken back when
//! it refuses, and undone (ARCHITECTURE §5, "Changes on their way"); on the store's thread.
//!
//! [`act`] and its neighbours are the user's side: each is one step in one transaction. `queue.rs`
//! is the server's side. Between them is `overlay.rs`, which keeps what the server says apart from
//! what the user changed; `deletions.rs`, `snooze.rs` and `organise.rs` are the actions with rules of their
//! own, and `steps.rs` the history and the failures.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use my_mail_model::{
    AccountId, ActionKind, CategoryColour, CategoryName, Classification, DraftId, FailureReason,
    FlagDates, FolderId, FolderName, FolderRole, Grouping, ListScope, ListView, MailAction,
    MessageId, RemoteMessage, RuleId, ServerId, StepId, Subject, Timestamp,
};
use rusqlite::{Connection, TransactionBehavior, params};

use self::organise::{Coloured, Other, Rearranged, Uncreated};
use self::value::{Delta, Field, Value};
use crate::StoreError;
use crate::db::Db;
use crate::draft_rows::ROWS_HERE;
use crate::list;
use crate::sync;

pub(crate) mod begun;
mod bulk;
pub(crate) mod chosen_folders;
pub(crate) mod deletions;
mod folder_order;
mod kind;
pub(crate) mod labels;
#[cfg(test)]
mod labels_tests;
#[cfg(test)]
mod model;
pub(crate) mod organise;
pub(crate) mod overlay;
pub(crate) mod pace;
pub(crate) mod queue;
mod relabel;
pub(crate) mod snooze;
pub(crate) mod steps;
#[cfg(test)]
mod tests;
pub(crate) mod value;

pub use deletions::{Deletion, DeletionWork, SeenIn};
pub use organise::{
    CategoryResult, CategoryTask, CategoryWork, FolderProblem, FolderResult, FolderTask,
    FolderWork, ListedCategory, NewParent, RemoteCategory, SenderResult, SenderWork,
};
pub use queue::{Answer, DeletionResult, MessageWork, MessagesReport, Send, Sent, Stopped, Work};
pub use steps::{HISTORY, HistoryStep, StepFailure};

/// How many senders one step can make a rule for.
const SENDERS: usize = 100;
/// How many folders last moved to are remembered for each account.
const RECENT: u32 = 8;

/// The messages a user chose. `up_to` is the highest message id there was when they did: what came
/// in later is not part of it, so mail nobody has seen is never moved or deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Chosen {
    /// Exactly these.
    Messages(Vec<MessageId>),
    /// Rows of a list, each named by its message, and single messages.
    Rows {
        /// The list.
        view: ListView,
        /// Its rows: in a list of conversations, each stands for the messages it counts.
        rows: Vec<MessageId>,
        /// Single messages.
        messages: Vec<MessageId>,
        /// See the type.
        up_to: Option<MessageId>,
    },
    /// Everything a list holds, without these rows and messages.
    AllBut {
        /// The list.
        view: ListView,
        /// The rows left out.
        rows: Vec<MessageId>,
        /// The messages left out.
        messages: Vec<MessageId>,
        /// See the type.
        up_to: Option<MessageId>,
    },
}

/// What is known about the messages chosen.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChosenFacts {
    /// How many.
    pub messages: u32,
    /// How many are unread.
    pub unread: u32,
    /// How many are flagged.
    pub flagged: u32,
    /// How many are Focused.
    pub focused: u32,
    /// How many are Other.
    pub other: u32,
    /// How many are snoozed.
    pub snoozed: u32,
    /// The folder, when all are in one.
    pub folder: Option<FolderId>,
    /// The account, when all are in one.
    pub account: Option<AccountId>,
    /// The subject, of one message.
    pub subject: Option<Subject>,
    /// Whether that stands only inside of what is encrypted, as [`MessageSummary::hides_subject`](my_mail_model::MessageSummary::hides_subject).
    pub hides_subject: bool,
    /// The flag's days, of one message.
    pub flag_dates: Option<FlagDates>,
    /// When it comes back, of one message.
    pub snoozed_until: Option<Timestamp>,
    /// The categories, with how many messages have each.
    pub categories: Vec<(CategoryName, u32)>,
    /// The highest message id there is now, for [`Chosen`].
    pub up_to: Option<MessageId>,
    /// The chosen drafts that only this computer has. No action takes them and none of the other numbers
    /// counts them: they are opened and thrown away as drafts.
    pub drafts_here: Vec<DraftId>,
}

/// What a change touched, for whoever shows it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Touched {
    /// Messages that changed, or came back.
    pub messages: BTreeSet<MessageId>,
    /// Messages that are gone.
    pub removed: Vec<MessageId>,
    /// Accounts whose folders, counts or categories may have changed.
    pub accounts: BTreeSet<AccountId>,
}

impl Touched {
    /// Whether nothing was.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty() && self.removed.is_empty() && self.accounts.is_empty()
    }

    /// The account, when only one was touched.
    fn only_account(&self) -> Option<AccountId> {
        let mut accounts = self.accounts.iter();
        accounts
            .next()
            .copied()
            .filter(|_| accounts.next().is_none())
    }

    pub(crate) fn account(&mut self, account: &str) {
        // What does not parse is no account the interface could know.
        self.accounts.extend(account.parse::<AccountId>().ok());
    }

    /// Message `id` changed, or went.
    pub(crate) fn message(&mut self, db: Db<'_>, id: i64) -> Result<(), StoreError> {
        let Some(message) = MessageId::from_raw(id) else {
            return Ok(());
        };
        if let Some(identity) = overlay::identity(db, id)? {
            self.messages.insert(message);
            self.account(&identity.account);
        } else {
            self.messages.remove(&message);
            if !self.removed.contains(&message) {
                self.removed.push(message);
            }
        }
        Ok(())
    }
}

/// A step that was done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepDone {
    /// The step.
    pub step: StepId,
    /// What it was.
    pub kind: ActionKind,
    /// How many messages it changed.
    pub messages: u32,
    /// The message's subject, when it was one.
    pub subject: Option<Subject>,
    /// The account it was done in; `None` when there were several. What is a category at one is a label at another
    /// ([`Capabilities::tags`](my_mail_model::Capabilities)).
    pub account: Option<AccountId>,
    /// Whether it can be undone.
    pub undo: bool,
}

/// What came of something the user did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Acted {
    /// The step; `None` when there was nothing to change.
    pub done: Option<StepDone>,
    /// What would be deleted for good, which has to be confirmed first
    /// ([`Store::delete_forever`](crate::Store::delete_forever)). Nothing was done then.
    pub ask: Option<Deletion>,
    /// What changed.
    pub touched: Touched,
}

/// A step that was taken back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Undone {
    /// What the step had been.
    pub kind: ActionKind,
    /// How many messages are back.
    pub messages: u32,
    /// The folder they are back in, when they were moved back and it is one.
    pub back_in: Option<FolderName>,
    /// The account it was undone in; `None` when there were several.
    pub account: Option<AccountId>,
    /// The folder the step had made stays; why is told like any other failure
    /// ([`Store::take_failures`](crate::Store::take_failures)).
    pub folder_stays: bool,
    /// What changed.
    pub touched: Touched,
}

/// Why a category cannot be created or changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CategoryProblem {
    /// There is one with the name.
    #[error("there is a category with this name")]
    NameTaken,
    /// The name is empty.
    #[error("a category needs a name")]
    NoName,
    /// The name is too long.
    #[error("the category's name is too long")]
    NameTooLong,
    /// The category is not on the list any more.
    #[error("the category is gone")]
    Gone,
}

/// How much of the database a step may keep in memory while it runs, in KiB. What does not fit is
/// written out and read back over and over: with SQLite's 2 MB, archiving 100 000 messages wrote
/// 25 GB. An ordinary step uses next to none of it, and after a large one it is given back.
const STEP_CACHE_KIB: i64 = 128 * 1024;
/// SQLite's own.
const CACHE_KIB: i64 = 2000;
/// The rows changed from which a step counts as large.
const LARGE_STEP: u64 = 5000;

/// Runs `work` in one transaction.
pub(crate) fn transaction<T>(
    connection: &mut Connection,
    path: &Path,
    work: impl FnOnce(Db<'_>) -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let before = connection.total_changes();
    // Negative: KiB, not pages.
    connection
        .pragma_update(None, "cache_size", -STEP_CACHE_KIB)
        .map_err(sqlite)?;
    let result = in_transaction(connection, path, work);
    // The step is done or taken back by now; a cache of another size changes neither.
    let restored = connection
        .pragma_update(None, "cache_size", -CACHE_KIB)
        .and_then(|()| {
            if connection.total_changes().saturating_sub(before) >= LARGE_STEP {
                connection.execute_batch("PRAGMA shrink_memory")?;
            }
            Ok(())
        });
    if let Err(error) = restored {
        tracing::warn!(%error, "the database's cache keeps its size");
    }
    result
}

fn in_transaction<T>(
    connection: &mut Connection,
    path: &Path,
    work: impl FnOnce(Db<'_>) -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(sqlite)?;
    let result = work(Db::new(&transaction, path))?;
    transaction.commit().map_err(sqlite)?;
    Ok(result)
}

// ----- The selection -----

/// Puts the messages of `chosen` into the temporary table `chosen`, which this connection keeps. Drafts that
/// only this computer has are no messages an action could be done to; those that were chosen are the answer.
fn choose(db: Db<'_>, chosen: &Chosen) -> Result<Vec<DraftId>, StoreError> {
    db.connection
        .execute_batch(
            "CREATE TEMP TABLE IF NOT EXISTS chosen (id INTEGER PRIMARY KEY) STRICT; \
             DELETE FROM chosen;",
        )
        .map_err(|error| StoreError::from_sqlite(db.path, error))?;
    let add = |id: i64| {
        db.run(
            "INSERT OR IGNORE INTO chosen SELECT id FROM messages WHERE id = ?1",
            [id],
        )
    };
    let limit = |up_to: &Option<MessageId>| up_to.map_or(i64::MAX, MessageId::raw);
    match chosen {
        Chosen::Messages(messages) => {
            for message in messages {
                add(message.raw())?;
            }
        }
        Chosen::Rows {
            view,
            rows,
            messages,
            up_to,
        } => {
            for row in rows {
                for id in list::behind_row(db, view, *row, limit(up_to))? {
                    add(id)?;
                }
            }
            for message in messages {
                add(message.raw())?;
            }
        }
        Chosen::AllBut {
            view,
            rows,
            messages,
            up_to,
        } => {
            list::choose_all(db, view, limit(up_to))?;
            for row in rows {
                for id in list::behind_row(db, view, *row, i64::MAX)? {
                    db.run("DELETE FROM chosen WHERE id = ?1", [id])?;
                }
            }
            for message in messages {
                db.run("DELETE FROM chosen WHERE id = ?1", [message.raw()])?;
            }
        }
    }
    let here: Vec<(i64, String)> = db.all(
        &format!(
            "SELECT m.id, m.server_id FROM messages AS m WHERE m.id IN ({ROWS_HERE}) \
             AND m.id IN (SELECT id FROM chosen) ORDER BY m.id"
        ),
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let mut drafts = Vec::with_capacity(here.len());
    for (id, server_id) in here {
        db.run("DELETE FROM chosen WHERE id = ?1", [id])?;
        let server_id: Option<ServerId> = server_id.parse().ok();
        drafts.extend(server_id.and_then(|id| id.as_draft()));
    }
    Ok(drafts)
}

/// The messages of `chosen`, by id.
fn ids(db: Db<'_>, chosen: &Chosen) -> Result<Vec<i64>, StoreError> {
    choose(db, chosen)?;
    db.all("SELECT id FROM chosen ORDER BY id", [], |row| row.get(0))
}

/// The messages of `chosen`, when there are no more than `most` and the server has every one of them.
pub(crate) fn name(
    db: Db<'_>,
    chosen: &Chosen,
    most: usize,
) -> Result<Option<Vec<MessageId>>, StoreError> {
    let only_here = choose(db, chosen)?;
    let count = db.count("SELECT count(*) FROM chosen", [])?;
    if !only_here.is_empty() || usize::try_from(count).is_ok_and(|count| count > most) {
        return Ok(None);
    }
    let ids: Vec<i64> = db.all("SELECT id FROM chosen ORDER BY id", [], |row| row.get(0))?;
    Ok(Some(
        ids.into_iter().filter_map(MessageId::from_raw).collect(),
    ))
}

pub(crate) fn describe(db: Db<'_>, chosen: &Chosen) -> Result<ChosenFacts, StoreError> {
    let drafts_here = choose(db, chosen)?;
    let counts = db.first(
        "SELECT count(*), coalesce(sum(m.is_read = 0), 0), coalesce(sum(m.flag = 1), 0), \
         coalesce(sum(m.classification = 0), 0), coalesce(sum(m.classification = 1), 0), \
         min(m.folder_id), max(m.folder_id), min(m.account_id), max(m.account_id), min(m.id), \
         (SELECT max(id) FROM messages) \
         FROM chosen AS c JOIN messages AS m ON m.id = c.id",
        [],
        |row| {
            Ok((
                [
                    row.get::<_, u32>(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ],
                (row.get::<_, Option<i64>>(5)?, row.get::<_, Option<i64>>(6)?),
                (
                    row.get::<_, Option<String>>(7)?,
                    row.get::<_, Option<String>>(8)?,
                ),
                row.get::<_, Option<i64>>(9)?,
                row.get::<_, Option<i64>>(10)?,
            ))
        },
    )?;
    let Some((counts, folders, accounts, first, newest)) = counts else {
        return Ok(ChosenFacts {
            drafts_here,
            ..ChosenFacts::default()
        });
    };
    let [messages, unread, flagged, focused, other] = counts;
    let mut facts = ChosenFacts {
        messages,
        unread,
        flagged,
        focused,
        other,
        up_to: newest.and_then(MessageId::from_raw),
        drafts_here,
        ..ChosenFacts::default()
    };
    if folders.0 == folders.1 {
        facts.folder = folders.0.and_then(FolderId::from_raw);
    }
    if accounts.0 == accounts.1 {
        facts.account = accounts
            .0
            .map(|id| id.parse())
            .transpose()
            .map_err(|_| db.invalid("messages", "account_id"))?;
    }
    facts.snoozed = db.count(
        "SELECT count(*) FROM snoozed_folders AS f JOIN snoozes AS s ON s.account_id = f.account_id \
         JOIN messages AS m ON m.account_id = s.account_id AND m.server_id = s.server_id \
         AND m.folder_id = f.folder_id WHERE m.id IN (SELECT id FROM chosen)",
        [],
    )?;
    if messages == 1
        && let Some(id) = first.and_then(MessageId::from_raw)
        && let Some(message) = crate::messages::summary(db.connection, db.path, id)?
    {
        facts.hides_subject = message.hides_subject;
        facts.subject = Some(message.subject);
        facts.flag_dates = message.flag_dates;
        facts.snoozed_until = message.snoozed_until;
    }
    let categories = db.all(
        "SELECT min(x.name), count(*) FROM message_categories AS x \
         WHERE x.message_id IN (SELECT id FROM chosen) GROUP BY x.name_key ORDER BY x.name_key",
        [],
        |row| Ok((row.get::<_, String>(0)?, row.get(1)?)),
    )?;
    facts.categories = categories
        .into_iter()
        .filter_map(|(name, count)| Some((CategoryName::new(&name)?, count)))
        .collect();
    Ok(facts)
}

// ----- A step being done -----

/// A step while it is done.
struct Doing<'a> {
    db: Db<'a>,
    step: i64,
    kind: ActionKind,
    changed: u32,
    failed: u32,
    last: Option<i64>,
    others: Vec<Other>,
    touched: Touched,
}

impl<'a> Doing<'a> {
    fn begin(db: Db<'a>, kind: ActionKind) -> Result<Self, StoreError> {
        Ok(Self {
            db,
            step: steps::begin(db, &kind)?,
            kind,
            changed: 0,
            failed: 0,
            last: None,
            others: Vec::new(),
            touched: Touched::default(),
        })
    }

    /// Message `id` was handled; `changed` says whether that changed anything.
    fn count(&mut self, id: i64, changed: bool) -> Result<(), StoreError> {
        if changed {
            self.changed = self.changed.saturating_add(1);
            self.last = Some(id);
            self.touched.message(self.db, id)?;
        }
        Ok(())
    }

    /// One message that is moved, flagged and read is one message.
    fn count_once(&mut self) {
        let changed = self.touched.messages.len() + self.touched.removed.len();
        self.changed = u32::try_from(changed).unwrap_or(u32::MAX);
    }

    /// Message `id` cannot be changed so.
    fn refuse(&mut self, id: i64, value: &Value, reason: FailureReason) -> Result<(), StoreError> {
        overlay::note(self.db, self.step, id, value, value)?;
        self.db.run(
            "UPDATE step_changes SET failed = ?4 \
             WHERE step_id = ?1 AND message_id = ?2 AND field = ?3",
            params![
                self.step,
                id,
                value.field().column(),
                kind::reason_column(reason)
            ],
        )?;
        self.failed = self.failed.saturating_add(1);
        self.last = Some(id);
        Ok(())
    }

    /// Gives every message of `ids` `value`; answers which of them it changed.
    fn change_all(&mut self, ids: &[i64], value: &Value) -> Result<Vec<i64>, StoreError> {
        let mut done = bulk::change(self.db, ids, value, self.step)?;
        for id in done.rest {
            // Moved by the user: it is not snoozed any more.
            if let Value::Place { .. } = value
                && !overlay::shown(self.db, id)?.is_none_or(|now| now.has(value))
            {
                snooze::ends(self.db, id, self.step)?;
            }
            if overlay::change(self.db, id, value, self.step)? {
                done.changed.push(id);
            }
        }
        Ok(done.changed)
    }

    /// As [`Self::change_all`], and counts them.
    fn set_all(&mut self, ids: &[i64], value: &Value) -> Result<(), StoreError> {
        for id in self.change_all(ids, value)? {
            self.count(id, true)?;
        }
        Ok(())
    }

    fn finish(self, undoable: bool) -> Result<Acted, StoreError> {
        let did = self.changed > 0 || !self.others.is_empty();
        let messages = self.changed.saturating_add(self.failed);
        let only = self.last.filter(|_| messages == 1);
        steps::finish(
            self.db,
            self.step,
            messages,
            only,
            &self.others,
            undoable && did,
        )?;
        let done = if did {
            Some(StepDone {
                step: StepId::from_raw(self.step)
                    .ok_or_else(|| self.db.invalid("action_steps", "id"))?,
                kind: self.kind,
                messages: self.changed,
                subject: match only {
                    Some(id) => self.db.first(
                        "SELECT subject FROM messages WHERE id = ?1",
                        [id],
                        |row| Ok(Subject::new(&row.get::<_, String>(0)?)),
                    )?,
                    None => None,
                },
                account: self.touched.only_account(),
                undo: undoable,
            })
        } else {
            None
        };
        Ok(Acted {
            done,
            ask: None,
            touched: self.touched,
        })
    }

    /// Nothing can be done, for `reason`: the step is kept only to say so.
    fn fail(self, reason: FailureReason) -> Result<Acted, StoreError> {
        steps::fail(self.db, self.step, reason, None)?;
        self.finish(false)
    }
}

/// Where each account's messages go, looked up once.
#[derive(Default)]
struct Destinations(HashMap<String, Option<i64>>);

impl Destinations {
    fn of(
        &mut self,
        db: Db<'_>,
        id: i64,
        find: impl FnOnce(&str) -> Result<Option<i64>, StoreError>,
    ) -> Result<Option<i64>, StoreError> {
        let Some(identity) = overlay::identity(db, id)? else {
            return Ok(None);
        };
        if let Some(known) = self.0.get(&identity.account) {
            return Ok(*known);
        }
        let folder = find(&identity.account)?;
        self.0.insert(identity.account, folder);
        Ok(folder)
    }
}

/// The folders in Deleted Items of every account, themselves among them.
fn trash(db: Db<'_>) -> Result<BTreeSet<i64>, StoreError> {
    let mut trash = BTreeSet::new();
    for top in db.all(
        "SELECT id FROM folders WHERE role = 'deleted_items'",
        [],
        |row| row.get::<_, i64>(0),
    )? {
        trash.extend(organise::tree(db, top)?);
    }
    Ok(trash)
}

/// Does `action` to the messages of `chosen`.
pub(crate) fn act(
    db: Db<'_>,
    chosen: &Chosen,
    action: &MailAction,
    now: Timestamp,
) -> Result<Acted, StoreError> {
    let mut ids = ids(db, chosen)?;
    if ids.is_empty() {
        return Ok(Acted::default());
    }
    let mut without_labels = Vec::new();
    let kind = match action {
        MailAction::Read(read) => ActionKind::Read(*read),
        MailAction::Flag(change) => ActionKind::Flag(*change),
        MailAction::Categories { add, remove } => ActionKind::Categories {
            added: add.clone(),
            removed: remove.clone(),
        },
        MailAction::MoveTo(folder) => ActionKind::Move {
            folder: organise::folder(db, folder.raw())?
                .map(|known| FolderName::new(&known.placed.name))
                .unwrap_or_default(),
        },
        MailAction::MoveToLabel(name) => {
            (ids, without_labels) = by_labels(db, ids)?;
            move_to_label(db, &ids, name)?
        }
        MailAction::Archive => ActionKind::Archive,
        MailAction::Delete => {
            let trash = trash(db)?;
            let mut kept = Vec::with_capacity(ids.len());
            for &id in &ids {
                let folder: Option<i64> = db.first(
                    "SELECT folder_id FROM messages WHERE id = ?1",
                    [id],
                    |row| row.get(0),
                )?;
                if folder.is_some_and(|folder| !trash.contains(&folder)) {
                    kept.push(id);
                }
            }
            if kept.is_empty() {
                return ask(db, &ids);
            }
            ids = kept;
            ActionKind::Delete
        }
        MailAction::DeleteForever => return ask(db, &ids),
        MailAction::Junk => ActionKind::Junk,
        MailAction::NotJunk => ActionKind::NotJunk,
        MailAction::Focus(to) => ActionKind::Focus(*to),
        MailAction::Snooze(until) => ActionKind::Snooze(*until),
        MailAction::Unsnooze => ActionKind::Unsnooze,
    };
    let mut doing = Doing::begin(db, kind)?;
    do_to(&mut doing, &ids, action, now)?;
    if matches!(action, MailAction::MoveToLabel(_)) {
        doing.count_once();
    }
    for id in without_labels {
        let nowhere = Value::Place {
            folder: None,
            places: None,
        };
        doing.refuse(id, &nowhere, FailureReason::OtherAccount)?;
    }
    doing.finish(true)
}

/// The messages of `ids` whose account has labels, and the others.
fn by_labels(db: Db<'_>, ids: Vec<i64>) -> Result<(Vec<i64>, Vec<i64>), StoreError> {
    let mut accounts: HashMap<String, bool> = HashMap::new();
    let (mut with, mut without) = (Vec::with_capacity(ids.len()), Vec::new());
    for id in ids {
        let Some(identity) = overlay::identity(db, id)? else {
            continue;
        };
        let has_labels = match accounts.get(&identity.account) {
            Some(known) => *known,
            None => {
                let has = relabel::has_labels(db, &identity.account)?;
                accounts.insert(identity.account, has);
                has
            }
        };
        if has_labels {
            with.push(id);
        } else {
            without.push(id);
        }
    }
    Ok((with, without))
}

/// What giving `ids` a label in place of where they are is: the places they come out of are told, and only those.
fn move_to_label(db: Db<'_>, ids: &[i64], name: &CategoryName) -> Result<ActionKind, StoreError> {
    let (mut inbox, mut folders) = (false, BTreeSet::new());
    let mut snoozed = Destinations::default();
    for &id in ids {
        let Some((folder, role, called)) = db.first(
            "SELECT f.id, f.role, f.name FROM messages AS m JOIN folders AS f ON f.id = m.folder_id \
             WHERE m.id = ?1",
            [id],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )?
        else {
            continue;
        };
        let leaves = match role.as_str() {
            "inbox" => {
                inbox = true;
                false
            }
            "junk_email" | "deleted_items" => true,
            _ => {
                let place = snoozed.of(db, id, |account| organise::snoozed_place(db, account))?;
                place == Some(folder)
            }
        };
        if leaves {
            folders.insert(called);
        }
    }
    // Of nothing that has labels: all of it is refused, and is no change of categories.
    if inbox || !folders.is_empty() || ids.is_empty() {
        return Ok(ActionKind::Label {
            name: name.clone(),
            inbox,
            folders: folders.iter().map(|name| FolderName::new(name)).collect(),
        });
    }
    Ok(ActionKind::Categories {
        added: vec![name.clone()],
        removed: Vec::new(),
    })
}

/// Does all of `actions` to `messages` as one step. With `rule` it is of a rule that ran by itself: it is not in the user's history, and what
/// fails of it is said at the rule.
pub(crate) fn rule_step(
    db: Db<'_>,
    messages: &[MessageId],
    actions: &[MailAction],
    rule: Option<RuleId>,
    now: Timestamp,
) -> Result<Acted, StoreError> {
    let is_place =
        |action: &&MailAction| matches!(action, MailAction::MoveTo(_) | MailAction::Delete);
    // Where it went says more than that it was marked as read.
    let Some(first) = actions.iter().find(is_place).or(actions.first()) else {
        return Ok(Acted::default());
    };
    let kind = match first {
        MailAction::MoveTo(folder) => ActionKind::Move {
            folder: organise::folder(db, folder.raw())?
                .map(|known| FolderName::new(&known.placed.name))
                .unwrap_or_default(),
        },
        MailAction::Flag(change) => ActionKind::Flag(*change),
        MailAction::Read(read) => ActionKind::Read(*read),
        MailAction::Categories { add, remove } => ActionKind::Categories {
            added: add.clone(),
            removed: remove.clone(),
        },
        // The other actions are none a rule has.
        _ => ActionKind::Delete,
    };
    let mut ids = Vec::with_capacity(messages.len());
    for id in messages {
        if overlay::identity(db, id.raw())?.is_some() {
            ids.push(id.raw());
        }
    }
    let mut doing = Doing::begin(db, kind)?;
    for action in actions {
        do_to(&mut doing, &ids, action, now)?;
    }
    doing.count_once();
    if let Some(rule) = rule {
        crate::rules::made_step(db, doing.step, rule)?;
    }
    doing.finish(rule.is_none())
}

fn ask(db: Db<'_>, ids: &[i64]) -> Result<Acted, StoreError> {
    Ok(Acted {
        ask: Some(Deletion::of(db, with_folders(db, ids)?, Vec::new())?),
        ..Acted::default()
    })
}

fn with_folders(db: Db<'_>, ids: &[i64]) -> Result<Vec<(i64, i64)>, StoreError> {
    let mut messages = Vec::with_capacity(ids.len());
    for &id in ids {
        messages.extend(db.first(
            "SELECT id, folder_id FROM messages WHERE id = ?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?);
    }
    Ok(messages)
}

fn do_to(
    doing: &mut Doing<'_>,
    ids: &[i64],
    action: &MailAction,
    now: Timestamp,
) -> Result<(), StoreError> {
    let db = doing.db;
    let set = |doing: &mut Doing<'_>, ids: &[i64], value: &Value| -> Result<(), StoreError> {
        doing.set_all(ids, value)
    };
    match action {
        MailAction::Read(read) => set(doing, ids, &Value::Read(*read)),
        MailAction::Flag(change) => {
            let (flag, keeps_days) = kind::flag_of(*change);
            let mut other = Vec::with_capacity(ids.len());
            for &id in ids {
                // Flagging what is flagged already leaves its days.
                let same = keeps_days
                    && db.exists(
                        "SELECT 1 FROM messages WHERE id = ?1 AND flag = ?2",
                        [id, flag.status],
                    )?;
                if !same {
                    other.push(id);
                }
            }
            set(doing, &other, &Value::Flag(flag))
        }
        MailAction::Categories { add, remove } => {
            let names = |names: &[CategoryName]| {
                names.iter().map(|name| name.as_str().to_owned()).collect()
            };
            // A name in both is taken: the last word of a list that takes is no.
            let delta = Delta {
                add: names(add),
                remove: Vec::new(),
            }
            .then(&Delta {
                add: Vec::new(),
                remove: names(remove),
            });
            set(doing, ids, &Value::Categories(delta))
        }
        MailAction::Focus(to) => set(doing, ids, &Value::focus(*to)),
        MailAction::MoveTo(folder) => move_into(doing, ids, folder.raw(), now),
        MailAction::MoveToLabel(name) => {
            let label = MailAction::Categories {
                add: vec![name.clone()],
                remove: Vec::new(),
            };
            do_to(doing, ids, &label, now)?;
            do_to(doing, ids, &MailAction::Archive, now)
        }
        MailAction::Archive | MailAction::Delete | MailAction::Junk => {
            let (step, mut places) = (doing.step, Destinations::default());
            let mut moves = Moves::new();
            for &id in ids {
                let place = places.of(db, id, |account| match action {
                    MailAction::Archive => organise::archive(db, account, step),
                    MailAction::Junk => organise::with_role(db, account, FolderRole::JunkEmail),
                    _ => organise::with_role(db, account, FolderRole::DeletedItems),
                })?;
                moves.entry(place).or_default().push(id);
            }
            move_all(doing, moves)
        }
        MailAction::NotJunk => {
            let mut inboxes = Destinations::default();
            let mut moves = Moves::new();
            for &id in ids {
                let in_junk = db.exists(
                    "SELECT 1 FROM messages AS m JOIN folders AS f ON f.id = m.folder_id \
                     WHERE m.id = ?1 AND f.role = 'junk_email'",
                    [id],
                )?;
                if in_junk {
                    let inbox = inboxes.of(db, id, |account| {
                        organise::with_role(db, account, FolderRole::Inbox)
                    })?;
                    moves.entry(inbox).or_default().push(id);
                }
            }
            move_all(doing, moves)
        }
        MailAction::Snooze(until) => snooze_all(doing, ids, *until),
        MailAction::Unsnooze => unsnooze_all(doing, ids, now),
        // Only after a question: `delete_forever`.
        MailAction::DeleteForever => Ok(()),
    }
}

/// Moves `ids` into their accounts' Snoozed folders until `until`.
fn snooze_all(doing: &mut Doing<'_>, ids: &[i64], until: Timestamp) -> Result<(), StoreError> {
    let db = doing.db;
    let (step, mut folders) = (doing.step, Destinations::default());
    let until = until.unix_millis();
    let value = Value::Snooze {
        until: Some(until),
        stands: Some(until),
    };
    let mut moves = Moves::new();
    for &id in ids {
        let folder = folders.of(db, id, |account| organise::snoozed(db, account, step))?;
        match folder {
            Some(_) => moves.entry(folder).or_default().push(id),
            None => doing.refuse(id, &value, FailureReason::FolderGone)?,
        }
    }
    for (folder, ids) in moves {
        let place = Value::Place {
            folder,
            places: None,
        };
        let mut done = bulk::change(db, &ids, &place, step)?;
        for id in done.rest {
            if overlay::change(db, id, &place, step)? {
                done.changed.push(id);
            }
        }
        let relocated: BTreeSet<i64> = done.changed.into_iter().collect();
        for id in ids {
            let set = snooze::set(db, id, &value, step)?;
            doing.count(id, set || relocated.contains(&id))?;
        }
    }
    Ok(())
}

/// Brings `ids` back to their Inboxes, as far as they are snoozed.
fn unsnooze_all(doing: &mut Doing<'_>, ids: &[i64], now: Timestamp) -> Result<(), StoreError> {
    let db = doing.db;
    let mut inboxes = Destinations::default();
    let back = Value::Snooze {
        until: None,
        stands: Some(now.unix_millis()),
    };
    for &id in ids {
        if snooze::time_of(db, id)?.is_none() {
            continue;
        }
        let inbox = inboxes.of(db, id, |account| {
            organise::with_role(db, account, FolderRole::Inbox)
        })?;
        let Some(inbox) = inbox else {
            doing.refuse(id, &back, FailureReason::FolderGone)?;
            continue;
        };
        overlay::change(db, id, &Value::place(inbox), doing.step)?;
        snooze::set(db, id, &back, doing.step)?;
        doing.count(id, true)?;
    }
    Ok(())
}

/// Messages by the folder they go to; `None`: there is none for them.
type Moves = BTreeMap<Option<i64>, Vec<i64>>;

fn move_all(doing: &mut Doing<'_>, moves: Moves) -> Result<(), StoreError> {
    for (folder, ids) in moves {
        if folder.is_some() {
            doing.set_all(
                &ids,
                &Value::Place {
                    folder,
                    places: None,
                },
            )?;
            continue;
        }
        for id in ids {
            doing.refuse(
                id,
                &Value::Place {
                    folder,
                    places: None,
                },
                FailureReason::FolderGone,
            )?;
        }
    }
    Ok(())
}

/// Moves `ids` into `folder`, which has to be in their account.
fn move_into(
    doing: &mut Doing<'_>,
    ids: &[i64],
    folder: i64,
    now: Timestamp,
) -> Result<(), StoreError> {
    let db = doing.db;
    let known = organise::folder(db, folder)?;
    let mut here = Vec::with_capacity(ids.len());
    for &id in ids {
        let Some(identity) = overlay::identity(db, id)? else {
            continue;
        };
        let can_be_there =
            || overlay::shown(db, id).map(|now| now.is_none_or(|now| now.can_be_in(folder)));
        match &known {
            Some(known) if known.account == identity.account && !can_be_there()? => {
                doing.refuse(id, &Value::place(folder), FailureReason::NotAllowed)?;
            }
            Some(known) if known.account == identity.account => here.push(id),
            Some(_) => doing.refuse(id, &Value::place(folder), FailureReason::OtherAccount)?,
            None => doing.refuse(id, &Value::place(folder), FailureReason::FolderGone)?,
        }
    }
    doing.set_all(&here, &Value::place(folder))?;
    if let Some(known) = known.filter(|_| doing.changed > 0) {
        db.run(
            "INSERT INTO recent_folders (folder_id, used_at) VALUES (?1, ?2) \
             ON CONFLICT DO UPDATE SET used_at = excluded.used_at",
            params![folder, now.unix_millis()],
        )?;
        db.run(
            "DELETE FROM recent_folders WHERE folder_id IN (SELECT r.folder_id \
             FROM recent_folders AS r JOIN folders AS f ON f.id = r.folder_id \
             WHERE f.account_id = ?1 ORDER BY r.used_at DESC, r.folder_id DESC LIMIT -1 OFFSET ?2)",
            params![known.account, RECENT],
        )?;
    }
    Ok(())
}

/// The folders of `account` last moved to, the latest first.
pub(crate) fn recent_folders(db: Db<'_>, account: &str) -> Result<Vec<FolderId>, StoreError> {
    let ids = db.all(
        "SELECT r.folder_id FROM recent_folders AS r JOIN folders AS f ON f.id = r.folder_id \
         WHERE f.account_id = ?1 AND f.is_hidden = 0 ORDER BY r.used_at DESC, r.folder_id DESC",
        [account],
        |row| row.get(0),
    )?;
    Ok(ids.into_iter().filter_map(FolderId::from_raw).collect())
}

// ----- Reading everything -----

/// Marks everything `scope` shows as read, and in a folder still being read what comes in of the mail
/// received until now.
pub(crate) fn mark_all_read(
    db: Db<'_>,
    scope: ListScope,
    now: Timestamp,
) -> Result<Acted, StoreError> {
    let view = ListView {
        filter: my_mail_model::ListFilter::Unread,
        grouping: Grouping::Messages,
        ..ListView::new(scope)
    };
    let unread = ids(
        db,
        &Chosen::AllBut {
            view,
            rows: Vec::new(),
            messages: Vec::new(),
            up_to: None,
        },
    )?;
    mark_read(db, &unread, list::folders_of(db, scope)?, now)
}

/// The same for every folder of `account`.
pub(crate) fn mark_account_read(
    db: Db<'_>,
    account: AccountId,
    now: Timestamp,
) -> Result<Acted, StoreError> {
    let id = account.to_string();
    let unread = db.all(
        "SELECT m.id FROM folders AS f JOIN messages AS m ON m.folder_id = f.id \
         WHERE f.account_id = ?1 AND m.is_read = 0",
        [&id],
        |row| row.get(0),
    )?;
    let folders = db.all(
        "SELECT id FROM folders WHERE account_id = ?1",
        [&id],
        |row| row.get(0),
    )?;
    mark_read(db, &unread, folders, now)
}

fn mark_read(
    db: Db<'_>,
    unread: &[i64],
    folders: Vec<i64>,
    now: Timestamp,
) -> Result<Acted, StoreError> {
    let mut doing = Doing::begin(db, ActionKind::MarkAllRead)?;
    let mut waiting = false;
    for folder in folders {
        let more = db.exists(
            &format!(
                "SELECT 1 FROM folders AS f JOIN {} AS s ON s.folder_id = f.id \
                 WHERE f.id = ?1 AND f.unread_count > 0 AND f.server_id NOT LIKE 'my-mail:new:%' \
                 AND (s.cursor IS NULL OR s.pass_open = 1)",
                sync::OF_FOLDERS
            ),
            [folder],
        )?;
        if more {
            db.run(
                "INSERT INTO read_marks (folder_id, until, step_id) VALUES (?1, ?2, ?3) \
                 ON CONFLICT DO UPDATE SET until = excluded.until, step_id = excluded.step_id",
                params![folder, now.unix_millis(), doing.step],
            )?;
            waiting = true;
        }
    }
    do_to(&mut doing, unread, &MailAction::Read(true), now)?;
    let step = doing.step;
    let mut acted = doing.finish(true)?;
    if waiting && acted.done.is_none() {
        // Nothing was here yet, but it was still something to do, and to undo.
        db.run("UPDATE action_steps SET undoable = 1 WHERE id = ?1", [step])?;
        acted.done = steps::newest(db)?.map(|newest| StepDone {
            step: newest.step,
            kind: newest.kind,
            messages: 0,
            subject: None,
            account: acted.touched.only_account(),
            undo: true,
        });
    }
    Ok(acted)
}

/// A message that was not here came in with a page of `folder`: when everything in it was marked
/// as read since the message was received, it is read.
pub(crate) fn mark_read_if_asked(
    db: Db<'_>,
    id: i64,
    folder: i64,
    message: &RemoteMessage,
) -> Result<(), StoreError> {
    if message.read {
        return Ok(());
    }
    let step: Option<i64> = db.first(
        "SELECT step_id FROM read_marks WHERE folder_id = ?1 AND until >= ?2",
        [folder, message.received_at.unix_millis()],
        |row| row.get(0),
    )?;
    if let Some(step) = step
        && overlay::change(db, id, &Value::Read(true), step)?
    {
        db.run(
            "UPDATE action_steps SET messages = messages + 1 WHERE id = ?1",
            [step],
        )?;
    }
    Ok(())
}

// ----- Emptying and deleting for good -----

/// Whether all of `folder` is stored, so that what is in it is known.
fn is_whole(db: Db<'_>, folder: i64) -> Result<bool, StoreError> {
    let empty_or_read = db.exists(
        &format!(
            "SELECT 1 FROM folders AS f JOIN {} AS s ON s.folder_id = f.id \
             WHERE f.id = ?1 AND (f.server_id LIKE 'my-mail:new:%' OR f.total_count = 0 \
             OR (s.cursor IS NOT NULL AND s.pass_open = 0))",
            sync::OF_FOLDERS
        ),
        [folder],
    )?;
    Ok(empty_or_read)
}

/// Everything in `folders`, to be deleted for good; `None` when one has not been read to its end.
fn everything_in(db: Db<'_>, folders: &[i64]) -> Result<Option<Vec<(i64, i64)>>, StoreError> {
    let mut messages = Vec::new();
    for &folder in folders {
        if !is_whole(db, folder)? {
            return Ok(None);
        }
        messages.extend(db.all(
            "SELECT id, folder_id FROM messages WHERE folder_id = ?1 ORDER BY id",
            [folder],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
        )?);
    }
    Ok(Some(messages))
}

/// Empties `folder`: into Deleted Items, or for good (after a question) where that is not possible.
pub(crate) fn empty(db: Db<'_>, folder: FolderId, now: Timestamp) -> Result<Acted, StoreError> {
    let Some(known) = organise::folder(db, folder.raw())? else {
        return Err(StoreError::FolderNotFound { id: folder });
    };
    let name = FolderName::new(&known.placed.name);
    let kind = ActionKind::Empty {
        folder: name.clone(),
    };
    let in_trash = organise::is_in_trash(db, known.id)?;
    if in_trash || known.role == "junk_email" {
        let folders = organise::tree(db, known.id)?;
        let Some(messages) = everything_in(db, &folders)? else {
            return Doing::begin(db, kind)?.fail(FailureReason::StillReading);
        };
        let mut inside: Vec<i64> = folders.into_iter().skip(1).collect();
        inside.reverse();
        let deletion = Deletion::of(db, messages, inside)?.about(name, false);
        return Ok(Acted {
            ask: Some(deletion).filter(|deletion| !deletion.is_empty()),
            ..Acted::default()
        });
    }
    let doing = Doing::begin(db, kind)?;
    let Some(messages) = everything_in(db, &[known.id])? else {
        return doing.fail(FailureReason::StillReading);
    };
    let mut doing = doing;
    let ids: Vec<i64> = messages.into_iter().map(|(id, _)| id).collect();
    do_to(&mut doing, &ids, &MailAction::Delete, now)?;
    doing.finish(true)
}

/// Deletes `folder`: into Deleted Items, or inside it for good, after a question.
pub(crate) fn delete_folder(
    db: Db<'_>,
    folder: FolderId,
) -> Result<Result<Acted, FolderProblem>, StoreError> {
    let Some(known) = organise::folder(db, folder.raw())? else {
        return Ok(Err(FolderProblem::Gone));
    };
    if known.role != "regular" {
        return Ok(Err(FolderProblem::Standard));
    }
    let name = FolderName::new(&known.placed.name);
    if organise::is_in_trash(db, known.id)? {
        let mut folders = organise::tree(db, known.id)?;
        let Some(messages) = everything_in(db, &folders)? else {
            let kind = ActionKind::DeleteFolderForever { folder: name };
            return Doing::begin(db, kind)?
                .fail(FailureReason::StillReading)
                .map(Ok);
        };
        folders.reverse();
        return Ok(Ok(Acted {
            ask: Some(Deletion::of(db, messages, folders)?.about(name, true)),
            ..Acted::default()
        }));
    }
    let mut doing = Doing::begin(db, ActionKind::DeleteFolder { folder: name })?;
    match organise::delete(db, folder, doing.step)? {
        Ok(other) => doing.others.push(other),
        Err(problem) => {
            doing.finish(false)?;
            return Ok(Err(problem));
        }
    }
    doing.touched.account(&known.account);
    doing.finish(true).map(Ok)
}

/// Deletes for good what the user said yes to. What was moved since the question is not that any more: it
/// stays, and the step says so.
pub(crate) fn delete_forever(db: Db<'_>, deletion: &Deletion) -> Result<Acted, StoreError> {
    let kind = match (deletion.folder(), deletion.whole_folder()) {
        (Some(folder), true) => ActionKind::DeleteFolderForever {
            folder: folder.clone(),
        },
        (Some(folder), false) => ActionKind::Empty {
            folder: folder.clone(),
        },
        (None, _) => ActionKind::DeleteForever,
    };
    let subject = match deletion.only() {
        Some(id) => db.first("SELECT subject FROM messages WHERE id = ?1", [id], |row| {
            row.get::<_, String>(0)
        })?,
        None => None,
    };
    let mut doing = Doing::begin(db, kind)?;
    let moved = deletion.moved(db)?;
    for &id in &moved {
        doing.refuse(id, &Value::Gone, FailureReason::MovedElsewhere)?;
    }
    let (messages, any) = deletions::delete(db, deletion, &moved, doing.step, &mut doing.touched)?;
    doing.changed = messages;
    if !any {
        return doing.finish(false);
    }
    db.run(
        "UPDATE action_steps SET subject = ?2 WHERE id = ?1",
        params![doing.step, subject],
    )?;
    let (step, messages, kind) = (doing.step, doing.changed, doing.kind.clone());
    let mut acted = doing.finish(false)?;
    acted.done = Some(StepDone {
        step: StepId::from_raw(step).ok_or_else(|| db.invalid("action_steps", "id"))?,
        kind,
        messages,
        subject: subject.as_deref().map(Subject::new),
        account: acted.touched.only_account(),
        undo: false,
    });
    Ok(acted)
}

// ----- Folders and categories -----

/// Creates a folder, and moves `then_move` into it in the same step.
pub(crate) fn create_folder(
    db: Db<'_>,
    account: AccountId,
    parent: Option<FolderId>,
    name: &str,
    then_move: Option<&Chosen>,
    now: Timestamp,
) -> Result<Result<(FolderId, Acted), FolderProblem>, StoreError> {
    let kind = ActionKind::CreateFolder {
        folder: FolderName::new(name),
    };
    let mut doing = Doing::begin(db, kind)?;
    let id = match organise::create(db, account, parent, name, doing.step)? {
        Ok(id) => id,
        Err(problem) => {
            doing.finish(false)?;
            return Ok(Err(problem));
        }
    };
    doing.others.push(Other::Created { folder: id });
    doing.touched.accounts.insert(account);
    if let Some(chosen) = then_move {
        let ids = ids(db, chosen)?;
        move_into(&mut doing, &ids, id, now)?;
    }
    let folder = FolderId::from_raw(id).ok_or_else(|| db.invalid("folders", "id"))?;
    Ok(Ok((folder, doing.finish(true)?)))
}

/// Renames or moves a folder.
pub(crate) fn change_folder(
    db: Db<'_>,
    folder: FolderId,
    how: Rearranged<'_>,
) -> Result<Result<Acted, FolderProblem>, StoreError> {
    let Some(known) = organise::folder(db, folder.raw())? else {
        return Ok(Err(FolderProblem::Gone));
    };
    let old = FolderName::new(&known.placed.name);
    let kind = match how {
        Rearranged::Named(name) => ActionKind::RenameFolder {
            from: old,
            to: FolderName::new(name),
        },
        Rearranged::Into(_) => ActionKind::MoveFolder { folder: old },
    };
    let mut doing = Doing::begin(db, kind)?;
    match organise::change(db, folder, how, doing.step)? {
        Ok(other) => doing.others.extend(other),
        Err(problem) => {
            doing.finish(false)?;
            return Ok(Err(problem));
        }
    }
    doing.touched.account(&known.account);
    doing.finish(true).map(Ok)
}

/// Adds a category to the account's list, and gives it to `add_to` in the same step.
pub(crate) fn create_category(
    db: Db<'_>,
    account: AccountId,
    name: &str,
    colour: CategoryColour,
    add_to: Option<&Chosen>,
    now: Timestamp,
) -> Result<Result<Acted, CategoryProblem>, StoreError> {
    if name.trim().chars().count() > my_mail_model::MAX_CATEGORY_CHARS {
        return Ok(Err(CategoryProblem::NameTooLong));
    }
    let Some(name) = CategoryName::new(name) else {
        return Ok(Err(CategoryProblem::NoName));
    };
    crate::folders::require_account(db.connection, db.path, account)?;
    let key = account.to_string();
    let there = organise::categories(db, &key)?;
    if there.iter().any(|one| one.name.key() == name.key()) {
        return Ok(Err(CategoryProblem::NameTaken));
    }
    let mut doing = Doing::begin(db, ActionKind::CreateCategory(name.clone()))?;
    // "Travel/Norway" is a label in the label "Travel", which has to be there to be shown.
    if relabel::has_labels(db, &key)? {
        let taken: BTreeSet<String> = there.iter().map(|one| one.name.key()).collect();
        for (end, _) in name.as_str().match_indices('/') {
            let above = CategoryName::new(&name.as_str()[..end])
                .filter(|above| above.as_str().len() == end && !above.as_str().ends_with('/'));
            let Some(above) = above.filter(|above| !taken.contains(&above.key())) else {
                continue;
            };
            let to = Coloured {
                name: above.as_str().to_owned(),
                colour: None,
            };
            let other = organise::set_category(db, &key, &above.key(), Some(to), doing.step)?;
            doing.others.extend(other);
        }
    }
    let to = Coloured {
        name: name.as_str().to_owned(),
        colour: colour.number(),
    };
    let other = organise::set_category(db, &key, &name.key(), Some(to), doing.step)?;
    doing.others.extend(other);
    doing.touched.accounts.insert(account);
    if let Some(chosen) = add_to {
        let ids = ids(db, chosen)?;
        let action = MailAction::Categories {
            add: vec![name],
            remove: Vec::new(),
        };
        do_to(&mut doing, &ids, &action, now)?;
    }
    doing.finish(true).map(Ok)
}

/// Gives a category of the list another colour, or takes it off (`None`). The messages keep its name.
pub(crate) fn change_category(
    db: Db<'_>,
    account: AccountId,
    name: &CategoryName,
    colour: Option<CategoryColour>,
) -> Result<Result<Acted, CategoryProblem>, StoreError> {
    let key = account.to_string();
    let there = organise::categories(db, &key)?;
    let Some(known) = there.into_iter().find(|one| one.name.key() == name.key()) else {
        return Ok(Err(CategoryProblem::Gone));
    };
    let kind = match colour {
        Some(_) => ActionKind::RecolourCategory(known.name.clone()),
        None => ActionKind::DeleteCategory(known.name.clone()),
    };
    let mut doing = Doing::begin(db, kind)?;
    let to = colour.map(|colour| Coloured {
        name: known.name.as_str().to_owned(),
        colour: colour.number(),
    });
    let other = organise::set_category(db, &key, &name.key(), to, doing.step)?;
    doing.others.extend(other);
    doing.touched.accounts.insert(account);
    doing.finish(true).map(Ok)
}

/// From now on, mail from the senders of step `step`, which put messages under Focused or Other,
/// goes there too. It joins the step. Answers how many senders.
pub(crate) fn always_for_sender(db: Db<'_>, step: StepId) -> Result<u32, StoreError> {
    let Some(mut done) = steps::load(db, step.raw())? else {
        return Ok(0);
    };
    let ActionKind::Focus(to) = done.kind else {
        return Ok(0);
    };
    if !steps::is_undoable(db, done.id)? {
        return Ok(0);
    }
    let column = match to {
        Classification::Focused => 0,
        Classification::Other => 1,
    };
    let mut senders = 0_u32;
    for (account, address, name) in organise::senders_of(db, done.id, SENDERS)? {
        let other = organise::set_sender(db, &account, &address, &name, Some(column), done.id)?;
        senders += u32::from(other.is_some());
        done.others.extend(other);
    }
    steps::set_others(db, done.id, &done.others)?;
    Ok(senders)
}

// ----- Back and again -----

/// Takes back step `step`, or the newest that can be. `None` when there is none.
pub(crate) fn undo(db: Db<'_>, step: Option<StepId>) -> Result<Option<Undone>, StoreError> {
    let step = match step {
        Some(step) => step.raw(),
        None => match steps::newest(db)? {
            Some(newest) => newest.step.raw(),
            None => return Ok(None),
        },
    };
    let Some(was) = steps::load(db, step)? else {
        return Ok(None);
    };
    if !steps::is_undoable(db, step)? {
        return Ok(None);
    }
    let mut doing = Doing::begin(db, was.kind)?;
    db.run("DELETE FROM read_marks WHERE step_id = ?1", [step])?;
    // A folder that was moved to Deleted Items is back before its messages are looked at, and one that
    // was created goes after they left it.
    let (created, others): (Vec<&Other>, Vec<&Other>) = was
        .others
        .iter()
        .partition(|other| matches!(other, Other::Created { .. }));
    for other in others.into_iter().rev() {
        organise::take_back(db, other, doing.step, &mut doing.touched)?;
    }
    let mut counted = BTreeSet::new();
    // Messages that cannot go back to where they were. One in the Snoozed folder keeps its time: it would sleep there for ever.
    let mut stay = BTreeSet::new();
    let (together, singly) = by_value(steps::done(db, step, false)?);
    for ((was, became), ids) in together {
        let was = Value::read(db, "step_changes", "was", &was)?;
        let became = Value::read(db, "step_changes", "became", &became)?;
        if let Value::Place { folder, .. } = was
            && !overlay::is_folder(db, folder)?
        {
            for id in bulk::having(db, &ids, &became)? {
                stay.insert(id);
                doing.refuse(id, &was, FailureReason::FolderGone)?;
            }
            continue;
        }
        let as_it_became = bulk::having(db, &ids, &became)?;
        let mut done = bulk::change(db, &as_it_became, &was, doing.step)?;
        for id in done.rest {
            if overlay::change(db, id, &was, doing.step)? {
                done.changed.push(id);
            }
        }
        for id in done.changed {
            doing.count(id, counted.insert(id))?;
        }
    }
    for done in singly {
        let Some(id) = done.message else {
            continue;
        };
        if stay.contains(&id) && matches!(done.became, Value::Snooze { until: Some(_), .. }) {
            continue;
        }
        let Some(changed) = steps::take_back(db, id, &done.was, &done.became, doing.step)? else {
            stay.insert(id);
            doing.refuse(id, &done.was, FailureReason::FolderGone)?;
            continue;
        };
        // Several fields of one message count once.
        if changed {
            doing.count(id, counted.insert(id))?;
        }
    }
    let mut folder_stays = false;
    for other in created {
        if let Other::Created { folder } = other {
            folder_stays |= take_away(db, *folder, &mut doing.touched)?;
        }
    }
    db.run("UPDATE action_steps SET undoable = 0 WHERE id = ?1", [step])?;
    let folders = db.all(
        "SELECT DISTINCT f.name FROM step_changes AS c JOIN messages AS m ON m.id = c.message_id \
         JOIN folders AS f ON f.id = m.folder_id \
         WHERE c.step_id = ?1 AND c.field = ?2 AND c.failed IS NULL LIMIT 2",
        params![doing.step, Field::Place.column()],
        |row| row.get::<_, String>(0),
    )?;
    let (kind, messages) = (doing.kind.clone(), doing.changed);
    let acted = doing.finish(false)?;
    Ok(Some(Undone {
        kind,
        messages,
        back_in: match folders.as_slice() {
            [only] => Some(FolderName::new(only)),
            _ => None,
        },
        account: acted.touched.only_account(),
        folder_stays,
        touched: acted.touched,
    }))
}

/// Takes away the folder an undone step made; answers whether it stays. That is a step of its own: when
/// it fails, now or on the server, what failed is deleting the folder, not making it.
fn take_away(db: Db<'_>, folder: i64, touched: &mut Touched) -> Result<bool, StoreError> {
    let Some(known) = organise::folder(db, folder)? else {
        return Ok(false);
    };
    touched.account(&known.account);
    let kind = ActionKind::DeleteFolder {
        folder: FolderName::new(&known.placed.name),
    };
    let mut doing = Doing::begin(db, kind)?;
    let stays = match organise::uncreate(db, folder, doing.step)? {
        Uncreated::Gone(moved) => {
            doing.others.extend(moved);
            false
        }
        Uncreated::Stays(reason) => {
            steps::fail(db, doing.step, reason, None)?;
            true
        }
    };
    doing.finish(false)?;
    Ok(stays)
}

/// Messages by what one field of them was and became.
type ByValue = BTreeMap<(String, String), Vec<i64>>;

/// Splits what a step did into what can be taken back for many messages at once, and the rest.
fn by_value(all: Vec<steps::Done>) -> (ByValue, Vec<steps::Done>) {
    let mut together = ByValue::new();
    let mut singly = Vec::new();
    for done in all {
        match (done.message, &done.was) {
            (
                Some(id),
                Value::Read(_)
                | Value::Flag(_)
                | Value::Focus(_)
                | Value::Place {
                    folder: Some(_), ..
                },
            ) => together
                .entry((done.was.write(), done.became.write()))
                .or_default()
                .push(id),
            _ => singly.push(done),
        }
    }
    (together, singly)
}

/// Whether trying again after `reason` can help.
#[must_use]
pub fn can_try_again(reason: FailureReason) -> bool {
    matches!(
        reason,
        FailureReason::MailboxFull
            | FailureReason::NotAllowed
            | FailureReason::NoAnswer
            | FailureReason::Refused
            | FailureReason::StillReading
    )
}

/// Does again what failed of step `step`, each part of it whose own reason can pass; the others are
/// told again. What was to be deleted for good is so only where the user saw it when they said yes: a
/// message that was anywhere else since, here or on the server, or whose folder was taken out of Deleted Items, was rescued,
/// even if it is back.
pub(crate) fn try_again(db: Db<'_>, step: StepId, now: Timestamp) -> Result<Acted, StoreError> {
    let Some(was) = steps::load(db, step.raw())? else {
        return Ok(Acted::default());
    };
    let failed = steps::done(db, step.raw(), true)?;
    let mut doing = Doing::begin(db, was.kind)?;
    if steps::failed_itself(db, step.raw())?.is_some_and(can_try_again) {
        for other in &was.others {
            let again = organise::redo(db, other, doing.step, &mut doing.touched)?;
            doing.others.extend(again);
        }
    }
    let mut last = None;
    let mut to_delete = Vec::new();
    // Those that cannot go where they were to go: one in the Snoozed folder keeps its time.
    let mut stay = BTreeSet::new();
    for done in failed {
        let Some(id) = done.message else {
            continue;
        };
        if let Some(reason) = done.failed.filter(|reason| !can_try_again(*reason)) {
            doing.refuse(id, &done.became, reason)?;
            continue;
        }
        let changed = match &done.became {
            Value::Gone => {
                match done.seen {
                    Some((seen_in, bin, way))
                        if deletions::is_as_it_came_back(db, id, seen_in)?
                            && match bin {
                                Some(bin) => organise::lies_so(db, seen_in, bin, way.as_deref())?,
                                None => true,
                            } =>
                    {
                        to_delete.push((id, seen_in));
                    }
                    _ => doing.refuse(id, &done.became, FailureReason::MovedElsewhere)?,
                }
                false
            }
            // A time that has passed since does not snooze.
            Value::Snooze { until, .. }
                if until.is_some_and(|until| until <= now.unix_millis()) =>
            {
                false
            }
            Value::Snooze { .. } if stay.contains(&id) => false,
            value @ Value::Snooze { .. } => snooze::set(db, id, value, doing.step)?,
            Value::Place {
                folder: Some(folder),
                ..
            } if organise::folder(db, *folder)?.is_none() => {
                stay.insert(id);
                doing.refuse(id, &done.became, FailureReason::FolderGone)?;
                false
            }
            Value::Place { folder: None, .. } => false,
            value @ Value::Place {
                folder: Some(folder),
                ..
            } => match snooze::moved_to(db, id, *folder, step.raw(), now)? {
                snooze::MovedTo::Over => false,
                snooze::MovedTo::Sleep(time) => {
                    let has_moved = overlay::change(db, id, value, doing.step)?;
                    snooze::set(db, id, &time, doing.step)? || has_moved
                }
                snooze::MovedTo::Folder => {
                    // As when the user moves it: it is not snoozed any more.
                    if !overlay::shown(db, id)?.is_none_or(|now| now.has(value)) {
                        snooze::ends(db, id, doing.step)?;
                    }
                    overlay::change(db, id, value, doing.step)?
                }
            },
            value => overlay::change(db, id, value, doing.step)?,
        };
        if changed && last != Some(id) {
            doing.count(id, true)?;
            last = Some(id);
        }
    }
    let deletes = !to_delete.is_empty();
    if deletes {
        let deletion = Deletion::of(db, to_delete, Vec::new())?;
        let (count, _) = deletions::delete(db, &deletion, &[], doing.step, &mut doing.touched)?;
        doing.changed = doing.changed.saturating_add(count);
    }
    db.run(
        "UPDATE action_steps SET told = 1 WHERE id = ?1",
        [step.raw()],
    )?;
    doing.finish(!deletes)
}
