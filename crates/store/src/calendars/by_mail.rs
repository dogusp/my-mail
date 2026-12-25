//! Meetings that came by mail (`docs/ARCHITECTURE.md` §9.2): which event of a calendar one is, by the name it has in everybody's
//! calendar (`UID`), and what is remembered of those no calendar has (`meetings_by_mail`).
//!
//! A `UID` is a stranger's word and can have any length, so only its hash is stored. Two events with the same one in two calendars
//! are both named: whoever asks does nothing then.

use my_mail_model::{AccountId, Answer, CalendarId, EventId, Timestamp};
use rusqlite::params;

use super::rows;
use crate::db::Db;
use crate::{Store, StoreError, folders};

/// A meeting with more text than this is not remembered.
pub const MAX_REMEMBERED: usize = 256 * 1024;

/// So many meetings are remembered for one account, and so many bytes of them. Strangers can send any number: those nobody checked
/// go first, then those that were changed longest ago.
pub const MOST_REMEMBERED: u32 = 1000;
const MOST_BYTES: usize = 32 * 1024 * 1024;

/// So long after its end a meeting is forgotten: a year. One without an end, or that was not checked, as long after its last
/// change: a stranger can say any day.
const REMEMBERED_FOR: i64 = 366 * rows::DAY;

/// An event with the `UID` somebody asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventOfUid {
    /// The event; of a series its own row, or its first occurrence when the server only says these.
    pub event: EventId,
    /// Its calendar.
    pub calendar: CalendarId,
}

/// Where an account's own calendars have a `UID`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventsOfUid {
    /// Each event or series once. More than one: nobody can say which is meant.
    pub found: Vec<EventOfUid>,
    /// Every calendar that was looked at is on this computer whole. Otherwise what is not found may be there all the same.
    pub is_all: bool,
}

/// What is remembered of a meeting that came by mail.
#[derive(Clone, PartialEq, Eq)]
pub struct MeetingByMail {
    /// The meeting as it was judged, as iCalendar text; `None` when a calendar has it, and only the delegates are kept here.
    pub series: Option<String>,
    /// Who may send for the organiser, in the core's words.
    pub delegates: String,
    /// The mail it is from was checked: it is the organiser's own.
    pub is_checked: bool,
    /// What the user answered.
    pub answer: Option<Answer>,
    /// When its last occurrence ends; `None` for one that has no end.
    pub last_at: Option<Timestamp>,
}

impl std::fmt::Debug for MeetingByMail {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("MeetingByMail")
            .field("has_series", &self.series.is_some())
            .field("is_checked", &self.is_checked)
            .field("answer", &self.answer)
            .field("last_at", &self.last_at)
            .finish_non_exhaustive()
    }
}

/// What stands in the tables for a `UID`; `None` for an empty one, which names nothing.
pub(crate) fn hash_of(uid: &str) -> Option<Vec<u8>> {
    (!uid.is_empty()).then(|| rows::print_of(&[Some(uid)]))
}

impl Store {
    /// Which events of `account` have this `UID`, in its own calendars: not in those of a colleague that were opened, nor in any
    /// whose events the user may not change, as the same `UID` stands there with somebody else's answer. An empty one names nothing.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn events_of_uid(
        &self,
        account: AccountId,
        uid: String,
    ) -> Result<EventsOfUid, StoreError> {
        self.call(move |connection, path| of_uid(Db::new(connection, path), account, &uid))
            .await
    }

    /// Remembers a meeting that came by mail, in place of what was remembered of it; the answer the user gave stays when `meeting` has
    /// none. `false` when it is not: what the organiser's own mail said is never replaced by one that was not checked, and one with more
    /// than [`MAX_REMEMBERED`] bytes is not kept, nor is then what stood in its place. Nor is one that was not checked when the account
    /// has [`MOST_REMEMBERED`] that were.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] when there is no such account, and the write errors of [`Store::add_account`].
    pub async fn remember_meeting(
        &self,
        account: AccountId,
        uid: String,
        meeting: MeetingByMail,
        now: Timestamp,
    ) -> Result<bool, StoreError> {
        self.durable_step(move |db| remember(db, account, &uid, &meeting, now))
            .await
    }

    /// What is remembered of the meeting with this `UID`.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn meeting_by_mail(
        &self,
        account: AccountId,
        uid: String,
    ) -> Result<Option<MeetingByMail>, StoreError> {
        self.call(move |connection, path| remembered(Db::new(connection, path), account, &uid))
            .await
    }

    /// Forgets the meetings that ended more than a year ago, and those without an end or a proof that did not change for a year; how
    /// many. For the start, and every now and then.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn forget_old_meetings(&self, now: Timestamp) -> Result<usize, StoreError> {
        self.step(move |db| {
            db.run(
                "DELETE FROM meetings_by_mail WHERE last_at < ?1 OR ((last_at IS NULL OR is_checked = 0) AND changed_at < ?1)",
                [now.unix_millis().saturating_sub(REMEMBERED_FOR)],
            )
        })
        .await
    }
}

fn of_uid(db: Db<'_>, account: AccountId, uid: &str) -> Result<EventsOfUid, StoreError> {
    let calendars: Vec<i64> = db.all(
        "SELECT id FROM calendars WHERE account_id = ?1 AND is_opened = 0 AND gone_since IS NULL \
         AND remote_id NOT LIKE 'new:%' ORDER BY id",
        [account.to_string()],
        |row| row.get(0),
    )?;
    let mut answer = EventsOfUid {
        found: Vec::new(),
        is_all: true,
    };
    let mut has_any = false;
    let hash = hash_of(uid);
    for id in calendars {
        let Some(calendar) = rows::calendar(db, id)? else {
            continue;
        };
        if !calendar.record.calendar.rights.change {
            continue;
        }
        has_any = true;
        // A server that counts names only what is in its window.
        let is_whole = !calendar.is_counted_there
            && db.exists(
                "SELECT 1 FROM calendar_windows WHERE calendar_id = ?1 AND synced_at IS NOT NULL AND unnamed = 0",
                [id],
            )?;
        answer.is_all &= is_whole;
        let found: Vec<i64> = db.all(
            "SELECT e.id, min(e.key) FROM event_texts AS t JOIN events AS e ON e.id = t.event_id \
             WHERE t.uid = ?1 AND e.calendar_id = ?2 GROUP BY coalesce(e.series, e.remote_id) ORDER BY e.id",
            params![hash, id],
            |row| row.get(0),
        )?;
        for event in found {
            answer.found.push(EventOfUid {
                event: rows::event_id(db, event)?,
                calendar: rows::calendar_id(db, id)?,
            });
        }
    }
    answer.is_all &= has_any;
    Ok(answer)
}

fn remember(
    db: Db<'_>,
    account: AccountId,
    uid: &str,
    meeting: &MeetingByMail,
    now: Timestamp,
) -> Result<bool, StoreError> {
    folders::require_account(db.connection, db.path, account)?;
    let Some(hash) = hash_of(uid) else {
        return Ok(false);
    };
    let account = account.to_string();
    let is_proved = db.exists(
        "SELECT 1 FROM meetings_by_mail WHERE account_id = ?1 AND uid = ?2 AND is_checked = 1",
        params![account, hash],
    )?;
    if is_proved && !meeting.is_checked {
        return Ok(false);
    }
    let size = meeting.series.as_ref().map_or(0, String::len) + meeting.delegates.len();
    if size > MAX_REMEMBERED {
        db.run(
            "DELETE FROM meetings_by_mail WHERE account_id = ?1 AND uid = ?2",
            params![account, hash],
        )?;
        return Ok(false);
    }
    db.run(
        "INSERT INTO meetings_by_mail (account_id, uid, series, delegates, is_checked, answer, last_at, changed_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) ON CONFLICT (account_id, uid) DO UPDATE SET \
         series = excluded.series, delegates = excluded.delegates, is_checked = excluded.is_checked, \
         answer = coalesce(excluded.answer, answer), last_at = excluded.last_at, changed_at = excluded.changed_at",
        params![
            account,
            hash,
            meeting.series,
            meeting.delegates,
            meeting.is_checked,
            meeting.answer.map(rows::answer_code),
            meeting.last_at.map(Timestamp::unix_millis),
            now.unix_millis()
        ],
    )?;
    db.run(
        "DELETE FROM meetings_by_mail WHERE id IN (SELECT id FROM ( \
           SELECT id, row_number() OVER newest AS place, \
             sum(coalesce(octet_length(series), 0) + octet_length(delegates)) OVER newest AS size \
           FROM meetings_by_mail WHERE account_id = ?1 \
           WINDOW newest AS (ORDER BY is_checked DESC, changed_at DESC, id DESC ROWS UNBOUNDED PRECEDING) \
         ) WHERE place > ?2 OR size > ?3)",
        params![
            account,
            MOST_REMEMBERED,
            i64::try_from(MOST_BYTES).unwrap_or(i64::MAX)
        ],
    )?;
    db.exists(
        "SELECT 1 FROM meetings_by_mail WHERE account_id = ?1 AND uid = ?2",
        params![account, hash],
    )
}

fn remembered(
    db: Db<'_>,
    account: AccountId,
    uid: &str,
) -> Result<Option<MeetingByMail>, StoreError> {
    let found = db.first(
        "SELECT series, delegates, is_checked, answer, last_at FROM meetings_by_mail WHERE account_id = ?1 AND uid = ?2",
        params![account.to_string(), hash_of(uid)],
        |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get::<_, Option<i64>>(3)?,
                row.get::<_, Option<i64>>(4)?,
            ))
        },
    )?;
    let Some((series, delegates, is_checked, answer, last_at)) = found else {
        return Ok(None);
    };
    let answer = answer
        .map(|code| rows::answer_of(code).ok_or_else(|| db.invalid("meetings_by_mail", "answer")))
        .transpose()?;
    Ok(Some(MeetingByMail {
        series,
        delegates,
        is_checked,
        answer,
        last_at: last_at.map(Timestamp::from_unix_millis),
    }))
}
