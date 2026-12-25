//! What is told of a series after it was cut names its meetings by what the server calls them: here they are found again.

use my_mail_model::{AccountId, Day, EventId, OccurrenceKey, RemoteId, Timestamp};
use rusqlite::params;

use super::rows;
use crate::db::Db;
use crate::{Store, StoreError};

/// The meetings of a series: those that are counted out, and those with a row of their own.
const OF_SERIES: &str = "FROM occurrences AS o JOIN events AS e ON e.id = o.event_id \
     JOIN events AS s ON s.id = ?1 \
     WHERE (e.id = s.id OR (e.calendar_id = s.calendar_id AND e.series = s.remote_id))";

/// How a meeting that is named was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoundBy {
    /// It has that very key.
    Key,
    /// It is the only one that was planned for that day: a series that was cut may take place at another hour.
    Plan,
    /// It is only the first that takes place on that day, and may be another one that was moved there: good for showing the day, and for
    /// nothing else.
    Day,
}

impl Store {
    /// The event or the series an account's calendar has under this name of the server's; `None` when it is not there.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn event_called(
        &self,
        account: AccountId,
        calendar: RemoteId,
        event: RemoteId,
    ) -> Result<Option<EventId>, StoreError> {
        self.call(move |connection, path| {
            let db = Db::new(connection, path);
            let found: Option<i64> = db.first(
                "SELECT e.id FROM events AS e JOIN calendars AS c ON c.id = e.calendar_id \
                 WHERE c.account_id = ?1 AND c.remote_id = ?2 AND c.gone_since IS NULL AND e.remote_id = ?3 AND e.key = ''",
                params![account.to_string(), calendar.as_str(), event.as_str()],
                |row| row.get(0),
            )?;
            found.map(|id| rows::event_id(db, id)).transpose()
        })
        .await
    }

    /// The meeting of a series that was planned for `key`; otherwise the only one that was planned for `day`, which goes from one of the
    /// `moments` to before the other; otherwise the first that takes place then. `None` when there is none, or nobody counted it that far.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn meeting_on(
        &self,
        series: EventId,
        key: OccurrenceKey,
        day: Day,
        moments: (Timestamp, Timestamp),
    ) -> Result<Option<(OccurrenceKey, FoundBy)>, StoreError> {
        self.call(move |connection, path| {
            let db = Db::new(connection, path);
            let is_there = db.exists(
                &format!("SELECT 1 {OF_SERIES} AND o.is_shown = 1 AND o.key = ?2"),
                params![series.raw(), key.to_string()],
            )?;
            if is_there {
                return Ok(Some((key, FoundBy::Key)));
            }
            if let Some(key) = only_planned(db, series, day, moments)? {
                return Ok(Some((key, FoundBy::Plan)));
            }
            let (from, until) = moments;
            let found: Option<String> = db.first(
                &format!(
                    "SELECT o.key {OF_SERIES} AND o.is_shown = 1 AND o.key <> '' \
                     AND ((o.all_day = 0 AND o.starts >= ?2 AND o.starts < ?3) OR (o.all_day = 1 AND o.starts = ?4)) \
                     ORDER BY o.starts, o.key LIMIT 1"
                ),
                params![
                    series.raw(),
                    from.unix_millis(),
                    until.unix_millis(),
                    i64::from(day.epoch_days())
                ],
                |row| row.get(0),
            )?;
            let found = found.map(|key| read_key(db, &key)).transpose()?;
            Ok(found.map(|key| (key, FoundBy::Day)))
        })
        .await
    }

    /// Something of what was left to say after a change was said: `what` is the rest.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn item_notice_said(&self, id: i64, what: String) -> Result<(), StoreError> {
        self.durable_step(move |db| {
            db.run(
                "UPDATE item_notices SET what = ?2 WHERE id = ?1",
                params![id, what],
            )?;
            Ok(())
        })
        .await
    }
}

fn read_key(db: Db<'_>, key: &str) -> Result<OccurrenceKey, StoreError> {
    key.parse().map_err(|_| db.invalid("occurrences", "key"))
}

/// The meeting of a series that was planned for a day, wherever it is now. `None` when there are several, as nobody can say then which one
/// is meant. One that is only hidden, because it is being called off, counts among them.
fn only_planned(
    db: Db<'_>,
    series: EventId,
    day: Day,
    (from, until): (Timestamp, Timestamp),
) -> Result<Option<OccurrenceKey>, StoreError> {
    // In UTC it can be the day before or after. Every key begins with its day.
    let near = |days| OccurrenceKey::Day(day.plus(days)).to_string();
    let rows: Vec<(String, bool)> = db.all(
        &format!("SELECT o.key, max(o.is_shown) {OF_SERIES} AND o.key >= ?2 AND o.key < ?3 GROUP BY o.key"),
        params![series.raw(), near(-1), near(2)],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let mut only = None;
    for (key, is_shown) in rows {
        let key = read_key(db, &key)?;
        let is_then = match key {
            OccurrenceKey::Day(planned) => planned == day,
            OccurrenceKey::Floating(at) => at.day() == day,
            OccurrenceKey::Utc(at) => (from..until).contains(&at.as_utc()),
        };
        if is_then && only.replace((key, is_shown)).is_some() {
            return Ok(None);
        }
    }
    Ok(only.and_then(|(key, is_shown)| is_shown.then_some(key)))
}
