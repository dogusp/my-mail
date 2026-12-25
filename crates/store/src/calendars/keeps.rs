//! What only this computer has of events: those that were written and not sent, and reminders that were put off or done where
//! the server keeps neither, and what is always to be done for an account.

use my_mail_model::{
    AccountId, CalendarId, EventId, OccurrenceKey, OccurrenceTime, TellingChoice, Timestamp,
};
use rusqlite::params;

use super::{files, rows, view};
use crate::db::Db;
use crate::{Store, StoreError, folders};

/// An event being written.
#[derive(Clone, PartialEq, Eq)]
pub struct EventDraftRow {
    /// Its number; `None` for one that was not stored yet.
    pub id: Option<i64>,
    /// The account.
    pub account: AccountId,
    /// The calendar it is meant for; `None` when that is gone.
    pub calendar: Option<CalendarId>,
    /// The event it changes; `None` for a new one.
    pub event: Option<EventId>,
    /// It changes an event, also when that is not there any more: then the user is asked before anybody is invited anew.
    pub is_change: bool,
    /// What was written, in the core's words.
    pub fields: String,
    /// When it is, for the grid.
    pub time: OccurrenceTime,
    /// The copies of files it has, by the names the store gave them, in the order of these. Those it had before and does not name are
    /// needed no more ([`Store::tidy_event_files`]).
    pub files: Vec<String>,
    /// When it was written.
    pub changed_at: Timestamp,
}

impl std::fmt::Debug for EventDraftRow {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("EventDraftRow")
            .field("id", &self.id)
            .field("event", &self.event)
            .field("time", &self.time)
            .finish_non_exhaustive()
    }
}

/// A reminder that was put off, or is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReminderMark {
    /// The event.
    pub event: EventId,
    /// Which occurrence.
    pub key: Option<OccurrenceKey>,
    /// The user is done with the reminder this many minutes before it begins and with all earlier ones; one nearer to it still comes. 0
    /// is all of them.
    pub minutes: u32,
    /// It comes again then; `None` when it is done.
    pub snoozed_until: Option<Timestamp>,
}

/// Which reminder a mark is about. Those of before are about all of an event's.
pub(crate) const EACH_REMINDER: &str = "ALTER TABLE reminder_marks ADD COLUMN minutes INTEGER NOT NULL DEFAULT 0 CHECK (minutes >= 0);";

/// A day in milliseconds, and how many of them a mark is kept.
const DAY: i64 = 86_400_000;
const KEPT_DAYS: i64 = 400;

/// A row of `event_drafts` as it is read.
type Drafted = (
    i64,
    String,
    Option<i64>,
    Option<i64>,
    String,
    (bool, i64, i64),
    i64,
    bool,
);

/// Keeps an event that is being written; its number. A calendar or an event that is gone by now is none.
pub(super) fn keep_draft(db: Db<'_>, draft: &EventDraftRow) -> Result<i64, StoreError> {
    folders::require_account(db.connection, db.path, draft.account)?;
    let (all_day, starts, ends) = rows::numbers(draft.time);
    let id = db.first(
        "INSERT INTO event_drafts (id, account_id, calendar_id, event_id, fields, all_day, starts, ends, changed_at, \
         is_change) VALUES (?1, ?2, (SELECT id FROM calendars WHERE id = ?3), (SELECT id FROM events WHERE id = ?4), ?5, ?6, ?7, ?8, ?9, ?10) ON CONFLICT (id) DO UPDATE SET \
         account_id = excluded.account_id, calendar_id = excluded.calendar_id, event_id = excluded.event_id, \
         fields = excluded.fields, all_day = excluded.all_day, starts = excluded.starts, ends = excluded.ends, \
         changed_at = excluded.changed_at, is_change = excluded.is_change RETURNING id",
        params![
            draft.id,
            draft.account.to_string(),
            draft.calendar.map(CalendarId::raw),
            draft.event.map(EventId::raw),
            draft.fields,
            all_day,
            starts,
            ends,
            draft.changed_at.unix_millis(),
            draft.is_change
        ],
        |row| row.get(0),
    )?;
    let id = id.ok_or_else(|| db.invalid("event_drafts", "id"))?;
    files::stay_with(db, id, &draft.files)?;
    Ok(id)
}

impl Store {
    /// Keeps an event that is being written; its number.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn keep_event_draft(&self, draft: EventDraftRow) -> Result<i64, StoreError> {
        self.durable_step(move |db| keep_draft(db, &draft)).await
    }

    /// The events that are being written, in the order they were begun, without what was sent.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn event_drafts(&self) -> Result<Vec<EventDraftRow>, StoreError> {
        self.call(|connection, path| {
            let db = Db::new(connection, path);
            let rows: Vec<Drafted> = db.all(
                "SELECT d.id, d.account_id, d.calendar_id, d.event_id, d.fields, d.all_day, d.starts, d.ends, d.changed_at, \
                 d.is_change FROM event_drafts AS d JOIN accounts AS a ON a.id = d.account_id WHERE a.removal_pending = 0 \
                 AND d.sent_step IS NULL ORDER BY d.id",
                [],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        (row.get(5)?, row.get(6)?, row.get(7)?),
                        row.get(8)?,
                        row.get(9)?,
                    ))
                },
            )?;
            rows.into_iter()
                .map(|(id, account, calendar, event, fields, (all_day, from, until), at, is_change)| {
                    Ok(EventDraftRow {
                        id: Some(id),
                        account: account
                            .parse()
                            .map_err(|_| db.invalid("event_drafts", "account_id"))?,
                        calendar: calendar.map(|id| rows::calendar_id(db, id)).transpose()?,
                        event: event.map(|id| rows::event_id(db, id)).transpose()?,
                        is_change,
                        fields,
                        time: view::time(all_day, from, until)
                            .ok_or_else(|| db.invalid("event_drafts", "starts"))?,
                        files: files::of_draft(db, id)?,
                        changed_at: Timestamp::from_unix_millis(at),
                    })
                })
                .collect()
        })
        .await
    }

    /// Forgets one that was sent or thrown away.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn drop_event_draft(&self, id: i64) -> Result<(), StoreError> {
        self.durable_step(move |db| {
            db.run("DELETE FROM event_drafts WHERE id = ?1", [id])?;
            Ok(())
        })
        .await
    }

    /// Notes that the reminders of what is at `time` were put off or are done, up to the one the mark says. When it is not there any more, or at another time
    /// by now, it does nothing: the mark was for the time that was shown.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn mark_reminder(
        &self,
        mark: ReminderMark,
        time: OccurrenceTime,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| {
            let (all_day, starts, _) = rows::numbers(time);
            db.run(
                "INSERT INTO reminder_marks (event_id, key, all_day, starts, snoozed_until, minutes) \
                 SELECT coalesce(r.id, e.id), o.key, o.all_day, o.starts, ?5, ?6 FROM occurrences AS o \
                 JOIN events AS e ON e.id = o.event_id \
                 LEFT JOIN events AS r ON (r.calendar_id, r.remote_id, r.key) = (e.calendar_id, e.series, '') \
                 WHERE o.event_id = ?1 AND o.key = ?2 AND o.all_day = ?3 AND o.starts = ?4 \
                 ON CONFLICT (event_id, key) DO UPDATE SET all_day = excluded.all_day, starts = excluded.starts, \
                 snoozed_until = excluded.snoozed_until, minutes = excluded.minutes",
                params![
                    mark.event.raw(),
                    mark.key.map_or_else(String::new, |key| key.to_string()),
                    all_day,
                    starts,
                    mark.snoozed_until.map(Timestamp::unix_millis),
                    mark.minutes
                ],
            )?;
            // A series that goes on for years has one for each day: those of long ago are of no use.
            db.run(
                "DELETE FROM reminder_marks WHERE (all_day, starts) IS NOT (?1, ?2) \
                 AND max(starts * CASE all_day WHEN 1 THEN ?4 ELSE 1 END, coalesce(snoozed_until, 0)) < ?3",
                params![
                    all_day,
                    starts,
                    starts * if all_day { DAY } else { 1 } - KEPT_DAYS * DAY,
                    DAY
                ],
            )?;
            Ok(())
        })
        .await
    }

    /// Every reminder that was put off or is done, of what is still at the time it was marked for, named as the views name it now. An event that was moved is
    /// reminded of anew.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn reminder_marks(&self) -> Result<Vec<ReminderMark>, StoreError> {
        self.call(|connection, path| {
            let db = Db::new(connection, path);
            let rows: Vec<(i64, String, Option<i64>, u32)> = db.all(
                "SELECT o.event_id, o.key, m.snoozed_until, m.minutes FROM reminder_marks AS m JOIN events AS e ON e.id = m.event_id \
                 LEFT JOIN events AS p ON (p.calendar_id, p.series, p.key) = (e.calendar_id, e.remote_id, m.key) AND m.key <> '' \
                 JOIN occurrences AS o ON o.event_id IN (e.id, p.id) \
                 AND (o.key, o.all_day, o.starts, o.is_shown) = (m.key, m.all_day, m.starts, 1) \
                 ORDER BY o.event_id, o.key",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )?;
            rows.into_iter()
                .map(|(event, key, until, minutes)| {
                    Ok(ReminderMark {
                        event: rows::event_id(db, event)?,
                        key: if key.is_empty() {
                            None
                        } else {
                            Some(
                                key.parse()
                                    .map_err(|_| db.invalid("reminder_marks", "key"))?,
                            )
                        },
                        minutes,
                        snoozed_until: until.map(Timestamp::from_unix_millis),
                    })
                })
                .collect()
        })
        .await
    }

    /// What each account does where the server does not say who tells people, for those whose user said "Always do this"; the
    /// others ask. In the order of the accounts.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn telling_choices(&self) -> Result<Vec<(AccountId, TellingChoice)>, StoreError> {
        self.call(|connection, path| {
            let db = Db::new(connection, path);
            let rows: Vec<(String, String)> = db.all(
                "SELECT id, telling FROM accounts WHERE telling IS NOT NULL AND removal_pending = 0 ORDER BY position",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            rows.into_iter()
                .map(|(account, telling)| {
                    let account = account.parse().map_err(|_| db.invalid("accounts", "id"))?;
                    let telling = CHOICES
                        .into_iter()
                        .find(|one| choice_name(*one) == telling)
                        .ok_or_else(|| db.invalid("accounts", "telling"))?;
                    Ok((account, telling))
                })
                .collect()
        })
        .await
    }

    /// Keeps `choice` for `account`; with `None` the user is asked again. Another calendar server forgets it, as it was said of
    /// the old one ([`Store::set_dav_servers`]).
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] when there is no such account, and the write errors of [`Store::add_account`].
    pub async fn set_telling_choice(
        &self,
        account: AccountId,
        choice: Option<TellingChoice>,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| {
            let changed = db.run(
                "UPDATE accounts SET telling = ?2 WHERE id = ?1",
                params![account.to_string(), choice.map(choice_name)],
            )?;
            if changed == 0 {
                return Err(StoreError::NotFound { id: account });
            }
            Ok(())
        })
        .await
    }
}

const CHOICES: [TellingChoice; 2] = [TellingChoice::ByMail, TellingChoice::Nobody];

const fn choice_name(choice: TellingChoice) -> &'static str {
    match choice {
        TellingChoice::ByMail => "by_mail",
        TellingChoice::Nobody => "nobody",
    }
}
