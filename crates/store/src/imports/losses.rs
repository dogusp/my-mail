//! What could not come in as it was, for the list at the end. A row says what is missing and where; the words are the core's.

use my_mail_model::Timestamp;
use rusqlite::params;

use super::{FileText, ImportId, signed, time, unsigned};
use crate::db::Db;
use crate::{Store, StoreError};

/// So many losses of an import are kept one by one. The others are only counted.
pub const MAX_LOSSES: u32 = 100_000;

/// Something to add to the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LossToAdd {
    /// The message, when it is about one that is known.
    pub item: Option<i64>,
    /// The source's number of the folder.
    pub folder: Option<u32>,
    /// The date of the message.
    pub date: Option<Timestamp>,
    /// What is missing, as a word of the core's.
    pub what: String,
    /// The name of it: a file, a label.
    pub name: Option<FileText>,
    /// How many; `None` when nobody knows.
    pub count: Option<u64>,
    /// Their size, when it is known.
    pub size: Option<u64>,
    /// Whether something is missing. Otherwise it was only noticed, and stands at the end of the list.
    pub is_loss: bool,
    /// The event or contact it is about.
    pub about: Option<LossAbout>,
}

/// The event or contact a loss is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LossAbout {
    /// Its number in the import, when it is one that is known.
    pub thing: Option<i64>,
    /// The source's number of its calendar or address book.
    pub shelf: u32,
    /// The title of the event, or the name of the contact.
    pub title: Option<FileText>,
}

/// A row of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportLoss {
    /// Its number: the next page begins after the last one.
    pub id: i64,
    /// What it says.
    pub loss: LossToAdd,
}

/// Adds rows, or counts them when the list is full; those that are not `is_new` were counted before.
pub(super) fn add(
    db: Db<'_>,
    id: ImportId,
    losses: &[LossToAdd],
    is_new: bool,
) -> Result<(), StoreError> {
    add_up_to(db, id, losses, is_new, MAX_LOSSES)
}

fn add_up_to(
    db: Db<'_>,
    id: ImportId,
    losses: &[LossToAdd],
    is_new: bool,
    limit: u32,
) -> Result<(), StoreError> {
    if losses.is_empty() {
        return Ok(());
    }
    let last = db
        .first(
            "SELECT max(id) FROM import_losses WHERE import_id = ?1",
            [id.0],
            |row| row.get::<_, Option<i64>>(0),
        )?
        .flatten()
        .unwrap_or(0);
    let mut more = 0_i64;
    for (number, loss) in (last + 1..).zip(losses) {
        if number > i64::from(limit) {
            more += 1;
            continue;
        }
        db.run(
            "INSERT INTO import_losses (import_id, id, item, folder, date, what, name, count, size, is_loss, thing, shelf, title) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                id.0,
                number,
                loss.item,
                loss.folder,
                loss.date.map(Timestamp::unix_millis),
                loss.what,
                loss.name.as_ref().map(FileText::as_str),
                loss.count.map(signed),
                loss.size.map(signed),
                loss.is_loss,
                loss.about.as_ref().and_then(|about| about.thing),
                loss.about.as_ref().map(|about| about.shelf),
                loss.about.as_ref().and_then(|about| about.title.as_ref()).map(FileText::as_str),
            ],
        )?;
    }
    if is_new && more > 0 {
        add_to_number(db, id, more)?;
    }
    Ok(())
}

fn add_to_number(db: Db<'_>, id: ImportId, more: i64) -> Result<(), StoreError> {
    db.run(
        "UPDATE imports SET more_losses = max(0, more_losses + ?2) WHERE id = ?1",
        [id.0, more],
    )?;
    Ok(())
}

/// The message is read again, or was there: what was missing in it is not what comes in.
pub(super) fn forget(db: Db<'_>, id: ImportId, item: i64) -> Result<(), StoreError> {
    db.run(
        "DELETE FROM import_losses INDEXED BY import_losses_of_item WHERE import_id = ?1 AND item = ?2",
        [id.0, item],
    )?;
    Ok(())
}

/// The same for an event or a contact.
pub(super) fn forget_thing(db: Db<'_>, id: ImportId, thing: i64) -> Result<(), StoreError> {
    db.run(
        "DELETE FROM import_losses INDEXED BY import_losses_of_thing WHERE import_id = ?1 AND thing = ?2",
        [id.0, thing],
    )?;
    Ok(())
}

/// The message itself is what is missing. What the reader could not get of it says nothing more.
pub(super) fn add_failure(
    db: Db<'_>,
    id: ImportId,
    item: i64,
    problem: &str,
) -> Result<(), StoreError> {
    forget(db, id, item)?;
    let loss = db.first(
        "SELECT folder, coalesce(put_date, date), size FROM import_items WHERE import_id = ?1 AND id = ?2",
        [id.0, item],
        |row| {
            Ok(LossToAdd {
                item: Some(item),
                folder: Some(row.get(0)?),
                date: time(row.get(1)?),
                what: problem.to_owned(),
                name: None,
                count: Some(1),
                size: Some(unsigned(row.get(2)?)),
                is_loss: true,
                about: None,
            })
        },
    )?;
    add(db, id, loss.as_slice(), true)
}

/// Why a message is not in for certain.
pub(super) fn failure_of(
    db: Db<'_>,
    id: ImportId,
    item: i64,
) -> Result<Option<String>, StoreError> {
    db.first(
        "SELECT what FROM import_losses INDEXED BY import_losses_of_item WHERE import_id = ?1 AND item = ?2 ORDER BY id",
        [id.0, item],
        |row| row.get(0),
    )
}

/// The message is tried again after all.
pub(super) fn forget_failure(db: Db<'_>, id: ImportId, item: i64) -> Result<(), StoreError> {
    let deleted = db.run(
        "DELETE FROM import_losses INDEXED BY import_losses_of_item WHERE import_id = ?1 AND item = ?2",
        [id.0, item],
    )?;
    if deleted == 0 {
        add_to_number(db, id, -1)?;
    }
    Ok(())
}

fn page(db: Db<'_>, id: ImportId, after: i64, limit: u32) -> Result<Vec<ImportLoss>, StoreError> {
    db.all(
        "SELECT id, item, folder, date, what, name, count, size, is_loss, thing, shelf, title FROM import_losses \
         WHERE import_id = ?1 AND id > ?2 ORDER BY id LIMIT ?3",
        params![id.0, after, limit],
        |row| {
            Ok(ImportLoss {
                id: row.get(0)?,
                loss: LossToAdd {
                    item: row.get(1)?,
                    folder: row.get(2)?,
                    date: time(row.get(3)?),
                    what: row.get(4)?,
                    name: row.get::<_, Option<String>>(5)?.map(FileText::new),
                    count: row.get::<_, Option<i64>>(6)?.map(unsigned),
                    size: row.get::<_, Option<i64>>(7)?.map(unsigned),
                    is_loss: row.get(8)?,
                    about: row.get::<_, Option<u32>>(10)?.map(|shelf| {
                        Ok::<_, rusqlite::Error>(LossAbout {
                            thing: row.get(9)?,
                            shelf,
                            title: row.get::<_, Option<String>>(11)?.map(FileText::new),
                        })
                    }).transpose()?,
                },
            })
        },
    )
}

/// How many losses there are: those in the list, and those there was no room for.
fn number(db: Db<'_>, id: ImportId) -> Result<(u64, u64), StoreError> {
    let number = db.first(
        "SELECT (SELECT count(*) FROM import_losses WHERE import_id = i.id AND is_loss = 1), more_losses FROM imports AS i WHERE i.id = ?1",
        [id.0],
        |row| Ok((unsigned(row.get(0)?), unsigned(row.get(1)?))),
    )?;
    Ok(number.unwrap_or_default())
}

impl Store {
    /// Adds to the list of what is missing: what the source as a whole lost, or what the server did not keep of a message.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn add_import_losses(
        &self,
        id: ImportId,
        losses: Vec<LossToAdd>,
    ) -> Result<(), StoreError> {
        self.step(move |db| add(db, id, &losses, true)).await
    }

    /// The next losses, after the one with the number `after` (0 at first).
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn import_losses(
        &self,
        id: ImportId,
        after: i64,
        limit: u32,
    ) -> Result<Vec<ImportLoss>, StoreError> {
        self.call(move |connection, path| page(Db::new(connection, path), id, after, limit))
            .await
    }

    /// How many losses in the list have each of these words, in their order.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn import_losses_with(
        &self,
        id: ImportId,
        words: Vec<String>,
    ) -> Result<Vec<u64>, StoreError> {
        self.call(move |connection, path| {
            let db = Db::new(connection, path);
            let count = |word| {
                let count: Option<i64> = db.first(
                    "SELECT count(*) FROM import_losses WHERE import_id = ?1 AND what = ?2",
                    params![id.0, word],
                    |row| row.get(0),
                )?;
                Ok(unsigned(count.unwrap_or_default()))
            };
            words.into_iter().map(count).collect()
        })
        .await
    }

    /// How many losses are in the list, and how many more there were than it holds.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn import_loss_numbers(&self, id: ImportId) -> Result<(u64, u64), StoreError> {
        self.call(move |connection, path| number(Db::new(connection, path), id))
            .await
    }
}

#[cfg(test)]
pub(super) fn add_with_room_for(
    db: Db<'_>,
    id: ImportId,
    losses: &[LossToAdd],
    limit: u32,
) -> Result<(), StoreError> {
    add_up_to(db, id, losses, true, limit)
}
