//! Calendars: what every server says of them and their events, what the user wants of them and no server has yet, and what is
//! shown of both.
//!
//! - **The server's word** is in `event_texts` and `event_left_out`; only news writes it ([`news`], [`outcomes`]).
//! - **The user's wishes** are in `item_changes`; only the user and outcomes write them ([`changes`]).
//! - **What is shown** (the columns of `events`, `occurrences`, `event_index`) is worked out from the two in the transaction
//!   that changes either ([`shown`]), but for the counting of series and the search, which come right after and are noted
//!   there ([`counting`], [`search`]).
//!
//! So a wish that is taken back is a deleted row, and no copy of an old state can go stale.

mod after_cut;
mod again;
mod by_mail;
pub(crate) mod changes;
mod counting;
pub(crate) mod files;
pub(crate) mod handed;
mod keeps;
pub(crate) mod large;
mod list;
mod managing;
mod news;
pub(crate) mod outcomes;
mod places;
pub(crate) mod rows;
mod saw;
mod schema;
mod search;
pub(crate) mod seen;
mod shown;
#[cfg(test)]
mod tests;
mod view;
mod windows;
mod working;

pub use after_cut::FoundBy;
pub(crate) use again::TAKEN_BACK;
pub(crate) use by_mail::hash_of;
pub use by_mail::{EventOfUid, EventsOfUid, MAX_REMEMBERED, MOST_REMEMBERED, MeetingByMail};
pub use changes::{
    AskedItem, Exchanged, ItemCall, ItemState, ItemToAsk, ItemsAdded, KEPT_LOST, LateTold, LetGone,
    MOST_TRIES, NewItemChange, WaitingItem,
};
pub use counting::{Counted, ToCount};
pub(crate) use files::FILES;
pub use handed::ToldGuests;
pub(crate) use keeps::EACH_REMINDER;
pub use keeps::{EventDraftRow, ReminderMark};
pub use list::{CalendarContents, CalendarLook, NextEvent, ShownCalendar};
pub use managing::CalendarDeletion;
pub(crate) use managing::{FOR_NEW, is_in_use};
pub use news::{CalendarPage, MOST_PARTS};
pub use outcomes::{
    BOTH_STAY, CALENDAR_GONE, CHANGED_ELSEWHERE, FATE_UNKNOWN, GONE, ItemEnd, ItemNotice,
    ItemOutcome, LOSES_SOMETHING, WHICH_OCCURRENCE, WOULD_COME_BACK, would_come_back,
};
pub use places::UsedPlace;
pub use saw::EventSight;
pub(crate) use schema::{LATE_TOLD, MADE_AT, SCHEMA, SENT_DRAFTS};
pub use search::{EventSearch, EventsFound, FoundEvent, FoundEvents};
pub use view::{
    CalendarMonth, CalendarView, EventName, EventSigns, EventsAhead, MissingMeetings, MonthDay,
    MonthSpan, OpenEvent, SeriesInPart, ToRead, ViewRow, ViewSpan, Waits,
};
pub use windows::{CalendarWindow, MAX_LOOKS, WindowId, WindowWish};

pub(crate) use working::WORKING;

pub(crate) use search::{events_with, index_missing, tidy};

use my_mail_model::AccountId;

use crate::StoreError;
use crate::db::Db;

/// So many events are deleted at once, each with its text, its occurrences and its words: a few milliseconds, and then
/// somebody else has the store's thread.
pub(crate) const PIECE: u32 = 25;

/// How many steps of an account in its calendars have not reached the server. A move to another account counts at both.
pub(crate) fn waiting_steps(db: Db<'_>, account: &str) -> Result<u32, StoreError> {
    db.count(
        "SELECT count(DISTINCT i.step) FROM item_changes AS i LEFT JOIN calendars AS o ON o.id = i.other_calendar_id \
         WHERE i.kind <> 'contact' AND (i.account_id = ?1 OR o.account_id = ?1)",
        [account],
    )
}

/// An account goes: what was on its way into its calendars from others is let go, so that nothing of theirs is shown as if it
/// still waited. In the caller's transaction, before the account is deleted.
pub(crate) fn before_removal(db: Db<'_>, account: AccountId) -> Result<(), StoreError> {
    let all = rows::ChangeRow::all(db)?;
    let account = account.to_string();
    let there: Vec<i64> = db.all(
        "SELECT id FROM calendars WHERE account_id = ?1",
        [&account],
        |row| row.get(0),
    )?;
    let ids: Vec<_> = all
        .iter()
        .filter(|change| {
            change.account.to_string() != account
                && change.other.is_some_and(|other| there.contains(&other))
        })
        .map(|change| change.id)
        .collect();
    for change in all
        .iter()
        .filter(|change| ids.contains(&change.id) && change.may_be_done)
    {
        // How far the move came is not known: what the server has of it now has to be asked for.
        large::read_again(db, change)?;
    }
    changes::take_out(db, &ids, &all)
}

/// An account is about to be removed, or is not after all: what was on its way between it and others is shown where it was, or where it
/// goes, at once.
pub(crate) fn removal_changed(db: Db<'_>, account: AccountId) -> Result<(), StoreError> {
    let account = account.to_string();
    let events: Vec<i64> = db.all(
        "SELECT i.event_id FROM item_changes AS i JOIN calendars AS c ON c.id IN (i.calendar_id, i.other_calendar_id) \
         WHERE i.kind = 'move' AND i.event_id IS NOT NULL AND c.account_id = ?1",
        [account],
        |row| row.get(0),
    )?;
    let mut touched = shown::Touched::default();
    for event in events {
        changes::touch_event(db, event, &mut touched)?;
    }
    shown::work_out(db, touched)
}

/// Deletes at most [`PIECE`] events of an account that is about to be removed, and first what waits in its calendars. Whether
/// there were any.
pub(crate) fn purge(db: Db<'_>, account: AccountId) -> Result<bool, StoreError> {
    let id = account.to_string();
    if !db.exists(
        "SELECT 1 FROM accounts WHERE id = ?1 AND removal_pending = 1",
        [&id],
    )? {
        return Ok(false);
    }
    before_removal(db, account)?;
    db.run("DELETE FROM item_changes WHERE account_id = ?1", [&id])?;
    let gone = db.run(
        "DELETE FROM events WHERE id IN (SELECT e.id FROM events AS e JOIN calendars AS c ON c.id = e.calendar_id \
         WHERE c.account_id = ?1 LIMIT ?2)",
        rusqlite::params![id, PIECE],
    )?;
    Ok(gone > 0)
}

/// Another server has the account's calendars from now on: what is here of the old one goes, with what waits for it. What the user
/// is writing stays. In the caller's transaction; [`Store::drop_left_calendars`](crate::Store) deletes the events after it.
pub(crate) fn forget(db: Db<'_>, account: AccountId) -> Result<(), StoreError> {
    before_removal(db, account)?;
    // "Always do this" was said of the old server.
    db.run(
        "UPDATE accounts SET telling = NULL WHERE id = ?1",
        [account.to_string()],
    )?;
    db.run(
        "DELETE FROM item_changes WHERE account_id = ?1 AND kind <> 'contact'",
        [account.to_string()],
    )?;
    let calendars: Vec<i64> = db.all(
        "UPDATE calendars SET gone_since = coalesce(gone_since, 0) WHERE account_id = ?1 RETURNING id",
        [account.to_string()],
        |row| row.get(0),
    )?;
    for calendar in calendars {
        list::leave(db, calendar)?;
    }
    Ok(())
}

/// Whether an account's main calendar is shown from here, and no longer from the agenda of before.
pub(crate) fn has_taken_over(db: Db<'_>, account: &str) -> Result<bool, StoreError> {
    let mains: Vec<i64> = db.all(
        "SELECT c.id FROM calendars AS c JOIN calendar_windows AS w ON w.calendar_id = c.id \
         WHERE c.account_id = ?1 AND w.is_main = 1 AND w.synced_at IS NOT NULL",
        [account],
        |row| row.get(0),
    )?;
    for calendar in mains {
        if rows::calendar(db, calendar)?.is_some_and(|row| row.record.calendar.is_main) {
            return Ok(true);
        }
    }
    Ok(false)
}
