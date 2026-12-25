//! Where the events of an account were: the rooms and places that are suggested for the next one.

use my_mail_model::{AccountId, AttendeeKind, EmailAddress, PlaceName};
use rusqlite::params;

use super::rows::{DAY, EventRow};
use super::search::as_shown;
use crate::db::Db;
use crate::{Store, StoreError};

/// So many places are remembered of an account.
const MOST: u32 = 100;

/// A place some event was at. `Debug` does not show it.
#[derive(Clone, PartialEq, Eq)]
pub struct UsedPlace {
    /// What it was called there.
    pub name: PlaceName,
    /// Where it is booked, when it is a room that was invited.
    pub room: Option<EmailAddress>,
}

impl std::fmt::Debug for UsedPlace {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("UsedPlace")
            .field("is_room", &self.room.is_some())
            .finish_non_exhaustive()
    }
}

impl Store {
    /// The places the events of an account's own calendars are or were at, the latest event's first, each once: at most a hundred. Addresses
    /// of web pages are none.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn used_places(&self, account: AccountId) -> Result<Vec<UsedPlace>, StoreError> {
        self.call(move |connection, path| used(Db::new(connection, path), account))
            .await
    }
}

fn used(db: Db<'_>, account: AccountId) -> Result<Vec<UsedPlace>, StoreError> {
    // SQLite gives the other columns of the row that has the greatest.
    let sql = format!(
        "SELECT e.id, e.place, max(e.starts * CASE e.all_day WHEN 1 THEN {DAY} ELSE 1 END) AS at FROM events AS e \
         JOIN calendars AS c ON c.id = e.calendar_id WHERE c.account_id = ?1 AND c.is_opened = 0 AND c.gone_since IS NULL \
         AND e.place <> '' AND instr(e.place, '://') = 0 AND e.starts IS NOT NULL \
         GROUP BY e.place ORDER BY at DESC, e.id DESC LIMIT ?2"
    );
    let latest: Vec<(i64, String)> = db.all(&sql, params![account.to_string(), MOST], |row| {
        Ok((row.get(0)?, row.get(1)?))
    })?;
    let mut places = Vec::with_capacity(latest.len());
    for (event, name) in latest {
        let event = match EventRow::of(db, event)? {
            Some(row) => as_shown(db, &row)?,
            None => None,
        };
        let rooms: Vec<_> = event
            .iter()
            .flat_map(|event| &event.people)
            .filter(|one| one.kind == AttendeeKind::Resource)
            .collect();
        // With several, only the one that is called so is the place.
        let room = rooms
            .iter()
            .find(|one| one.who.name.as_str() == name)
            .or_else(|| rooms.first().filter(|_| rooms.len() == 1));
        places.push(UsedPlace {
            name: PlaceName::new(&name),
            room: room.and_then(|one| one.who.address.as_str().parse().ok()),
        });
    }
    Ok(places)
}
