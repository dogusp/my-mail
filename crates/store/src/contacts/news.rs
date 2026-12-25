//! What a round of changes, a contact read by itself, or a call of ours says, and how it is stored.
//!
//! - **A part is never taken for the whole**: what a record says it did not read whole stays as it was known, as long as the part
//!   can be the beginning of it, and the contact is read by itself.
//! - **Google's lists lag behind** by some minutes, for contacts and for groups. What says when it was written is not taken when it is
//!   older than what is stored, nor when we deleted it since; and for [`LAG`] after a call of ours a list that does not know it
//!   yet takes nothing away.
//! - **A reading from the start can go on after a call of ours**, and still say what was before it: what the call brought stays, and
//!   the contact is read by itself.
//! - **A reading from the start** takes away what none of its rounds named, once it is through.

use std::collections::BTreeSet;
use std::sync::Arc;

use my_mail_model::{
    ContactCard, ContactDay, ContactField, ContactId, ContactNews, ContactPlaceId, ContactRecord,
    GroupKey, GroupMember, GroupRecord, NewItemKey, RemoteId, StoredContact, Timestamp,
};
use rusqlite::params;

use super::rows::{self, GroupRow, PersonRow, PlaceRow};
use super::shown::{self, Touched};
use super::sought;
use crate::calendars::changes::ItemCall;
use crate::calendars::large::Safe;
use crate::calendars::outcomes::look_for_lost;
use crate::calendars::rows::ChangeRow;
use crate::db::Db;
use crate::{Store, StoreError};

/// So many news are stored at once, and so much is taken away at once.
const PIECE: usize = 100;

/// For how long after a call of ours a list can still say what was before it. Google names some minutes.
pub(super) const LAG: i64 = 3_600_000;

/// For how long it is known that we deleted something.
pub(super) const KNOWN_DELETED: i64 = 24 * 3_600_000;
/// So long what only this computer knows of a contact is kept, in milliseconds, when a list doesn't name it any more. A server that has nobody for a
/// moment says the same as one where everybody was deleted.
pub(super) const MISSED: i64 = 30 * 24 * 3_600_000;

/// What a round of changes brought, as `ContactRound` of the provider says it. `Debug` shows nobody.
#[derive(Clone, PartialEq, Eq)]
pub struct ContactPage {
    /// What is new, in this order.
    pub news: Vec<ContactNews>,
    /// Where the next one begins.
    pub cursor: String,
    /// It is a reading from the start, or a part of one.
    pub is_full: bool,
    /// Such a reading begins with it.
    pub begins: bool,
    /// So many entries did not say whom they are about.
    pub unnamed: usize,
    /// There is more now.
    pub has_more: bool,
    /// These did not come for too long.
    pub stuck: Vec<RemoteId>,
}

impl std::fmt::Debug for ContactPage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ContactPage")
            .field("news", &self.news.len())
            .field("is_full", &self.is_full)
            .field("begins", &self.begins)
            .field("unnamed", &self.unnamed)
            .field("has_more", &self.has_more)
            .field("stuck", &self.stuck.len())
            .finish_non_exhaustive()
    }
}

/// Whose news it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum From {
    /// Of a list, which can lag behind.
    Round,
    /// One contact, asked for by itself.
    Whole,
    OurCall,
}

/// Which part of a page is stored in a transaction.
#[derive(Debug, Clone, Copy)]
struct Part {
    is_first: bool,
    is_last: bool,
}

/// How a part ended.
enum Stored {
    /// It is stored, and with the last one the cursor.
    All,
    /// There is more to take away before the cursor can be stored.
    MoreToTakeAway,
    /// The address book is not there any more.
    NoPlace,
}

impl Store {
    /// Stores a page of an address book's changes, and with the last of it the cursor. `false` when the address book is not there
    /// any more: then the page is for nothing. Others are served in between.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`]. The cursor is not stored then, and the same round can be asked for again.
    pub async fn apply_contact_page(
        &self,
        place: ContactPlaceId,
        page: ContactPage,
        now: Timestamp,
    ) -> Result<bool, StoreError> {
        let mut page = page;
        let mut news = settled(std::mem::take(&mut page.news));
        let page = Arc::new(page);
        let mut is_first = true;
        loop {
            let rest = news.split_off(news.len().min(PIECE));
            let part = Part {
                is_first,
                is_last: rest.is_empty(),
            };
            let page = Arc::clone(&page);
            let stored = self.step_with(Safe::Later, news, move |db, news| {
                apply(db, place, &page, news, part, now)
            });
            match stored.await? {
                Stored::NoPlace => return Ok(false),
                Stored::All if part.is_last => return Ok(true),
                Stored::All | Stored::MoreToTakeAway => {}
            }
            is_first = false;
            news = rest;
        }
    }

    /// Stores what the server said when one contact was asked for by itself ([`Store::contacts_to_read`]).
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`]; nothing is stored then.
    pub async fn put_read_contact(
        &self,
        contact: ContactId,
        news: ContactNews,
        now: Timestamp,
    ) -> Result<(), StoreError> {
        self.step_with(Safe::Later, vec![news], move |db, news| {
            read_whole(db, contact, news, now)
        })
        .await
    }
}

/// The news without a removal of what the same page brings again, under the same id or another one: it is the same contact, with what this
/// computer knows of it. What a server says of an old id can stand before what it says of the new one.
fn settled(mut news: Vec<ContactNews>) -> Vec<ContactNews> {
    let mut comes_again = BTreeSet::new();
    news.reverse();
    news.retain(|one| match one {
        ContactNews::Contact(stored) => {
            comes_again.insert(stored.contact.id.clone());
            true
        }
        ContactNews::Renamed { from, .. } => {
            comes_again.insert(from.clone());
            true
        }
        ContactNews::Removed(id) => !comes_again.contains(id),
        _ => true,
    });
    news.reverse();
    news
}

pub(super) fn last_pass(db: Db<'_>) -> Result<i64, StoreError> {
    let last = db.first("SELECT last FROM sync_passes WHERE id = 1", [], |row| {
        row.get(0)
    })?;
    last.ok_or_else(|| db.invalid("sync_passes", "last"))
}

fn apply(
    db: Db<'_>,
    place: ContactPlaceId,
    page: &ContactPage,
    news: &[ContactNews],
    part: Part,
    now: Timestamp,
) -> Result<Stored, StoreError> {
    let Some(mut place) = PlaceRow::of(db, place.raw())? else {
        return Ok(Stored::NoPlace);
    };
    if part.is_first && page.is_full && (page.begins || !place.is_pass_open) {
        db.run("UPDATE sync_passes SET last = last + 1 WHERE id = 1", [])?;
        place.pass = last_pass(db)?;
        place.is_pass_open = true;
        place.unnamed = 0;
    }
    if part.is_first && place.is_pass_open {
        let unnamed = i64::try_from(page.unnamed).unwrap_or(i64::MAX);
        place.unnamed = place.unnamed.saturating_add(unnamed);
    }
    let mut touched = Touched::default();
    take(db, &place, news, From::Round, now, &mut touched)?;
    let is_through = part.is_last && !page.has_more;
    if is_through && place.is_pass_open && place.unnamed == 0 {
        let is_more = take_away(db, &place, now, &mut touched)?;
        if is_more {
            place.write(db)?;
            shown::work_out(db, touched)?;
            return Ok(Stored::MoreToTakeAway);
        }
    }
    if part.is_last {
        for id in &page.stuck {
            db.run(
                "UPDATE contacts SET stuck_since = coalesce(stuck_since, ?3) WHERE place_id = ?1 AND remote_id = ?2",
                params![place.id, id.as_str(), now.unix_millis()],
            )?;
        }
        if is_through {
            place.is_pass_open = false;
            place.synced_at = Some(now.unix_millis());
        }
        place.cursor = Some(page.cursor.clone());
    }
    place.write(db)?;
    shown::work_out(db, touched)?;
    if part.is_last {
        look_for_lost(db)?;
        sought::ask(db, now)?;
    }
    Ok(Stored::All)
}

fn read_whole(
    db: Db<'_>,
    contact: ContactId,
    news: &[ContactNews],
    now: Timestamp,
) -> Result<(), StoreError> {
    let Some(row) = PersonRow::of(db, contact.raw())? else {
        return Ok(());
    };
    let Some(place) = PlaceRow::of(db, row.place)? else {
        return Ok(());
    };
    let mut touched = Touched::default();
    if let [ContactNews::Contact(stored)] = news
        && stored.contact.id.as_str() != row.remote
    {
        let mut taking = Taking::new(db, &place, From::Whole, now, &mut touched)?;
        taking.rename(&row, &stored.contact.id)?;
        let from = rows::remote(db, &row.remote)?;
        sought::found(db, &row.account, &from, &stored.contact.id)?;
    }
    take(db, &place, news, From::Whole, now, &mut touched)?;
    // Whatever came, it was asked for: one that cannot be read is not asked for again and again.
    db.run("UPDATE contacts SET to_read = 0 WHERE id = ?1", [row.id])?;
    touched.contacts.insert(row.id);
    shown::work_out(db, touched)?;
    look_for_lost(db)?;
    sought::ask(db, now)
}

/// The end of a reading from the start: some of what it did not name goes. Whether there is more.
fn take_away(
    db: Db<'_>,
    place: &PlaceRow,
    now: Timestamp,
    touched: &mut Touched,
) -> Result<bool, StoreError> {
    let since = now.unix_millis() - LAG;
    let most = i64::try_from(PIECE).unwrap_or(i64::MAX);
    let people: Vec<i64> = db.all(
        "SELECT c.id FROM contacts AS c WHERE c.place_id = ?1 AND c.seen_pass < ?2 AND (c.written_at IS NULL OR c.ours_at IS NULL OR c.ours_at < ?3) \
           AND (c.to_read = 1 OR EXISTS (SELECT 1 FROM contact_texts AS t WHERE t.contact_id = c.id)) LIMIT ?4",
        params![place.id, place.pass, since, most],
        |row| row.get(0),
    )?;
    for id in &people {
        forget_text(db, *id, touched)?;
        db.run(
            "UPDATE contacts SET missed_since = ?2 WHERE id = ?1 AND (is_star_here = 1 OR EXISTS ( \
               SELECT 1 FROM contacts_apart WHERE one = ?1 UNION ALL SELECT 1 FROM contacts_apart WHERE other = ?1))",
            params![id, now.unix_millis()],
        )?;
    }
    let missed: Vec<i64> = db.all(
        "SELECT id FROM contacts WHERE place_id = ?1 AND missed_since NOT BETWEEN ?2 AND ?3",
        params![place.id, now.unix_millis() - MISSED, now.unix_millis()],
        |row| row.get(0),
    )?;
    for id in missed {
        forget_text(db, id, touched)?;
    }
    // What we made or changed just now need not be on the list yet. Whether it is there is asked once the list has to know it.
    db.run(
        "UPDATE contacts SET to_read = 1 WHERE place_id = ?1 AND seen_pass < ?2 AND written_at IS NOT NULL AND ours_at >= ?3 AND to_read = 0",
        params![place.id, place.pass, since],
    )?;
    let groups: Vec<i64> = db.all(
        "SELECT id FROM contact_groups WHERE place_id = ?1 AND seen_pass < ?2 AND record IS NOT NULL LIMIT ?3",
        params![place.id, place.pass, most],
        |row| row.get(0),
    )?;
    for id in &groups {
        forget_group(db, *id, touched)?;
    }
    Ok(people.len() == PIECE || groups.len() == PIECE)
}

/// The server has a contact no more. Its row stays while something waits for it.
fn forget_text(db: Db<'_>, contact: i64, touched: &mut Touched) -> Result<(), StoreError> {
    db.run("DELETE FROM contact_texts WHERE contact_id = ?1", [contact])?;
    db.run(
        "UPDATE contacts SET to_read = 0, written_at = NULL, ours_at = NULL, missed_since = NULL WHERE id = ?1",
        [contact],
    )?;
    touched.contacts.insert(contact);
    Ok(())
}

/// The server has a group no more.
fn forget_group(db: Db<'_>, group: i64, touched: &mut Touched) -> Result<(), StoreError> {
    touch_members(db, group, touched)?;
    db.run(
        "DELETE FROM contact_group_says WHERE group_id = ?1",
        [group],
    )?;
    db.run(
        "UPDATE contact_groups SET record = NULL, ours_at = NULL WHERE id = ?1",
        [group],
    )?;
    Ok(())
}

fn touch_members(db: Db<'_>, group: i64, touched: &mut Touched) -> Result<(), StoreError> {
    let members: Vec<i64> = db.all(
        "SELECT contact_id FROM group_members WHERE group_id = ?1",
        [group],
        |row| row.get(0),
    )?;
    touched.contacts.extend(members);
    touched.groups.insert(group);
    Ok(())
}

/// Stores news, in their order.
pub(super) fn take(
    db: Db<'_>,
    place: &PlaceRow,
    news: &[ContactNews],
    from: From,
    now: Timestamp,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    let mut taking = Taking::new(db, place, from, now, touched)?;
    for one in news {
        match one {
            ContactNews::Contact(stored) => taking.contact(stored)?,
            ContactNews::Group(record) => taking.group(record)?,
            ContactNews::AllGroups(groups) => taking.all_groups(groups)?,
            ContactNews::Removed(id) => taking.removed(id)?,
            ContactNews::Renamed { from, to } => {
                if let Some(row) = PersonRow::anywhere(db, &taking.account, from.as_str())? {
                    taking.rename(&row, to)?;
                }
                sought::found(db, &taking.account, from, to)?;
            }
            ContactNews::Unreadable(id) => taking.name(id)?,
            ContactNews::Members {
                group,
                joined,
                left,
            } => taking.members(group, joined, left)?,
            ContactNews::Favourite { id, is_favourite } => taking.favourite(id, *is_favourite)?,
        }
    }
    Ok(())
}

pub(super) struct Taking<'a, 't> {
    db: Db<'a>,
    place: &'a PlaceRow,
    account: String,
    from: From,
    now: i64,
    pass: i64,
    touched: &'t mut Touched,
}

impl<'a, 't> Taking<'a, 't> {
    pub(super) fn new(
        db: Db<'a>,
        place: &'a PlaceRow,
        from: From,
        now: Timestamp,
        touched: &'t mut Touched,
    ) -> Result<Self, StoreError> {
        Ok(Self {
            db,
            place,
            account: place.account.to_string(),
            from,
            now: now.unix_millis(),
            pass: last_pass(db)?,
            touched,
        })
    }

    /// Whether a call of ours was so short a while ago that a list need not know it.
    const fn is_recent(&self, ours_at: Option<i64>) -> bool {
        match ours_at {
            Some(at) => at > self.now - LAG,
            None => false,
        }
    }

    /// It is there, whatever it is.
    fn name(&self, id: &RemoteId) -> Result<(), StoreError> {
        for table in ["contacts", "contact_groups"] {
            self.db.run(
                &format!(
                    "UPDATE {table} SET seen_pass = ?3 WHERE place_id = ?1 AND remote_id = ?2"
                ),
                params![self.place.id, id.as_str(), self.pass],
            )?;
        }
        Ok(())
    }

    /// The row of a contact: one that is in another address book of the account has moved here, with all that hangs on it.
    fn row(&mut self, id: &RemoteId) -> Result<PersonRow, StoreError> {
        if let Some(row) = PersonRow::named(self.db, self.place.id, id.as_str())? {
            return Ok(row);
        }
        let Some(row) = PersonRow::anywhere(self.db, &self.account, id.as_str())? else {
            return rows::insert(self.db, self.place, id.as_str());
        };
        // A change of a group names the group's address book, and speaks of people of others too: that moves nobody.
        if self.from == From::OurCall && rows::is_place_there(self.db, row.place)? {
            return Ok(row);
        }
        self.db.run(
            "UPDATE contacts SET place_id = ?2 WHERE id = ?1",
            [row.id, self.place.id],
        )?;
        self.touched.contacts.insert(row.id);
        let here = rows::remote(self.db, &self.place.remote)?;
        for change in ChangeRow::naming_contact(self.db, row.id)? {
            let ItemCall::Contact(call) = &change.call else {
                continue;
            };
            if change.has_begun {
                continue;
            }
            let call = call.in_place(id, &here);
            change.set_call(self.db, &ItemCall::Contact(call))?;
            if change.contact == Some(row.id) {
                self.db.run(
                    "UPDATE item_changes SET place_id = ?2 WHERE id = ?1",
                    [change.id, self.place.id],
                )?;
            }
        }
        Ok(PersonRow {
            place: self.place.id,
            ..row
        })
    }

    fn was_deleted(&self, id: &RemoteId, since: i64) -> Result<bool, StoreError> {
        self.db.exists(
            "SELECT 1 FROM contact_deletions WHERE place_id = ?1 AND remote_id = ?2 AND at >= ?3",
            params![self.place.id, id.as_str(), since],
        )
    }

    fn contact(&mut self, stored: &StoredContact) -> Result<(), StoreError> {
        let id = &stored.contact.id;
        let written = stored.contact.written_at.map(Timestamp::unix_millis);
        if let Some(written) = written {
            if self.from == From::Round && self.was_deleted(id, written)? {
                return Ok(());
            }
            self.db.run(
                "DELETE FROM contact_deletions WHERE place_id = ?1 AND remote_id = ?2",
                params![self.place.id, id.as_str()],
            )?;
        }
        if let Some(group) = GroupRow::named(self.db, self.place.id, id.as_str())?
            && group.record.is_some()
        {
            forget_group(self.db, group.id, self.touched)?;
        }
        let row = self.row(id)?;
        let before = rows::text(self.db, row.id)?;
        if self.is_late(&row, written, before.as_ref(), &stored.contact)? {
            return self.name(id);
        }
        let mut stored = stored.clone();
        if let Some(before) = &before
            && self.from != From::Whole
        {
            keep_whole(&mut stored.contact, &before.card);
        }
        let is_new = rows::write_text(self.db, row.id, &stored)?;
        let is_whole = stored.contact.in_part.is_empty() || self.from == From::Whole;
        // A part that says nothing new needs nobody to ask once more.
        let to_read = if is_whole {
            Some(false)
        } else {
            is_new.then_some(true)
        };
        let ours_at = (self.from == From::OurCall).then_some(self.now);
        let member = stored.contact.uid.as_deref().unwrap_or(id.as_str());
        self.db.run(
            "UPDATE contacts SET written_at = ?2, ours_at = ?3, seen_pass = ?4, stuck_since = NULL, missed_since = NULL, \
               to_read = coalesce(?5, to_read), member_id = ?6 WHERE id = ?1",
            params![row.id, written, ours_at, self.pass, to_read, member],
        )?;
        if member != row.member {
            // Somebody new has no name for groups with an id until the server says it, and may be meant to join one already.
            let uid = Some(member).filter(|uid| *uid != id.as_str());
            for change in ChangeRow::naming_contact(self.db, row.id)? {
                if let ItemCall::Contact(call) = &change.call {
                    let call = call.renamed(id, id, uid);
                    change.set_call(self.db, &ItemCall::Contact(call))?;
                }
            }
        }
        if is_new || member != row.member || before.is_none() {
            self.touched.contacts.insert(row.id);
        }
        Ok(())
    }

    /// Whether what a server says of a contact is older than what is stored. A change of ours that touches no more than a group or a
    /// star says no time: for a while a list with the same time as before is one of before. A server that names no time at all has lists that
    /// know everything, but for a reading that began before the call.
    fn is_late(
        &self,
        row: &PersonRow,
        written: Option<i64>,
        before: Option<&ContactRecord>,
        now: &ContactRecord,
    ) -> Result<bool, StoreError> {
        let Some(before) = before else {
            return Ok(false);
        };
        let (Some(written), Some(known)) = (written, row.written_at) else {
            let is_of_before = self.from == From::Round
                && self.place.is_pass_open
                && row.ours_at.is_some()
                && row.seen_pass >= self.place.pass;
            return if is_of_before && before != now {
                self.read_by_itself(row)
            } else {
                Ok(false)
            };
        };
        if self.from == From::OurCall || written > known {
            return Ok(false);
        }
        if written < known {
            return Ok(true);
        }
        if self.from == From::Round && self.is_recent(row.ours_at) && before != now {
            self.read_by_itself(row)
        } else {
            Ok(false)
        }
    }

    /// It is late, unless somebody changed the same: then the contact itself says it.
    fn read_by_itself(&self, row: &PersonRow) -> Result<bool, StoreError> {
        self.db
            .run("UPDATE contacts SET to_read = 1 WHERE id = ?1", [row.id])?;
        Ok(true)
    }

    fn group(&mut self, record: &GroupRecord) -> Result<(), StoreError> {
        let id = &record.id;
        if let Some(contact) = PersonRow::named(self.db, self.place.id, id.as_str())? {
            forget_text(self.db, contact.id, self.touched)?;
        }
        let row = GroupRow::named(self.db, self.place.id, id.as_str())?;
        let row = if let Some(row) = row {
            row.id
        } else {
            self.db.run(
                "INSERT INTO contact_groups (account_id, place_id, remote_id) VALUES (?1, ?2, ?3)",
                params![self.account, self.place.id, id.as_str()],
            )?;
            self.db.connection.last_insert_rowid()
        };
        let text = record
            .to_stored()
            .map_err(|_| self.db.invalid("contact_groups", "record"))?;
        let is_new = self.db.run(
            "UPDATE contact_groups SET record = ?2 WHERE id = ?1 AND record IS NOT ?2",
            params![row, text],
        )? > 0;
        let ours_at = (self.from == From::OurCall).then_some(self.now);
        self.db.run(
            "UPDATE contact_groups SET seen_pass = ?2, ours_at = ?3 WHERE id = ?1",
            params![row, self.pass, ours_at],
        )?;
        if !is_new {
            return Ok(());
        }
        self.touched.groups.insert(row);
        self.says(row, record)
    }

    /// Whom a group names, in place of whom it named.
    fn says(&mut self, group: i64, record: &GroupRecord) -> Result<(), StoreError> {
        let before: Vec<String> = self.db.all(
            "SELECT member FROM contact_group_says WHERE group_id = ?1",
            [group],
            |row| row.get(0),
        )?;
        let before: BTreeSet<_> = before.into_iter().collect();
        let members = record.members.iter().flatten();
        let now: BTreeSet<_> = members
            .filter_map(|member| match member {
                GroupMember::Contact(uid) => Some(uid.clone()),
                GroupMember::Address(_) | GroupMember::Unknown => None,
            })
            .collect();
        for member in before.difference(&now) {
            self.db.run(
                "DELETE FROM contact_group_says WHERE group_id = ?1 AND member = ?2",
                params![group, member],
            )?;
        }
        for member in now.difference(&before) {
            self.db.run(
                "INSERT INTO contact_group_says (group_id, member) VALUES (?1, ?2)",
                params![group, member],
            )?;
        }
        for member in before.symmetric_difference(&now) {
            let people: Vec<i64> = self.db.all(
                "SELECT id FROM contacts WHERE account_id = ?1 AND member_id = ?2",
                [&self.account, member],
                |row| row.get(0),
            )?;
            self.touched.contacts.extend(people);
        }
        Ok(())
    }

    fn all_groups(&mut self, groups: &[GroupRecord]) -> Result<(), StoreError> {
        for record in groups {
            if self.was_deleted(&record.id, self.now - LAG)? {
                continue;
            }
            let row = GroupRow::named(self.db, self.place.id, record.id.as_str())?;
            let known = row.as_ref().map(|row| row.record(self.db)).transpose()?;
            let is_late = row.is_some_and(|row| self.is_recent(row.ours_at))
                && known
                    .flatten()
                    .as_ref()
                    .is_some_and(|known| known != record);
            if is_late {
                self.name(&record.id)?;
            } else {
                self.group(record)?;
            }
        }
        let named: BTreeSet<_> = groups.iter().map(|one| one.id.as_str()).collect();
        let there: Vec<(i64, String, Option<i64>)> = self.db.all(
            "SELECT id, remote_id, ours_at FROM contact_groups WHERE place_id = ?1 AND record IS NOT NULL",
            [self.place.id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        for (group, remote, ours_at) in there {
            if named.contains(remote.as_str()) {
                continue;
            }
            if self.is_recent(ours_at) {
                self.db.run(
                    "UPDATE contact_groups SET seen_pass = ?2 WHERE id = ?1",
                    [group, self.pass],
                )?;
            } else {
                forget_group(self.db, group, self.touched)?;
            }
        }
        Ok(())
    }

    fn removed(&mut self, id: &RemoteId) -> Result<(), StoreError> {
        let mut at = self.now;
        // A list speaks of its own address book only, a call of ours of anybody it named.
        let row = match self.from {
            From::OurCall => PersonRow::anywhere(self.db, &self.account, id.as_str())?,
            From::Round | From::Whole => PersonRow::named(self.db, self.place.id, id.as_str())?,
        };
        let place = row.as_ref().map_or(self.place.id, |row| row.place);
        if let Some(row) = row {
            // By the server's clock it can have been written later than it is now by ours.
            at = at.max(row.written_at.unwrap_or(at));
            forget_text(self.db, row.id, self.touched)?;
        }
        if let Some(group) = GroupRow::named(self.db, self.place.id, id.as_str())? {
            forget_group(self.db, group.id, self.touched)?;
        }
        if self.from == From::OurCall {
            self.db.run(
                "DELETE FROM contact_deletions WHERE at < ?1",
                [self.now - KNOWN_DELETED],
            )?;
            self.db.run(
                "INSERT INTO contact_deletions (place_id, remote_id, at) VALUES (?1, ?2, ?3) \
                 ON CONFLICT (place_id, remote_id) DO UPDATE SET at = excluded.at",
                params![place, id.as_str(), at],
            )?;
        }
        Ok(())
    }

    /// A contact has another id from now on. The row stays the same one, so everything that hangs on it does; one that is
    /// there under the new id is taken in.
    pub(super) fn rename(&mut self, row: &PersonRow, to: &RemoteId) -> Result<(), StoreError> {
        if row.remote == to.as_str() {
            return Ok(());
        }
        self.touched.contacts.insert(row.id);
        for change in ChangeRow::of_contact(self.db, row.id)? {
            crate::calendars::changes::renumbered(self.db, &change)?;
        }
        let mut member = if row.member == row.remote {
            to.as_str().to_owned()
        } else {
            row.member.clone()
        };
        if let Some(other) = PersonRow::anywhere(self.db, &self.account, to.as_str())? {
            member.clone_from(&other.member);
            self.take_in(row.id, &other)?;
        }
        self.db.run(
            "UPDATE contacts SET remote_id = ?2, member_id = ?3 WHERE id = ?1",
            params![row.id, to.as_str(), member],
        )?;
        let uid = (member != to.as_str()).then_some(member.as_str());
        let from = rows::remote(self.db, &row.remote)?;
        for change in ChangeRow::naming_contact(self.db, row.id)? {
            if let ItemCall::Contact(call) = &change.call {
                let call = call.renamed(&from, to, uid);
                change.set_call(self.db, &ItemCall::Contact(call))?;
            }
        }
        Ok(())
    }

    /// `other` is the same contact as `row`, which takes over everything that hangs on it.
    fn take_in(&mut self, row: i64, other: &PersonRow) -> Result<(), StoreError> {
        let db = self.db;
        let old = rows::remote(db, &other.remote)?;
        for change in ChangeRow::naming_contact(db, other.id)? {
            if let ItemCall::Contact(call) = &change.call {
                // Its own id is the one that stays.
                let call = call.renamed(
                    &old,
                    &old,
                    Some(&other.member)
                        .filter(|uid| **uid != other.remote)
                        .map(String::as_str),
                );
                change.set_call(db, &ItemCall::Contact(call))?;
            }
        }
        touch_groups(db, other.id, self.touched)?;
        for table in ["item_changes", "item_change_links"] {
            db.run(
                &format!("UPDATE {table} SET contact_id = ?1 WHERE contact_id = ?2"),
                [row, other.id],
            )?;
        }
        db.run(
            "INSERT OR IGNORE INTO contacts_apart (one, other) \
             SELECT min(?1, CASE one WHEN ?2 THEN other ELSE one END), max(?1, CASE one WHEN ?2 THEN other ELSE one END) \
             FROM contacts_apart WHERE (one = ?2 OR other = ?2) AND one <> ?1 AND other <> ?1",
            [row, other.id],
        )?;
        let has_text = db.exists(
            "SELECT 1 FROM contact_texts WHERE contact_id = ?1",
            [other.id],
        )?;
        if has_text {
            db.run("DELETE FROM contact_texts WHERE contact_id = ?1", [row])?;
            db.run(
                "UPDATE contact_texts SET contact_id = ?1 WHERE contact_id = ?2",
                [row, other.id],
            )?;
        }
        db.run(
            "UPDATE contacts SET written_at = o.written_at, ours_at = o.ours_at, seen_pass = o.seen_pass, to_read = o.to_read, \
               place_id = o.place_id, stuck_since = o.stuck_since, missed_since = o.missed_since, is_star_here = max(contacts.is_star_here, o.is_star_here) \
             FROM contacts AS o WHERE contacts.id = ?1 AND o.id = ?2",
            [row, other.id],
        )?;
        // Whoever was one person with it is looked at again.
        self.touched.affected.before(db, other.id)?;
        db.run("DELETE FROM contacts WHERE id = ?1", [other.id])?;
        Ok(())
    }

    /// Somebody a call named whom nobody knows yet: they are asked for by themselves.
    fn unknown(&self, id: &RemoteId) -> Result<(), StoreError> {
        rows::insert(self.db, self.place, id.as_str())?;
        self.db.run(
            "UPDATE contacts SET to_read = 1, seen_pass = ?3 WHERE place_id = ?1 AND remote_id = ?2",
            params![self.place.id, id.as_str(), self.pass],
        )?;
        Ok(())
    }

    /// Writes one thing about a contact that is known; one that is not is asked for.
    fn one_thing(
        &mut self,
        id: &RemoteId,
        change: impl FnOnce(&mut ContactRecord),
    ) -> Result<(), StoreError> {
        let row = PersonRow::anywhere(self.db, &self.account, id.as_str())?;
        let Some(row) = row else {
            return self.unknown(id);
        };
        self.touched.contacts.insert(row.id);
        let Some(mut record) = rows::text(self.db, row.id)? else {
            self.db.run(
                "UPDATE contacts SET to_read = 1, seen_pass = ?2 WHERE id = ?1",
                [row.id, self.pass],
            )?;
            return Ok(());
        };
        let before = record.clone();
        change(&mut record);
        if record != before {
            rows::write_record(self.db, row.id, &record)?;
        }
        let ours_at = (self.from == From::OurCall).then_some(self.now);
        self.db.run(
            "UPDATE contacts SET seen_pass = ?2, ours_at = coalesce(?3, ours_at) WHERE id = ?1",
            params![row.id, self.pass, ours_at],
        )?;
        Ok(())
    }

    fn members(
        &mut self,
        group: &GroupKey,
        joined: &[RemoteId],
        left: &[RemoteId],
    ) -> Result<(), StoreError> {
        for id in joined {
            self.one_thing(id, |record| {
                if !record.groups.contains(group) {
                    record.groups.push(group.clone());
                }
            })?;
        }
        for id in left.iter().filter(|id| !joined.contains(id)) {
            self.one_thing(id, |record| record.groups.retain(|one| one != group))?;
        }
        Ok(())
    }

    fn favourite(&mut self, id: &RemoteId, is_favourite: bool) -> Result<(), StoreError> {
        self.one_thing(id, |record| record.is_favourite = is_favourite)
    }
}

fn touch_groups(db: Db<'_>, contact: i64, touched: &mut Touched) -> Result<(), StoreError> {
    let groups: Vec<i64> = db.all(
        "SELECT group_id FROM group_members WHERE contact_id = ?1",
        [contact],
        |row| row.get(0),
    )?;
    touched.groups.extend(groups);
    Ok(())
}

/// A group that was made here has its id: the row that waited is that one.
pub(super) fn group_has_id(
    db: Db<'_>,
    group: i64,
    to: &RemoteId,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    let Some(row) = GroupRow::of(db, group)? else {
        return Ok(());
    };
    let Some(place) = row.place else {
        return Ok(());
    };
    if row.remote.as_deref() == Some(to.as_str()) {
        return Ok(());
    }
    let from = row.key(db)?;
    if let Some(other) = GroupRow::named(db, place, to.as_str())? {
        take_group_in(db, group, &other, touched)?;
    }
    db.run(
        "UPDATE contact_groups SET remote_id = ?2 WHERE id = ?1",
        params![group, to.as_str()],
    )?;
    regroup(db, group, &from, &GroupKey::Item(to.clone()), touched)
}

/// A group that is only a name has another one: the row stays the same, or takes in the one that has the name already.
pub(super) fn group_has_name(
    db: Db<'_>,
    group: i64,
    to: &str,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    let Some(row) = GroupRow::of(db, group)? else {
        return Ok(());
    };
    let key = rows::name_key(db, &row.account, to)?;
    let from = row.key(db)?;
    let to = GroupKey::Name(to.to_owned());
    if let Some(other) = GroupRow::meant(db, &row.account, &to)?
        && other.id != group
    {
        take_group_in(db, group, &other, touched)?;
    }
    db.run(
        "UPDATE contact_groups SET name_key = ?2 WHERE id = ?1",
        params![group, key],
    )?;
    regroup(db, group, &from, &to, touched)
}

/// The changes that name a group name it by what it is known by from now on.
fn regroup(
    db: Db<'_>,
    group: i64,
    from: &GroupKey,
    to: &GroupKey,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    touch_members(db, group, touched)?;
    for change in ChangeRow::naming_group(db, group)? {
        if let ItemCall::Contact(call) = &change.call {
            let call = call.regrouped(from, to);
            change.set_call(db, &ItemCall::Contact(call))?;
        }
    }
    Ok(())
}

/// `other` is the same group as `row`, which takes over what the server says of it and what waits.
fn take_group_in(
    db: Db<'_>,
    row: i64,
    other: &GroupRow,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    touch_members(db, other.id, touched)?;
    touched.groups.remove(&other.id);
    for (table, column) in [
        ("item_changes", "group_id"),
        ("item_change_links", "group_id"),
    ] {
        db.run(
            &format!("UPDATE {table} SET {column} = ?1 WHERE {column} = ?2"),
            [row, other.id],
        )?;
    }
    db.run(
        "UPDATE contact_groups SET record = coalesce(o.record, contact_groups.record), seen_pass = o.seen_pass, ours_at = o.ours_at \
         FROM contact_groups AS o WHERE contact_groups.id = ?1 AND o.id = ?2",
        [row, other.id],
    )?;
    if other.record.is_some() {
        db.run("DELETE FROM contact_group_says WHERE group_id = ?1", [row])?;
        db.run(
            "UPDATE contact_group_says SET group_id = ?1 WHERE group_id = ?2",
            [row, other.id],
        )?;
    }
    db.run("DELETE FROM contact_groups WHERE id = ?1", [other.id])?;
    Ok(())
}

/// What was read in part stays as it is known whole, when the part can be the beginning of it.
fn keep_whole(now: &mut ContactRecord, before: &ContactCard) {
    fn text(now: &mut String, before: &str) {
        // Some say that there is more.
        let part = now.trim_end_matches(['.', '\u{2026}']).trim_end();
        if before.len() > now.len() && before.starts_with(part) {
            before.clone_into(now);
        }
    }
    fn list<T: Clone + PartialEq>(now: &mut Vec<T>, before: &[T]) {
        if before.len() > now.len() && before.starts_with(now) {
            *now = before.to_vec();
        }
    }
    let card = &mut now.card;
    for field in &now.in_part {
        match field {
            ContactField::Name => {
                let (now, before) = (&mut card.name, &before.name);
                text(&mut now.given, &before.given);
                text(&mut now.middle, &before.middle);
                text(&mut now.family, &before.family);
                text(&mut now.prefix, &before.prefix);
                text(&mut now.suffix, &before.suffix);
            }
            ContactField::Nickname => text(&mut card.nickname, &before.nickname),
            ContactField::Company => text(&mut card.company, &before.company),
            ContactField::Department => text(&mut card.department, &before.department),
            ContactField::JobTitle => text(&mut card.job_title, &before.job_title),
            ContactField::Emails => list(&mut card.emails, &before.emails),
            ContactField::Phones => list(&mut card.phones, &before.phones),
            ContactField::Addresses => list(&mut card.addresses, &before.addresses),
            ContactField::Pages => list(&mut card.pages, &before.pages),
            ContactField::Chats => list(&mut card.chats, &before.chats),
            ContactField::Birthday => {
                if card.birthday == ContactDay::Unsaid {
                    card.birthday.clone_from(&before.birthday);
                }
            }
            ContactField::Notes => text(&mut card.notes, &before.notes),
        }
    }
}

/// The id under which something new was made.
pub(super) fn new_id(news: &[ContactNews], key: &NewItemKey) -> Option<(RemoteId, bool)> {
    let own = key.as_id();
    news.iter().find_map(|one| match one {
        ContactNews::Contact(stored) if Some(&stored.contact.id) != own.as_ref() => {
            Some((stored.contact.id.clone(), false))
        }
        ContactNews::Group(record) if Some(&record.id) != own.as_ref() => {
            Some((record.id.clone(), true))
        }
        _ => None,
    })
}
