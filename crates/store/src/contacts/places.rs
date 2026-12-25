//! The address books: what the server says of them, and what becomes of one that is gone.

use my_mail_model::{AccountId, ContactPlaceId, ContactPlaceRecord, Timestamp};
use rusqlite::params;

use super::outcomes::place_is_gone;
use super::{PIECE, rows, shown};
use crate::db::Db;
use crate::{Store, StoreError, folders};

/// An address book, or a folder of contacts. `Debug` does not show its name.
#[derive(Clone, PartialEq, Eq)]
pub struct ContactPlace {
    /// Its number here.
    pub id: ContactPlaceId,
    /// The account.
    pub account: AccountId,
    /// What the server says of it.
    pub record: ContactPlaceRecord,
    /// Where the next round of changes begins; `None` for a reading from the start.
    pub cursor: Option<String>,
    /// When it was last read to its end; `None` while it never was.
    pub synced_at: Option<Timestamp>,
}

impl std::fmt::Debug for ContactPlace {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ContactPlace")
            .field("id", &self.id)
            .field("record", &self.record)
            .field("synced_at", &self.synced_at)
            .finish_non_exhaustive()
    }
}

impl Store {
    /// Stores the address books of an account as the server lists them. When some could not be read (`unreadable`), one that is
    /// missing is not known to be gone and stays.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn put_contact_places(
        &self,
        account: AccountId,
        places: Vec<ContactPlaceRecord>,
        unreadable: usize,
        now: Timestamp,
    ) -> Result<(), StoreError> {
        self.step(move |db| put(db, account, &places, unreadable, now))
            .await
    }

    /// The address books of every account, in the order of their accounts and lists.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn contact_places(&self) -> Result<Vec<ContactPlace>, StoreError> {
        self.views()
            .read(|connection, path| all(Db::new(connection, path)))
            .await
    }

    /// The server says that an address book is not there any more. What waits in it ends as failed, and is shown until the user
    /// lets it go; what was asked already keeps until it has its outcome.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn contact_place_is_gone(
        &self,
        place: ContactPlaceId,
        now: Timestamp,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| gone(db, &[place.raw()], now))
            .await
    }

    /// Deletes some of what is left of address books that are nobody's any more; whether more is left. It is a part of
    /// [`Store::index_waiting`], as with calendars.
    pub(crate) async fn drop_left_places(&self) -> Result<bool, StoreError> {
        let is_left = self
            .call(|connection, path| Ok(first_left(Db::new(connection, path))?.is_some()))
            .await?;
        if is_left {
            self.step(drop_some).await
        } else {
            Ok(false)
        }
    }
}

fn put(
    db: Db<'_>,
    account: AccountId,
    places: &[ContactPlaceRecord],
    unreadable: usize,
    now: Timestamp,
) -> Result<(), StoreError> {
    folders::require_account(db.connection, db.path, account)?;
    let account = account.to_string();
    let mut named = Vec::new();
    let mut back = Vec::new();
    for (position, record) in (0_i64..).zip(places) {
        let text = record
            .to_stored()
            .map_err(|_| db.invalid("contact_places", "record"))?;
        let before: Option<Option<i64>> = db.first(
            "SELECT gone_since FROM contact_places WHERE account_id = ?1 AND remote_id = ?2",
            [&account, record.id.as_str()],
            |row| row.get(0),
        )?;
        let id: Option<i64> = db.first(
            "INSERT INTO contact_places (account_id, remote_id, record, position) VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT (account_id, remote_id) DO UPDATE SET record = excluded.record, position = excluded.position, \
             gone_since = NULL RETURNING id",
            params![account, record.id.as_str(), text, position],
            |row| row.get(0),
        )?;
        let id = id.ok_or_else(|| db.invalid("contact_places", "id"))?;
        named.push(id);
        if before.flatten().is_some() {
            back.push(id);
        }
    }
    shown::look_again(db, &back)?;
    if unreadable > 0 {
        return Ok(());
    }
    let there: Vec<i64> = db.all(
        "SELECT id FROM contact_places WHERE account_id = ?1 AND gone_since IS NULL",
        [&account],
        |row| row.get(0),
    )?;
    let missing: Vec<_> = there.into_iter().filter(|id| !named.contains(id)).collect();
    gone(db, &missing, now)
}

fn all(db: Db<'_>) -> Result<Vec<ContactPlace>, StoreError> {
    type Row = (i64, String, String, Option<String>, Option<i64>);
    let rows: Vec<Row> = db.all(
        "SELECT p.id, p.account_id, p.record, p.cursor, p.synced_at FROM contact_places AS p \
         JOIN accounts AS a ON a.id = p.account_id WHERE p.gone_since IS NULL AND a.removal_pending = 0 \
         ORDER BY a.position, p.position, p.id",
        [],
        |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        },
    )?;
    rows.into_iter()
        .map(|(id, account, record, cursor, synced_at)| {
            Ok(ContactPlace {
                id: rows::place_id(db, id)?,
                account: account
                    .parse()
                    .map_err(|_| db.invalid("contact_places", "account_id"))?,
                record: rows::place_record(db, &record)?,
                cursor,
                synced_at: synced_at.map(Timestamp::from_unix_millis),
            })
        })
        .collect()
}

/// Address books nobody has any more. What they hold is not to be seen from now on.
pub(super) fn gone(db: Db<'_>, places: &[i64], now: Timestamp) -> Result<(), StoreError> {
    for place in places {
        db.run(
            "UPDATE contact_places SET gone_since = coalesce(gone_since, ?2) WHERE id = ?1",
            params![place, now.unix_millis()],
        )?;
    }
    shown::look_again(db, places)?;
    for place in places {
        place_is_gone(db, *place)?;
    }
    leave_all(db)
}

/// Leaves the address books that are gone and that nothing waits for any more. Such a one is nobody's from then on: its id is one
/// no server can have, so the same can come again. Its contacts can be many, and are deleted a few at a time.
///
/// A change that has begun keeps the address book it was asked with, while its contact may have moved on: both are looked at.
pub(crate) fn leave_all(db: Db<'_>) -> Result<(), StoreError> {
    db.run(
        &format!(
            "UPDATE contact_places SET remote_id = char(1) || id \
             WHERE gone_since IS NOT NULL AND substr(remote_id, 1, 1) <> char(1) AND {NOBODY_WAITS}"
        ),
        [],
    )?;
    Ok(())
}

/// Nothing that waits refers to the address book, or to somebody or a group in it: these are all the references that keep a row from being
/// deleted.
const NOBODY_WAITS: &str = "NOT EXISTS (SELECT 1 FROM item_changes AS c LEFT JOIN contacts AS p ON p.id = c.contact_id \
       LEFT JOIN contact_groups AS g ON g.id = c.group_id \
       WHERE contact_places.id IN (c.place_id, p.place_id, g.place_id)) \
     AND NOT EXISTS (SELECT 1 FROM item_change_links AS l LEFT JOIN contacts AS p ON p.id = l.contact_id \
       LEFT JOIN contact_groups AS g ON g.id = l.group_id WHERE contact_places.id IN (p.place_id, g.place_id))";

/// One of those that were left. One that something refers to all the same is passed over, so that it holds up neither the others nor
/// the search index.
fn first_left(db: Db<'_>) -> Result<Option<i64>, StoreError> {
    db.first(
        &format!(
            "SELECT id FROM contact_places WHERE substr(remote_id, 1, 1) = char(1) AND {NOBODY_WAITS} LIMIT 1"
        ),
        [],
        |row| row.get(0),
    )
}

/// Deletes some contacts of an address book that was left, or the address book when it has none; whether more can be left.
fn drop_some(db: Db<'_>) -> Result<bool, StoreError> {
    let Some(place) = first_left(db)? else {
        return Ok(false);
    };
    if drop_contacts(db, "place_id", &place)? == 0 {
        db.run("DELETE FROM contact_places WHERE id = ?1", [place])?;
    }
    Ok(true)
}

/// Deletes some contacts by the address book or the account they are of; how many. Groups that are only a name on them go when
/// the last one does.
pub(super) fn drop_contacts(
    db: Db<'_>,
    column: &str,
    of: &dyn rusqlite::ToSql,
) -> Result<usize, StoreError> {
    let groups: Vec<i64> = db.all(
        &format!(
            "SELECT DISTINCT g.id FROM contact_groups AS g JOIN group_members AS m ON m.group_id = g.id \
             WHERE g.name_key IS NOT NULL AND m.contact_id IN (SELECT id FROM contacts WHERE {column} = ?1 ORDER BY id LIMIT ?2)"
        ),
        params![of, PIECE],
        |row| row.get(0),
    )?;
    let dropped = db.run(
        &format!(
            "DELETE FROM contacts WHERE id IN (SELECT id FROM contacts WHERE {column} = ?1 ORDER BY id LIMIT ?2)"
        ),
        params![of, PIECE],
    )?;
    let mut touched = shown::Touched::default();
    touched.groups.extend(groups);
    shown::work_out(db, touched)?;
    Ok(dropped)
}
