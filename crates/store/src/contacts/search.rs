//! Finding people by their words and numbers, and suggesting whom to write to. What is **shown** is indexed, in the transaction
//! that changes it.

use std::collections::{BTreeMap, HashMap};

use my_mail_model::{AccountId, ContactDay, ContactGroupId, ContactId, ContactRecord};
use my_mail_search::fold;
use rusqlite::params;

use super::list::{self, ContactRow};
use super::rows;
use crate::address;
use crate::calendars::rows::print_of;
use crate::db::Db;
use crate::{Store, StoreError};

/// So many digits at least say something about a number.
const FEWEST_DIGITS: usize = 3;
/// More of a number is not looked at.
const MOST_DIGITS: usize = 20;

/// Up to so many of those found are looked at one by one.
const FEW: usize = 500;
/// So many people are gone through at once in the order of their names.
const PEOPLE_AT_ONCE: u32 = 500;

/// Somebody, or a group, to write to. `Debug` shows nobody.
#[derive(Clone, PartialEq, Eq)]
pub enum SuggestedContact {
    /// A person.
    Person {
        /// One of their contacts.
        contact: ContactId,
        /// The name.
        name: String,
        /// The addresses in every account, those written to most first.
        addresses: Vec<String>,
        /// It is a favourite.
        is_favourite: bool,
    },
    /// A group.
    Group {
        /// Which.
        group: ContactGroupId,
        /// The account it belongs to.
        account: AccountId,
        /// Its name.
        name: String,
        /// How many are in it.
        people: u32,
    },
}

impl std::fmt::Debug for SuggestedContact {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Person { contact, .. } => formatter
                .debug_struct("Person")
                .field("contact", contact)
                .finish_non_exhaustive(),
            Self::Group { group, people, .. } => formatter
                .debug_struct("Group")
                .field("group", group)
                .field("people", people)
                .finish_non_exhaustive(),
        }
    }
}

impl Store {
    /// The people who have every one of these words, or this number, in anything their contacts say, by first name.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn find_contacts(
        &self,
        text: String,
        most: u32,
    ) -> Result<Vec<ContactRow>, StoreError> {
        self.views()
            .read(move |connection, path| find(Db::new(connection, path), &text, most, FEW))
            .await
    }

    /// Whom to write to, while a name or an address is being typed: favourites first, then by `written`, how often one wrote
    /// to an address (in ASCII lower case), then by name. Only those who have an address, and groups with somebody in them.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn suggest_contacts(
        &self,
        text: String,
        written: std::sync::Arc<HashMap<String, u32>>,
        most: usize,
    ) -> Result<Vec<SuggestedContact>, StoreError> {
        self.views()
            .read(move |connection, path| {
                suggest(Db::new(connection, path), &text, &written, most, FEW)
            })
            .await
    }
}

/// The digits of a number from each place on, so that it is found by any part of it.
fn digits(number: &str) -> Vec<String> {
    let all: String = number.chars().filter(char::is_ascii_digit).collect();
    let all = &all[..all.len().min(MOST_DIGITS)];
    (0..(all.len() + 1).saturating_sub(FEWEST_DIGITS))
        .map(|from| all[from..].to_owned())
        .collect()
}

/// Writes the words of a contact, or takes them away.
pub(super) fn write(
    db: Db<'_>,
    contact: i64,
    record: Option<&ContactRecord>,
) -> Result<(), StoreError> {
    let texts = record.map(words);
    let print = texts.as_ref().map(|texts| {
        let parts: Vec<_> = texts.iter().map(|text| Some(text.as_str())).collect();
        print_of(&parts)
    });
    let is_new = db.run(
        "UPDATE contacts SET words = ?2 WHERE id = ?1 AND words IS NOT ?2",
        params![contact, print],
    )? > 0;
    if !is_new {
        return Ok(());
    }
    db.run("DELETE FROM contact_index WHERE rowid = ?1", [contact])?;
    if let Some([name, addresses, work, notes]) = texts {
        db.run(
            "INSERT INTO contact_index (rowid, name, addresses, work, notes) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![contact, name, addresses, work, notes],
        )?;
    }
    Ok(())
}

fn words(record: &ContactRecord) -> [String; 4] {
    let card = &record.card;
    let name = [
        record.shown_name.as_str(),
        &card.name.full(),
        &card.name.prefix,
        &card.name.suffix,
        &card.nickname,
    ];
    let mut addresses: Vec<String> = card
        .emails
        .iter()
        .map(|email| email.address.clone())
        .chain(card.chats.iter().map(|chat| chat.address.clone()))
        .chain(card.phones.iter().map(|phone| phone.number.clone()))
        .collect();
    addresses.extend(card.phones.iter().flat_map(|phone| digits(&phone.number)));
    let work = [&card.company, &card.department, &card.job_title].map(String::as_str);
    let mut notes = vec![card.notes.clone()];
    notes.extend(record.more.iter().map(|more| more.text.clone()));
    notes.extend(card.pages.iter().map(|page| page.address.clone()));
    for address in &card.addresses {
        notes.extend([
            address.po_box.clone(),
            address.extended.clone(),
            address.street.clone(),
            address.city.clone(),
            address.region.clone(),
            address.code.clone(),
            address.country.clone(),
        ]);
    }
    if let ContactDay::Words(words) = &card.birthday {
        notes.push(words.clone());
    }
    [
        fold(&name.join(" ")),
        fold(&addresses.join(" ")),
        fold(&work.join(" ")),
        fold(&notes.join(" ")),
    ]
}

/// What was typed as the index takes it, each word as a beginning. `None` when it says nothing.
fn query(text: &str) -> Option<String> {
    let is_number = text
        .chars()
        .all(|letter| letter.is_ascii_digit() || " +-()/.".contains(letter));
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    if is_number && digits.len() >= FEWEST_DIGITS {
        // The zero, or the two, of a number as it is dialled at home are not in it as it is written for everybody.
        let digits = digits.trim_start_matches('0');
        let digits = &digits[..digits.len().min(MOST_DIGITS)];
        return (!digits.is_empty()).then(|| format!("\"{digits}\"*"));
    }
    let folded = fold(text);
    let words: Vec<_> = folded
        .split_whitespace()
        .map(|word| format!("\"{}\"*", word.replace('"', "\"\"")))
        .collect();
    (!words.is_empty()).then(|| words.join(" AND "))
}

/// Contacts that were found, each with its person, by person. Those that are not to be seen are not among them.
struct Matches {
    all: Vec<(i64, i64)>,
    is_many: bool,
}

impl Matches {
    /// Up to `few` are looked up one by one; more are picked out of an index, which costs the same however many they are.
    fn of(db: Db<'_>, query: &str, few: usize) -> Result<Self, StoreError> {
        let rows: Vec<i64> = db.all(
            "SELECT rowid FROM contact_index WHERE contact_index MATCH ?1 ORDER BY rowid",
            [query],
            |row| row.get(0),
        )?;
        let is_many = rows.len() > few;
        let mut all = Vec::new();
        if is_many {
            db.each(
                "SELECT person, id FROM contacts WHERE person > 0 ORDER BY person, id",
                [],
                |row| {
                    let (person, contact) = (row.get(0)?, row.get(1)?);
                    if rows.binary_search(&contact).is_ok() {
                        all.push((person, contact));
                    }
                    Ok(())
                },
            )?;
        } else {
            for contact in rows {
                let person: Option<i64> = db.first(
                    "SELECT person FROM contacts WHERE id = ?1 AND person > 0",
                    [contact],
                    |row| row.get(0),
                )?;
                all.extend(person.map(|person| (person, contact)));
            }
            all.sort_unstable();
        }
        Ok(Self { all, is_many })
    }

    /// The contacts of a person that were found.
    fn of_person(&self, person: i64) -> impl Iterator<Item = i64> {
        let from = self.all.partition_point(|(other, _)| *other < person);
        let rest = self.all[from..].iter();
        rest.take_while(move |(other, _)| *other == person)
            .map(|(_, contact)| *contact)
    }

    fn has(&self, person: i64, contact: i64) -> bool {
        self.all.binary_search(&(person, contact)).is_ok()
    }

    fn persons(&self) -> Vec<i64> {
        let mut persons: Vec<_> = self.all.iter().map(|(person, _)| *person).collect();
        persons.dedup();
        persons
    }

    /// The first `most` of them by first name whom `is_wanted` takes.
    fn by_name(
        &self,
        db: Db<'_>,
        most: usize,
        mut is_wanted: impl FnMut(i64) -> Result<bool, StoreError>,
    ) -> Result<Vec<i64>, StoreError> {
        let mut found = Vec::new();
        if !self.is_many {
            let mut order: Vec<(String, i64)> = Vec::new();
            for person in self.persons() {
                order.extend(name_of(db, person)?.map(|(_, by)| (by, person)));
            }
            order.sort_unstable();
            for (_, person) in order {
                if found.len() == most {
                    break;
                }
                if is_wanted(person)? {
                    found.push(person);
                }
            }
            return Ok(found);
        }
        // Everybody in the order of the names, until there are enough.
        let mut last = (String::new(), 0);
        loop {
            let people: Vec<(String, i64)> = db.all(
                "SELECT by_first, id FROM contacts WHERE person = id AND (by_first, id) > (?1, ?2) ORDER BY by_first, id LIMIT ?3",
                params![last.0, last.1, PEOPLE_AT_ONCE],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            for (_, person) in &people {
                if found.len() == most {
                    return Ok(found);
                }
                if self.of_person(*person).next().is_some() && is_wanted(*person)? {
                    found.push(*person);
                }
            }
            match people.into_iter().next_back() {
                Some(next) => last = next,
                None => return Ok(found),
            }
        }
    }
}

/// The name of a person, and by what it is sorted.
fn name_of(db: Db<'_>, person: i64) -> Result<Option<(String, String)>, StoreError> {
    db.first(
        "SELECT name, by_first FROM contacts WHERE id = ?1",
        [person],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
}

pub(super) fn find(
    db: Db<'_>,
    text: &str,
    most: u32,
    few: usize,
) -> Result<Vec<ContactRow>, StoreError> {
    let Some(query) = query(text) else {
        return Ok(Vec::new());
    };
    let most = usize::try_from(most).unwrap_or(usize::MAX);
    Matches::of(db, &query, few)?
        .by_name(db, most, |_| Ok(true))?
        .into_iter()
        .filter_map(|person| list::person_row(db, person).transpose())
        .collect()
}

/// How much one is to be suggested, the greatest first.
#[derive(PartialEq, Eq, PartialOrd, Ord, Default, Clone, Copy)]
struct Rank {
    is_favourite: bool,
    written: u32,
}

/// How much a person is to be suggested, by those of their contacts that were found. `None` when these have no address.
fn rank(
    db: Db<'_>,
    matches: &Matches,
    person: i64,
    written: &HashMap<String, u32>,
) -> Result<Option<Rank>, StoreError> {
    let mut rank: Option<Rank> = None;
    for contact in matches.of_person(person) {
        db.each(
            "SELECT c.is_favourite OR c.is_star_here, address_key(a.address_key) FROM contacts AS c \
               JOIN contact_addresses AS a ON a.contact_id = c.id WHERE c.id = ?1",
            [contact],
            |row| {
                let count = written.get(row.get_ref(1)?.as_str()?).copied();
                let rank = rank.get_or_insert_default();
                rank.is_favourite |= row.get::<_, bool>(0)?;
                rank.written = rank.written.max(count.unwrap_or(0));
                Ok(())
            },
        )?;
    }
    Ok(rank)
}

/// Of very many, those who stand before the others: the favourites, and whom one wrote to most, until there are `most`. They are
/// looked for from the stars and from the addresses written to, not one by one.
fn ranked(
    db: Db<'_>,
    matches: &Matches,
    written: &HashMap<String, u32>,
    most: usize,
) -> Result<BTreeMap<i64, Rank>, StoreError> {
    let mut ranks = BTreeMap::new();
    let mut take = |person, contact| -> Result<usize, StoreError> {
        if matches.has(person, contact) && !ranks.contains_key(&person) {
            ranks.extend(rank(db, matches, person, written)?.map(|rank| (person, rank)));
        }
        Ok(ranks.len())
    };
    let starred: Vec<(i64, i64)> = db.all(
        "SELECT person, id FROM contacts WHERE is_favourite = 1 OR is_star_here = 1",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    for (person, contact) in starred {
        take(person, contact)?;
    }
    let mut order: Vec<(u32, &str)> = written
        .iter()
        .filter(|(_, count)| **count > 0)
        .map(|(key, count)| (*count, key.as_str()))
        .collect();
    order.sort_unstable_by(|one, other| other.cmp(one));
    // As often as the last who has room: they stand in the order of their names.
    let mut least = 0;
    for (count, key) in order {
        if count < least {
            break;
        }
        let mut holders: Vec<(i64, i64)> = Vec::new();
        for key in address::written(key) {
            holders.extend(db.all(
                "SELECT c.person, c.id FROM contact_addresses AS a JOIN contacts AS c ON c.id = a.contact_id WHERE a.address_key = ?1",
                [key],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?);
        }
        for (person, contact) in holders {
            if take(person, contact)? >= most && least == 0 {
                least = count;
            }
        }
    }
    Ok(ranks)
}

pub(super) fn suggest(
    db: Db<'_>,
    text: &str,
    written: &HashMap<String, u32>,
    most: usize,
    few: usize,
) -> Result<Vec<SuggestedContact>, StoreError> {
    let Some(query) = query(text) else {
        return Ok(Vec::new());
    };
    let matches = Matches::of(db, &format!("{{name addresses}} : ({query})"), few)?;
    let ranks = if matches.is_many {
        ranked(db, &matches, written, most)?
    } else {
        let mut ranks = BTreeMap::new();
        for person in matches.persons() {
            ranks.extend(rank(db, &matches, person, written)?.map(|rank| (person, rank)));
        }
        ranks.retain(|_, rank| *rank != Rank::default());
        ranks
    };
    let mut found = Vec::new();
    let unranked = matches.by_name(db, most.saturating_sub(ranks.len()), |person| {
        Ok(!ranks.contains_key(&person) && rank(db, &matches, person, written)?.is_some())
    })?;
    let unranked = unranked.into_iter().map(|person| (person, Rank::default()));
    for (person, rank) in ranks.iter().map(|(id, rank)| (*id, *rank)).chain(unranked) {
        if let Some((name, by)) = name_of(db, person)? {
            found.push((rank, by, person, name));
        }
    }
    found.sort_unstable_by(|one, other| {
        other
            .0
            .cmp(&one.0)
            .then_with(|| (&one.1, one.2).cmp(&(&other.1, other.2)))
    });
    found.truncate(most);
    let mut all = Vec::new();
    for (rank, by, person, name) in found {
        let one = SuggestedContact::Person {
            contact: rows::contact_id(db, person)?,
            name,
            addresses: addresses(db, person, written)?,
            is_favourite: rank.is_favourite,
        };
        all.push((rank, by, one));
    }
    groups(db, text, written, &mut all)?;
    all.sort_by(|one, other| other.0.cmp(&one.0).then_with(|| one.1.cmp(&other.1)));
    all.truncate(most);
    Ok(all.into_iter().map(|(_, _, one)| one).collect())
}

/// The addresses of a person, each once.
fn addresses(
    db: Db<'_>,
    person: i64,
    written: &HashMap<String, u32>,
) -> Result<Vec<String>, StoreError> {
    let mut all: Vec<(String, String)> = db.all(
        "SELECT a.address, address_key(a.address_key) FROM contacts AS c JOIN contact_addresses AS a ON a.contact_id = c.id \
         WHERE c.person = ?1 ORDER BY c.id, a.position",
        [person],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let mut known = std::collections::HashSet::new();
    all.retain(|(_, key)| known.insert(key.clone()));
    all.sort_by_key(|(_, key)| std::cmp::Reverse(written.get(key).copied().unwrap_or(0)));
    Ok(all.into_iter().map(|(address, _)| address).collect())
}

/// Groups whose name has the words, each as a beginning. How often one wrote to a group is how often one wrote to the one of
/// its people one wrote to least: that one was written to with all of them.
fn groups(
    db: Db<'_>,
    text: &str,
    written: &HashMap<String, u32>,
    all: &mut Vec<(Rank, String, SuggestedContact)>,
) -> Result<(), StoreError> {
    let folded = fold(text);
    let words: Vec<_> = folded.split_whitespace().collect();
    for group in list::groups(db)? {
        let name = fold(&group.name);
        let is_meant = !words.is_empty()
            && words
                .iter()
                .all(|word| name.split_whitespace().any(|part| part.starts_with(word)));
        if !is_meant || group.people == 0 {
            continue;
        }
        let keys: Vec<Option<String>> = db.all(
            "SELECT min(address_key(a.address_key)) FROM group_members AS m JOIN contacts AS c ON c.id = m.contact_id AND c.person > 0 \
             LEFT JOIN contact_addresses AS a ON a.contact_id = c.id WHERE m.group_id = ?1 GROUP BY c.id",
            [group.id.raw()],
            |row| row.get(0),
        )?;
        let least = keys
            .iter()
            .flatten()
            .map(|key| written.get(key).copied().unwrap_or(0))
            .min();
        let rank = Rank {
            is_favourite: false,
            written: least.unwrap_or(0),
        };
        let one = SuggestedContact::Group {
            group: group.id,
            account: group.account,
            name: group.name,
            people: group.people,
        };
        all.push((rank, name, one));
    }
    Ok(())
}

/// Does about so many pages of the work that keeps the index small, and takes deleted words out of the file. Whether there was
/// any.
pub(crate) fn tidy(db: Db<'_>, pages: u16) -> Result<bool, StoreError> {
    let before = db.connection.total_changes();
    db.run(
        "INSERT INTO contact_index (contact_index, rank) VALUES ('merge', ?1)",
        [-i64::from(pages)],
    )?;
    // As for events: fewer than two changes say that nothing was left.
    Ok(db.connection.total_changes() - before >= 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_is_found_by_any_part_of_it() {
        assert_eq!(digits("+49 (30) 12"), ["493012", "93012", "3012", "012"]);
        assert_eq!(digits("12"), [""; 0]);
        for (typed, wanted) in [
            ("030 12", Some("\"3012\"*")),
            ("0049-30", Some("\"4930\"*")),
            ("000", None),
            ("7", Some("\"7\"*")),
            ("4b", Some("\"4b\"*")),
            ("Ann Le", Some("\"ann\"* AND \"le\"*")),
            (" .", None),
        ] {
            assert_eq!(query(typed).as_deref(), wanted, "{typed}");
        }
    }
}
