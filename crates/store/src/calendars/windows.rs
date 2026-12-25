//! Which part of a calendar is on this computer. Where my-mail counts out series itself there is one window with one cursor
//! for the whole calendar, and looking further away only counts more. Where the server counts, each window is read by itself.

use my_mail_model::{CalendarId, Timestamp};
use rusqlite::params;

use super::news;
use super::rows::{self, CalendarRow};
use super::shown::{self, Touched};
use crate::db::Db;
use crate::{Store, StoreError};

/// So many windows beside the main one are kept where the server counts.
pub const MAX_LOOKS: usize = 3;

/// A window of a calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WindowId(i64);

impl WindowId {
    /// Its number.
    #[must_use]
    pub const fn raw(self) -> i64 {
        self.0
    }
}

/// The part of a calendar that is wanted here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowWish {
    /// From this moment.
    pub from: Timestamp,
    /// To this one.
    pub until: Timestamp,
    /// The zone of this computer, by its IANA name: whole days and times on a floating clock are in it.
    pub zone: String,
    /// Which state of the world's zone rules this computer has (`zone_rules` of the provider's calendars). When it is another one
    /// than the days were worked out with, everything is counted and read again; what is there stays on the screen until then.
    pub rules: String,
    /// The one that is kept up to date always; without it one more, as the user looks further away.
    pub is_main: bool,
    /// The server forgot what was before the span it was read for: it has to be read from the start.
    pub begins_anew: bool,
}

/// A window, and where its reading stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarWindow {
    /// Which one.
    pub id: WindowId,
    /// Of which calendar.
    pub calendar: CalendarId,
    /// The one that is always kept up to date.
    pub is_main: bool,
    /// From this moment.
    pub from: Timestamp,
    /// To this one.
    pub until: Timestamp,
    /// Where the next round begins; `None` from the start.
    pub cursor: Option<String>,
    /// When it was read through last.
    pub synced_at: Option<Timestamp>,
}

pub(super) struct WindowRow {
    pub(super) id: i64,
    pub(super) calendar: i64,
    pub(super) is_main: bool,
    pub(super) from: i64,
    pub(super) until: i64,
    pub(super) zone: String,
    rules: String,
    pub(super) cursor: Option<String>,
    pub(super) pass: i64,
    pub(super) is_pass_open: bool,
    pub(super) unnamed: i64,
    pub(super) synced_at: Option<i64>,
    /// The highest number given when its last round ended, and the one before that.
    pub(super) heard: i64,
    pub(super) heard_before: i64,
}

const WINDOW: &str = "SELECT id, calendar_id, is_main, starts, ends, zone, cursor, pass, pass_open, unnamed, synced_at, \
     heard, heard_before, rules FROM calendar_windows";

impl WindowRow {
    fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            calendar: row.get(1)?,
            is_main: row.get(2)?,
            from: row.get(3)?,
            until: row.get(4)?,
            zone: row.get(5)?,
            cursor: row.get(6)?,
            pass: row.get(7)?,
            is_pass_open: row.get(8)?,
            unnamed: row.get(9)?,
            synced_at: row.get(10)?,
            heard: row.get(11)?,
            heard_before: row.get(12)?,
            rules: row.get(13)?,
        })
    }

    pub(super) fn of(db: Db<'_>, id: WindowId) -> Result<Option<Self>, StoreError> {
        db.first(&format!("{WINDOW} WHERE id = ?1"), [id.0], Self::read)
    }

    /// The main one first, then those looked at longest ago.
    pub(super) fn all(db: Db<'_>, calendar: i64) -> Result<Vec<Self>, StoreError> {
        db.all(
            &format!("{WINDOW} WHERE calendar_id = ?1 ORDER BY is_main DESC, looked_at, id"),
            [calendar],
            Self::read,
        )
    }

    pub(super) fn write(&self, db: Db<'_>) -> Result<(), StoreError> {
        db.run(
            "UPDATE calendar_windows SET starts = ?2, ends = ?3, zone = ?4, cursor = ?5, pass = ?6, pass_open = ?7, \
             unnamed = ?8, synced_at = ?9, heard = ?10, heard_before = ?11, rules = ?12 WHERE id = ?1",
            params![
                self.id,
                self.from,
                self.until,
                self.zone,
                self.cursor,
                self.pass,
                self.is_pass_open,
                self.unnamed,
                self.synced_at,
                self.heard,
                self.heard_before,
                self.rules
            ],
        )?;
        Ok(())
    }

    /// Whether it has said what became of the call of ours with this number.
    pub(super) const fn has_heard(&self, call: i64) -> bool {
        self.heard_before >= call
    }

    pub(super) const fn has(&self, time: (bool, i64, i64)) -> bool {
        news::is_within(time, self.from, self.until)
    }

    /// Reads it from the start. What is stored stays on the screen meanwhile.
    fn begin_anew(&mut self) {
        self.cursor = None;
        self.is_pass_open = false;
        self.unnamed = 0;
    }
}

impl Store {
    /// Says which part of a calendar is wanted. The windows that are to be read now come back, the main one first; none when
    /// there is no such calendar.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn put_calendar_window(
        &self,
        calendar: CalendarId,
        wish: WindowWish,
        now: Timestamp,
    ) -> Result<Vec<CalendarWindow>, StoreError> {
        self.step(move |db| {
            if let Some(calendar) = rows::calendar(db, calendar.raw())?
                && wish.from < wish.until
            {
                put(db, &calendar, &wish, now)?;
            }
            all(db, calendar)
        })
        .await
    }

    /// The windows of a calendar, the main one first.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn calendar_windows(
        &self,
        calendar: CalendarId,
    ) -> Result<Vec<CalendarWindow>, StoreError> {
        self.call(move |connection, path| all(Db::new(connection, path), calendar))
            .await
    }

    /// The server does not take the cursor of this window any more: it is read from the start.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn read_calendar_anew(&self, window: WindowId) -> Result<(), StoreError> {
        self.step(move |db| {
            if let Some(mut window) = WindowRow::of(db, window)? {
                window.begin_anew();
                window.write(db)?;
            }
            Ok(())
        })
        .await
    }
}

fn all(db: Db<'_>, calendar: CalendarId) -> Result<Vec<CalendarWindow>, StoreError> {
    let windows = WindowRow::all(db, calendar.raw())?;
    Ok(windows
        .into_iter()
        .map(|window| CalendarWindow {
            id: WindowId(window.id),
            calendar,
            is_main: window.is_main,
            from: Timestamp::from_unix_millis(window.from),
            until: Timestamp::from_unix_millis(window.until),
            cursor: window.cursor,
            synced_at: window.synced_at.map(Timestamp::from_unix_millis),
        })
        .collect())
}

fn put(
    db: Db<'_>,
    calendar: &CalendarRow,
    wish: &WindowWish,
    now: Timestamp,
) -> Result<(), StoreError> {
    let mut windows = WindowRow::all(db, calendar.id)?;
    let (from, until) = (wish.from.unix_millis(), wish.until.unix_millis());
    let is_other_zone = windows.iter().any(|window| window.zone != wish.zone);
    db.run(
        "UPDATE calendar_windows SET zone = ?2 WHERE calendar_id = ?1",
        params![calendar.id, wish.zone],
    )?;
    let mut has_to_count = is_other_zone;
    for window in windows.iter_mut().filter(|one| one.rules != wish.rules) {
        // The moments of what takes place once came with it, worked out by the old rules here or at the server.
        window.begin_anew();
        wish.rules.clone_into(&mut window.rules);
        wish.zone.clone_into(&mut window.zone);
        window.write(db)?;
        has_to_count = true;
    }
    let main = windows.into_iter().find(|window| window.is_main);
    match main {
        // One window for everything: it grows as one looks further, and moves on with the days.
        Some(mut main) if wish.is_main || !calendar.is_counted_there => {
            let (from, until) = if wish.is_main {
                (from, until)
            } else {
                (from.min(main.from), until.max(main.until))
            };
            let is_other = (from, until) != (main.from, main.until);
            has_to_count |= is_other;
            (main.from, main.until) = (from, until);
            wish.zone.clone_into(&mut main.zone);
            if wish.begins_anew || (is_other && calendar.is_counted_there) {
                main.begin_anew();
            }
            main.write(db)?;
        }
        Some(main) if main.from <= from && until <= main.until => {}
        Some(_) => look(db, calendar.id, wish, now)?,
        None => insert(db, calendar.id, wish, true, now)?,
    }
    if calendar.is_counted_there {
        forget_outside(db, calendar.id)?;
    }
    if has_to_count {
        db.run(
            "UPDATE events SET to_count = 1, revision = revision + 1 WHERE calendar_id = ?1 AND counts <> ''",
            [calendar.id],
        )?;
    }
    Ok(())
}

fn insert(
    db: Db<'_>,
    calendar: i64,
    wish: &WindowWish,
    is_main: bool,
    now: Timestamp,
) -> Result<(), StoreError> {
    db.run(
        "INSERT INTO calendar_windows (calendar_id, is_main, starts, ends, zone, rules, looked_at, heard) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, (SELECT last FROM sync_passes WHERE id = 1))",
        params![
            calendar,
            is_main,
            wish.from.unix_millis(),
            wish.until.unix_millis(),
            wish.zone,
            wish.rules,
            now.unix_millis()
        ],
    )?;
    Ok(())
}

/// One more window, unless one has all of it. The one looked at longest ago goes when there are too many.
fn look(db: Db<'_>, calendar: i64, wish: &WindowWish, now: Timestamp) -> Result<(), StoreError> {
    let seen = db.run(
        "UPDATE calendar_windows SET looked_at = ?4 WHERE calendar_id = ?1 AND is_main = 0 AND starts <= ?2 AND ends >= ?3",
        params![
            calendar,
            wish.from.unix_millis(),
            wish.until.unix_millis(),
            now.unix_millis()
        ],
    )?;
    if seen == 0 {
        insert(db, calendar, wish, false, now)?;
    }
    let looks: Vec<i64> = WindowRow::all(db, calendar)?
        .iter()
        .filter(|window| !window.is_main)
        .map(|window| window.id)
        .collect();
    let too_many = looks.len().saturating_sub(MAX_LOOKS);
    for window in looks.into_iter().take(too_many) {
        db.run("DELETE FROM calendar_windows WHERE id = ?1", [window])?;
    }
    Ok(())
}

/// Where the server counts, what no window has is not kept up to date by anybody: it goes. What waits keeps its event.
fn forget_outside(db: Db<'_>, calendar: i64) -> Result<(), StoreError> {
    let windows = WindowRow::all(db, calendar)?;
    let rows: Vec<(i64, String, bool, i64, i64)> = db.all(
        "SELECT e.id, coalesce(e.series, e.remote_id), e.all_day, e.starts, e.ends FROM events AS e \
         JOIN event_texts AS t ON t.event_id = e.id \
         WHERE e.calendar_id = ?1 AND e.kind <> 1 AND e.waits = 0 AND e.starts IS NOT NULL",
        [calendar],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
    )?;
    let mut touched = Touched::default();
    // One that has not said yet what became of our calls can be gone.
    news::hear(db, calendar, &windows, &mut touched)?;
    for (event, family, all_day, from, until) in rows {
        let is_in = windows
            .iter()
            .any(|window| window.has((all_day, from, until)));
        if !is_in {
            db.run("DELETE FROM event_texts WHERE event_id = ?1", [event])?;
            touched.family(calendar, &family);
        }
    }
    shown::work_out(db, touched)
}

/// The main calendar was read through for the first time: from now on it is shown from these tables, and what the agenda of
/// before kept of it goes, in the same transaction.
pub(super) fn take_over_agenda(db: Db<'_>, calendar: i64) -> Result<(), StoreError> {
    for table in ["agendas", "agenda_series"] {
        db.run(
            &format!(
                "DELETE FROM {table} WHERE account_id = (SELECT account_id FROM calendars WHERE id = ?1)"
            ),
            [calendar],
        )?;
    }
    Ok(())
}
