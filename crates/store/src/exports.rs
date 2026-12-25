//! Mail that is saved as files (`exports` and its tables; they come with the migration of `imports`): which messages, and how far.
//!
//! - **The messages are ours by our own number**, which is never given again and stays when a server gives a message another id. So one
//!   that is gone when its turn comes is known to be gone, and is named by its folder and date.
//! - **A message is written only when its bytes are on the disk**: [`Store::wrote_export`] says up to where a file is safe, in one step
//!   with the messages in it. After a restart the file is cut back to there.
//! - As with imports, an export of an account that is being removed is suspended and keeps its state.

use std::path::{Path, PathBuf};

use my_mail_model::{AccountId, FolderId, MessageId, Timestamp};
use rusqlite::{Row, params};

use crate::actions::chosen_folders::ChosenFolders;
use crate::db::Db;
use crate::imports::{FileText, ImportWait, number, signed, time, unsigned, words};
use crate::{Store, StoreError};

/// How many messages, of any account, one step of the choice looks at.
const RANGE: i64 = 20_000;

number! {
    /// An export. Its number is never given again.
    ExportId
}

words! {
    /// What files are made.
    ExportKind {
        /// One for each folder, or several when it is large.
        Mbox = "mbox",
        /// One for each message.
        Eml = "eml",
    }
}

words! {
    /// How an export stands.
    ExportState {
        /// Its messages are being chosen. Ends with my-mail.
        New = "new",
        /// Another one runs.
        Queued = "queued",
        /// It runs.
        Running = "running",
        /// It goes on by itself, or when somebody did something.
        Waiting = "waiting",
        /// Until the user goes on.
        Paused = "paused",
        /// It was stopped. The files that are written stay.
        Stopped = "stopped",
        /// Every message is written or named.
        Done = "done",
    }
}

/// An export, as the page shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Export {
    /// Which.
    pub id: ExportId,
    /// Whose mail.
    pub account: AccountId,
    /// What files.
    pub kind: ExportKind,
    /// The folder on this computer they are in.
    pub place: ExportPlace,
    /// How it stands.
    pub state: ExportState,
    /// Whether it stands still because its account is being removed, which can be undone.
    pub is_suspended: bool,
    /// Why it waits, as a word of the core's.
    pub reason: Option<String>,
    /// When it goes on by itself.
    pub retry_at: Option<Timestamp>,
    /// How many messages were chosen.
    pub chosen: u64,
    /// Their size, about.
    pub bytes: u64,
    /// How many are written so far.
    pub written: u64,
    /// How many could not be, or were gone.
    pub failed: u64,
    /// When it was chosen.
    pub created_at: Timestamp,
    /// When it ended.
    pub ended_at: Option<Timestamp>,
}

/// A folder on this computer.
#[derive(Clone, PartialEq, Eq)]
pub struct ExportPlace(PathBuf);

impl ExportPlace {
    /// The folder `path`; `None` when it cannot be written down, as it is no Unicode.
    #[must_use]
    pub fn new(path: &Path) -> Option<Self> {
        path.to_str().map(|path| Self(path.into()))
    }

    /// The folder.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl std::fmt::Debug for ExportPlace {
    /// Redacted: it has the user's name in it.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ExportPlace(<redacted>)")
    }
}

/// Which messages are saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportChoice {
    /// Of these folders.
    pub folders: Vec<FolderId>,
    /// Received from then on.
    pub from: Option<Timestamp>,
    /// Received before then.
    pub until: Option<Timestamp>,
}

/// How much an [`ExportChoice`] is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExportSums {
    /// How many messages of each folder; one without any is not named. Each message counts once, as it is saved once.
    pub folders: Vec<(FolderId, u64)>,
    /// All of them.
    pub messages: u64,
    /// Their size, about: one whose size nobody knows counts as the others do on average.
    pub bytes: u64,
}

/// A message to be saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportItem {
    /// Its number in the export.
    pub id: i64,
    /// The message. It may be gone.
    pub message: MessageId,
    /// The folder it was in when it was chosen.
    pub folder: FolderId,
    /// When it was received.
    pub date: Timestamp,
    /// Its size, about; 0 when nobody knows.
    pub size: u64,
}

/// What became of a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportOutcome {
    /// It is in the file.
    Written,
    /// It was deleted meanwhile.
    Gone,
    /// It could not be saved, for this word of the core's.
    Failed(String),
}

/// A file of an export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportFile {
    /// Its number in the export.
    pub id: i64,
    /// The folder whose messages are in it.
    pub folder: FolderId,
    /// Its name, below the place of the export.
    pub name: FileText,
    /// Up to here it is on the disk and whole.
    pub safe_bytes: u64,
    /// Whether nothing more comes into it.
    pub is_whole: bool,
}

const EXPORTS: &str = "SELECT e.id, e.account_id, e.kind, e.place, e.state, a.removal_pending, e.reason, e.retry_at, e.chosen, \
     e.bytes, e.written, e.failed, e.created_at, e.ended_at FROM exports AS e JOIN accounts AS a ON a.id = e.account_id \
     WHERE e.state <> 'dropped'";

fn read(db: Db<'_>, row: &Row<'_>) -> rusqlite::Result<Result<Export, StoreError>> {
    let invalid = |column| db.invalid("exports", column);
    let account: String = row.get(1)?;
    let kind: String = row.get(2)?;
    let state: String = row.get(4)?;
    let (Ok(account), Some(kind), Some(state)) = (
        account.parse(),
        ExportKind::from_word(&kind),
        ExportState::from_word(&state),
    ) else {
        return Ok(Err(invalid("state")));
    };
    Ok(Ok(Export {
        id: ExportId::new(row.get(0)?),
        account,
        kind,
        place: ExportPlace(row.get::<_, String>(3)?.into()),
        state,
        is_suspended: row.get(5)?,
        reason: row.get(6)?,
        retry_at: time(row.get(7)?),
        chosen: unsigned(row.get(8)?),
        bytes: unsigned(row.get(9)?),
        written: unsigned(row.get(10)?),
        failed: unsigned(row.get(11)?),
        created_at: Timestamp::from_unix_millis(row.get(12)?),
        ended_at: time(row.get(13)?),
    }))
}

/// Takes in what is chosen among the messages numbered after `after`; the last number it looked at.
///
/// By their numbers and not folder by folder: one that is moved meanwhile is neither missed nor taken twice.
fn choose(
    db: Db<'_>,
    id: ExportId,
    choice: &ExportChoice,
    after: i64,
) -> Result<Option<i64>, StoreError> {
    let last: Option<i64> = db
        .first("SELECT max(id) FROM messages", [], |row| row.get(0))?
        .flatten();
    let Some(last) = last.filter(|last| *last > after) else {
        return Ok(None);
    };
    let until = last.min(after + RANGE);
    let account: Option<String> = db.first(
        "SELECT account_id FROM exports WHERE id = ?1",
        [id.raw()],
        |row| row.get(0),
    )?;
    let Some(account) = account else {
        return Ok(None);
    };
    let account = account
        .parse()
        .map_err(|_| db.invalid("exports", "account_id"))?;
    // In a mailbox that has labels a message lies in several folders, and the lists show it in one.
    let folders = ChosenFolders::of(db, account, &choice.folders)?;
    let sql = format!(
        "INSERT INTO export_items (export_id, id, message, folder, date, size) \
             SELECT ?1, e.chosen + row_number() OVER (ORDER BY m.id), m.id, {}, m.received_at, max(m.size, 0) \
             FROM exports AS e JOIN messages AS m ON m.account_id = e.account_id AND m.id > ?2 AND m.id <= ?3 \
             WHERE e.id = ?1 AND e.state = 'new' AND m.received_at >= ?4 AND m.received_at < ?5 AND {}",
        folders.folder(),
        folders.holds(),
    );
    db.run(
        &sql,
        params![
            id.raw(),
            after,
            until,
            choice.from.map_or(i64::MIN, Timestamp::unix_millis),
            choice.until.map_or(i64::MAX, Timestamp::unix_millis),
        ],
    )?;
    db.run(
        "UPDATE exports SET (chosen, bytes) = (SELECT exports.chosen + count(*), \
             CAST(exports.bytes + total(size) AS INTEGER) FROM export_items WHERE export_id = ?1 AND id > exports.chosen) \
         WHERE id = ?1 AND state = 'new'",
        [id.raw()],
    )?;
    Ok(Some(until))
}

fn sums(db: Db<'_>, account: AccountId, choice: &ExportChoice) -> Result<ExportSums, StoreError> {
    let folders = ChosenFolders::of(db, account, &choice.folders)?;
    let sql = format!(
        "SELECT {} AS folder, count(*), CAST(total(max(m.size, 0)) AS INTEGER), count(CASE WHEN m.size > 0 THEN 1 END) \
             FROM messages AS m WHERE m.account_id = ?1 AND m.received_at >= ?2 AND m.received_at < ?3 AND {} \
             GROUP BY folder ORDER BY folder",
        folders.folder(),
        folders.holds(),
    );
    let rows: Vec<(i64, i64, i64, i64)> = db.all(
        &sql,
        params![
            account.to_string(),
            choice.from.map_or(i64::MIN, Timestamp::unix_millis),
            choice.until.map_or(i64::MAX, Timestamp::unix_millis),
        ],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )?;
    let mut sums = ExportSums::default();
    let mut sized = 0;
    for (folder, count, bytes, known) in rows {
        let folder =
            FolderId::from_raw(folder).ok_or_else(|| db.invalid("messages", "folder_id"))?;
        sums.folders.push((folder, unsigned(count)));
        sums.messages += unsigned(count);
        sums.bytes = sums.bytes.saturating_add(unsigned(bytes));
        sized += unsigned(known);
    }
    let average = sums.bytes.checked_div(sized).unwrap_or(0);
    let unknown = average.saturating_mul(sums.messages - sized);
    sums.bytes = sums.bytes.saturating_add(unknown);
    Ok(sums)
}

/// The file `file` is gone, or no longer what it was: what was in it waits again.
fn redo(db: Db<'_>, id: ExportId, file: i64) -> Result<(), StoreError> {
    let again = db.run(
        "UPDATE export_items SET state = 'waiting', file = NULL WHERE export_id = ?1 AND file = ?2 AND state = 'written'",
        params![id.raw(), file],
    )?;
    db.run(
        "UPDATE exports SET written = written - ?2 WHERE id = ?1",
        params![id.raw(), signed(again as u64)],
    )?;
    db.run(
        "UPDATE export_files SET safe_bytes = 0, is_whole = 0 WHERE export_id = ?1 AND id = ?2",
        params![id.raw(), file],
    )?;
    Ok(())
}

fn waiting(
    db: Db<'_>,
    id: ExportId,
    after: Option<&ExportItem>,
    limit: u32,
) -> Result<Vec<ExportItem>, StoreError> {
    let after = after.map_or((0, i64::MIN, 0), |item| {
        (item.folder.raw(), item.date.unix_millis(), item.id)
    });
    let rows = db.all(
        "SELECT id, message, folder, date, size FROM export_items INDEXED BY export_items_waiting \
         WHERE export_id = ?1 AND state = 'waiting' AND (folder, date, id) > (?2, ?3, ?4) ORDER BY folder, date, id LIMIT ?5",
        params![id.raw(), after.0, after.1, after.2, limit],
        read_item,
    )?;
    items(db, rows)
}

/// Up to three that are written, the smallest first, and then the last three that wait.
fn samples(db: Db<'_>, id: ExportId) -> Result<Vec<ExportItem>, StoreError> {
    let mut rows = db.all(
        "SELECT id, message, folder, date, size FROM export_items \
         WHERE export_id = ?1 AND state = 'written' ORDER BY size, id LIMIT 3",
        [id.raw()],
        read_item,
    )?;
    rows.extend(db.all(
        "SELECT id, message, folder, date, size FROM export_items INDEXED BY export_items_waiting \
         WHERE export_id = ?1 AND state = 'waiting' ORDER BY folder DESC, date DESC, id DESC LIMIT 3",
        [id.raw()],
        read_item,
    )?);
    items(db, rows)
}

type ItemRow = (i64, Option<MessageId>, Option<FolderId>, i64, i64);

fn read_item(row: &Row<'_>) -> rusqlite::Result<ItemRow> {
    Ok((
        row.get(0)?,
        MessageId::from_raw(row.get(1)?),
        FolderId::from_raw(row.get(2)?),
        row.get(3)?,
        row.get(4)?,
    ))
}

fn item(db: Db<'_>, (id, message, folder, date, size): ItemRow) -> Result<ExportItem, StoreError> {
    let invalid = |column| db.invalid("export_items", column);
    Ok(ExportItem {
        id,
        message: message.ok_or_else(|| invalid("message"))?,
        folder: folder.ok_or_else(|| invalid("folder"))?,
        date: Timestamp::from_unix_millis(date),
        size: unsigned(size),
    })
}

fn items(db: Db<'_>, rows: Vec<ItemRow>) -> Result<Vec<ExportItem>, StoreError> {
    rows.into_iter().map(|row| item(db, row)).collect()
}

fn wrote(
    db: Db<'_>,
    id: ExportId,
    file: i64,
    safe_bytes: u64,
    is_whole: bool,
    outcomes: &[(i64, ExportOutcome)],
) -> Result<(), StoreError> {
    db.run(
        "UPDATE export_files SET safe_bytes = ?3, is_whole = ?4 WHERE export_id = ?1 AND id = ?2",
        params![id.raw(), file, signed(safe_bytes), is_whole],
    )?;
    let (mut written, mut failed) = (0, 0);
    for (item, outcome) in outcomes {
        let (state, file, problem) = match outcome {
            ExportOutcome::Written => ("written", Some(file), None),
            ExportOutcome::Gone => ("gone", None, None),
            ExportOutcome::Failed(problem) => ("failed", None, Some(problem)),
        };
        let changed = db.run(
            "UPDATE export_items SET state = ?3, file = ?4, problem = ?5 WHERE export_id = ?1 AND id = ?2 AND state = 'waiting'",
            params![id.raw(), item, state, file, problem],
        )?;
        let place = if *outcome == ExportOutcome::Written {
            &mut written
        } else {
            &mut failed
        };
        *place += signed(changed as u64);
    }
    db.run(
        "UPDATE exports SET written = written + ?2, failed = failed + ?3 WHERE id = ?1",
        params![id.raw(), written, failed],
    )?;
    Ok(())
}

fn set_state(
    db: Db<'_>,
    id: ExportId,
    state: ExportState,
    wait: Option<&ImportWait>,
    now: Timestamp,
) -> Result<bool, StoreError> {
    use ExportState::{Done, New, Stopped};
    let changed = db.run(
        "UPDATE exports SET state = ?2, reason = ?3, retry_at = ?4, ended_at = ?5 WHERE id = ?1 \
         AND state IN ('queued', 'running', 'waiting', 'paused') AND ?2 <> 'new' \
         AND EXISTS (SELECT 1 FROM accounts WHERE id = exports.account_id AND removal_pending = 0) \
         AND (?2 <> 'done' OR NOT EXISTS (SELECT 1 FROM export_items INDEXED BY export_items_waiting \
             WHERE export_id = ?1 AND state = 'waiting')) \
         AND (?2 <> 'done' OR NOT EXISTS (SELECT 1 FROM export_shelves WHERE export_id = ?1 AND state IN ('waiting', 'ready')))",
        params![
            id.raw(),
            state.word(),
            wait.map(|wait| &wait.reason),
            wait.and_then(|wait| wait.retry_at)
                .map(Timestamp::unix_millis),
            matches!(state, Done | Stopped).then_some(now.unix_millis()),
        ],
    )?;
    debug_assert!(state != New || changed == 0);
    Ok(changed > 0)
}

/// The account is another mailbox now: what is not saved yet is not here any more.
pub(crate) fn leave(db: Db<'_>, account: &str, now: Timestamp) -> Result<(), StoreError> {
    db.run(
        "UPDATE exports SET state = 'stopped', reason = NULL, retry_at = NULL, ended_at = ?2 WHERE account_id = ?1 \
         AND state IN ('queued', 'running', 'waiting', 'paused')",
        params![account, now.unix_millis()],
    )?;
    db.run(
        "UPDATE exports SET state = 'dropped' WHERE account_id = ?1 AND state = 'new'",
        [account],
    )?;
    Ok(())
}

impl Store {
    /// Mail of `account` is to be saved in `place`: takes in the messages that were chosen, as they are now. It is queued only
    /// with [`Store::begin_export`]. Cut off, it is dropped at the next start.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`]; an account that is gone is refused by the database.
    pub async fn new_export(
        &self,
        account: AccountId,
        kind: ExportKind,
        place: ExportPlace,
        choice: ExportChoice,
        now: Timestamp,
    ) -> Result<ExportId, StoreError> {
        let id = self
            .step(move |db| {
                db.run(
                    "INSERT INTO exports (account_id, kind, place, state, created_at) VALUES (?1, ?2, ?3, 'new', ?4)",
                    params![
                        account.to_string(),
                        kind.word(),
                        place.0.to_str(),
                        now.unix_millis()
                    ],
                )?;
                Ok(ExportId::new(db.connection.last_insert_rowid()))
            })
            .await?;
        let mut after = Some(0);
        while let Some(last) = after {
            let choice = choice.clone();
            after = self.step(move |db| choose(db, id, &choice, last)).await?;
        }
        Ok(id)
    }

    /// The export is queued, and lasts from here on. `false` when it is no new one or its account is being removed.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn begin_export(&self, id: ExportId) -> Result<bool, StoreError> {
        self.durable_step(move |db| {
            let begun = db.run(
                "UPDATE exports SET state = 'queued' WHERE id = ?1 AND state = 'new' \
                 AND EXISTS (SELECT 1 FROM accounts WHERE id = exports.account_id AND removal_pending = 0)",
                [id.raw()],
            )?;
            Ok(begun > 0)
        })
        .await
    }

    /// The user gave up an export that has not begun. `false` when it has.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn drop_export(&self, id: ExportId) -> Result<bool, StoreError> {
        let dropped = self
            .step(move |db| {
                db.run(
                    "UPDATE exports SET state = 'dropped' WHERE id = ?1 AND state = 'new'",
                    [id.raw()],
                )
            })
            .await?;
        self.clear_dropped().await?;
        Ok(dropped > 0)
    }

    /// How much `choice` is in `account` now.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn export_sums(
        &self,
        account: AccountId,
        choice: ExportChoice,
    ) -> Result<ExportSums, StoreError> {
        self.call(move |connection, path| sums(Db::new(connection, path), account, &choice))
            .await
    }

    /// Every export, the oldest first, those that are suspended too ([`Export::is_suspended`]).
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn exports(&self) -> Result<Vec<Export>, StoreError> {
        self.call(|connection, path| {
            let db = Db::new(connection, path);
            db.all(&format!("{EXPORTS} ORDER BY e.id"), [], |row| read(db, row))?
                .into_iter()
                .collect()
        })
        .await
    }

    /// Changes how an export stands, on the disk when it is answered. `false`, and nothing changed, when it is new or ended, while
    /// it is suspended, or when it is to be [`Done`](ExportState::Done) and messages, calendars or contacts still wait.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`]; a `wait` without [`ExportState::Waiting`], or that without a `wait`, is refused
    /// by the database.
    pub async fn set_export_state(
        &self,
        id: ExportId,
        state: ExportState,
        wait: Option<ImportWait>,
        now: Timestamp,
    ) -> Result<bool, StoreError> {
        self.durable_step(move |db| set_state(db, id, state, wait.as_ref(), now))
            .await
    }

    /// The next messages that wait, after `after`: folder by folder, and in each the oldest first.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn waiting_export_items(
        &self,
        id: ExportId,
        after: Option<ExportItem>,
        limit: u32,
    ) -> Result<Vec<ExportItem>, StoreError> {
        self.call(move |connection, path| {
            waiting(Db::new(connection, path), id, after.as_ref(), limit)
        })
        .await
    }

    /// A few messages by which one sees whether the server gives any out: up to three that it gave already, and the last three that wait.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn export_samples(&self, id: ExportId) -> Result<Vec<ExportItem>, StoreError> {
        self.call(move |connection, path| samples(Db::new(connection, path), id))
            .await
    }

    /// Messages that are not in the files, after the one with the number `after` (0 at first); with why, or `None` for one that was
    /// deleted meanwhile.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn export_failures(
        &self,
        id: ExportId,
        after: i64,
        limit: u32,
    ) -> Result<Vec<(ExportItem, Option<String>)>, StoreError> {
        self.call(move |connection, path| {
            let db = Db::new(connection, path);
            db.all(
                "SELECT id, message, folder, date, size, problem FROM export_items \
                 WHERE export_id = ?1 AND id > ?2 AND state IN ('gone', 'failed') ORDER BY id LIMIT ?3",
                params![id.raw(), after, limit],
                |row| Ok((read_item(row)?, row.get(5)?)),
            )?
            .into_iter()
            .map(|(row, problem)| Ok((item(db, row)?, problem)))
            .collect()
        })
        .await
    }

    /// The files of an export, in the order they were begun.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn export_files(&self, id: ExportId) -> Result<Vec<ExportFile>, StoreError> {
        self.call(move |connection, path| {
            let db = Db::new(connection, path);
            db.all(
                "SELECT id, folder, name, safe_bytes, is_whole FROM export_files WHERE export_id = ?1 ORDER BY id",
                [id.raw()],
                |row| {
                    Ok((
                        row.get(0)?,
                        FolderId::from_raw(row.get(1)?),
                        FileText::new(row.get(2)?),
                        unsigned(row.get(3)?),
                        row.get(4)?,
                    ))
                },
            )?
            .into_iter()
            .map(|(id, folder, name, safe_bytes, is_whole)| {
                Ok(ExportFile {
                    id,
                    folder: folder.ok_or_else(|| db.invalid("export_files", "folder"))?,
                    name,
                    safe_bytes,
                    is_whole,
                })
            })
            .collect()
        })
        .await
    }

    /// A file is begun: its name is on the disk before the file is, so that one left by a crash is known as ours. Its number.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn new_export_file(
        &self,
        id: ExportId,
        folder: FolderId,
        name: FileText,
    ) -> Result<i64, StoreError> {
        self.durable_step(move |db| {
            let last = db.count(
                "SELECT coalesce(max(id), 0) FROM export_files WHERE export_id = ?1",
                [id.raw()],
            );
            let number = i64::from(last?) + 1;
            db.run(
                "INSERT INTO export_files (export_id, id, folder, name) VALUES (?1, ?2, ?3, ?4)",
                params![id.raw(), number, folder.raw(), name.as_str()],
            )?;
            Ok(number)
        })
        .await
    }

    /// The file `file` is on the disk up to `safe_bytes`, and with it became of these messages what `outcomes` says; on the disk when
    /// it is answered. Only after the file itself was waited for.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`]. After one the file is cut back to what was safe before.
    pub async fn wrote_export(
        &self,
        id: ExportId,
        file: i64,
        safe_bytes: u64,
        is_whole: bool,
        outcomes: Vec<(i64, ExportOutcome)>,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| wrote(db, id, file, safe_bytes, is_whole, &outcomes))
            .await
    }

    /// The file `file` was taken away or changed by somebody before it was whole: the messages in it are saved again.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn redo_export_file(&self, id: ExportId, file: i64) -> Result<(), StoreError> {
        self.durable_step(move |db| redo(db, id, file)).await
    }
}
