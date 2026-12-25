//! Who was to join or leave a group and wasn't there under the id that was named. Google gives a contact another id when it likes, and its
//! list says so only later: once it does, the same is asked for again under the new one.

use my_mail_model::{AccountId, ContactCall, ContactWork, GroupKey, Member, RemoteId, Timestamp};
use rusqlite::params;

use super::news::KNOWN_DELETED;
use super::rows::{self, GroupRow, PersonRow, PlaceRow};
use crate::StoreError;
use crate::calendars::changes::{ItemCall, NewItemChange, add};
use crate::calendars::rows::ChangeRow;
use crate::db::Db;

/// Notes whom a change of a group with an id didn't find. To be called before the change is taken away, as that says whom it was about.
pub(super) fn seek(
    db: Db<'_>,
    change: &ChangeRow,
    call: &ContactCall,
    missing: &[RemoteId],
    now: Timestamp,
) -> Result<(), StoreError> {
    let none = Vec::new();
    let (join, leave) = match &call.work {
        ContactWork::ChangeMembers {
            group: GroupKey::Item(_),
            join,
            leave,
        } => (join, leave),
        ContactWork::CreateGroup { members, .. } => (members, &none),
        _ => return Ok(()),
    };
    let Some(group) = change.group.filter(|_| !missing.is_empty()) else {
        return Ok(());
    };
    db.run(
        "DELETE FROM group_members_sought WHERE at < ?1",
        [now.unix_millis() - KNOWN_DELETED],
    )?;
    for (members, joins) in [(join, true), (leave, false)] {
        for member in members.iter().filter(|one| missing.contains(&one.id)) {
            db.run(
                "INSERT OR REPLACE INTO group_members_sought (group_id, remote_id, joins, at) VALUES (?1, ?2, ?3, ?4)",
                params![group, member.id.as_str(), joins, now.unix_millis()],
            )?;
        }
    }
    // Whoever got another id while the call was out is known under that one already.
    let named = |id: &str| join.iter().chain(leave).any(|one| one.id.as_str() == id);
    let linked: Vec<(String, i64)> = db.all(
        "SELECT c.remote_id, l.what FROM item_change_links AS l JOIN contacts AS c ON c.id = l.contact_id WHERE l.change_id = ?1",
        [change.id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    for (id, what) in linked.iter().filter(|(id, _)| !named(id)) {
        db.run(
            "INSERT OR REPLACE INTO group_members_sought (group_id, remote_id, joins, now_id, at) VALUES (?1, ?2, ?3, ?2, ?4)",
            params![group, id, *what != LEAVES, now.unix_millis()],
        )?;
    }
    Ok(())
}

/// `item_change_links.what` of somebody who leaves.
const LEAVES: i64 = 1;

/// A list says that a contact of this account has another id.
pub(super) fn found(
    db: Db<'_>,
    account: &str,
    from: &RemoteId,
    to: &RemoteId,
) -> Result<(), StoreError> {
    db.run(
        "UPDATE group_members_sought SET now_id = ?3 WHERE coalesce(now_id, remote_id) = ?2 \
         AND group_id IN (SELECT id FROM contact_groups WHERE account_id = ?1)",
        params![account, from.as_str(), to.as_str()],
    )?;
    Ok(())
}

/// Asks again for whoever was found.
pub(super) fn ask(db: Db<'_>, now: Timestamp) -> Result<(), StoreError> {
    let found: Vec<(i64, String, bool)> = db.all(
        "SELECT group_id, now_id, joins FROM group_members_sought WHERE now_id IS NOT NULL ORDER BY group_id, now_id",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    for (group, id, joins) in &found {
        if let Some(change) = again(db, *group, id, *joins, now)? {
            // When one of them is not there any more, or is being deleted, nothing is left to do.
            add(db, &[change], None)?;
        }
    }
    if !found.is_empty() {
        db.run(
            "DELETE FROM group_members_sought WHERE now_id IS NOT NULL",
            [],
        )?;
    }
    Ok(())
}

fn again(
    db: Db<'_>,
    group: i64,
    id: &str,
    joins: bool,
    now: Timestamp,
) -> Result<Option<NewItemChange>, StoreError> {
    let Some(group) = GroupRow::of(db, group)?.filter(|group| group.record.is_some()) else {
        return Ok(None);
    };
    let place = group.place.map(|place| PlaceRow::of(db, place));
    let place = place.transpose()?.flatten();
    let (Some(place), Some(remote)) = (place, &group.remote) else {
        return Ok(None);
    };
    let Some(person) = PersonRow::anywhere(db, &group.account, id)? else {
        return Ok(None);
    };
    // What the user did about the same two meanwhile is newer.
    let of_group: Vec<i64> = ChangeRow::naming_group(db, group.id)?
        .iter()
        .map(|one| one.id)
        .collect();
    let is_newer = |one: &ChangeRow| of_group.contains(&one.id);
    if ChangeRow::naming_contact(db, person.id)?
        .iter()
        .any(is_newer)
    {
        return Ok(None);
    }
    let Some(home) = PlaceRow::of(db, person.place)? else {
        return Ok(None);
    };
    let member = Member {
        place: rows::remote(db, &home.remote)?,
        id: rows::remote(db, id)?,
        uid: (person.member != person.remote).then(|| person.member.clone()),
    };
    let (join, leave) = if joins {
        (vec![member], Vec::new())
    } else {
        (Vec::new(), vec![member])
    };
    let account: AccountId = place.account;
    Ok(Some(NewItemChange {
        account,
        call: ItemCall::Contact(ContactCall {
            place: rows::remote(db, &place.remote)?,
            work: ContactWork::ChangeMembers {
                group: GroupKey::Item(rows::remote(db, remote)?),
                join,
                leave,
            },
            at: now,
        }),
        kept: None,
    }))
}
