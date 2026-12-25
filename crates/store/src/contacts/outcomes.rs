//! What a change of contacts came to: its news, its end, and what follows from it for the later ones, in one transaction
//! (`calendars/outcomes.rs` calls it).

use std::collections::{BTreeMap, BTreeSet};

use my_mail_model::{
    ContactCall, ContactField, ContactNews, ContactOutcome, ContactSaved, ContactWork, GroupKey,
    RemoteId, Timestamp,
};
use rusqlite::params;

use super::news::{self, From, LAG};
use super::rows::{self, GroupRow, PersonRow, PlaceRow};
use super::shown::{self, Touched};
use super::sought;
use crate::StoreError;
use crate::calendars::changes::{self as items, ItemCall, ItemState, Placed};
use crate::calendars::handed;
use crate::calendars::outcomes::{CHANGED_ELSEWHERE, FATE_UNKNOWN, GONE, ItemEnd};
use crate::calendars::rows::ChangeRow;
use crate::calendars::seen;
use crate::db::Db;

/// Its address book is not there any more.
pub const PLACE_GONE: &str = "place_gone";

/// The fields somebody else changed meanwhile, of the problem of a change that asks about it
/// ([`WaitingItem::problem`](crate::WaitingItem::problem)). `None` when it is another problem; empty for a group, whose name it is, and
/// where nobody can say which.
#[must_use]
pub fn fields_changed_elsewhere(problem: &str) -> Option<Vec<ContactField>> {
    let rest = problem.strip_prefix(CHANGED_ELSEWHERE)?;
    if rest.is_empty() {
        return Some(Vec::new());
    }
    serde_json::from_str(rest.strip_prefix(':')?).ok()
}

pub(crate) fn changed_elsewhere(db: Db<'_>, fields: &[ContactField]) -> Result<String, StoreError> {
    if fields.is_empty() {
        return Ok(CHANGED_ELSEWHERE.to_owned());
    }
    let fields =
        serde_json::to_string(fields).map_err(|_| db.invalid("item_changes", "problem"))?;
    Ok(format!("{CHANGED_ELSEWHERE}:{fields}"))
}

/// Stores how a change ended.
pub(crate) fn done(
    db: Db<'_>,
    change: &ChangeRow,
    call: &ContactCall,
    outcome: &ContactOutcome,
    now: Timestamp,
) -> Result<ItemEnd, StoreError> {
    let place = change
        .place
        .map(|place| PlaceRow::of(db, place))
        .transpose()?;
    let place = place
        .flatten()
        .ok_or_else(|| db.invalid("item_changes", "place_id"))?;
    let mut touched = Touched::default();
    match outcome {
        ContactOutcome::Done(saved) => {
            is_made(db, change, call, saved, now, &mut touched)?;
            news::take(db, &place, &saved.news, From::OurCall, now, &mut touched)?;
            read_missing(db, &place, &saved.missing)?;
            sought::seek(db, change, call, &saved.missing, now)?;
            finish(db, change, touched)?;
            sought::ask(db, now)?;
            Ok(ItemEnd::Over)
        }
        ContactOutcome::ChangedElsewhere { news, fields } => {
            news::take(db, &place, news, From::OurCall, now, &mut touched)?;
            shown::work_out(db, touched)?;
            let problem = changed_elsewhere(db, fields)?;
            items::stop(db, change.id, ItemState::Question, &problem)?;
            Ok(ItemEnd::Question)
        }
        ContactOutcome::Gone => {
            if follows(db, change, call)? {
                return Ok(ItemEnd::GoesOn);
            }
            let since = match &call.work {
                ContactWork::Delete { id } => gone_since(db, &place, id)?,
                _ => None,
            };
            let gone = match (&call.work, own_group(&call.work)) {
                (
                    ContactWork::Change { id, .. }
                    | ContactWork::Delete { id }
                    | ContactWork::Favourite { id, .. },
                    _,
                )
                | (_, Some(id)) => vec![ContactNews::Removed(id.clone())],
                _ => Vec::new(),
            };
            if since.is_none() {
                // It can have another id only, and be there again under that one.
                items::remember_shown(db, change)?;
                news::take(db, &place, &gone, From::OurCall, now, &mut touched)?;
            }
            if matches!(call.work, ContactWork::Delete { .. }) {
                let since = since.unwrap_or_else(|| now.unix_millis());
                let is_certain = place.synced_at.is_some_and(|at| at >= since + LAG);
                if !is_certain {
                    // Or it has another id, and is wanted to be gone under that one too.
                    shown::work_out(db, touched)?;
                    put_off(
                        db,
                        change,
                        (since + LAG).max(now.unix_millis() + LOOK_AGAIN),
                    )?;
                    return Ok(ItemEnd::GoesOn);
                }
            }
            if matches!(
                call.work,
                ContactWork::Delete { .. } | ContactWork::DeleteGroup { .. }
            ) {
                // That is what was wished.
                finish(db, change, touched)?;
                return Ok(ItemEnd::Over);
            }
            shown::work_out(db, touched)?;
            items::stop(db, change.id, ItemState::Failed, GONE)?;
            Ok(ItemEnd::Failed)
        }
    }
}

/// How long it is until it is asked once more whether a contact is gone, when no list said it yet.
const LOOK_AGAIN: i64 = 5 * 60_000;

/// Since when it is known that a contact isn't there under its id.
fn gone_since(db: Db<'_>, place: &PlaceRow, id: &RemoteId) -> Result<Option<i64>, StoreError> {
    db.first(
        "SELECT at FROM contact_deletions WHERE place_id = ?1 AND remote_id = ?2",
        params![place.id, id.as_str()],
        |row| row.get(0),
    )
}

/// Nothing of it was done: it waits for a list that says whether the contact is only called something else.
fn put_off(db: Db<'_>, change: &ChangeRow, retry_at: i64) -> Result<(), StoreError> {
    db.run(
        "UPDATE item_changes SET state = 'ready', problem = ?2, retry_at = ?3 WHERE id = ?1",
        params![change.id, GONE, retry_at],
    )?;
    Ok(())
}

/// The contact got another id while the call was out with the one before, and that is what is gone: the change goes on with the new
/// one.
fn follows(db: Db<'_>, change: &ChangeRow, call: &ContactCall) -> Result<bool, StoreError> {
    let (ContactWork::Change { id, .. }
    | ContactWork::Delete { id }
    | ContactWork::Favourite { id, .. }) = &call.work
    else {
        return Ok(false);
    };
    let row = change.contact.map(|contact| PersonRow::of(db, contact));
    let Some(row) = row.transpose()?.flatten() else {
        return Ok(false);
    };
    if row.remote == id.as_str() {
        return Ok(false);
    }
    items::stop(db, change.id, ItemState::Failed, GONE)?;
    let stopped = ChangeRow::of(db, change.id)?;
    let stopped = stopped.ok_or_else(|| db.invalid("item_changes", "id"))?;
    items::renumbered(db, &stopped)?;
    let to = rows::remote(db, &row.remote)?;
    let uid = (row.member != row.remote).then_some(row.member.as_str());
    stopped.set_call(db, &ItemCall::Contact(call.renamed(id, &to, uid)))?;
    let mut touched = Touched::default();
    super::changes::touch(db, &stopped, &mut touched)?;
    shown::work_out(db, touched)?;
    Ok(true)
}

const fn own_group(work: &ContactWork) -> Option<&RemoteId> {
    match work {
        ContactWork::RenameGroup {
            group: GroupKey::Item(id),
            ..
        }
        | ContactWork::DeleteGroup {
            group: GroupKey::Item(id),
            ..
        }
        | ContactWork::ChangeMembers {
            group: GroupKey::Item(id),
            ..
        } => Some(id),
        _ => None,
    }
}

/// What was new has the id of the server from now on, and a group that is a name its new one.
fn is_made(
    db: Db<'_>,
    change: &ChangeRow,
    call: &ContactCall,
    saved: &ContactSaved,
    now: Timestamp,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    if let Some(key) = call.key()
        && let Some((id, is_group)) = news::new_id(&saved.news, key)
    {
        match (change.contact, change.group) {
            (Some(contact), _) if !is_group => {
                let row = PersonRow::of(db, contact)?;
                let place = row
                    .as_ref()
                    .map(|row| PlaceRow::of(db, row.place))
                    .transpose()?;
                if let (Some(row), Some(Some(place))) = (row, place) {
                    news::Taking::new(db, &place, From::OurCall, now, touched)?
                        .rename(&row, &id)?;
                }
            }
            (_, Some(group)) if is_group => news::group_has_id(db, group, &id, touched)?,
            _ => {}
        }
    }
    if let (
        ContactWork::RenameGroup {
            group: GroupKey::Name(_),
            to,
            ..
        },
        Some(group),
    ) = (&call.work, change.group)
    {
        news::group_has_name(db, group, to, touched)?;
    }
    Ok(())
}

/// Somebody who was not found where they were: the server is asked what became of them.
fn read_missing(db: Db<'_>, place: &PlaceRow, missing: &[RemoteId]) -> Result<(), StoreError> {
    for id in missing {
        db.run(
            "UPDATE contacts SET to_read = 1 WHERE account_id = ?1 AND remote_id = ?2",
            [place.account.to_string().as_str(), id.as_str()],
        )?;
    }
    Ok(())
}

/// Whether a change made something no server has a name for.
fn is_nowhere(db: Db<'_>, change: &ChangeRow) -> Result<bool, StoreError> {
    let ItemCall::Contact(call) = &change.call else {
        return Ok(false);
    };
    let Some(id) = call.key().and_then(my_mail_model::NewItemKey::as_id) else {
        return Ok(false);
    };
    db.exists(
        "SELECT 1 FROM contacts WHERE id = ?1 AND remote_id = ?3 \
         UNION ALL SELECT 1 FROM contact_groups WHERE id = ?2 AND remote_id = ?3",
        params![change.contact, change.group, id.as_str()],
    )
}

/// What a change that is over means for a later one of the same contact. That one is compared with what the user saw when they made it,
/// so only what this one wrote itself is taken from what the contact says now. A field that says something else than was wished is not
/// taken either: whether its server wrote it in its own way or somebody else was there cannot be told, and then the user is asked.
fn has_written(db: Db<'_>, change: &ChangeRow, contact: i64, later: i64) -> Result<(), StoreError> {
    let (Some(text), Some(kept)) = (rows::text(db, contact)?, rows::kept(db, contact)?) else {
        return Ok(());
    };
    let ItemCall::Contact(call) = &change.call else {
        return Ok(());
    };
    match &call.work {
        // Whoever saw what the server has of it already saw that.
        ContactWork::Create { .. } if seen::of(db, later)?.kept.is_some() => Ok(()),
        ContactWork::Create { card, .. } => {
            let unseen = names(db, &card.differences(&text.card))?;
            seen::begin(db, later, &kept, &unseen)
        }
        ContactWork::Change { wish, .. } => {
            let others = wish.beyond(&text.card).fields();
            let own = names(db, &wish.without(&others).fields())?;
            seen::wrote(db, later, &kept, &own)
        }
        _ => Ok(()),
    }
}

/// Where an earlier change of the user's own waits, they saw what they wrote themselves, and not what the server has under it. Of that they
/// know what they saw when they made the earlier one: so this one is compared with that in these fields, until the earlier one is done and says
/// what it has written. What they did not see then either counts as not seen.
pub(crate) fn note_hidden(db: Db<'_>, change: &ChangeRow) -> Result<(), StoreError> {
    let Some(contact) = change.contact else {
        return Ok(());
    };
    let words = seen::of(db, change.id)?;
    // Of several earlier ones that write the same field, the first saw the server's.
    let (mut hidden, mut before) = (BTreeSet::new(), BTreeMap::new());
    for earlier in ChangeRow::of_contact(db, contact)? {
        let ItemCall::Contact(ContactCall {
            work: ContactWork::Change { wish, .. },
            ..
        }) = &earlier.call
        else {
            continue;
        };
        if earlier.id >= change.id {
            continue;
        }
        let its = seen::of(db, earlier.id)?;
        for field in names(db, &wish.fields())? {
            if hidden.contains(&field) || before.contains_key(&field) {
                continue;
            }
            match its.sight_of(&field) {
                Some(sight) => {
                    before.insert(field, sight.clone());
                }
                None => {
                    hidden.insert(field);
                }
            }
        }
    }
    if !hidden.is_empty() {
        let hidden: Vec<_> = hidden.into_iter().collect();
        seen::not_seen(db, change.id, &hidden)?;
    }
    for (field, sight) in before {
        if words.kept.as_ref() != Some(&sight) {
            seen::wrote(db, change.id, &sight, &[field])?;
        }
    }
    Ok(())
}

/// The user decided about a change without being asked what others wrote, and what they saw when they made it is lost. Whatever it touches counts as
/// not seen: where the server says something else, they are asked.
pub(crate) fn all_hidden(db: Db<'_>, change: i64, work: &ContactWork) -> Result<(), StoreError> {
    let fields = match work {
        ContactWork::Change { wish, .. } => wish.fields(),
        ContactWork::Delete { .. } => ContactField::ALL.to_vec(),
        _ => return Ok(()),
    };
    seen::not_seen(db, change, &names(db, &fields)?)
}

fn names(db: Db<'_>, fields: &[ContactField]) -> Result<Vec<String>, StoreError> {
    let names = fields.iter().map(|field| {
        serde_json::to_value(field)
            .ok()
            .and_then(|name| name.as_str().map(str::to_owned))
            .ok_or_else(|| db.invalid("change_own", "fields"))
    });
    names.collect()
}

/// The change is over: it goes, and the others about the same contact learn what it wrote.
fn finish(db: Db<'_>, change: &ChangeRow, mut touched: Touched) -> Result<(), StoreError> {
    super::changes::touch(db, change, &mut touched)?;
    let all = ChangeRow::all(db)?;
    let placed = Placed::all(db, &all)?;
    if let Some(one) = placed.iter().find(|one| one.change.id == change.id) {
        for other in placed.iter().filter(|other| one.ends(other)) {
            super::changes::touch(db, other.change, &mut touched)?;
            db.run("DELETE FROM item_changes WHERE id = ?1", [other.change.id])?;
            handed::settle(db, other.change.id)?;
        }
    }
    let mut gone = Vec::new();
    if is_nowhere(db, change)?
        && let Some(one) = placed.iter().find(|one| one.change.id == change.id)
    {
        // It was made, and somebody deleted it before we heard its id. What only names it goes on without it.
        let later = placed.iter().filter(|later| later.change.id != change.id);
        let (going, staying): (Vec<_>, Vec<_>) =
            later.partition(|later| super::changes::goes_with(later, one));
        gone.extend(going.iter().map(|later| later.change.id));
        let staying: Vec<_> = staying.iter().map(|later| later.change).collect();
        super::changes::strip(db, &[change], &staying, &mut touched)?;
    }
    db.run("DELETE FROM item_changes WHERE id = ?1", [change.id])?;
    handed::settle(db, change.id)?;
    if let Some(contact) = change.contact {
        let has_text = rows::text(db, contact)?.is_some();
        for later in ChangeRow::of_contact(db, contact)? {
            if gone.contains(&later.id) || later.has_begun || later.state == ItemState::Failed {
                continue;
            }
            if !has_text {
                // Somebody deleted it before we heard of it.
                gone.push(later.id);
            } else if later.call.needs_kept() {
                has_written(db, change, contact, later.id)?;
            }
        }
    }
    if let Some(group) = change.group {
        let is_there = GroupRow::of(db, group)?
            .is_some_and(|row| row.remote.is_none() || row.record.is_some());
        for later in ChangeRow::of_group(db, group)? {
            if !later.has_begun
                && later.state != ItemState::Failed
                && !is_there
                && !gone.contains(&later.id)
            {
                gone.push(later.id);
            }
        }
    }
    shown::work_out(db, touched)?;
    for later in gone {
        items::stop(db, later, ItemState::Failed, GONE)?;
    }
    super::places::leave_all(db)
}

/// A change that was asked for and can't be asked for in the same words any more, once its contact was read again: it is over when
/// the contact is as it was wished, and otherwise the user has to be asked.
pub(crate) fn found_again(db: Db<'_>, change: &ChangeRow) -> Result<(), StoreError> {
    let (Some(contact), ItemCall::Contact(call)) = (change.contact, &change.call) else {
        return Ok(());
    };
    let text = rows::text(db, contact)?;
    let is_as_wished = match (&call.work, &text) {
        (ContactWork::Delete { .. }, None) => true,
        (ContactWork::Change { wish, .. }, Some(text)) => wish.beyond(&text.card).is_empty(),
        _ => false,
    };
    if is_as_wished {
        return finish(db, change, Touched::default());
    }
    if text.is_none() {
        return items::stop(db, change.id, ItemState::Failed, GONE);
    }
    items::stop(db, change.id, ItemState::Question, FATE_UNKNOWN)
}

/// An address book is not there any more: what waits in it ends, but for what is on its way.
pub(super) fn place_is_gone(db: Db<'_>, place: i64) -> Result<(), StoreError> {
    let mut touched = Touched::default();
    for change in ChangeRow::of_place(db, place)? {
        let is_wished = matches!(
            &change.call,
            ItemCall::Contact(ContactCall {
                work: ContactWork::Delete { .. } | ContactWork::DeleteGroup { .. },
                ..
            })
        );
        if is_wished {
            super::changes::touch(db, &change, &mut touched)?;
            db.run("DELETE FROM item_changes WHERE id = ?1", params![change.id])?;
            handed::settle(db, change.id)?;
        } else if !change.may_be_done && change.state != ItemState::Failed {
            items::stop(db, change.id, ItemState::Failed, PLACE_GONE)?;
        }
        items::end_without_words(db, change.id)?;
    }
    shown::work_out(db, touched)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fields_somebody_changed_are_read_as_they_were_written() {
        let fields = [ContactField::Emails, ContactField::JobTitle];
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        let db = Db::new(&connection, std::path::Path::new("/"));
        let problem = changed_elsewhere(db, &fields).unwrap();
        assert_eq!(fields_changed_elsewhere(&problem).unwrap(), fields);
        let problem = changed_elsewhere(db, &[]).unwrap();
        assert_eq!(fields_changed_elsewhere(&problem), Some(Vec::new()));
        for other in ["gone", "changed_elsewhere_too", "changed_elsewhere:x", ""] {
            assert_eq!(fields_changed_elsewhere(other), None, "{other}");
        }
    }
}
