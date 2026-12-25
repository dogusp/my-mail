//! The messages of an import: each comes from `waiting` through `asked` to its one outcome.

use std::fmt;

use my_mail_model::{AccountId, InternetId, Timestamp};
use rusqlite::{Row, params};

use super::losses::{self, LossToAdd};
use super::things::UNSURE;
use super::{ImportId, ImportState, one, signed, time, unsigned};
use crate::db::Db;
use crate::{Store, StoreError};

const TABLE: &str = "import_items";

const HOUR_MILLIS: i64 = 60 * 60 * 1000;

/// The hours that count towards a day at a provider, the one that is only partly over with them.
const DAY: i64 = 25;

/// A message the first look found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemToAdd {
    /// The source's number of its folder.
    pub folder: u32,
    /// In which file of the source it is.
    pub file: u32,
    /// Where in it, in the source's own terms.
    pub at: u64,
    /// Its date, as far as the look knows it.
    pub date: Option<Timestamp>,
    /// Its size, about.
    pub size: u64,
}

/// A message that waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImportItem {
    /// Its number in the import.
    pub id: i64,
    /// Where it is.
    pub place: ItemToAdd,
    /// How often it was sent, but for the times its account was in the way.
    pub tries: u32,
}

/// What is sent, as it is known once the message was read from its file.
#[derive(Clone, PartialEq, Eq)]
pub struct ImportPut {
    /// Its `Message-ID`, or the one that was made for it.
    pub message_id: InternetId,
    /// The SHA-256 of all its bytes.
    pub sha256: [u8; 32],
    /// The date it is given at the server; `None` when it has none.
    pub date: Option<Timestamp>,
    /// How many bytes it has.
    pub size: u64,
    /// Whether it is to have a flag.
    pub is_flagged: bool,
    /// Whether it was answered.
    pub is_answered: bool,
    /// The labels it is to have beside its folder.
    pub labels: Vec<String>,
}

impl fmt::Debug for ImportPut {
    /// Redacted: a hash tells whether somebody has a certain message.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ImportPut")
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

/// Whether a message may be sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskedImport {
    /// It is `asked` on the disk. It is sent now.
    Go,
    /// One like it is in its folder. That is its outcome.
    Already,
    /// One with the same bytes is on its way into the same folder: ask again when that one has its outcome.
    Later,
    /// One with the same bytes may be in its folder, and nobody can say: this one could be there twice, so it is not sent either. That is its
    /// outcome, until the other one is found.
    Unsure,
    /// Nothing may begin: the import does not run, its account is being removed, its folder is not ready, or the message does not
    /// wait. Nothing was changed.
    NotNow,
}

/// What became of a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportOutcome {
    /// It is in: the server's own answer to it said so, and under which id, if it did. Only from `asked`.
    There(Option<String>),
    /// It is in, found by a look, under this id if only one was found. Whose it is that says not: it is never taken out again. Only from
    /// `asked`.
    Found(Option<String>),
    /// It is certainly not there, and waits again. Only from `asked`.
    Again,
    /// The same, for a reason that was the account's and not the message's: it does not count as a try. Only from `asked`.
    Held,
    /// Nobody knows; it is looked for then. Only from `asked`.
    LookAt {
        /// When.
        at: Timestamp,
        /// Whether it was just looked for in vain.
        was_looked_for: bool,
    },
    /// It does not come in; the word of the core's for why goes into the list.
    Failed(String),
    /// It may be in, and nobody can say for certain: never sent again, never taken out, and named in the list. Only from `asked`.
    Unsure(String),
}

/// A message that may be at the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemToLookFor {
    /// The message.
    pub item: ImportItem,
    /// What was sent.
    pub put: ImportPut,
    /// How often it was looked for in vain.
    pub looks: u32,
}

/// A message that came in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemInAccount {
    /// Its number in the import.
    pub id: i64,
    /// The source's number of its folder.
    pub folder: u32,
    /// What was sent.
    pub put: ImportPut,
    /// Its id at the server, given by the server's answer or found.
    pub remote_id: Option<String>,
    /// Whether an answer to it never came: another copy of it can be there, now or later, and nobody can say whose it is.
    pub is_in_doubt: bool,
    /// How often it was sent, but for the times its account was in the way.
    pub tries: u32,
    /// Whether it is told as not certain.
    pub is_unsure: bool,
}

/// A message that is about to be sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportToAsk {
    /// Its number in the import.
    pub item: i64,
    /// What will be sent.
    pub put: ImportPut,
    /// What the reader could not get of it.
    pub lost: Vec<LossToAdd>,
    /// The server was asked, and the very same message is in the folder: another import brought it there.
    pub is_there: bool,
}

/// How a message is at the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportLook {
    /// It is there, under this id. Without one (of several, or not described), or with another than the server's answer named, it was only
    /// found, and is never taken out again.
    There(Option<String>),
    /// It is not there, whatever the server said before; the word of the core's for it goes into the list.
    Vanished(String),
    /// Nobody can say; the word for it.
    Unsure(String),
}

/// What came of taking a message out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemovedItem {
    /// Its number in the import.
    pub id: i64,
    /// What became of it.
    pub end: RemovedAs,
}

/// What became of a message that was to be taken out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemovedAs {
    /// It is gone.
    Gone,
    /// It stays, as the user has moved it to another folder.
    Moved,
    /// It stays, as the user has done something with it since: it is theirs. It counts as [`changed`](super::ImportResult::changed).
    Changed,
    /// It stays, as nobody can say that it is the one the server named. It counts as [`unnamed`](super::ImportResult::unnamed).
    Unsure,
}

/// How many messages of a folder are where, and their bytes in the source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ImportSums {
    /// Wait.
    pub waiting: u64,
    /// Are on their way, or nobody knows.
    pub asked: u64,
    /// Came in, and are there as far as we know.
    pub there: u64,
    /// Were there.
    pub already: u64,
    /// Do not come in.
    pub failed: u64,
    /// May be in.
    pub unsure: u64,
    /// Were taken out again.
    pub removed: u64,
    /// Of those that are there: only found, never named by the server's own answer ([`ImportResult::unnamed`](super::ImportResult::unnamed)).
    pub unnamed: u64,
    /// Of those that are there: the user has done something with them ([`ImportResult::changed`](super::ImportResult::changed)).
    pub changed: u64,
    /// The bytes of those that have an outcome.
    pub done_bytes: u64,
    /// The bytes of those that have none.
    pub open_bytes: u64,
}

impl ImportSums {
    /// All of them.
    #[must_use]
    pub const fn all(&self) -> u64 {
        self.waiting
            + self.asked
            + self.there
            + self.already
            + self.failed
            + self.unsure
            + self.removed
    }

    /// Both together.
    #[must_use]
    pub const fn and(self, other: Self) -> Self {
        Self {
            waiting: self.waiting + other.waiting,
            asked: self.asked + other.asked,
            there: self.there + other.there,
            already: self.already + other.already,
            failed: self.failed + other.failed,
            unsure: self.unsure + other.unsure,
            removed: self.removed + other.removed,
            unnamed: self.unnamed + other.unnamed,
            changed: self.changed + other.changed,
            done_bytes: self.done_bytes.saturating_add(other.done_bytes),
            open_bytes: self.open_bytes.saturating_add(other.open_bytes),
        }
    }
}

fn add(db: Db<'_>, id: ImportId, items: &[ItemToAdd]) -> Result<bool, StoreError> {
    if one(db, id)?.is_none_or(|import| import.state != ImportState::New) {
        return Ok(false);
    }
    let last: Option<i64> = db.first(
        "SELECT max(id) FROM import_items WHERE import_id = ?1",
        [id.0],
        |row| Ok(row.get::<_, Option<i64>>(0)?.unwrap_or(0)),
    )?;
    for (number, item) in (last.unwrap_or(0) + 1..).zip(items) {
        db.run(
            "INSERT INTO import_items (import_id, id, folder, file, at, date, size) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                id.0,
                number,
                item.folder,
                item.file,
                item.at.cast_signed(),
                item.date.map(Timestamp::unix_millis),
                signed(item.size),
            ],
        )?;
    }
    Ok(true)
}

/// `id, folder, file, at, date, size, tries - holds` from column 0 on.
fn read_item(row: &Row<'_>) -> rusqlite::Result<ImportItem> {
    Ok(ImportItem {
        id: row.get(0)?,
        place: ItemToAdd {
            folder: row.get(1)?,
            file: row.get(2)?,
            at: row.get::<_, i64>(3)?.cast_unsigned(),
            date: time(row.get(4)?),
            size: unsigned(row.get(5)?),
        },
        tries: row.get(6)?,
    })
}

fn waiting(
    db: Db<'_>,
    id: ImportId,
    after: i64,
    limit: u32,
) -> Result<Vec<ImportItem>, StoreError> {
    db.all(
        "SELECT id, folder, file, at, date, size, tries - holds FROM import_items INDEXED BY import_items_waiting \
         WHERE import_id = ?1 AND state = 'waiting' AND id > ?2 ORDER BY id LIMIT ?3",
        params![id.0, after, limit],
        read_item,
    )
}

/// The account of an import that runs now, when `item` waits in it and its folder is ready; with the item's folder.
fn may_begin(
    db: Db<'_>,
    id: ImportId,
    item: i64,
) -> Result<Option<(String, u32, u32)>, StoreError> {
    db.first(
        "SELECT a.id, t.folder, t.tries FROM imports AS i JOIN accounts AS a ON a.id = i.account_id AND a.removal_pending = 0 \
         JOIN import_items AS t ON t.import_id = i.id AND t.id = ?2 AND t.state = 'waiting' \
         JOIN import_folders AS f ON f.import_id = i.id AND f.folder = t.folder AND f.is_wanted = 1 AND f.state = 'there' \
         AND f.is_compared = 1 \
         WHERE i.id = ?1 AND i.state = 'running'",
        [id.0, item],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )
}

/// The folders of an import that are the one with the number `?2` at the server: two of a file can go into one. One that is gone is none of
/// them, though a new one can have its id.
const SAME_PLACE: &str = "folder IN (SELECT ?2 UNION SELECT b.folder FROM import_folders AS a JOIN import_folders AS b \
     ON b.import_id = a.import_id AND b.server_id = a.server_id AND b.is_gone = 0 WHERE a.import_id = ?1 AND a.folder = ?2 AND a.is_gone = 0)";

/// Something is known of a message whose answer never came: it holds for those like it, too, that were not sent because of it. They are in
/// with it, or not certain for the same `problem`. They have no `doubt`, as they never went out.
fn settle_twins(
    db: Db<'_>,
    id: ImportId,
    first: i64,
    problem: Option<&str>,
) -> Result<(), StoreError> {
    let own: Option<(u32, Option<[u8; 32]>)> = db.first(
        "SELECT folder, sha256 FROM import_items WHERE import_id = ?1 AND id = ?2",
        [id.0, first],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let Some((folder, Some(sha256))) = own else {
        return Ok(());
    };
    let twins: Vec<i64> = db.all(
        &format!(
            "SELECT id FROM import_items INDEXED BY import_items_unsure \
             WHERE import_id = ?1 AND {SAME_PLACE} AND sha256 = ?3 AND state = 'unsure' AND doubt = 0 AND id <> ?4"
        ),
        params![id.0, folder, sha256, first],
        |row| row.get(0),
    )?;
    for twin in twins {
        losses::forget_failure(db, id, twin)?;
        if let Some(problem) = problem {
            losses::add_failure(db, id, twin, problem)?;
        } else {
            db.run(
                "UPDATE import_items SET state = 'already' WHERE import_id = ?1 AND id = ?2",
                [id.0, twin],
            )?;
        }
    }
    Ok(())
}

/// The second a message is of: servers keep no more.
fn second(date: Timestamp) -> i64 {
    date.unix_millis().div_euclid(1000)
}

fn ask(
    db: Db<'_>,
    id: ImportId,
    own: &ImportToAsk,
    now: Timestamp,
) -> Result<AskedImport, StoreError> {
    let ImportToAsk {
        item, put, lost, ..
    } = own;
    let item = *item;
    let Some((account, folder, tries)) = may_begin(db, id, item)? else {
        return Ok(AskedImport::NotNow);
    };
    let twin: Option<bool> = db.first(
        &format!(
            "SELECT max(state = 'there') FROM import_items INDEXED BY import_items_in \
             WHERE import_id = ?1 AND {SAME_PLACE} AND sha256 = ?3 AND state IN ('asked', 'there') HAVING count(*) > 0"
        ),
        params![id.0, folder, put.sha256],
        |row| row.get(0),
    )?;
    if twin == Some(false) {
        return Ok(AskedImport::Later);
    }
    let was_there = match put.date {
        Some(date) => db.exists(
            "SELECT 1 FROM import_there WHERE import_id = ?1 AND folder = ?2 AND message_id = ?3 AND second = ?4",
            params![id.0, folder, put.message_id.as_str(), second(date)],
        )?,
        None => false,
    };
    if twin == Some(true) || was_there || own.is_there {
        db.run(
            "UPDATE import_items SET state = 'already' WHERE import_id = ?1 AND id = ?2",
            [id.0, item],
        )?;
        losses::forget(db, id, item)?;
        return Ok(AskedImport::Already);
    }
    let first: Option<i64> = db.first(
        &format!(
            "SELECT id FROM import_items INDEXED BY import_items_unsure \
             WHERE import_id = ?1 AND {SAME_PLACE} AND sha256 = ?3 AND state = 'unsure' ORDER BY doubt DESC, id"
        ),
        params![id.0, folder, put.sha256],
        |row| row.get(0),
    )?;
    if let Some(first) = first {
        // It has no `doubt`: it never went out, and nothing is to be looked for.
        db.run(
            "UPDATE import_items SET state = 'unsure', message_id = ?3, sha256 = ?4, put_date = ?5, put_size = ?6 \
             WHERE import_id = ?1 AND id = ?2",
            params![
                id.0,
                item,
                put.message_id.as_str(),
                put.sha256,
                put.date.map(Timestamp::unix_millis),
                signed(put.size),
            ],
        )?;
        // It is uncertain for the same reason.
        let problem = losses::failure_of(db, id, first)?;
        losses::add_failure(db, id, item, problem.as_deref().unwrap_or(UNSURE))?;
        return Ok(AskedImport::Unsure);
    }
    db.run(
        "UPDATE import_items SET state = 'asked', tries = tries + 1, looks = 0, look_at = NULL, message_id = ?3, sha256 = ?4, \
         put_date = ?5, put_size = ?6, put_flagged = ?7, put_labels = ?8, put_answered = ?9, is_seen = 0 WHERE import_id = ?1 AND id = ?2",
        params![
            id.0,
            item,
            put.message_id.as_str(),
            put.sha256,
            put.date.map(Timestamp::unix_millis),
            signed(put.size),
            put.is_flagged,
            (!put.labels.is_empty()).then(|| serde_json::Value::from(put.labels.as_slice()).to_string()),
            put.is_answered,
        ],
    )?;
    // A message that is read again lacks the same again.
    losses::forget(db, id, item)?;
    losses::add(db, id, lost, tries == 0)?;
    count_bytes(db, &account, put.size, now)?;
    Ok(AskedImport::Go)
}

/// Counts what is sent now towards the day. Before it is sent: a provider counts what arrives, also when its answer does not.
fn count_bytes(db: Db<'_>, account: &str, bytes: u64, now: Timestamp) -> Result<(), StoreError> {
    let hour = now.unix_millis().div_euclid(HOUR_MILLIS);
    db.run(
        "INSERT INTO import_hours (account_id, hour, bytes) VALUES (?1, ?2, ?3) \
         ON CONFLICT DO UPDATE SET bytes = min(bytes, 9223372036854775807 - excluded.bytes) + excluded.bytes",
        params![account, hour, signed(bytes)],
    )?;
    db.run(
        "DELETE FROM import_hours WHERE account_id = ?1 AND hour <= ?2",
        params![account, hour - DAY],
    )?;
    Ok(())
}

fn settle(
    db: Db<'_>,
    id: ImportId,
    item: i64,
    outcome: &ImportOutcome,
) -> Result<bool, StoreError> {
    let changed = match outcome {
        ImportOutcome::There(remote) | ImportOutcome::Found(remote) => db.run(
            "UPDATE import_items SET state = 'there', look_at = NULL, remote_id = ?3, named = ?4 \
             WHERE import_id = ?1 AND id = ?2 AND state = 'asked'",
            params![
                id.0,
                item,
                remote,
                remote.is_some() && matches!(outcome, ImportOutcome::There(_))
            ],
        )?,
        ImportOutcome::Again => db.run(
            "UPDATE import_items SET state = 'waiting', look_at = NULL WHERE import_id = ?1 AND id = ?2 AND state = 'asked'",
            [id.0, item],
        )?,
        ImportOutcome::Held => db.run(
            "UPDATE import_items SET state = 'waiting', look_at = NULL, holds = holds + 1 \
             WHERE import_id = ?1 AND id = ?2 AND state = 'asked'",
            [id.0, item],
        )?,
        ImportOutcome::LookAt { at, was_looked_for } => db.run(
            "UPDATE import_items SET look_at = ?3, looks = looks + ?4, doubt = 2 WHERE import_id = ?1 AND id = ?2 AND state = 'asked'",
            params![id.0, item, at.unix_millis(), was_looked_for],
        )?,
        ImportOutcome::Failed(problem) => {
            let failed = db.run(
                "UPDATE import_items SET state = 'failed', look_at = NULL \
                 WHERE import_id = ?1 AND id = ?2 AND state IN ('waiting', 'asked')",
                [id.0, item],
            )?;
            if failed > 0 {
                losses::add_failure(db, id, item, problem)?;
            }
            failed
        }
        ImportOutcome::Unsure(problem) => {
            let unsure = db.run(
                "UPDATE import_items SET state = 'unsure', look_at = NULL WHERE import_id = ?1 AND id = ?2 AND state = 'asked'",
                [id.0, item],
            )?;
            if unsure > 0 {
                losses::add_failure(db, id, item, problem)?;
            }
            unsure
        }
    };
    Ok(changed > 0)
}

/// Takes back that messages failed: each is tried once more.
fn give_back(db: Db<'_>, id: ImportId, items: &[i64]) -> Result<(), StoreError> {
    for item in items {
        let back = db.run(
            "UPDATE import_items SET state = 'waiting', tries = min(tries, 1), holds = 0 WHERE import_id = ?1 AND id = ?2 AND state = 'failed'",
            [id.0, *item],
        )?;
        if back > 0 {
            losses::forget_failure(db, id, *item)?;
        }
    }
    Ok(())
}

/// The columns of [`read_put`].
const PUT: &str = "message_id, sha256, put_date, put_size, put_flagged, put_labels, put_answered";

/// A row's [`PUT`] from column `first` on; `None` when one my-mail writes is not one.
fn read_put(row: &Row<'_>, first: usize) -> rusqlite::Result<Option<ImportPut>> {
    let message_id = InternetId::new(&row.get::<_, String>(first)?);
    let (sha256, date, size) = (
        row.get(first + 1)?,
        time(row.get(first + 2)?),
        unsigned(row.get(first + 3)?),
    );
    let is_flagged = row.get(first + 4)?;
    let labels: Option<String> = row.get(first + 5)?;
    let is_answered = row.get(first + 6)?;
    let labels = labels.map_or_else(|| Some(Vec::new()), |text| serde_json::from_str(&text).ok());
    Ok(message_id
        .zip(labels)
        .map(|(message_id, labels)| ImportPut {
            message_id,
            sha256,
            date,
            size,
            is_flagged,
            is_answered,
            labels,
        }))
}

fn to_look_for(
    db: Db<'_>,
    id: ImportId,
    now: Timestamp,
    limit: u32,
) -> Result<Vec<ItemToLookFor>, StoreError> {
    db.all(
        &format!(
            "SELECT id, folder, file, at, date, size, tries - holds, looks, {PUT} \
             FROM import_items INDEXED BY import_items_asked \
             WHERE import_id = ?1 AND state = 'asked' AND look_at <= ?2 ORDER BY look_at, id LIMIT ?3"
        ),
        params![id.0, now.unix_millis(), limit],
        |row| Ok((read_item(row)?, read_put(row, 8)?, row.get(7)?)),
    )?
    .into_iter()
    .map(|(item, put, looks)| {
        let put = put.ok_or_else(|| db.invalid(TABLE, "message_id"))?;
        Ok(ItemToLookFor { item, put, looks })
    })
    .collect()
}

fn sums(db: Db<'_>, id: ImportId) -> Result<Vec<(u32, ImportSums)>, StoreError> {
    let rows = db.all(
        "SELECT folder, state, count(*), total(size), count(*) - sum(named), sum(is_changed) FROM import_items WHERE import_id = ?1 GROUP BY folder, state",
        [id.0],
        |row| {
            Ok((
                row.get(0)?,
                row.get::<_, String>(1)?,
                unsigned(row.get(2)?),
                row.get::<_, f64>(3)?,
                unsigned(row.get(4)?),
                unsigned(row.get(5)?),
            ))
        },
    )?;
    let mut folders: Vec<(u32, ImportSums)> = Vec::new();
    for (folder, state, count, bytes, unnamed, changed) in rows {
        if folders.last().is_none_or(|(last, _)| *last != folder) {
            folders.push((folder, ImportSums::default()));
        }
        let Some((_, sums)) = folders.last_mut() else {
            continue;
        };
        let bytes = to_bytes(bytes);
        let place = match state.as_str() {
            "waiting" => &mut sums.waiting,
            "asked" => &mut sums.asked,
            "already" => &mut sums.already,
            "failed" => &mut sums.failed,
            "unsure" => &mut sums.unsure,
            "removed" => &mut sums.removed,
            _ => &mut sums.there,
        };
        *place += count;
        if matches!(state.as_str(), "there" | "stays") {
            sums.unnamed += unnamed;
            sums.changed += changed;
        }
        if matches!(state.as_str(), "waiting" | "asked") {
            sums.open_bytes = sums.open_bytes.saturating_add(bytes);
        } else {
            sums.done_bytes = sums.done_bytes.saturating_add(bytes);
        }
    }
    Ok(folders)
}

/// A sum that cannot overflow, as `total` is a float: exact up to 2^53, eight million GB.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a sum of sizes is a whole number and never negative, and a float too large becomes the largest"
)]
fn to_bytes(total: f64) -> u64 {
    total as u64
}

fn compare(
    db: Db<'_>,
    id: ImportId,
    folder: u32,
    there: &[(InternetId, Timestamp)],
    is_first: bool,
    is_last: bool,
) -> Result<(), StoreError> {
    if is_first {
        db.run(
            "DELETE FROM import_there WHERE import_id = ?1 AND folder = ?2",
            params![id.0, folder],
        )?;
    }
    for (message_id, date) in there {
        db.run(
            "INSERT OR IGNORE INTO import_there (import_id, folder, message_id, second) VALUES (?1, ?2, ?3, ?4)",
            params![id.0, folder, message_id.as_str(), second(*date)],
        )?;
    }
    if is_last {
        db.run(
            "UPDATE import_folders SET is_compared = 1 WHERE import_id = ?1 AND folder = ?2 AND state = 'there'",
            params![id.0, folder],
        )?;
    }
    Ok(())
}

/// Messages of an import that were sent, while it stands like `states`, with a condition of their own.
fn in_account(
    db: Db<'_>,
    id: ImportId,
    after: i64,
    limit: u32,
    states: &str,
    only: &str,
) -> Result<Vec<ItemInAccount>, StoreError> {
    db.all(
        &format!(
            "SELECT id, folder, remote_id, doubt = 2, tries - holds, state = 'unsure', {PUT} FROM import_items WHERE import_id = ?1 AND id > ?2 \
             AND {only} AND EXISTS (SELECT 1 FROM imports AS i JOIN accounts AS a ON a.id = i.account_id AND a.removal_pending = 0 \
             WHERE i.id = ?1 AND i.state IN ({states})) ORDER BY id LIMIT ?3"
        ),
        params![id.0, after, limit],
        |row| {
            Ok((
                (
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ),
                read_put(row, 6)?,
            ))
        },
    )?
    .into_iter()
    .map(|((id, folder, remote_id, is_in_doubt, tries, is_unsure), put)| {
        Ok(ItemInAccount {
            id,
            folder,
            put: put.ok_or_else(|| db.invalid(TABLE, "message_id"))?,
            remote_id,
            is_in_doubt,
            tries,
            is_unsure,
        })
    })
    .collect()
}

/// The ids of others in the same folder of the server that have the same `Message-ID`, or every byte the same when its sum is given. Two
/// folders of a file, and two imports, can go into one.
fn others(
    db: Db<'_>,
    id: ImportId,
    item: i64,
    sha256: Option<[u8; 32]>,
) -> Result<Vec<String>, StoreError> {
    let alike = match sha256 {
        Some(_) => "other.sha256 = ?3",
        None => "other.message_id = own.message_id AND ?3 IS NULL",
    };
    db.all(
        &format!(
            "SELECT other.remote_id FROM import_items AS own \
             JOIN import_folders AS f ON f.import_id = own.import_id AND f.folder = own.folder \
             JOIN imports AS i ON i.id = own.import_id \
             JOIN imports AS oi ON oi.account_id = i.account_id \
             JOIN import_folders AS o ON o.import_id = oi.id AND o.server_id = f.server_id \
             JOIN import_items AS other INDEXED BY import_items_in ON other.import_id = o.import_id AND other.folder = o.folder \
             AND other.state IN ('asked', 'there') AND other.state = 'there' AND {alike} \
             AND (other.import_id, other.id) <> (own.import_id, own.id) AND other.remote_id IS NOT NULL \
             WHERE own.import_id = ?1 AND own.id = ?2"
        ),
        params![id.0, item, sha256],
        |row| row.get(0),
    )
}

/// The states in which nothing more is sent and the import is looked at for the last time.
const LAST: &str = "'checking', 'stopping'";

fn looked_for(
    db: Db<'_>,
    id: ImportId,
    items: &[(i64, ImportLook)],
    lost: &[LossToAdd],
) -> Result<(), StoreError> {
    for (item, look) in items {
        let (state, remote) = match look {
            ImportLook::There(remote) => ("there", remote.as_ref()),
            ImportLook::Vanished(_) => {
                db.run(
                    "UPDATE import_items SET is_seen = 1 WHERE import_id = ?1 AND id = ?2 AND state IN ('failed', 'unsure') AND doubt > 0",
                    [id.0, *item],
                )?;
                continue;
            }
            ImportLook::Unsure(_) => ("unsure", None),
        };
        let changed = db.run(
            "UPDATE import_items SET state = ?3, is_seen = 1, remote_id = CASE WHEN ?3 = 'there' THEN ?4 ELSE remote_id END, \
             named = named AND (?3 <> 'there' OR ?4 IS remote_id) \
             WHERE import_id = ?1 AND id = ?2 AND state IN ('failed', 'unsure') AND doubt > 0",
            params![id.0, item, state, remote],
        )?;
        if changed == 0 {
            continue;
        }
        losses::forget_failure(db, id, *item)?;
        if let ImportLook::Unsure(problem) = look {
            losses::add_failure(db, id, *item, problem)?;
        }
        for loss in lost.iter().filter(|loss| loss.item == Some(*item)) {
            losses::add(db, id, std::slice::from_ref(loss), true)?;
        }
        let problem = match look {
            ImportLook::Unsure(problem) => Some(problem.as_str()),
            _ => None,
        };
        settle_twins(db, id, *item, problem)?;
    }
    Ok(())
}

fn looked_at(
    db: Db<'_>,
    id: ImportId,
    items: &[(i64, ImportLook)],
    lost: &[LossToAdd],
) -> Result<(), StoreError> {
    for (item, look) in items {
        let (state, remote, problem) = match look {
            ImportLook::There(remote) => ("there", remote.as_ref(), None),
            ImportLook::Vanished(problem) => ("failed", None, Some(problem)),
            ImportLook::Unsure(problem) => ("unsure", None, Some(problem)),
        };
        let changed = db.run(
            "UPDATE import_items SET state = ?3, is_seen = 1, remote_id = coalesce(?4, remote_id), \
             named = named AND (?3 <> 'there' OR ?4 IS remote_id), \
             doubt = CASE WHEN ?3 = 'failed' THEN max(doubt, 1) ELSE doubt END \
             WHERE import_id = ?1 AND id = ?2 AND state = 'there' AND is_seen = 0",
            params![id.0, item, state, remote],
        )?;
        if changed == 0 {
            continue;
        }
        if let Some(problem) = problem {
            losses::add_failure(db, id, *item, problem)?;
        }
        for loss in lost.iter().filter(|loss| loss.item == Some(*item)) {
            losses::add(db, id, std::slice::from_ref(loss), true)?;
        }
    }
    Ok(())
}

impl Store {
    /// Adds messages the look found, in the order of the file; about a thousand at a time. `false` when the import is not looked
    /// at any more.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn add_import_items(
        &self,
        id: ImportId,
        items: Vec<ItemToAdd>,
    ) -> Result<bool, StoreError> {
        self.step(move |db| add(db, id, &items)).await
    }

    /// The next messages that wait, after the one with the number `after` (0 at first), in the order of the file.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn waiting_import_items(
        &self,
        id: ImportId,
        after: i64,
        limit: u32,
    ) -> Result<Vec<ImportItem>, StoreError> {
        self.call(move |connection, path| waiting(Db::new(connection, path), id, after, limit))
            .await
    }

    /// Asks which of these messages may be sent, and writes down that they are, on the disk when it is answered: only after
    /// [`AskedImport::Go`] a byte of one may go out. The answers come in the order of the questions.
    ///
    /// All of them together wait for the disk once, which is what takes long.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`]. After one the message must not be sent.
    pub async fn ask_import_items(
        &self,
        id: ImportId,
        items: Vec<ImportToAsk>,
        now: Timestamp,
    ) -> Result<Vec<AskedImport>, StoreError> {
        self.durable_step(move |db| {
            let items = items.iter();
            items.map(|own| ask(db, id, own, now)).collect()
        })
        .await
    }

    /// Writes down what became of a message. An answer that comes late counts too, however the import stands by then. `false` when
    /// the message has its outcome already.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`]. After one the message is still `asked`, and is looked for.
    pub async fn settle_import_item(
        &self,
        id: ImportId,
        item: i64,
        outcome: ImportOutcome,
    ) -> Result<bool, StoreError> {
        self.step(move |db| settle(db, id, item, &outcome)).await
    }

    /// Takes back that these messages failed: it was the server, not the messages. Each is tried once more.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn give_back_import_items(
        &self,
        id: ImportId,
        items: Vec<i64>,
    ) -> Result<(), StoreError> {
        self.step(move |db| give_back(db, id, &items)).await
    }

    /// A run begins, and none is under way: what an earlier one left on its way is looked for at once.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn begin_import_run(&self, id: ImportId, now: Timestamp) -> Result<(), StoreError> {
        self.step(move |db| {
            db.run(
                "UPDATE import_items INDEXED BY import_items_asked SET look_at = ?2, doubt = 2 \
                 WHERE import_id = ?1 AND state = 'asked' AND look_at IS NULL",
                [id.0, now.unix_millis()],
            )?;
            Ok(())
        })
        .await
    }

    /// Messages whose answer never came and that are to be looked for by `now`.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn import_items_to_look_for(
        &self,
        id: ImportId,
        now: Timestamp,
        limit: u32,
    ) -> Result<Vec<ItemToLookFor>, StoreError> {
        self.call(move |connection, path| to_look_for(Db::new(connection, path), id, now, limit))
            .await
    }

    /// When the next message is to be looked for.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn next_import_look(&self, id: ImportId) -> Result<Option<Timestamp>, StoreError> {
        self.call(move |connection, path| {
            let next = Db::new(connection, path).first(
                "SELECT min(look_at) FROM import_items INDEXED BY import_items_asked WHERE import_id = ?1 AND state = 'asked' \
                 AND look_at IS NOT NULL",
                [id.0],
                |row| row.get(0),
            )?;
            Ok(time(next.flatten()))
        })
        .await
    }

    /// How many messages of each folder are where. Counts all rows, beside the store's thread: for the start and the end of a run.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn import_sums(&self, id: ImportId) -> Result<Vec<(u32, ImportSums)>, StoreError> {
        self.reader()
            .read(move |connection, path| sums(Db::new(connection, path), id))
            .await
    }

    /// What is in a folder that was there before the import: the numbers and dates of its messages, in pieces. Until the last piece
    /// no message goes into it; when my-mail ends in between, it begins with the first again.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn compare_import_folder(
        &self,
        id: ImportId,
        folder: u32,
        there: Vec<(InternetId, Timestamp)>,
        is_first: bool,
        is_last: bool,
    ) -> Result<(), StoreError> {
        self.step(move |db| compare(db, id, folder, &there, is_first, is_last))
            .await
    }

    /// How many bytes were sent to an account in each hour (since 1970) of the last day, for all its imports.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn import_hours(&self, account: AccountId) -> Result<Vec<(i64, u64)>, StoreError> {
        self.call(move |connection, path| {
            Db::new(connection, path).all(
                "SELECT hour, bytes FROM import_hours WHERE account_id = ?1 ORDER BY hour",
                [account.to_string()],
                |row| Ok((row.get(0)?, unsigned(row.get(1)?))),
            )
        })
        .await
    }

    /// The next messages to take out again, after the one with the number `after`; none unless the import is
    /// [`Removing`](ImportState::Removing) and its account is here to stay. **Only those the server's own answer named**: what was only
    /// found can be the user's, and stays.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn import_items_to_remove(
        &self,
        id: ImportId,
        after: i64,
        limit: u32,
    ) -> Result<Vec<ItemInAccount>, StoreError> {
        self.call(move |connection, path| {
            let db = Db::new(connection, path);
            in_account(
                db,
                id,
                after,
                limit,
                "'removing'",
                "state = 'there' AND named",
            )
        })
        .await
    }

    /// The next messages the server took and nobody has looked at since, after the one with the number `after`.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn import_items_to_look_at(
        &self,
        id: ImportId,
        after: i64,
        limit: u32,
    ) -> Result<Vec<ItemInAccount>, StoreError> {
        self.call(move |connection, path| {
            let db = Db::new(connection, path);
            let states = "'running', 'checking', 'stopping'";
            in_account(
                db,
                id,
                after,
                limit,
                states,
                "state = 'there' AND is_seen = 0",
            )
        })
        .await
    }

    /// The next messages that came in after an answer of theirs never came, after the one with the number `after`: each may be there more
    /// than once. One that was only refused before, or held up by a full mailbox, is not among them.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn import_items_in_doubt(
        &self,
        id: ImportId,
        after: i64,
        limit: u32,
    ) -> Result<Vec<ItemInAccount>, StoreError> {
        self.call(move |connection, path| {
            let db = Db::new(connection, path);
            in_account(db, id, after, limit, LAST, "state = 'there' AND doubt = 2")
        })
        .await
    }

    /// The next messages that did not come in as far as we know (missing or not certain), and that the server may have all the same, after the one with the number
    /// `after`: an answer never came, or it took one and did not show it. What was put is what is looked for.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn missing_import_items(
        &self,
        id: ImportId,
        after: i64,
        limit: u32,
    ) -> Result<Vec<ItemInAccount>, StoreError> {
        self.call(move |connection, path| {
            let db = Db::new(connection, path);
            in_account(
                db,
                id,
                after,
                limit,
                LAST,
                "state IN ('failed', 'unsure') AND doubt > 0",
            )
        })
        .await
    }

    /// Writes down what came of looking for [`missing_import_items`](Self::missing_import_items): one that is there is in, with what is
    /// missing in it (`lost`), and is not told as missing any more. For one that is still not there nothing changes.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn looked_for_missing_import_items(
        &self,
        id: ImportId,
        items: Vec<(i64, ImportLook)>,
        lost: Vec<LossToAdd>,
    ) -> Result<(), StoreError> {
        self.step(move |db| looked_for(db, id, &items, &lost)).await
    }

    /// Nobody could look for the messages that may have come in after all: whether they did is not known, and the core's word for that
    /// (`problem`) goes into the list in place of the one that says they are missing. Those that were looked for stay as they are. One whose
    /// answer never came is as uncertain, and nobody looks for it any more.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn missing_import_items_are_unsure(
        &self,
        id: ImportId,
        problem: String,
    ) -> Result<(), StoreError> {
        self.step(move |db| {
            let open: Vec<i64> = db.all(
                "SELECT id FROM import_items INDEXED BY import_items_asked WHERE import_id = ?1 AND state = 'asked'",
                [id.0],
                |row| row.get(0),
            )?;
            for item in open {
                // It went out, or may have.
                db.run(
                    "UPDATE import_items SET doubt = 2 WHERE import_id = ?1 AND id = ?2",
                    [id.0, item],
                )?;
                settle(db, id, item, &ImportOutcome::Unsure(problem.clone()))?;
            }
            let items: Vec<i64> = db.all(
                "SELECT id FROM import_items WHERE import_id = ?1 AND state = 'failed' AND doubt > 0 AND is_seen = 0",
                [id.0],
                |row| row.get(0),
            )?;
            let unsure = |item| (item, ImportLook::Unsure(problem.clone()));
            looked_for(db, id, &items.into_iter().map(unsure).collect::<Vec<_>>(), &[])
        })
        .await
    }

    /// The folder is gone at the server: whatever came into it is looked at again.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn look_at_import_folder_again(
        &self,
        id: ImportId,
        folder: u32,
    ) -> Result<(), StoreError> {
        self.step(move |db| {
            db.run(
                "UPDATE import_items SET is_seen = 0 WHERE import_id = ?1 AND folder = ?2 AND state = 'there'",
                params![id.0, folder],
            )?;
            Ok(())
        })
        .await
    }

    /// Writes down how messages are at the server, each once, with what is missing in them (`lost`, by [`LossToAdd::item`]).
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn looked_at_import_items(
        &self,
        id: ImportId,
        items: Vec<(i64, ImportLook)>,
        lost: Vec<LossToAdd>,
    ) -> Result<(), StoreError> {
        self.step(move |db| looked_at(db, id, &items, &lost)).await
    }

    /// The ids at the server of other messages that came in with the same `Message-ID` into the same folder there, with any import of the
    /// account: none of them is this one.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn import_namesakes(
        &self,
        id: ImportId,
        item: i64,
    ) -> Result<Vec<String>, StoreError> {
        self.reader()
            .read(move |connection, path| others(Db::new(connection, path), id, item, None))
            .await
    }

    /// As [`import_namesakes`](Self::import_namesakes), only those of which every byte is the same: `sha256` is its sum, as the message
    /// may not have been sent yet.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn import_twins(
        &self,
        id: ImportId,
        item: i64,
        sha256: [u8; 32],
    ) -> Result<Vec<String>, StoreError> {
        self.reader()
            .read(move |connection, path| others(Db::new(connection, path), id, item, Some(sha256)))
            .await
    }

    /// Writes down what came of taking messages out. Lost in a power cut, they are asked for again and found gone.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn removed_import_items(
        &self,
        id: ImportId,
        items: Vec<RemovedItem>,
    ) -> Result<(), StoreError> {
        self.step(move |db| {
            for item in &items {
                db.run(
                    "UPDATE import_items SET state = CASE WHEN ?3 THEN 'removed' ELSE 'stays' END, named = named AND NOT ?4, is_changed = ?5 \
                     WHERE import_id = ?1 AND id = ?2 AND state = 'there'",
                    params![
                        id.0,
                        item.id,
                        item.end == RemovedAs::Gone,
                        item.end == RemovedAs::Unsure,
                        item.end == RemovedAs::Changed
                    ],
                )?;
            }
            Ok(())
        })
        .await
    }
}
