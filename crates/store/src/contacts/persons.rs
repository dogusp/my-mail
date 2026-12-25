//! Who is one person: contacts of different accounts that share an address. Nothing is written to any server for that, and
//! nothing is merged; `contacts.person` says which rows are shown as one.
//!
//! - An address of more than [`MOST_HOLDERS`] contacts (`info@`) joins nobody.
//! - Where several contacts of one account have an address (a family), only one of the same name joins those of another account.
//! - Nobody is joined with two contacts of one account, nor two that the user set apart. The pairs are taken in the order of the
//!   rows, so the result is the same whatever happened first.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::params;

use super::rows;
use crate::StoreError;
use crate::address;
use crate::db::Db;

/// An address of more contacts than this says nothing about who somebody is.
pub(super) const MOST_HOLDERS: usize = 20;

/// Whose person may be another one after a transaction.
#[derive(Debug, Default)]
pub(crate) struct Affected {
    contacts: BTreeSet<i64>,
    keys: BTreeSet<String>,
    persons: BTreeSet<i64>,
}

impl Affected {
    /// A contact is about to change: whoever it is one person with now, or shares an address with, is looked at.
    pub(super) fn before(&mut self, db: Db<'_>, contact: i64) -> Result<(), StoreError> {
        self.keys(db, contact)?;
        let person: Option<i64> = db.first(
            "SELECT person FROM contacts WHERE id = ?1",
            [contact],
            |row| row.get(0),
        )?;
        self.persons.extend(person.filter(|person| *person > 0));
        Ok(())
    }

    /// It is to be seen as it is now.
    pub(super) fn shown(&mut self, db: Db<'_>, contact: i64) -> Result<(), StoreError> {
        // Until it is known better it is somebody of its own.
        db.run(
            "UPDATE contacts SET person = id WHERE id = ?1 AND person = 0",
            [contact],
        )?;
        self.contacts.insert(contact);
        self.keys(db, contact)
    }

    /// Everything of an address book comes or goes.
    pub(super) fn place(&mut self, db: Db<'_>, place: i64) -> Result<(), StoreError> {
        // Those who share nothing with anybody are nobody's business. An address with letters beyond ASCII can be written in
        // another way there, and is looked at below.
        let keys: Vec<String> = db.all(
            "SELECT DISTINCT address_key(a.address_key) FROM contacts AS c JOIN contact_addresses AS a ON a.contact_id = c.id \
             WHERE c.place_id = ?1 AND (a.address_key GLOB '*[^ -~]*' OR a.address_key LIKE '%xn--%' \
               OR EXISTS (SELECT 1 FROM contact_addresses AS b \
                 WHERE b.address_key = a.address_key AND b.contact_id <> c.id))",
            [place],
            |row| row.get(0),
        )?;
        self.keys.extend(keys);
        let persons: Vec<i64> = db.all(
            "SELECT DISTINCT c.person FROM contacts AS c WHERE c.place_id = ?1 AND c.person > 0 AND EXISTS \
               (SELECT 1 FROM contacts AS o WHERE o.person = c.person AND o.id <> c.id)",
            [place],
            |row| row.get(0),
        )?;
        self.persons.extend(persons);
        Ok(())
    }

    /// The user said that these are one or are not.
    pub(super) fn contacts(&mut self, contacts: &[i64]) {
        self.contacts.extend(contacts);
    }

    fn keys(&mut self, db: Db<'_>, contact: i64) -> Result<(), StoreError> {
        let keys: Vec<String> = db.all(
            "SELECT address_key(address_key) FROM contact_addresses WHERE contact_id = ?1",
            [contact],
            |row| row.get(0),
        )?;
        self.keys.extend(keys);
        Ok(())
    }
}

/// One that is to be seen.
struct Seen {
    account: String,
    name: String,
    person: i64,
    keys: Vec<String>,
}

fn seen(db: Db<'_>, contact: i64) -> Result<Option<Seen>, StoreError> {
    let found = db.first(
        "SELECT account_id, name, person FROM contacts WHERE id = ?1 AND person > 0",
        [contact],
        |row| Ok((row.get(0)?, row.get::<_, String>(1)?, row.get(2)?)),
    )?;
    let Some((account, name, person)) = found else {
        return Ok(None);
    };
    let keys = db.all(
        "SELECT DISTINCT address_key(address_key) FROM contact_addresses WHERE contact_id = ?1",
        [contact],
        |row| row.get(0),
    )?;
    Ok(Some(Seen {
        account,
        name: rows::sorted_by(&name),
        person,
        keys,
    }))
}

/// Who has an address, and is to be seen: one more than [`MOST_HOLDERS`] at most.
fn holders(db: Db<'_>, key: &str) -> Result<Vec<i64>, StoreError> {
    let most = i64::try_from(MOST_HOLDERS + 1).unwrap_or(i64::MAX);
    let mut all = BTreeSet::new();
    for key in address::written(key) {
        all.extend(db.all(
            "SELECT DISTINCT a.contact_id FROM contact_addresses AS a JOIN contacts AS c ON c.id = a.contact_id \
             WHERE a.address_key = ?1 AND c.person > 0 ORDER BY a.contact_id LIMIT ?2",
            params![key, most],
            |row| row.get::<_, i64>(0),
        )?);
    }
    Ok(all.into_iter().take(MOST_HOLDERS + 1).collect())
}

/// Those of an address that joins nobody who are one person with somebody: it can have joined them until now.
fn joined_holders(db: Db<'_>, key: &str) -> Result<Vec<i64>, StoreError> {
    let mut all = BTreeSet::new();
    for key in address::written(key) {
        all.extend(db.all(
            "SELECT DISTINCT a.contact_id FROM contact_addresses AS a JOIN contacts AS c ON c.id = a.contact_id \
             WHERE a.address_key = ?1 AND c.person > 0 AND (c.person <> c.id OR EXISTS \
               (SELECT 1 FROM contacts AS o WHERE o.person = c.id AND o.id <> c.id))",
            [key],
            |row| row.get::<_, i64>(0),
        )?);
    }
    Ok(all.into_iter().collect())
}

/// Everybody who is connected with those affected, through addresses that join, or was one person with them until now.
struct Circle {
    people: BTreeMap<i64, Seen>,
    /// The addresses that can join somebody.
    keys: BTreeMap<String, Vec<i64>>,
}

impl Circle {
    fn of(db: Db<'_>, affected: Affected) -> Result<Self, StoreError> {
        let mut circle = Self {
            people: BTreeMap::new(),
            keys: BTreeMap::new(),
        };
        let mut known = BTreeSet::new();
        let mut persons = BTreeSet::new();
        let mut open: Vec<i64> = affected.contacts.into_iter().collect();
        for key in affected.keys {
            circle.key(db, &key, &mut known, &mut open)?;
        }
        for person in affected.persons {
            person_of(db, person, &mut persons, &mut open)?;
        }
        while let Some(contact) = open.pop() {
            if circle.people.contains_key(&contact) {
                continue;
            }
            let Some(one) = seen(db, contact)? else {
                continue;
            };
            for key in &one.keys {
                circle.key(db, key, &mut known, &mut open)?;
            }
            person_of(db, one.person, &mut persons, &mut open)?;
            circle.people.insert(contact, one);
        }
        Ok(circle)
    }

    fn key(
        &mut self,
        db: Db<'_>,
        key: &str,
        known: &mut BTreeSet<String>,
        open: &mut Vec<i64>,
    ) -> Result<(), StoreError> {
        if !known.insert(key.to_owned()) {
            return Ok(());
        }
        let there = holders(db, key)?;
        if there.len() > MOST_HOLDERS {
            open.extend(joined_holders(db, key)?);
        } else if there.len() > 1 {
            open.extend(&there);
            self.keys.insert(key.to_owned(), there);
        } else {
            open.extend(there);
        }
        Ok(())
    }

    /// The pairs that share an address in a way that says they are one, in the order of the rows.
    fn pairs(&self) -> BTreeSet<(i64, i64)> {
        let mut pairs = BTreeSet::new();
        for holders in self.keys.values() {
            let of = |id: &i64| self.people.get(id);
            let is_alone = |one: &Seen| {
                holders
                    .iter()
                    .filter_map(of)
                    .filter(|other| other.account == one.account)
                    .count()
                    == 1
            };
            for (at, first) in holders.iter().enumerate() {
                for second in &holders[at + 1..] {
                    let (Some(one), Some(other)) = (of(first), of(second)) else {
                        continue;
                    };
                    let is_same = one.name == other.name || (is_alone(one) && is_alone(other));
                    if one.account != other.account && is_same {
                        pairs.insert((*first, *second));
                    }
                }
            }
        }
        pairs
    }
}

fn person_of(
    db: Db<'_>,
    person: i64,
    known: &mut BTreeSet<i64>,
    open: &mut Vec<i64>,
) -> Result<(), StoreError> {
    if known.insert(person) {
        let all: Vec<i64> = db.all(
            "SELECT id FROM contacts WHERE person = ?1",
            [person],
            |row| row.get(0),
        )?;
        open.extend(all);
    }
    Ok(())
}

pub(super) fn work_out(db: Db<'_>, affected: Affected) -> Result<(), StoreError> {
    let circle = Circle::of(db, affected)?;
    // Each group of contacts under its lowest number, and which one everybody is in.
    let mut persons: BTreeMap<i64, Vec<i64>> =
        circle.people.keys().map(|id| (*id, vec![*id])).collect();
    let mut is_in: BTreeMap<i64, i64> = circle.people.keys().map(|id| (*id, *id)).collect();
    for (first, second) in circle.pairs() {
        let (Some(one), Some(other)) = (is_in.get(&first).copied(), is_in.get(&second).copied())
        else {
            continue;
        };
        let (least, most) = (one.min(other), one.max(other));
        if least == most || !can_be_one(db, &circle, &persons, least, most)? {
            continue;
        }
        let joining = persons.remove(&most).unwrap_or_default();
        for contact in &joining {
            is_in.insert(*contact, least);
        }
        persons.entry(least).or_default().extend(joining);
    }
    for (contact, person) in is_in {
        if circle
            .people
            .get(&contact)
            .is_some_and(|one| one.person != person)
        {
            db.run(
                "UPDATE contacts SET person = ?2 WHERE id = ?1",
                [contact, person],
            )?;
        }
    }
    Ok(())
}

fn can_be_one(
    db: Db<'_>,
    circle: &Circle,
    persons: &BTreeMap<i64, Vec<i64>>,
    one: i64,
    other: i64,
) -> Result<bool, StoreError> {
    let (Some(ones), Some(others)) = (persons.get(&one), persons.get(&other)) else {
        return Ok(false);
    };
    for first in ones {
        for second in others {
            let account = |id| circle.people.get(id).map(|one| one.account.as_str());
            if account(first) == account(second) {
                return Ok(false);
            }
            let is_apart = db.exists(
                "SELECT 1 FROM contacts_apart WHERE one = ?1 AND other = ?2",
                [first.min(second), first.max(second)],
            )?;
            if is_apart {
                return Ok(false);
            }
        }
    }
    Ok(true)
}
