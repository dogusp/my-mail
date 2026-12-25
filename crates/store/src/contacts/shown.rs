//! What is shown of a contact and of a group: the server's word with what waits laid over it. It is worked out again in the
//! transaction that changed either; nothing else writes these columns.
//!
//! **What failed, or waits for the user, stays laid over**, so that no word the user wrote disappears. Only what would take
//! something away (deleting, leaving a group) is not: then it is there with its sign.

use std::collections::{BTreeMap, BTreeSet};

use my_mail_model::{
    ContactCard, ContactField, ContactRecord, ContactWork, GroupKey, GroupMember, GroupRecord,
};
use rusqlite::params;

use super::changes::{IN_IT, JOINS, LEAVES};
use super::persons::{self, Affected};
use super::rows::{self, GroupRow, PersonRow, PlaceRow};
use super::search;
use crate::StoreError;
use crate::calendars::changes::{ItemCall, ItemState};
use crate::calendars::rows::ChangeRow;
use crate::db::Db;

/// What was touched in one transaction.
#[derive(Debug, Default)]
pub(crate) struct Touched {
    pub(super) contacts: BTreeSet<i64>,
    pub(super) groups: BTreeSet<i64>,
    /// Whose person may be another one because of somebody who is not there any more.
    pub(super) affected: Affected,
}

/// How the sign for something that waits stands in its column.
pub(super) const fn waits(state: ItemState) -> i64 {
    match state {
        ItemState::Held | ItemState::Ready | ItemState::Asked => 1,
        ItemState::Question => 2,
        ItemState::Failed => 3,
    }
}

const fn is_stopped(state: ItemState) -> bool {
    matches!(state, ItemState::Question | ItemState::Failed)
}

/// A contact with what waits laid over it.
pub(super) struct Laid {
    /// As it is shown. Its groups are those the server's word names, as they stand there.
    pub(super) record: ContactRecord,
    pub(super) waits: i64,
    /// It is just being deleted.
    pub(super) is_going: bool,
}

/// `None` when nothing is known of it, and nobody makes it.
pub(super) fn laid(db: Db<'_>, row: &PersonRow) -> Result<Option<Laid>, StoreError> {
    let changes = ChangeRow::of_contact(db, row.id)?;
    let mut record = rows::text(db, row.id)?;
    let mut shown = 0;
    let mut is_going = false;
    for change in &changes {
        shown = shown.max(waits(change.state));
        let ItemCall::Contact(call) = &change.call else {
            continue;
        };
        match (&call.work, &mut record) {
            (ContactWork::Create { card, .. }, None) => {
                record = Some(ContactRecord {
                    id: rows::remote(db, &row.remote)?,
                    uid: None,
                    shown_name: card.shown_name(),
                    card: (**card).clone(),
                    groups: Vec::new(),
                    is_favourite: false,
                    in_part: Vec::new(),
                    more: Vec::new(),
                    written_at: None,
                });
            }
            (ContactWork::Change { wish, .. }, Some(record)) => {
                let now = record.card.with(wish);
                record.shown_name = named(&record.shown_name, &record.card, &now);
                record.card = now;
            }
            (ContactWork::Favourite { is_favourite, .. }, Some(record)) => {
                record.is_favourite = *is_favourite;
            }
            (ContactWork::Delete { .. }, _) => is_going |= !is_stopped(change.state),
            _ => {}
        }
    }
    Ok(record.map(|record| Laid {
        record,
        waits: shown,
        is_going,
    }))
}

/// The name once the card is `now`: a server makes it anew from what it was made of. One it was given by itself stays until
/// the name is another one.
fn named(shown: &str, before: &ContactCard, now: &ContactCard) -> String {
    let is_made_of_it = shown == before.shown_name();
    let is_renamed = before.differences(now).contains(&ContactField::Name);
    if is_made_of_it || is_renamed {
        now.shown_name()
    } else {
        shown.to_owned()
    }
}

/// The groups a contact is in: what it says, what the groups say, and what waits, in this order.
fn groups_of(
    db: Db<'_>,
    row: &PersonRow,
    text: Option<&ContactRecord>,
) -> Result<BTreeSet<i64>, StoreError> {
    let mut groups = BTreeSet::new();
    for key in text.iter().flat_map(|text| &text.groups) {
        groups.insert(match GroupRow::meant(db, &row.account, key)? {
            Some(group) => group.id,
            None => rows::insert_group(db, row, key)?,
        });
    }
    let said: Vec<i64> = db.all(
        "SELECT s.group_id FROM contact_group_says AS s JOIN contact_groups AS g ON g.id = s.group_id \
         WHERE s.member = ?1 AND g.account_id = ?2",
        [&row.member, &row.account],
        |row| row.get(0),
    )?;
    groups.extend(said);
    let waiting: Vec<(i64, i64, String)> = db.all(
        "SELECT l.what, coalesce(l.group_id, c.group_id), c.state FROM item_change_links AS l \
         JOIN item_changes AS c ON c.id = l.change_id \
         WHERE (l.contact_id = ?1 AND c.group_id IS NOT NULL) OR (l.group_id IS NOT NULL AND c.contact_id = ?1) \
         ORDER BY c.id, l.id",
        [row.id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    for (what, group, state) in waiting {
        let is_stopped = ItemState::from_name(&state).is_none_or(is_stopped);
        match what {
            JOINS => {
                groups.insert(group);
            }
            LEAVES if !is_stopped => {
                groups.remove(&group);
            }
            LEAVES | IN_IT => {}
            _ => return Err(db.invalid("item_change_links", "what")),
        }
    }
    Ok(groups)
}

/// Works out again what was touched, and everything that hangs on it.
pub(crate) fn work_out(db: Db<'_>, touched: Touched) -> Result<(), StoreError> {
    let Touched {
        contacts,
        mut groups,
        mut affected,
    } = touched;
    let mut places = Places::default();
    for id in contacts {
        contact(db, id, &mut places, &mut groups, &mut affected)?;
    }
    for id in groups {
        group(db, id)?;
    }
    persons::work_out(db, affected)
}

/// Whether what an address book holds is to be seen at all, asked once for each.
#[derive(Default)]
struct Places(BTreeMap<i64, bool>);

impl Places {
    fn are_shown(&mut self, db: Db<'_>, place: i64) -> Result<bool, StoreError> {
        if let Some(known) = self.0.get(&place) {
            return Ok(*known);
        }
        let is_shown = rows::is_place_shown(db, place)?;
        self.0.insert(place, is_shown);
        Ok(is_shown)
    }
}

fn contact(
    db: Db<'_>,
    id: i64,
    places: &mut Places,
    groups: &mut BTreeSet<i64>,
    affected: &mut Affected,
) -> Result<(), StoreError> {
    let Some(row) = PersonRow::of(db, id)? else {
        return Ok(());
    };
    affected.before(db, id)?;
    let was_in: BTreeSet<i64> = db
        .all(
            "SELECT group_id FROM group_members WHERE contact_id = ?1",
            [id],
            |row| row.get(0),
        )?
        .into_iter()
        .collect();
    let text = rows::text(db, id)?;
    // It may come again, and then it has its star.
    let is_missed = db.exists(
        "SELECT 1 FROM contacts WHERE id = ?1 AND missed_since IS NOT NULL",
        [id],
    )?;
    let is_wanted = text.is_some() || row.is_to_read || is_missed || is_meant(db, id)?;
    if !is_wanted {
        groups.extend(was_in);
        db.run("DELETE FROM contacts WHERE id = ?1", [id])?;
        return Ok(());
    }
    let is_in = groups_of(db, &row, text.as_ref())?;
    for group in was_in.difference(&is_in) {
        db.run(
            "DELETE FROM group_members WHERE group_id = ?1 AND contact_id = ?2",
            [group, &id],
        )?;
    }
    for group in is_in.difference(&was_in) {
        db.run(
            "INSERT INTO group_members (group_id, contact_id) VALUES (?1, ?2)",
            [group, &id],
        )?;
    }
    // Whether anybody is still seen in a group can change with this one.
    groups.extend(was_in);
    groups.extend(is_in);
    let laid = laid(db, &row)?.filter(|laid| !laid.is_going);
    write(db, id, laid.as_ref())?;
    if laid.is_some() && places.are_shown(db, row.place)? {
        affected.shown(db, id)?;
    } else {
        db.run("UPDATE contacts SET person = 0 WHERE id = ?1", [id])?;
    }
    Ok(())
}

/// Whether something that waits is about it.
fn is_meant(db: Db<'_>, contact: i64) -> Result<bool, StoreError> {
    db.exists(
        "SELECT 1 FROM item_changes WHERE contact_id = ?1 \
         UNION ALL SELECT 1 FROM item_change_links WHERE contact_id = ?1",
        [contact],
    )
}

fn write(db: Db<'_>, id: i64, laid: Option<&Laid>) -> Result<(), StoreError> {
    db.run("DELETE FROM contact_addresses WHERE contact_id = ?1", [id])?;
    let Some(Laid { record, waits, .. }) = laid else {
        let state = ChangeRow::of_contact(db, id)?;
        let waits = state.iter().map(|change| waits(change.state)).max();
        // What it was called stays: something that failed can still say whom it was about (`Store::contact_row`).
        db.run(
            "UPDATE contacts SET is_hidden = 1, waits = ?2 WHERE id = ?1",
            [id, waits.unwrap_or(0)],
        )?;
        return search::write(db, id, None);
    };
    let card = &record.card;
    let mut place = 0_i64;
    for email in &card.emails {
        let key = rows::address_key(&email.address);
        if key.is_empty() {
            continue;
        }
        db.run(
            "INSERT INTO contact_addresses (contact_id, position, address, address_key) VALUES (?1, ?2, ?3, ?4)",
            params![id, place, email.address, key],
        )?;
        place += 1;
    }
    let (by_first, by_last) = sorted(record);
    db.run(
        "UPDATE contacts SET name = ?2, job = ?3, company = ?4, address = ?5, by_first = ?6, by_last = ?7, is_favourite = ?8, \
           waits = ?9, is_hidden = 0 WHERE id = ?1",
        params![
            id,
            record.shown_name,
            card.job_title,
            card.company,
            rows::main_address(card).unwrap_or_default(),
            by_first,
            by_last,
            record.is_favourite,
            waits
        ],
    )?;
    search::write(db, id, Some(record))
}

/// What it stands by in a list by first name, and in one by last name.
fn sorted(record: &ContactRecord) -> (String, String) {
    let name = &record.card.name;
    let (given, family) = (name.given.trim(), name.family.trim());
    if given.is_empty() && family.is_empty() {
        let shown = rows::sorted_by(&record.shown_name);
        return (shown.clone(), shown);
    }
    let both = |one: &str, other: &str| rows::sorted_by(&format!("{one} {other}"));
    (both(given, family), both(family, given))
}

/// A group with what waits laid over it.
fn group(db: Db<'_>, id: i64) -> Result<(), StoreError> {
    let Some(row) = GroupRow::of(db, id)? else {
        return Ok(());
    };
    let record = row.record(db)?;
    let changes = ChangeRow::of_group(db, id)?;
    let is_named = db.exists(
        "SELECT 1 FROM group_members WHERE group_id = ?1 UNION ALL \
         SELECT 1 FROM item_change_links WHERE group_id = ?1",
        [id],
    )?;
    if record.is_none() && changes.is_empty() && !is_named {
        db.run("DELETE FROM contact_groups WHERE id = ?1", [id])?;
        return Ok(());
    }
    let mut name = record.as_ref().map(|record| record.name.clone());
    let mut is_hidden = row.remote.is_some() && record.is_none();
    if row.remote.is_none() {
        name = rows::said_name(db, id)?.or(meant_name(db, &row)?);
        is_hidden = !db.exists(
            "SELECT 1 FROM group_members AS m JOIN contacts AS c ON c.id = m.contact_id \
             WHERE m.group_id = ?1 AND c.person > 0",
            [id],
        )?;
    }
    let mut shown = 0;
    for change in &changes {
        shown = shown.max(waits(change.state));
        let ItemCall::Contact(call) = &change.call else {
            continue;
        };
        match &call.work {
            ContactWork::CreateGroup { name: made, .. } => {
                name.get_or_insert_with(|| made.clone());
                is_hidden = false;
            }
            ContactWork::RenameGroup { to, .. } => name = Some(to.clone()),
            ContactWork::DeleteGroup { .. } => is_hidden |= !is_stopped(change.state),
            _ => {}
        }
    }
    db.run(
        "UPDATE contact_groups SET name = ?2, others = ?3, waits = ?4, is_hidden = ?5 WHERE id = ?1",
        params![
            id,
            name.unwrap_or(row.name),
            i64::try_from(others(record.as_ref()).len()).unwrap_or(i64::MAX),
            shown,
            is_hidden
        ],
    )?;
    Ok(())
}

/// Those a group names by an address alone, each once.
pub(super) fn others(record: Option<&GroupRecord>) -> Vec<String> {
    let mut keys = BTreeSet::new();
    let members = record.and_then(|record| record.members.as_ref());
    members
        .into_iter()
        .flatten()
        .filter_map(|member| match member {
            GroupMember::Address(address) => Some(address),
            GroupMember::Contact(_) | GroupMember::Unknown => None,
        })
        .filter(|address| {
            let key = rows::address_key(address);
            !key.is_empty() && keys.insert(key)
        })
        .cloned()
        .collect()
}

/// How a call writes a group that is a name nobody has yet.
fn meant_name(db: Db<'_>, group: &GroupRow) -> Result<Option<String>, StoreError> {
    let Some(key) = &group.name_key else {
        return Ok(None);
    };
    for change in ChangeRow::naming_group(db, group.id)? {
        let ItemCall::Contact(call) = &change.call else {
            continue;
        };
        let keys = match &call.work {
            ContactWork::Create { groups, .. } => groups.as_slice(),
            ContactWork::RenameGroup { group, .. }
            | ContactWork::DeleteGroup { group, .. }
            | ContactWork::ChangeMembers { group, .. } => std::slice::from_ref(group),
            _ => &[],
        };
        for name in keys {
            if let GroupKey::Name(name) = name
                && rows::name_key(db, &group.account, name)? == *key
            {
                return Ok(Some(name.clone()));
            }
        }
    }
    Ok(None)
}

/// Everything of an address book is to be seen from now on, or no more. What it says is as it was.
pub(super) fn look_again(db: Db<'_>, places: &[i64]) -> Result<(), StoreError> {
    let mut touched = Touched::default();
    for place in places {
        touched.affected.place(db, *place)?;
        // A group that is a name is there as long as somebody in it is.
        let groups: Vec<i64> = db.all(
            "SELECT g.id FROM contact_groups AS g WHERE g.name_key IS NOT NULL AND EXISTS (SELECT 1 FROM group_members AS m \
               JOIN contacts AS c ON c.id = m.contact_id WHERE m.group_id = g.id AND c.place_id = ?1)",
            [place],
            |row| row.get(0),
        )?;
        touched.groups.extend(groups);
        let is_shown = PlaceRow::of(db, *place)?.is_some() && rows::is_place_shown(db, *place)?;
        db.run(
            "UPDATE contacts SET person = CASE WHEN ?2 AND is_hidden = 0 THEN id ELSE 0 END WHERE place_id = ?1",
            params![place, is_shown],
        )?;
    }
    work_out(db, touched)
}
