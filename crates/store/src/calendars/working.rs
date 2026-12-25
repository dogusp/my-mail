//! When the user works, as their mailboxes say it. It is kept, so that the calendar looks the same before anybody was asked and
//! without a network.

use my_mail_model::{AccountId, Weekday, Weekdays, WorkTimes};
use rusqlite::params;

use crate::db::Db;
use crate::{Store, StoreError};

/// `days` has a bit for each day, Monday's the lowest. `recent_event_searches` is as `recent_searches`, for the calendar's box.
pub(crate) const WORKING: &str = "
    CREATE TABLE work_times (
        account_id TEXT    NOT NULL PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
        days       INTEGER NOT NULL CHECK (days BETWEEN 1 AND 127),
        starts     INTEGER NOT NULL CHECK (starts >= 0),
        ends       INTEGER NOT NULL CHECK (ends > starts AND ends <= 1440),
        zone       TEXT
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE recent_event_searches (
        text    TEXT    NOT NULL PRIMARY KEY CHECK (text <> ''),
        used_at INTEGER NOT NULL
    ) STRICT, WITHOUT ROWID;";

fn code(days: Weekdays) -> i64 {
    let all = Weekday::ALL.into_iter().enumerate();
    let on = all.filter(|(_, day)| days.has(*day));
    on.map(|(place, _)| 1 << place).sum()
}

fn days_of(code: i64) -> Weekdays {
    let all = Weekday::ALL.into_iter().enumerate();
    let on = all.filter(|(place, _)| code & (1 << place) != 0);
    on.map(|(_, day)| day).collect()
}

impl Store {
    /// When the user works by each mailbox that says it, in the order of the accounts.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn work_times(&self) -> Result<Vec<(AccountId, WorkTimes)>, StoreError> {
        type Row = (String, i64, (u16, u16), Option<String>);
        self.call(|connection, path| {
            let db = Db::new(connection, path);
            let rows: Vec<Row> = db.all(
                "SELECT w.account_id, w.days, w.starts, w.ends, w.zone FROM work_times AS w \
                 JOIN accounts AS a ON a.id = w.account_id WHERE a.removal_pending = 0 ORDER BY a.position",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, (row.get(2)?, row.get(3)?), row.get(4)?)),
            )?;
            rows.into_iter()
                .map(|(account, days, (from, until), zone)| {
                    let bad = |column| db.invalid("work_times", column);
                    let account = account.parse().map_err(|_| bad("account_id"))?;
                    let times = WorkTimes::new(days_of(days), from, until, zone);
                    Ok((account, times.ok_or_else(|| bad("days"))?))
                })
                .collect()
        })
        .await
    }

    /// Keeps what a mailbox says of it, `None` when it says nothing. An account that is gone keeps nothing.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn keep_work_times(
        &self,
        account: AccountId,
        times: Option<WorkTimes>,
    ) -> Result<(), StoreError> {
        self.step(move |db| {
            let account = account.to_string();
            db.run("DELETE FROM work_times WHERE account_id = ?1", [&account])?;
            if let Some(times) = times {
                db.run(
                    "INSERT INTO work_times (account_id, days, starts, ends, zone) \
                     SELECT id, ?2, ?3, ?4, ?5 FROM accounts WHERE id = ?1",
                    params![
                        account,
                        code(times.days),
                        times.from,
                        times.until,
                        times.zone
                    ],
                )?;
            }
            Ok(())
        })
        .await
    }
}
