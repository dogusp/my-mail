//! Contacts that may be the same person: two of one account are only offered to the user, and whom the user set apart is
//! neither offered nor joined.

use std::collections::{BTreeMap, BTreeSet};

use my_mail_model::{AccountId, ContactId, ContactRecord};
use my_mail_search::fold;

use super::persons::MOST_HOLDERS;
use super::rows::{self, PersonRow};
use super::shown::{self, Touched};
use crate::db::Db;
use crate::{Store, StoreError};

/// What two contacts have in common, beside names that match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SameBy {
    /// An address.
    Address,
    /// A phone number.
    Number,
}

/// Two contacts of one account that may be the same person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Twins {
    /// The one that was there first.
    pub one: ContactId,
    /// The other one.
    pub other: ContactId,
    /// Why.
    pub same: SameBy,
}

impl Store {
    /// The contacts of an account that have an address or a number in common, and names that match: every word of one is in the
    /// other. Those the user set apart are not among them.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn contact_twins(&self, account: AccountId) -> Result<Vec<Twins>, StoreError> {
        self.views()
            .read(move |connection, path| twins(Db::new(connection, path), account))
            .await
    }

    /// Says that these are all different people ("Separate", "Leave them apart"), or takes that back. Only this computer knows.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn set_contacts_apart(
        &self,
        contacts: Vec<ContactId>,
        are_apart: bool,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| set_apart(db, &contacts, are_apart))
            .await
    }
}

fn set_apart(db: Db<'_>, contacts: &[ContactId], are_apart: bool) -> Result<(), StoreError> {
    let mut ids = BTreeSet::new();
    for contact in contacts {
        ids.extend(PersonRow::of(db, contact.raw())?.map(|row| row.id));
    }
    let ids: Vec<_> = ids.into_iter().collect();
    for (at, one) in ids.iter().enumerate() {
        for other in &ids[at + 1..] {
            let sql = if are_apart {
                "INSERT OR IGNORE INTO contacts_apart (one, other) VALUES (?1, ?2)"
            } else {
                "DELETE FROM contacts_apart WHERE one = ?1 AND other = ?2"
            };
            db.run(sql, [one, other])?;
        }
    }
    let mut touched = Touched::default();
    for id in &ids {
        touched.affected.before(db, *id)?;
    }
    touched.affected.contacts(&ids);
    shown::work_out(db, touched)
}

fn do_names_match(one: &BTreeSet<String>, other: &BTreeSet<String>) -> bool {
    !one.is_empty() && !other.is_empty() && (one.is_subset(other) || other.is_subset(one))
}

fn digits(number: &str) -> String {
    number.chars().filter(char::is_ascii_digit).collect()
}

/// What two contacts can have in common, the strongest first.
fn marks(record: &ContactRecord) -> BTreeSet<(u8, String)> {
    let emails = record
        .card
        .emails
        .iter()
        .map(|email| (0, rows::address_key(&email.address)));
    let phones = record
        .card
        .phones
        .iter()
        .map(|phone| (1, digits(&phone.number)));
    emails
        .chain(phones)
        .filter(|(_, mark)| mark.len() > 5)
        .collect()
}

fn twins(db: Db<'_>, account: AccountId) -> Result<Vec<Twins>, StoreError> {
    let ids: Vec<i64> = db.all(
        "SELECT id FROM contacts WHERE account_id = ?1 AND person > 0 ORDER BY id",
        [account.to_string()],
        |row| row.get(0),
    )?;
    let mut holders: BTreeMap<(u8, String), Vec<i64>> = BTreeMap::new();
    let mut names: BTreeMap<i64, BTreeSet<String>> = BTreeMap::new();
    for id in ids {
        let Some(row) = PersonRow::of(db, id)? else {
            continue;
        };
        let Some(laid) = shown::laid(db, &row)? else {
            continue;
        };
        for mark in marks(&laid.record) {
            holders.entry(mark).or_default().push(id);
        }
        let name = fold(&laid.record.shown_name);
        names.insert(id, name.split_whitespace().map(str::to_owned).collect());
    }
    let mut found: BTreeMap<(i64, i64), SameBy> = BTreeMap::new();
    for ((kind, _), holders) in holders {
        if holders.len() > MOST_HOLDERS {
            continue;
        }
        let same = if kind == 0 {
            SameBy::Address
        } else {
            SameBy::Number
        };
        for (at, one) in holders.iter().enumerate() {
            for other in &holders[at + 1..] {
                let is_match = matches!(
                    (names.get(one), names.get(other)),
                    (Some(one), Some(other)) if do_names_match(one, other)
                );
                if is_match {
                    found.entry((*one, *other)).or_insert(same);
                }
            }
        }
    }
    let mut twins = Vec::new();
    for ((one, other), same) in found {
        let is_apart = db.exists(
            "SELECT 1 FROM contacts_apart WHERE one = ?1 AND other = ?2",
            [one, other],
        )?;
        if !is_apart {
            twins.push(Twins {
                one: rows::contact_id(db, one)?,
                other: rows::contact_id(db, other)?,
                same,
            });
        }
    }
    Ok(twins)
}
