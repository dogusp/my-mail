//! What the user does with the calendars themselves: which are shown, their colours, where new events go, and deleting one.

use my_mail_model::{AccountId, CalendarCall, CalendarId, CalendarWork, RemoteId, Rgb, Timestamp};
use rusqlite::params;

use super::changes::{self, ItemCall, ItemState, ItemsAdded, NewItemChange};
use super::rows::{self, ChangeRow};
use crate::db::Db;
use crate::{Store, StoreError};

/// The calendar new events go to, when the user chose one. It is one at most, whatever account it is in.
pub(crate) const FOR_NEW: &str =
    "ALTER TABLE calendars ADD COLUMN for_new INTEGER NOT NULL DEFAULT 0 CHECK (for_new IN (0, 1));
    CREATE UNIQUE INDEX calendars_for_new ON calendars (for_new) WHERE for_new = 1;";

/// What became of the wish to delete a calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalendarDeletion {
    /// The server is to delete it. One that was never made there is gone already.
    Begun,
    /// An event is on its way into it or out of it: nothing was done.
    StillMoving,
    /// It is not there any more, or is just being deleted.
    Gone,
}

impl Store {
    /// Shows the events of a calendar, or hides them. Only this computer knows. `false` when it is not there any more.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn show_calendar(
        &self,
        calendar: CalendarId,
        is_shown: bool,
    ) -> Result<bool, StoreError> {
        self.durable_step(move |db| {
            let changed = db.run(
                "UPDATE calendars SET is_hidden = ?2 WHERE id = ?1 AND gone_since IS NULL",
                params![calendar.raw(), !is_shown],
            )?;
            Ok(changed > 0)
        })
        .await
    }

    /// Shows the events of one calendar, and hides those of all others. `false` when it is not there any more; nothing is changed then.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn show_only_calendar(&self, calendar: CalendarId) -> Result<bool, StoreError> {
        self.durable_step(move |db| {
            if !is_there(db, calendar)? {
                return Ok(false);
            }
            db.run(
                "UPDATE calendars SET is_hidden = (id <> ?1) WHERE gone_since IS NULL",
                [calendar.raw()],
            )?;
            Ok(true)
        })
        .await
    }

    /// Gives a calendar a colour on this computer. `false` when it is not there any more.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn colour_calendar(
        &self,
        calendar: CalendarId,
        Rgb([red, green, blue]): Rgb,
    ) -> Result<bool, StoreError> {
        self.durable_step(move |db| {
            let colour = i64::from(red) << 16 | i64::from(green) << 8 | i64::from(blue);
            let changed = db.run(
                "UPDATE calendars SET own_colour = ?2 WHERE id = ?1 AND gone_since IS NULL",
                params![calendar.raw(), colour],
            )?;
            Ok(changed > 0)
        })
        .await
    }

    /// New events go to this calendar from now on, and to no other. `false` when it is not there any more; nothing is changed then.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn use_for_new_events(&self, calendar: CalendarId) -> Result<bool, StoreError> {
        self.durable_step(move |db| {
            if !is_there(db, calendar)? {
                return Ok(false);
            }
            // Two at a time are refused, so the one before gives way first.
            db.run("UPDATE calendars SET for_new = 0 WHERE for_new = 1", [])?;
            db.run(
                "UPDATE calendars SET for_new = 1 WHERE id = ?1",
                [calendar.raw()],
            )?;
            Ok(true)
        })
        .await
    }

    /// Has the server delete a calendar with everything in it. What the user did in it and what was never asked for is given up with
    /// it: whoever calls this has said so ([`Store::calendar_contents`]). What the server was asked for already comes to its end first.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`]; nothing is changed then.
    pub async fn delete_calendar(
        &self,
        calendar: CalendarId,
        now: Timestamp,
    ) -> Result<CalendarDeletion, StoreError> {
        self.durable_step(move |db| delete(db, calendar, now)).await
    }
}

fn is_there(db: Db<'_>, calendar: CalendarId) -> Result<bool, StoreError> {
    db.exists(
        "SELECT 1 FROM calendars WHERE id = ?1 AND gone_since IS NULL",
        [calendar.raw()],
    )
}

/// Whether an event is on its way into or out of the calendar this change is one of.
pub(super) fn is_moving(change: &ChangeRow) -> bool {
    matches!(change.call, ItemCall::Move(_)) && change.state != ItemState::Failed
}

/// Whether something is in a calendar, or on its way into or out of it, as far as this computer knows. What waits counts wherever it stands:
/// an event that can still be undone, one whose move did not work, a name the user gave the calendar. Nobody who deletes the calendar by
/// themselves, as an import that is taken out again does, was told of any of it.
///
/// The server says what other devices put in it; here is what it may not have yet, and what it got since it was asked.
pub(crate) fn is_in_use(
    db: Db<'_>,
    account: AccountId,
    calendar: &RemoteId,
) -> Result<bool, StoreError> {
    db.exists(
        "SELECT 1 FROM calendars AS c WHERE c.account_id = ?1 AND c.remote_id = ?2 AND c.gone_since IS NULL \
         AND (EXISTS (SELECT 1 FROM item_changes AS w WHERE w.calendar_id = c.id OR w.other_calendar_id = c.id) \
           OR EXISTS (SELECT 1 FROM events AS e JOIN event_texts AS t ON t.event_id = e.id WHERE e.calendar_id = c.id))",
        params![account.to_string(), calendar.as_str()],
    )
}

fn delete(
    db: Db<'_>,
    calendar: CalendarId,
    now: Timestamp,
) -> Result<CalendarDeletion, StoreError> {
    if !is_there(db, calendar)? {
        return Ok(CalendarDeletion::Gone);
    }
    let Some(row) = rows::calendar(db, calendar.raw())? else {
        return Ok(CalendarDeletion::Gone);
    };
    let of_it = ChangeRow::of_calendar(db, calendar.raw())?;
    if of_it.iter().any(changes::deletes_calendar) {
        return Ok(CalendarDeletion::Gone);
    }
    if of_it.iter().any(is_moving) {
        return Ok(CalendarDeletion::StillMoving);
    }
    let is_given_up = |change: &&ChangeRow| match change.state {
        ItemState::Held | ItemState::Question | ItemState::Failed => true,
        // One that may be done already is asked once more, and has its end before the calendar has.
        ItemState::Ready => !change.may_be_done,
        ItemState::Asked => false,
    };
    let given_up: Vec<i64> = of_it
        .iter()
        .filter(is_given_up)
        .map(|change| change.id)
        .collect();
    changes::take_out(db, &given_up, &ChangeRow::all(db)?)?;
    // It had no more than the wish to be made.
    let Some(row) = rows::calendar(db, row.id)? else {
        return Ok(CalendarDeletion::Begun);
    };
    let call = ItemCall::Calendar(CalendarCall {
        work: CalendarWork::Delete {
            calendar: rows::remote(db, &row.remote)?,
        },
        at: now,
    });
    let change = NewItemChange {
        account: row.account,
        call,
        kept: None,
    };
    Ok(match changes::add(db, &[change], None)? {
        ItemsAdded::Step(_) => CalendarDeletion::Begun,
        ItemsAdded::StillMoving => CalendarDeletion::StillMoving,
        ItemsAdded::Changed | ItemsAdded::Gone => CalendarDeletion::Gone,
    })
}
