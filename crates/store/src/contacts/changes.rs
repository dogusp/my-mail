//! What the user wants of contacts and groups. The rows, their states and their order are those of every change
//! (`calendars/changes.rs`); here is what is different: whom a call names beside its own contact or group, and who has to wait for
//! whom because of that.

use std::collections::BTreeSet;

use my_mail_model::{ContactCall, ContactField, ContactWork, GroupKey, Member, RemoteId};
use rusqlite::params;

use super::rows::{self, GroupRow, PersonRow, PlaceRow};
use super::shown::{self, Touched};
use crate::StoreError;
use crate::calendars::changes::{ItemCall, ItemState, ItemsAdded, NewItemChange, Placed};
use crate::calendars::rows::ChangeRow;
use crate::db::Db;

/// What a link says ([`super::schema`]): somebody joins a group with the change.
pub(super) const JOINS: i64 = 0;
/// Somebody leaves it.
pub(super) const LEAVES: i64 = 1;
/// Somebody is in the group the change is about.
pub(super) const IN_IT: i64 = 2;

/// Whom a change is about.
#[derive(Debug, Default)]
pub(crate) struct About {
    pub(crate) place: Option<i64>,
    pub(crate) contact: Option<i64>,
    pub(crate) group: Option<i64>,
    links: Vec<Link>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Linked {
    Contact(i64),
    Group(i64),
}

#[derive(Debug, Clone, Copy)]
struct Link {
    what: i64,
    who: Linked,
}

/// Whom a stored change is about, so that many can be compared without asking each time.
#[derive(Debug, Default)]
pub(crate) struct Who {
    contact: Option<i64>,
    group: Option<i64>,
    links: Vec<Linked>,
}

impl Who {
    pub(crate) fn of(db: Db<'_>, change: &ChangeRow) -> Result<Self, StoreError> {
        if !matches!(change.call, ItemCall::Contact(_)) {
            return Ok(Self::default());
        }
        let links = db.all(
            "SELECT contact_id, group_id FROM item_change_links WHERE change_id = ?1",
            [change.id],
            |row| Ok((row.get::<_, Option<i64>>(0)?, row.get::<_, Option<i64>>(1)?)),
        )?;
        Ok(Self {
            contact: change.contact,
            group: change.group,
            links: links
                .into_iter()
                .filter_map(|(contact, group)| {
                    contact.map(Linked::Contact).or(group.map(Linked::Group))
                })
                .collect(),
        })
    }

    fn is_about(&self, who: Linked) -> bool {
        match who {
            Linked::Contact(id) => self.contact == Some(id),
            Linked::Group(id) => self.group == Some(id),
        }
    }

    fn names(&self, who: Linked) -> bool {
        self.is_about(who) || self.links.contains(&who)
    }

    fn own(&self) -> Option<Linked> {
        let contact = self.contact.map(Linked::Contact);
        contact.or(self.group.map(Linked::Group))
    }
}

fn work<'a>(one: &'a Placed<'_>) -> Option<&'a ContactWork> {
    match &one.change.call {
        ItemCall::Contact(call) => Some(&call.work),
        _ => None,
    }
}

const fn is_stopped(state: ItemState) -> bool {
    matches!(state, ItemState::Question | ItemState::Failed)
}

/// Whether `later` deletes a contact whose place `earlier`, of the same step, gives to another one: two become one. Until the other has
/// what this one says, it is not deleted, and never when that is let go of.
fn replaces(later: &Placed<'_>, earlier: &Placed<'_>) -> bool {
    later.change.id > earlier.change.id
        && later.change.step == earlier.change.step
        && matches!(work(later), Some(ContactWork::Delete { .. }))
        && matches!(work(earlier), Some(ContactWork::Change { .. }))
}

/// Whether `later` cannot be done as long as `earlier` was not: it names what that one makes, or [replaces](replaces) it.
pub(crate) fn needs(later: &Placed<'_>, earlier: &Placed<'_>) -> bool {
    let makes = matches!(
        work(earlier),
        Some(ContactWork::Create { .. } | ContactWork::CreateGroup { .. })
    );
    replaces(later, earlier)
        || makes
            && later.change.id > earlier.change.id
            && earlier.who.own().is_some_and(|made| later.who.names(made))
}

/// Whether `later` would be nothing without what `earlier` makes. Otherwise it goes on without it.
pub(crate) fn goes_with(later: &Placed<'_>, earlier: &Placed<'_>) -> bool {
    replaces(later, earlier)
        || needs(later, earlier) && without(later.change, earlier.change).is_none()
}

/// What is left of a call when what `made` was to make is never made. `None` when that is nothing.
fn without(later: &ChangeRow, made: &ChangeRow) -> Option<ContactCall> {
    let ItemCall::Contact(call) = &later.call else {
        return None;
    };
    let ItemCall::Contact(making) = &made.call else {
        return Some(call.clone());
    };
    let id = making.key().and_then(my_mail_model::NewItemKey::as_id)?;
    match making.work {
        ContactWork::CreateGroup { .. } => call.without_group(&GroupKey::Item(id)),
        _ => call.without(&id),
    }
}

/// Whether `other` stopped and nothing is left of what it was about once `one` is done. What was never made cannot be deleted: there the user
/// lets go of its making.
pub(crate) fn ends(one: &Placed<'_>, other: &Placed<'_>) -> bool {
    matches!(
        work(one),
        Some(ContactWork::Delete { .. } | ContactWork::DeleteGroup { .. })
    ) && one.change.id > other.change.id
        && is_stopped(other.change.state)
        && !needs(one, other)
        && one.who.own().is_some_and(|who| other.who.is_about(who))
}

/// Whether `one` has to wait for `other`. Changes to the same contact, or to the same group, are done in their order, also
/// behind one that stopped: they were made on top of it. Two that only name the same person beside that are kept apart, as both
/// can write to that contact, but one that stopped holds up nobody.
pub(crate) fn waits_for(one: &Placed<'_>, other: &Placed<'_>) -> bool {
    if one.change.id == other.change.id || ends(one, other) {
        return false;
    }
    if needs(one, other) {
        return true;
    }
    let is_same = one.who.own().is_some_and(|who| other.who.is_about(who));
    let shares = [(&one.who, &other.who), (&other.who, &one.who)]
        .into_iter()
        .any(|(who, with)| {
            let own = who.own().into_iter();
            let mut names = own.chain(who.links.iter().copied());
            names.any(|named| with.names(named))
        });
    if !(is_same || shares && !is_stopped(other.change.state)) {
        return false;
    }
    // As for events: one the server was asked for already goes first.
    match (one.is_open(), other.is_open()) {
        (true, false) => false,
        (false, true) => true,
        _ => one.change.id > other.change.id,
    }
}

/// Why a change cannot be stored. `made` are the ids of what the same step makes before it.
pub(crate) fn check(
    db: Db<'_>,
    change: &NewItemChange,
    call: &ContactCall,
    made: &BTreeSet<RemoteId>,
) -> Result<Option<ItemsAdded>, StoreError> {
    let Some(place) = PlaceRow::named(db, change.account, &call.place)? else {
        return Ok(Some(ItemsAdded::Gone));
    };
    let is_there = |place: i64, id: &RemoteId| -> Result<bool, StoreError> {
        if made.contains(id) {
            return Ok(true);
        }
        let Some(row) = PersonRow::named(db, place, id.as_str())? else {
            return Ok(false);
        };
        Ok(shown::laid(db, &row)?.is_some_and(|laid| !laid.is_going))
    };
    let is_member = |member: &Member| -> Result<bool, StoreError> {
        match PlaceRow::named(db, change.account, &member.place)? {
            Some(place) => is_there(place.id, &member.id),
            None => Ok(false),
        }
    };
    let is_group = |key: &GroupKey| -> Result<bool, StoreError> {
        if let GroupKey::Item(id) = key
            && made.contains(id)
        {
            return Ok(true);
        }
        let Some(group) = GroupRow::meant(db, &place.account.to_string(), key)? else {
            return Ok(false);
        };
        db.exists(
            "SELECT 1 FROM contact_groups WHERE id = ?1 AND is_hidden = 0",
            [group.id],
        )
    };
    // A group that is a name is there as soon as somebody is in it.
    let can_be_joined = |key: &GroupKey| Ok(matches!(key, GroupKey::Name(_)) || is_group(key)?);
    let all = |members: &[Member]| -> Result<bool, StoreError> {
        for member in members {
            if !is_member(member)? {
                return Ok(false);
            }
        }
        Ok(true)
    };
    let is_sound = match &call.work {
        ContactWork::Create { groups, .. } => {
            let mut all: Result<bool, StoreError> = Ok(true);
            for group in groups {
                all = Ok(all? && can_be_joined(group)?);
            }
            all?
        }
        ContactWork::Change { id, .. }
        | ContactWork::Delete { id }
        | ContactWork::Favourite { id, .. } => is_there(place.id, id)?,
        ContactWork::CreateGroup { members, .. } => all(members)?,
        ContactWork::RenameGroup { group, members, .. }
        | ContactWork::DeleteGroup { group, members } => is_group(group)? && all(members)?,
        ContactWork::ChangeMembers { group, join, leave } => {
            can_be_joined(group)? && all(join)? && all(leave)?
        }
    };
    Ok((!is_sound).then_some(ItemsAdded::Gone))
}

/// Finds whom a call is about; somebody and a group that are new get a row. `None` when something of it is not there.
pub(crate) fn place(
    db: Db<'_>,
    change: &NewItemChange,
    call: &ContactCall,
) -> Result<Option<About>, StoreError> {
    let Some(place) = PlaceRow::named(db, change.account, &call.place)? else {
        return Ok(None);
    };
    let person = |id: &RemoteId| -> Result<Option<i64>, StoreError> {
        Ok(PersonRow::named(db, place.id, id.as_str())?.map(|row| row.id))
    };
    let (contact, group) = match &call.work {
        ContactWork::Create { key, .. } => {
            let id = key
                .as_id()
                .ok_or_else(|| db.invalid("item_changes", "new_key"))?;
            (Some(rows::insert(db, &place, id.as_str())?.id), None)
        }
        ContactWork::Change { id, .. }
        | ContactWork::Delete { id }
        | ContactWork::Favourite { id, .. } => (person(id)?, None),
        ContactWork::CreateGroup { key, .. } => {
            let id = key
                .as_id()
                .ok_or_else(|| db.invalid("item_changes", "new_key"))?;
            db.run(
                "INSERT INTO contact_groups (account_id, place_id, remote_id) VALUES (?1, ?2, ?3)",
                params![place.account.to_string(), place.id, id.as_str()],
            )?;
            (None, Some(db.connection.last_insert_rowid()))
        }
        ContactWork::RenameGroup { group, .. }
        | ContactWork::DeleteGroup { group, .. }
        | ContactWork::ChangeMembers { group, .. } => (None, group_row(db, &place, group)?),
    };
    if contact.is_none() && group.is_none() {
        return Ok(None);
    }
    Ok(links(db, &place, call)?.map(|links| About {
        place: Some(place.id),
        contact,
        group,
        links,
    }))
}

/// The row of a group. One that is only a name gets one as soon as somebody is to be in it.
fn group_row(db: Db<'_>, place: &PlaceRow, key: &GroupKey) -> Result<Option<i64>, StoreError> {
    let account = place.account.to_string();
    if let Some(group) = GroupRow::meant(db, &account, key)? {
        return Ok(Some(group.id));
    }
    let GroupKey::Name(name) = key else {
        return Ok(None);
    };
    db.run(
        "INSERT INTO contact_groups (account_id, name_key, name) VALUES (?1, ?2, ?3)",
        params![account, rows::name_key(db, &account, name)?, name],
    )?;
    Ok(Some(db.connection.last_insert_rowid()))
}

/// Whom a call names beside its own contact or group. `None` when one of them is not there.
fn links(
    db: Db<'_>,
    place: &PlaceRow,
    call: &ContactCall,
) -> Result<Option<Vec<Link>>, StoreError> {
    let mut links = Vec::new();
    let lists: &[(i64, &[Member])] = match &call.work {
        ContactWork::Create { groups, .. } => {
            let account = place.account.to_string();
            for key in groups {
                // Before a row is made for any.
                let is_there = GroupRow::meant(db, &account, key)?.is_some();
                if !is_there && matches!(key, GroupKey::Item(_)) {
                    return Ok(None);
                }
            }
            for key in groups {
                let Some(group) = group_row(db, place, key)? else {
                    return Ok(None);
                };
                links.push(Link {
                    what: JOINS,
                    who: Linked::Group(group),
                });
            }
            &[]
        }
        ContactWork::CreateGroup { members, .. } => &[(JOINS, members)],
        ContactWork::RenameGroup { members, .. } | ContactWork::DeleteGroup { members, .. } => {
            &[(IN_IT, members)]
        }
        ContactWork::ChangeMembers { join, leave, .. } => &[(JOINS, join), (LEAVES, leave)],
        ContactWork::Change { .. } | ContactWork::Delete { .. } | ContactWork::Favourite { .. } => {
            &[]
        }
    };
    for (what, members) in lists {
        for member in *members {
            let there = PlaceRow::named(db, place.account, &member.place)?;
            let row = there
                .map(|there| PersonRow::named(db, there.id, member.id.as_str()))
                .transpose()?;
            let Some(row) = row.flatten() else {
                return Ok(None);
            };
            links.push(Link {
                what: *what,
                who: Linked::Contact(row.id),
            });
        }
    }
    Ok(Some(links))
}

/// Stores whom a change names.
pub(crate) fn link(db: Db<'_>, change: i64, place: &About) -> Result<(), StoreError> {
    db.run(
        "DELETE FROM item_change_links WHERE change_id = ?1",
        [change],
    )?;
    for link in &place.links {
        let (contact, group) = match link.who {
            Linked::Contact(id) => (Some(id), None),
            Linked::Group(id) => (None, Some(id)),
        };
        db.run(
            "INSERT INTO item_change_links (change_id, what, contact_id, group_id) VALUES (?1, ?2, ?3, ?4)",
            params![change, link.what, contact, group],
        )?;
    }
    Ok(())
}

/// Another call took the place of a stopped one about the same: whom it names now. `false`, and nothing is written, when it is
/// about somebody else, or somebody it names is not there.
pub(crate) fn relink(
    db: Db<'_>,
    change: &ChangeRow,
    call: &ContactCall,
) -> Result<bool, StoreError> {
    let Some(place) = change
        .place
        .map(|place| PlaceRow::of(db, place))
        .transpose()?
        .flatten()
    else {
        return Ok(false);
    };
    let is_same_place = place.remote == call.place.as_str();
    let is_same = match &call.work {
        // It was the same key before this was asked.
        ContactWork::Create { .. } | ContactWork::CreateGroup { .. } => true,
        ContactWork::Change { id, .. }
        | ContactWork::Delete { id }
        | ContactWork::Favourite { id, .. } => {
            let row = PersonRow::named(db, place.id, id.as_str())?;
            row.is_some_and(|row| Some(row.id) == change.contact)
        }
        ContactWork::RenameGroup { group, .. }
        | ContactWork::DeleteGroup { group, .. }
        | ContactWork::ChangeMembers { group, .. } => {
            let row = GroupRow::meant(db, &place.account.to_string(), group)?;
            row.is_some_and(|row| Some(row.id) == change.group)
        }
    };
    if !is_same_place || !is_same {
        return Ok(false);
    }
    let Some(links) = links(db, &place, call)? else {
        return Ok(false);
    };
    link(
        db,
        change.id,
        &About {
            links,
            ..About::default()
        },
    )?;
    Ok(true)
}

/// Everybody a change is about has to be worked out again.
pub(crate) fn touch(
    db: Db<'_>,
    change: &ChangeRow,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    if !matches!(change.call, ItemCall::Contact(_)) {
        return Ok(());
    }
    touched.contacts.extend(change.contact);
    touched.groups.extend(change.group);
    for who in Who::of(db, change)?.links {
        match who {
            Linked::Contact(id) => touched.contacts.insert(id),
            Linked::Group(id) => touched.groups.insert(id),
        };
    }
    Ok(())
}

/// Whether a change names somebody, or a group, that was never made and nobody is about to make: no server knows whom it means.
pub(crate) fn names_nobody(db: Db<'_>, change: &ChangeRow) -> Result<bool, StoreError> {
    let ItemCall::Contact(call) = &change.call else {
        return Ok(false);
    };
    let nobody = "remote_id LIKE 'new:%' AND NOT EXISTS (SELECT 1 FROM item_changes AS m WHERE 'new:' || m.new_key = w.remote_id)";
    let own = call.key().is_none();
    db.exists(
        &format!(
            "SELECT 1 FROM contacts AS w WHERE {nobody} AND ((?2 AND w.id = ?3) \
               OR w.id IN (SELECT contact_id FROM item_change_links WHERE change_id = ?1)) \
             UNION ALL SELECT 1 FROM contact_groups AS w WHERE {nobody} AND ((?2 AND w.id = ?4) \
               OR w.id IN (SELECT group_id FROM item_change_links WHERE change_id = ?1))"
        ),
        params![change.id, own, change.contact, change.group],
    )
}

/// Changes were taken out: the later ones that named what they were to make go on without it.
pub(crate) fn strip(
    db: Db<'_>,
    gone: &[&ChangeRow],
    left: &[&ChangeRow],
    touched: &mut Touched,
) -> Result<(), StoreError> {
    for made in gone {
        let is_making = matches!(
            &made.call,
            ItemCall::Contact(call) if call.key().is_some()
        );
        if !is_making {
            continue;
        }
        for later in left.iter().filter(|later| later.id > made.id) {
            let Some(now) = ChangeRow::of(db, later.id)? else {
                continue;
            };
            let who = Who::of(db, &now)?;
            let own = made
                .contact
                .map(Linked::Contact)
                .or(made.group.map(Linked::Group));
            if !own.is_some_and(|own| who.links.contains(&own)) {
                continue;
            }
            touch(db, &now, touched)?;
            if let Some(call) = without(&now, made) {
                now.set_call(db, &ItemCall::Contact(call))?;
            }
            db.run(
                "DELETE FROM item_change_links WHERE change_id = ?1 AND (contact_id IS ?2 AND ?2 IS NOT NULL \
                   OR group_id IS ?3 AND ?3 IS NOT NULL)",
                params![now.id, made.contact, made.group],
            )?;
        }
    }
    Ok(())
}

pub(crate) use super::shown::work_out;

/// What a change would write over in a contact as it is now. `None` when it isn't about fields of a contact.
pub(crate) fn would_write_over(
    db: Db<'_>,
    change: &ChangeRow,
) -> Result<Option<Vec<ContactField>>, StoreError> {
    let (Some(contact), ItemCall::Contact(call)) = (change.contact, &change.call) else {
        return Ok(None);
    };
    let ContactWork::Change { wish, .. } = &call.work else {
        return Ok(None);
    };
    let now = rows::text(db, contact)?;
    Ok(now.map(|now| wish.beyond(&now.card).fields()))
}
