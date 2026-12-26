//! The rows of address books, contacts and groups, and the texts of the server beside them.

use my_mail_model::{
    AccountId, ContactCard, ContactGroupId, ContactId, ContactPlaceId, ContactPlaceRecord,
    ContactRecord, GroupKey, GroupRecord, Kept, RemoteId, StoredContact,
};
use my_mail_search::fold;
use rusqlite::{Row, params};

use crate::StoreError;
use crate::calendars::large::{columns, from_columns};
use crate::calendars::rows::print_of;
use crate::db::Db;

pub(crate) fn contact_id(db: Db<'_>, raw: i64) -> Result<ContactId, StoreError> {
    ContactId::from_raw(raw).ok_or_else(|| db.invalid("contacts", "id"))
}

pub(crate) fn place_id(db: Db<'_>, raw: i64) -> Result<ContactPlaceId, StoreError> {
    ContactPlaceId::from_raw(raw).ok_or_else(|| db.invalid("contact_places", "id"))
}

pub(crate) fn group_id(db: Db<'_>, raw: i64) -> Result<ContactGroupId, StoreError> {
    ContactGroupId::from_raw(raw).ok_or_else(|| db.invalid("contact_groups", "id"))
}

pub(crate) fn remote(db: Db<'_>, text: &str) -> Result<RemoteId, StoreError> {
    text.parse()
        .map_err(|_| db.invalid("contacts", "remote_id"))
}

/// An address book; none for one that is only still to be deleted.
pub(crate) struct PlaceRow {
    pub(crate) id: i64,
    pub(crate) account: AccountId,
    pub(crate) remote: String,
    pub(crate) cursor: Option<String>,
    pub(crate) pass: i64,
    pub(crate) is_pass_open: bool,
    pub(crate) unnamed: i64,
    pub(crate) synced_at: Option<i64>,
}

const PLACE: &str = "SELECT id, account_id, remote_id, cursor, pass, pass_open, unnamed, synced_at FROM contact_places \
     WHERE substr(remote_id, 1, 1) <> char(1)";

impl PlaceRow {
    fn some(
        db: Db<'_>,
        condition: &str,
        values: impl rusqlite::Params,
    ) -> Result<Option<Self>, StoreError> {
        let found = db.first(&format!("{PLACE} AND {condition}"), values, |row| {
            Ok((
                row.get::<_, String>(1)?,
                Self {
                    id: row.get(0)?,
                    account: AccountId::random(),
                    remote: row.get(2)?,
                    cursor: row.get(3)?,
                    pass: row.get(4)?,
                    is_pass_open: row.get(5)?,
                    unnamed: row.get(6)?,
                    synced_at: row.get(7)?,
                },
            ))
        })?;
        let Some((account, place)) = found else {
            return Ok(None);
        };
        let account = account
            .parse()
            .map_err(|_| db.invalid("contact_places", "account_id"))?;
        Ok(Some(Self { account, ..place }))
    }

    pub(crate) fn of(db: Db<'_>, id: i64) -> Result<Option<Self>, StoreError> {
        Self::some(db, "id = ?1", [id])
    }

    /// The one with this id at the server, when it is still there.
    pub(crate) fn named(
        db: Db<'_>,
        account: AccountId,
        id: &RemoteId,
    ) -> Result<Option<Self>, StoreError> {
        Self::some(
            db,
            "account_id = ?1 AND remote_id = ?2 AND gone_since IS NULL",
            params![account.to_string(), id.as_str()],
        )
    }

    pub(crate) fn write(&self, db: Db<'_>) -> Result<(), StoreError> {
        db.run(
            "UPDATE contact_places SET cursor = ?2, pass = ?3, pass_open = ?4, unnamed = ?5, synced_at = ?6 WHERE id = ?1",
            params![
                self.id,
                self.cursor,
                self.pass,
                self.is_pass_open,
                self.unnamed,
                self.synced_at
            ],
        )?;
        Ok(())
    }
}

pub(crate) fn place_record(db: Db<'_>, text: &str) -> Result<ContactPlaceRecord, StoreError> {
    ContactPlaceRecord::from_stored(text).map_err(|_| db.invalid("contact_places", "record"))
}

/// A row of `contacts`, without the columns that say what is shown.
#[derive(Debug, Clone)]
pub(crate) struct PersonRow {
    pub(crate) id: i64,
    pub(crate) place: i64,
    pub(crate) account: String,
    pub(crate) remote: String,
    /// What groups with an id know it by.
    pub(crate) member: String,
    pub(crate) written_at: Option<i64>,
    /// When a call of ours brought it, until a list named it.
    pub(crate) ours_at: Option<i64>,
    pub(crate) is_to_read: bool,
    /// The reading from the start that was the last one when it was named.
    pub(crate) seen_pass: i64,
}

const PERSON: &str = "SELECT id, place_id, account_id, remote_id, member_id, written_at, ours_at, to_read, seen_pass FROM contacts";

impl PersonRow {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            place: row.get(1)?,
            account: row.get(2)?,
            remote: row.get(3)?,
            member: row.get(4)?,
            written_at: row.get(5)?,
            ours_at: row.get(6)?,
            is_to_read: row.get(7)?,
            seen_pass: row.get(8)?,
        })
    }

    pub(crate) fn of(db: Db<'_>, id: i64) -> Result<Option<Self>, StoreError> {
        db.first(&format!("{PERSON} WHERE id = ?1"), [id], Self::read)
    }

    pub(crate) fn named(db: Db<'_>, place: i64, remote: &str) -> Result<Option<Self>, StoreError> {
        db.first(
            &format!("{PERSON} WHERE place_id = ?1 AND remote_id = ?2"),
            params![place, remote],
            Self::read,
        )
    }

    /// The one with this id in any address book of an account: a server never gives one twice.
    pub(crate) fn anywhere(
        db: Db<'_>,
        account: &str,
        remote: &str,
    ) -> Result<Option<Self>, StoreError> {
        db.first(
            &format!("{PERSON} WHERE account_id = ?1 AND remote_id = ?2 ORDER BY id LIMIT 1"),
            [account, remote],
            Self::read,
        )
    }
}

/// A row for somebody no text is known of yet.
pub(crate) fn insert(db: Db<'_>, place: &PlaceRow, remote: &str) -> Result<PersonRow, StoreError> {
    db.run(
        "INSERT INTO contacts (place_id, account_id, remote_id, member_id) VALUES (?1, ?2, ?3, ?3)",
        params![place.id, place.account.to_string(), remote],
    )?;
    let id = db.connection.last_insert_rowid();
    PersonRow::of(db, id)?.ok_or_else(|| db.invalid("contacts", "id"))
}

/// A row for a group that is named and not known yet, on behalf of `contact`.
pub(crate) fn insert_group(
    db: Db<'_>,
    contact: &PersonRow,
    key: &GroupKey,
) -> Result<i64, StoreError> {
    match key {
        GroupKey::Item(id) => db.run(
            "INSERT INTO contact_groups (account_id, place_id, remote_id) VALUES (?1, ?2, ?3)",
            params![contact.account, contact.place, id.as_str()],
        )?,
        GroupKey::Name(name) => db.run(
            "INSERT INTO contact_groups (account_id, name_key, name) VALUES (?1, ?2, ?3)",
            params![contact.account, name_key(db, &contact.account, name)?, name],
        )?,
    };
    Ok(db.connection.last_insert_rowid())
}

/// Whether an address book is still there, seen or not.
pub(crate) fn is_place_there(db: Db<'_>, place: i64) -> Result<bool, StoreError> {
    db.exists(
        "SELECT 1 FROM contact_places WHERE id = ?1 AND gone_since IS NULL",
        [place],
    )
}

/// Whether what an address book holds is to be seen: it is there, its account is not being removed, and the user wants to see its
/// contacts.
pub(crate) fn is_place_shown(db: Db<'_>, place: i64) -> Result<bool, StoreError> {
    db.exists(
        "SELECT 1 FROM contact_places AS p JOIN accounts AS a ON a.id = p.account_id \
         WHERE p.id = ?1 AND p.gone_since IS NULL AND a.removal_pending = 0 \
           AND NOT EXISTS (SELECT 1 FROM contact_accounts AS s WHERE s.account_id = a.id AND s.is_shown = 0)",
        [place],
    )
}

/// The address to write to: the one that is preferred, or the first.
pub(crate) fn main_address(card: &ContactCard) -> Option<&str> {
    let preferred = card.emails.iter().find(|email| email.is_preferred);
    let email = preferred.or_else(|| card.emails.first());
    email.map(|email| email.address.as_str())
}

/// The server's word about a contact.
pub(crate) fn text(db: Db<'_>, contact: i64) -> Result<Option<ContactRecord>, StoreError> {
    let record: Option<String> = db.first(
        "SELECT record FROM contact_texts WHERE contact_id = ?1",
        [contact],
        |row| row.get(0),
    )?;
    record
        .map(|record| {
            ContactRecord::from_stored(&record).map_err(|_| db.invalid("contact_texts", "record"))
        })
        .transpose()
}

/// A print of what is shown of a contact, whichever id it has and whenever it was written.
pub(crate) fn shown_print(db: Db<'_>, contact: i64) -> Result<Vec<u8>, StoreError> {
    let Some(record) = text(db, contact)? else {
        return Ok(print_of(&[]));
    };
    let shown = ContactRecord {
        id: remote(db, "-")?,
        uid: None,
        written_at: None,
        ..record
    };
    let shown = shown
        .to_stored()
        .map_err(|_| db.invalid("contact_texts", "record"))?;
    Ok(print_of(&[Some(&shown)]))
}

/// What goes with a change of a contact.
pub(crate) fn kept(db: Db<'_>, contact: i64) -> Result<Option<Kept>, StoreError> {
    let kept = db.first(
        "SELECT kept, kept_file FROM contact_texts WHERE contact_id = ?1",
        [contact],
        |row| Ok(from_columns(row.get(0)?, row.get(1)?)),
    )?;
    Ok(kept.flatten())
}

/// Writes the server's word. Whether anything is different.
pub(crate) fn write_text(
    db: Db<'_>,
    contact: i64,
    stored: &StoredContact,
) -> Result<bool, StoreError> {
    let record = stored
        .contact
        .to_stored()
        .map_err(|_| db.invalid("contact_texts", "record"))?;
    let print = print_of(&[Some(&record), Some(stored.kept.as_str())]);
    let before: Option<Vec<u8>> = db.first(
        "SELECT print FROM contact_texts WHERE contact_id = ?1",
        [contact],
        |row| row.get(0),
    )?;
    if before.as_ref() == Some(&print) {
        return Ok(false);
    }
    let (text, file) = columns(Some(&stored.kept));
    db.run(
        "INSERT INTO contact_texts (contact_id, record, print, kept, kept_file) VALUES (?1, ?2, ?3, ?4, ?5) \
         ON CONFLICT (contact_id) DO UPDATE SET record = excluded.record, print = excluded.print, kept = excluded.kept, \
         kept_file = excluded.kept_file",
        params![contact, record, print, text, file],
    )?;
    Ok(true)
}

/// Writes one thing the server said of a contact; what is kept of it stays.
pub(crate) fn write_record(
    db: Db<'_>,
    contact: i64,
    record: &ContactRecord,
) -> Result<(), StoreError> {
    let text = record
        .to_stored()
        .map_err(|_| db.invalid("contact_texts", "record"))?;
    // The print is of no text there can be, so the next whole one is taken.
    db.run(
        "UPDATE contact_texts SET record = ?2, print = zeroblob(32) WHERE contact_id = ?1",
        params![contact, text],
    )?;
    Ok(())
}

/// A row of `contact_groups`.
#[derive(Debug, Clone)]
pub(crate) struct GroupRow {
    pub(crate) id: i64,
    pub(crate) account: String,
    /// The address book of one with an id.
    pub(crate) place: Option<i64>,
    pub(crate) remote: Option<String>,
    /// What one that is a name is found by.
    pub(crate) name_key: Option<String>,
    /// The server's word about one with an id.
    pub(crate) record: Option<String>,
    /// As it is shown.
    pub(crate) name: String,
    pub(crate) ours_at: Option<i64>,
}

const GROUP: &str = "SELECT id, account_id, place_id, remote_id, name_key, record, name, ours_at FROM contact_groups";

impl GroupRow {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            account: row.get(1)?,
            place: row.get(2)?,
            remote: row.get(3)?,
            name_key: row.get(4)?,
            record: row.get(5)?,
            name: row.get(6)?,
            ours_at: row.get(7)?,
        })
    }

    pub(crate) fn of(db: Db<'_>, id: i64) -> Result<Option<Self>, StoreError> {
        db.first(&format!("{GROUP} WHERE id = ?1"), [id], Self::read)
    }

    pub(crate) fn named(db: Db<'_>, place: i64, remote: &str) -> Result<Option<Self>, StoreError> {
        db.first(
            &format!("{GROUP} WHERE place_id = ?1 AND remote_id = ?2"),
            params![place, remote],
            Self::read,
        )
    }

    /// The group `key` means in an account. One with an id is in one of its address books.
    pub(crate) fn meant(
        db: Db<'_>,
        account: &str,
        key: &GroupKey,
    ) -> Result<Option<Self>, StoreError> {
        match key {
            GroupKey::Item(id) => db.first(
                &format!(
                    "{GROUP} WHERE remote_id = ?2 AND place_id IN (SELECT id FROM contact_places WHERE account_id = ?1)"
                ),
                [account, id.as_str()],
                Self::read,
            ),
            GroupKey::Name(name) => {
                let key = name_key(db, account, name)?;
                db.first(
                    &format!("{GROUP} WHERE account_id = ?1 AND name_key = ?2"),
                    [account, &key],
                    Self::read,
                )
            }
        }
    }

    pub(crate) fn record(&self, db: Db<'_>) -> Result<Option<GroupRecord>, StoreError> {
        self.record
            .as_deref()
            .map(|text| {
                GroupRecord::from_stored(text).map_err(|_| db.invalid("contact_groups", "record"))
            })
            .transpose()
    }

    /// What a call names it by.
    pub(crate) fn key(&self, db: Db<'_>) -> Result<GroupKey, StoreError> {
        if let Some(id) = &self.remote {
            return Ok(GroupKey::Item(remote(db, id)?));
        }
        // As its people have it, which can differ from the key in what servers don't tell apart.
        let said = said_name(db, self.id)?.or_else(|| self.name_key.clone());
        Ok(GroupKey::Name(said.unwrap_or_else(|| self.name.clone())))
    }
}

/// Whether the server has anybody in a group, as far as this computer knows: also somebody of an account whose contacts are not shown.
pub(crate) fn has_people(db: Db<'_>, group: i64) -> Result<bool, StoreError> {
    db.exists(
        "SELECT 1 FROM group_members AS m JOIN contact_texts AS t ON t.contact_id = m.contact_id WHERE m.group_id = ?1",
        [group],
    )
}

/// How the first of its people writes a group that is only a name.
pub(crate) fn said_name(db: Db<'_>, group: i64) -> Result<Option<String>, StoreError> {
    let Some(row) = GroupRow::of(db, group)? else {
        return Ok(None);
    };
    let people: Vec<i64> = db.all(
        "SELECT m.contact_id FROM group_members AS m JOIN contact_texts AS t ON t.contact_id = m.contact_id \
         WHERE m.group_id = ?1 ORDER BY m.contact_id",
        [group],
        |row| row.get(0),
    )?;
    for contact in people {
        let Some(record) = text(db, contact)? else {
            continue;
        };
        for said in &record.groups {
            if let GroupKey::Name(name) = said
                && GroupRow::meant(db, &row.account, said)?.is_some_and(|one| one.id == group)
            {
                return Ok(Some(name.clone()));
            }
        }
    }
    Ok(None)
}

/// What a group that is a name is found by: how many spaces are between the words is not seen by anybody, and Microsoft does not
/// tell capitals apart.
pub(crate) fn name_key(db: Db<'_>, account: &str, name: &str) -> Result<String, StoreError> {
    let words: Vec<_> = name.split_whitespace().collect();
    let name = words.join(" ");
    let is_microsoft = db.exists(
        "SELECT 1 FROM accounts WHERE id = ?1 AND access = 'graph'",
        [account],
    )?;
    let key = if is_microsoft {
        name.to_lowercase()
    } else {
        name
    };
    // Never empty, whatever a server says.
    Ok(if key.is_empty() { "-".to_owned() } else { key })
}

/// Text to sort by: as it is read, whatever its capitals and accents.
pub(crate) fn sorted_by(text: &str) -> String {
    let folded = fold(text);
    if folded.is_empty() {
        text.trim().to_lowercase()
    } else {
        folded
    }
}

/// An address as it is compared.
pub(crate) fn address_key(address: &str) -> String {
    my_mail_model::ClaimedAddress::new(address).key()
}
