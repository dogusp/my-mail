//! What is on the screen: who is there and in which groups, one person with everything their contacts say, and who has an
//! address.

use std::collections::BTreeMap;

use my_mail_model::{
    AccountId, ContactGroupId, ContactId, ContactPlaceId, ContactRecord, Kept, RemoteId, Timestamp,
};
use rusqlite::params;

use super::news::LAG;
use super::rows::{self, GroupRow, PersonRow};
use super::shown;
use crate::calendars::Waits;
use crate::db::Db;
use crate::{Store, StoreError};

/// Which contacts are listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContactsOf {
    /// Everybody, each person once.
    All,
    /// The favourites among them.
    Favourites,
    /// The contacts of an account.
    Account(AccountId),
    /// The contacts in a group.
    Group(ContactGroupId),
}

/// By what a list of contacts is sorted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContactOrder {
    /// The first name.
    FirstName,
    /// The last name.
    LastName,
}

impl ContactOrder {
    const fn column(self) -> &'static str {
        match self {
            Self::FirstName => "by_first",
            Self::LastName => "by_last",
        }
    }
}

/// A row in a list of contacts. `Debug` shows nobody.
#[derive(Clone, PartialEq, Eq)]
pub struct ContactRow {
    /// The contact, or the first one of a person.
    pub contact: ContactId,
    /// The name.
    pub name: String,
    /// The job.
    pub job: String,
    /// The company.
    pub company: String,
    /// The address to write to; empty when there is none.
    pub address: String,
    /// It is a favourite, at a server or on this computer.
    pub is_favourite: bool,
    /// The star, or one of them, is kept on this computer alone.
    pub is_star_here: bool,
    /// Whether the server has it as it is shown.
    pub waits: Waits,
}

/// One of somebody's contacts, and the groups it is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactStands {
    /// Which.
    pub contact: ContactId,
    /// Its account.
    pub account: AccountId,
    /// Its groups.
    pub groups: Vec<ContactGroupId>,
}

impl std::fmt::Debug for ContactRow {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ContactRow")
            .field("contact", &self.contact)
            .field("is_favourite", &self.is_favourite)
            .field("waits", &self.waits)
            .finish_non_exhaustive()
    }
}

/// How many there are of each.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ContactCounts {
    /// People.
    pub all: u32,
    /// The favourites among them.
    pub favourites: u32,
    /// The contacts of each account that has any.
    pub accounts: BTreeMap<AccountId, u32>,
}

/// A group in the left pane. `Debug` does not show its name.
#[derive(Clone, PartialEq, Eq)]
pub struct ShownGroup {
    /// Its number here.
    pub id: ContactGroupId,
    /// The account.
    pub account: AccountId,
    /// Its name.
    pub name: String,
    /// How many are in it, also those it names by an address alone.
    pub people: u32,
    /// Whether the server has it as it is shown.
    pub waits: Waits,
}

impl std::fmt::Debug for ShownGroup {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ShownGroup")
            .field("id", &self.id)
            .field("people", &self.people)
            .field("waits", &self.waits)
            .finish_non_exhaustive()
    }
}

/// A group with whatever a change of it needs. `Debug` shows neither its name nor who is in it.
#[derive(Clone, PartialEq, Eq)]
pub struct OpenGroup {
    /// As in the left pane.
    pub group: ShownGroup,
    /// What a call names it by.
    pub key: my_mail_model::GroupKey,
    /// Its address book; `None` for one that is only a name on its people.
    pub place: Option<RemoteId>,
    /// The contacts in it, as a call names them.
    pub members: Vec<(ContactId, my_mail_model::Member)>,
    /// Those it names by an address alone.
    pub others: Vec<String>,
}

impl std::fmt::Debug for OpenGroup {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("OpenGroup")
            .field("group", &self.group)
            .field("members", &self.members.len())
            .field("others", &self.others.len())
            .finish_non_exhaustive()
    }
}

/// One contact of a person, with everything it says. `Debug` shows what the record's shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenContact {
    /// Its number here.
    pub id: ContactId,
    /// The account.
    pub account: AccountId,
    /// Its address book.
    pub place: ContactPlaceId,
    /// As it is shown.
    pub record: ContactRecord,
    /// The groups it is shown in.
    pub groups: Vec<ContactGroupId>,
    /// It has the star of this computer.
    pub is_star_here: bool,
    /// It was not read whole, and is read again before what is missing can be changed.
    pub has_to_be_read: bool,
    /// What goes with a change of it.
    pub kept: Option<Kept>,
    /// Whether the server has it as it is shown.
    pub waits: Waits,
    /// It could not be read since then.
    pub stuck_since: Option<Timestamp>,
}

/// A contact that is to be read whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactToRead {
    /// Which row, for [`Store::put_read_contact`].
    pub contact: ContactId,
    /// The account whose server has it.
    pub account: AccountId,
    /// The id of its address book there.
    pub place: RemoteId,
    /// Its id there, unique only within the account.
    pub id: RemoteId,
}

impl Store {
    /// The rows from `from` on, at most `most`, of a list.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn contact_list(
        &self,
        of: ContactsOf,
        order: ContactOrder,
        from: u32,
        most: u32,
    ) -> Result<Vec<ContactRow>, StoreError> {
        self.views()
            .read(move |connection, path| list(Db::new(connection, path), of, order, from, most))
            .await
    }

    /// The place of a contact in a list, the first is 0; `None` when it is not in it. Where the list has people, each of somebody's
    /// contacts is at their row.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn contact_position(
        &self,
        contact: ContactId,
        of: ContactsOf,
        order: ContactOrder,
    ) -> Result<Option<u32>, StoreError> {
        self.views()
            .read(move |connection, path| {
                before(Db::new(connection, path), contact.raw(), of, order)
            })
            .await
    }

    /// The letters a list has headings for, in its order, and how many stand under each: together that is all of the list. Names are
    /// sorted without their accents, in lower case, and so are the letters; `None` is for what begins with none.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn contact_letters(
        &self,
        of: ContactsOf,
        order: ContactOrder,
    ) -> Result<Vec<(Option<char>, u32)>, StoreError> {
        self.views()
            .read(move |connection, path| letters(Db::new(connection, path), of, order))
            .await
    }

    /// How many contacts there are.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn contact_counts(&self) -> Result<ContactCounts, StoreError> {
        self.views()
            .read(|connection, path| counts(Db::new(connection, path)))
            .await
    }

    /// The groups of every account, in the order of the accounts and by name.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn contact_groups(&self) -> Result<Vec<ShownGroup>, StoreError> {
        self.views()
            .read(|connection, path| groups(Db::new(connection, path)))
            .await
    }

    /// Where these people stand, in their order: all contacts of each, with their groups. Nothing for one that is not there any more.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn contacts_stand(
        &self,
        people: Vec<ContactId>,
    ) -> Result<Vec<Vec<ContactStands>>, StoreError> {
        self.views()
            .read(move |connection, path| {
                let db = Db::new(connection, path);
                people.iter().map(|one| stands(db, one.raw())).collect()
            })
            .await
    }

    /// A group with all who are in it. `None` when it is not there any more.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn open_contact_group(
        &self,
        group: ContactGroupId,
    ) -> Result<Option<OpenGroup>, StoreError> {
        self.views()
            .read(move |connection, path| open_group(Db::new(connection, path), group))
            .await
    }

    /// All contacts of the person `contact` is one of, that one first. Empty when it is not there any more.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn open_person(&self, contact: ContactId) -> Result<Vec<OpenContact>, StoreError> {
        let mut again = true;
        'read: loop {
            let found = self
                .views()
                .read(move |connection, path| open(Db::new(connection, path), contact.raw()))
                .await?;
            let mut whole = Vec::new();
            for one in found {
                match self.whole(one.kept).await? {
                    Ok(kept) => whole.push(OpenContact { kept, ..one }),
                    // The contact changed in between, or the file is broken.
                    Err(_) if again => {
                        again = false;
                        continue 'read;
                    }
                    Err(hash) => {
                        self.forget_file(hash).await?;
                        whole.push(OpenContact {
                            kept: None,
                            has_to_be_read: true,
                            ..one
                        });
                    }
                }
            }
            return Ok(whole);
        }
    }

    /// What the server says of a contact, without what the user changed in it and what still waits. `None` for one no server has, or that
    /// is not there any more.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn contact_at_server(
        &self,
        contact: ContactId,
    ) -> Result<Option<ContactRecord>, StoreError> {
        self.views()
            .read(move |connection, path| rows::text(Db::new(connection, path), contact.raw()))
            .await
    }

    /// One contact as a row, also one that is not to be seen any more while something still waits for it: it says what it was called.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn contact_row(&self, contact: ContactId) -> Result<Option<ContactRow>, StoreError> {
        self.views()
            .read(move |connection, path| contact_row(Db::new(connection, path), contact.raw()))
            .await
    }

    /// Who has each of these addresses, in their order: `None` for one that is in no contacts. For the card of a sender, and for
    /// whom one wrote to without saving them.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn contacts_with(
        &self,
        addresses: Vec<String>,
    ) -> Result<Vec<Option<ContactRow>>, StoreError> {
        self.views()
            .read(move |connection, path| {
                let db = Db::new(connection, path);
                addresses.iter().map(|address| with(db, address)).collect()
            })
            .await
    }

    /// Sets or takes the star of this computer, for an account whose server has none.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn set_star_here(
        &self,
        contact: ContactId,
        is_favourite: bool,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| {
            db.run(
                "UPDATE contacts SET is_star_here = ?2 WHERE id = ?1",
                params![contact.raw(), is_favourite],
            )?;
            Ok(())
        })
        .await
    }

    /// How many stars of `account` only this computer keeps: they go when its contacts do.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn stars_here(&self, account: AccountId) -> Result<u32, StoreError> {
        self.call(move |connection, path| {
            super::stars_here(Db::new(connection, path), &account.to_string())
        })
        .await
    }

    /// Contacts that were not said whole, or that something was said of and nobody knows, a few at a time. One that a call of ours
    /// changed a short while ago, where lists lag behind, is not among them yet: the server may not know it itself.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn contacts_to_read(
        &self,
        now: Timestamp,
        most: u32,
    ) -> Result<Vec<ContactToRead>, StoreError> {
        self.call(move |connection, path| to_read(Db::new(connection, path), now, most))
            .await
    }
}

fn waits(db: Db<'_>, code: i64) -> Result<Waits, StoreError> {
    Ok(match code {
        0 => Waits::Nothing,
        1 => Waits::ToBeSaved,
        2 => Waits::Question,
        3 => Waits::Failed,
        _ => return Err(db.invalid("contacts", "waits")),
    })
}

/// Which rows a list has, and what stands for `?1` in it. An order of ids alone is not looked up: the index has all of it.
fn condition(of: ContactsOf) -> (&'static str, rusqlite::types::Value) {
    match of {
        ContactsOf::All => (
            "c.person = c.id AND ?1 IS NULL",
            rusqlite::types::Value::Null,
        ),
        ContactsOf::Favourites => (
            "c.person = c.id AND ?1 IS NULL AND c.id IN \
               (SELECT person FROM contacts WHERE is_favourite = 1 OR is_star_here = 1)",
            rusqlite::types::Value::Null,
        ),
        ContactsOf::Account(account) => (
            "c.person > 0 AND c.account_id = ?1",
            account.to_string().into(),
        ),
        ContactsOf::Group(group) => (
            "c.person > 0 AND c.id IN (SELECT contact_id FROM group_members WHERE group_id = ?1)",
            group.raw().into(),
        ),
    }
}

fn list(
    db: Db<'_>,
    of: ContactsOf,
    order: ContactOrder,
    from: u32,
    most: u32,
) -> Result<Vec<ContactRow>, StoreError> {
    let (condition, value) = condition(of);
    let by = order.column();
    let ids: Vec<i64> = db.all(
        &format!("SELECT c.id FROM contacts AS c WHERE {condition} ORDER BY c.{by}, c.id LIMIT ?2 OFFSET ?3"),
        params![value, most, from],
        |row| row.get(0),
    )?;
    let is_person = matches!(of, ContactsOf::All | ContactsOf::Favourites);
    ids.into_iter()
        .filter_map(|id| {
            if is_person {
                person_row(db, id).transpose()
            } else {
                contact_row(db, id).transpose()
            }
        })
        .collect()
}

/// How many stand before a contact in a list. Where a list has people, any of their contacts stands for them.
fn before(
    db: Db<'_>,
    contact: i64,
    of: ContactsOf,
    order: ContactOrder,
) -> Result<Option<u32>, StoreError> {
    let (condition, value) = condition(of);
    let by = order.column();
    let whose = match of {
        ContactsOf::All | ContactsOf::Favourites => "person",
        ContactsOf::Account(_) | ContactsOf::Group(_) => "id",
    };
    let own: Option<(i64, String)> = db.first(
        &format!(
            "SELECT c.id, c.{by} FROM contacts AS c WHERE {condition} \
               AND c.id = (SELECT {whose} FROM contacts WHERE id = ?2 AND person > 0)"
        ),
        params![value, contact],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let Some((id, name)) = own else {
        return Ok(None);
    };
    let before = db.count(
        &format!(
            "SELECT count(*) FROM contacts AS c WHERE {condition} AND (c.{by}, c.id) < (?2, ?3)"
        ),
        params![value, name, id],
    )?;
    Ok(Some(before))
}

fn letters(
    db: Db<'_>,
    of: ContactsOf,
    order: ContactOrder,
) -> Result<Vec<(Option<char>, u32)>, StoreError> {
    let (condition, value) = condition(of);
    let by = order.column();
    let found: Vec<(String, u32)> = db.all(
        &format!(
            "SELECT substr(c.{by}, 1, 1) AS letter, count(*) FROM contacts AS c WHERE {condition} GROUP BY letter ORDER BY letter"
        ),
        [value],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let mut letters: Vec<(Option<char>, u32)> = Vec::new();
    for (letter, count) in found {
        let letter = letter
            .chars()
            .next()
            .filter(|letter| letter.is_alphabetic());
        match letters.last_mut() {
            Some((last, all)) if *last == letter => *all = all.saturating_add(count),
            _ => letters.push((letter, count)),
        }
    }
    Ok(letters)
}

fn stands(db: Db<'_>, contact: i64) -> Result<Vec<ContactStands>, StoreError> {
    let all: Vec<(i64, String)> = db.all(
        "SELECT id, account_id FROM contacts WHERE person > 0 AND person = (SELECT person FROM contacts WHERE id = ?1) ORDER BY id",
        [contact],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let one = |(id, account): (i64, String)| {
        let groups: Vec<i64> = db.all(
            "SELECT group_id FROM group_members WHERE contact_id = ?1 ORDER BY group_id",
            [id],
            |row| row.get(0),
        )?;
        let groups = groups.into_iter().map(|group| rows::group_id(db, group));
        Ok(ContactStands {
            contact: rows::contact_id(db, id)?,
            account: account
                .parse()
                .map_err(|_| db.invalid("contacts", "account_id"))?,
            groups: groups.collect::<Result<_, StoreError>>()?,
        })
    };
    all.into_iter().map(one).collect()
}

const ROW: &str = "SELECT id, name, job, company, address, is_favourite OR is_star_here, is_star_here, waits FROM contacts";

/// The parts of a row as they are read.
type Parts = (i64, [String; 4], [bool; 2], i64);

fn parts(row: &rusqlite::Row<'_>) -> rusqlite::Result<Parts> {
    Ok((
        row.get(0)?,
        [row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?],
        [row.get(5)?, row.get(6)?],
        row.get(7)?,
    ))
}

fn contact_row(db: Db<'_>, id: i64) -> Result<Option<ContactRow>, StoreError> {
    let found = db.first(&format!("{ROW} WHERE id = ?1"), [id], parts)?;
    found.map(|one| as_row(db, vec![one])).transpose()
}

/// A person as a row: what the first contact doesn't say, the next one does.
pub(super) fn person_row(db: Db<'_>, person: i64) -> Result<Option<ContactRow>, StoreError> {
    let all = db.all(
        &format!("{ROW} WHERE person = ?1 ORDER BY id"),
        [person],
        parts,
    )?;
    if all.is_empty() {
        return Ok(None);
    }
    as_row(db, all).map(Some)
}

fn as_row(db: Db<'_>, all: Vec<Parts>) -> Result<ContactRow, StoreError> {
    let first = all.first().map_or(0, |one| one.0);
    let is_favourite = all.iter().any(|one| one.2[0]);
    let is_star_here = all.iter().any(|one| one.2[1]);
    let shown = all.iter().map(|one| one.3).max().unwrap_or(0);
    let mut texts = <[String; 4]>::default();
    for (_, says, _, _) in all {
        for (text, says) in texts.iter_mut().zip(says) {
            if text.is_empty() {
                *text = says;
            }
        }
    }
    let [name, job, company, address] = texts;
    Ok(ContactRow {
        contact: rows::contact_id(db, first)?,
        name,
        job,
        company,
        address,
        is_favourite,
        is_star_here,
        waits: waits(db, shown)?,
    })
}

fn counts(db: Db<'_>) -> Result<ContactCounts, StoreError> {
    let accounts: Vec<(String, u32)> = db.all(
        "SELECT account_id, count(*) FROM contacts WHERE person > 0 GROUP BY account_id",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok(ContactCounts {
        all: db.count("SELECT count(*) FROM contacts WHERE person = id", [])?,
        favourites: db.count(
            "SELECT count(DISTINCT person) FROM contacts WHERE (is_favourite = 1 OR is_star_here = 1) AND person > 0",
            [],
        )?,
        accounts: accounts
            .into_iter()
            .map(|(account, count)| {
                let account = account
                    .parse()
                    .map_err(|_| db.invalid("contacts", "account_id"))?;
                Ok((account, count))
            })
            .collect::<Result<_, StoreError>>()?,
    })
}

pub(super) fn groups(db: Db<'_>) -> Result<Vec<ShownGroup>, StoreError> {
    some_groups(db, "TRUE", 0)
}

fn some_groups(db: Db<'_>, condition: &str, id: i64) -> Result<Vec<ShownGroup>, StoreError> {
    let mut found: Vec<(i64, String, i64, String, u32, i64)> = db.all(
        &format!(
            "SELECT g.id, g.account_id, a.position, g.name, g.others + (SELECT count(*) FROM group_members AS m \
               JOIN contacts AS c ON c.id = m.contact_id AND c.person > 0 WHERE m.group_id = g.id), g.waits \
             FROM contact_groups AS g JOIN accounts AS a ON a.id = g.account_id \
             LEFT JOIN contact_places AS p ON p.id = g.place_id \
             WHERE g.is_hidden = 0 AND a.removal_pending = 0 AND p.gone_since IS NULL AND {condition} AND ?1 = ?1 \
               AND NOT EXISTS (SELECT 1 FROM contact_accounts AS s WHERE s.account_id = a.id AND s.is_shown = 0)"
        ),
        [id],
        |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ))
        },
    )?;
    found.sort_by_cached_key(|(id, _, position, name, _, _)| {
        (*position, rows::sorted_by(name), *id)
    });
    found
        .into_iter()
        .map(|(id, account, _, name, people, code)| {
            Ok(ShownGroup {
                id: rows::group_id(db, id)?,
                account: account
                    .parse()
                    .map_err(|_| db.invalid("contact_groups", "account_id"))?,
                name,
                people,
                waits: waits(db, code)?,
            })
        })
        .collect()
}

fn open_group(db: Db<'_>, group: ContactGroupId) -> Result<Option<OpenGroup>, StoreError> {
    let shown = some_groups(db, "g.id = ?1", group.raw())?.pop();
    let (Some(shown), Some(row)) = (shown, GroupRow::of(db, group.raw())?) else {
        return Ok(None);
    };
    let place: Option<String> = db.first(
        "SELECT remote_id FROM contact_places WHERE id = ?1",
        [row.place],
        |row| row.get(0),
    )?;
    let people: Vec<(i64, String, String, String)> = db.all(
        "SELECT c.id, c.remote_id, c.member_id, p.remote_id FROM group_members AS m JOIN contacts AS c ON c.id = m.contact_id \
         JOIN contact_places AS p ON p.id = c.place_id WHERE m.group_id = ?1 AND c.person > 0 ORDER BY c.by_first, c.id",
        [group.raw()],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )?;
    let members = people
        .into_iter()
        .map(|(contact, id, member, place)| {
            let uid = (member != id).then_some(member);
            Ok((
                rows::contact_id(db, contact)?,
                my_mail_model::Member {
                    place: rows::remote(db, &place)?,
                    id: rows::remote(db, &id)?,
                    uid,
                },
            ))
        })
        .collect::<Result<_, StoreError>>()?;
    Ok(Some(OpenGroup {
        group: shown,
        key: row.key(db)?,
        place: place.map(|place| rows::remote(db, &place)).transpose()?,
        members,
        others: shown::others(row.record(db)?.as_ref()),
    }))
}

fn open(db: Db<'_>, contact: i64) -> Result<Vec<OpenContact>, StoreError> {
    let all: Vec<i64> = db.all(
        "SELECT o.id FROM contacts AS c JOIN contacts AS o ON o.person = c.person WHERE c.id = ?1 AND c.person > 0 \
         ORDER BY o.id <> ?1, o.id",
        [contact],
        |row| row.get(0),
    )?;
    let mut parts = Vec::new();
    for id in all {
        let Some(row) = PersonRow::of(db, id)? else {
            continue;
        };
        let Some(laid) = shown::laid(db, &row)? else {
            continue;
        };
        let state = db.first(
            "SELECT is_star_here, stuck_since FROM contacts WHERE id = ?1",
            [id],
            |row| Ok((row.get(0)?, row.get::<_, Option<i64>>(1)?)),
        )?;
        let (is_star_here, stuck_since) = state.unwrap_or_default();
        let groups: Vec<i64> = db.all(
            "SELECT g.id FROM group_members AS m JOIN contact_groups AS g ON g.id = m.group_id \
             WHERE m.contact_id = ?1 AND g.is_hidden = 0 ORDER BY g.id",
            [id],
            |row| row.get(0),
        )?;
        parts.push(OpenContact {
            id: rows::contact_id(db, id)?,
            account: row
                .account
                .parse()
                .map_err(|_| db.invalid("contacts", "account_id"))?,
            place: rows::place_id(db, row.place)?,
            record: laid.record,
            groups: groups
                .into_iter()
                .map(|group| rows::group_id(db, group))
                .collect::<Result<_, _>>()?,
            is_star_here,
            has_to_be_read: row.is_to_read,
            kept: rows::kept(db, id)?,
            waits: waits(db, laid.waits)?,
            stuck_since: stuck_since.map(Timestamp::from_unix_millis),
        });
    }
    Ok(parts)
}

fn with(db: Db<'_>, address: &str) -> Result<Option<ContactRow>, StoreError> {
    let mut person: Option<i64> = None;
    for key in crate::address::written(&rows::address_key(address)) {
        let found = db.first(
            "SELECT c.person FROM contact_addresses AS a JOIN contacts AS c ON c.id = a.contact_id \
             WHERE a.address_key = ?1 AND c.person > 0 ORDER BY c.person LIMIT 1",
            [key],
            |row| row.get(0),
        )?;
        person = [person, found].into_iter().flatten().min();
    }
    match person {
        Some(person) => person_row(db, person),
        None => Ok(None),
    }
}

fn to_read(db: Db<'_>, now: Timestamp, most: u32) -> Result<Vec<ContactToRead>, StoreError> {
    let rows: Vec<(i64, String, String, String)> = db.all(
        "SELECT c.id, c.account_id, p.remote_id, c.remote_id FROM contacts AS c JOIN contact_places AS p ON p.id = c.place_id \
         JOIN accounts AS a ON a.id = c.account_id \
         WHERE c.to_read = 1 AND p.gone_since IS NULL AND a.removal_pending = 0 \
           AND (c.written_at IS NULL OR c.ours_at IS NULL OR c.ours_at < ?1) ORDER BY c.id LIMIT ?2",
        params![now.unix_millis() - LAG, most],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )?;
    rows.into_iter()
        .map(|(contact, account, place, id)| {
            Ok(ContactToRead {
                contact: rows::contact_id(db, contact)?,
                account: account
                    .parse()
                    .map_err(|_| db.invalid("contacts", "account_id"))?,
                place: rows::remote(db, &place)?,
                id: rows::remote(db, &id)?,
            })
        })
        .collect()
}
