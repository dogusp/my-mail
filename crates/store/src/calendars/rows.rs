//! The rows of calendars as Rust sees them: ids, codes, stored texts, and what waits. No rule of what is shown is here.

use my_mail_model::{
    AccountId, Answer, CalendarId, CalendarRecord, Description, EventId, EventKind, EventRecord,
    ItemChangeId, Kept, OccurrenceKey, OccurrenceTime, Online, Privacy, RemoteId, ShowAs,
    StoredEvent, Timestamp,
};
use rusqlite::{Row, params};
use sha2::{Digest as _, Sha256};

use super::changes::{ItemCall, ItemState};
use super::large::{columns, from_columns};
use crate::StoreError;
use crate::db::Db;

/// What is longer than two days stands in an index of its own.
pub(crate) const LONG_DAYS: i64 = 2;
pub(crate) const DAY: i64 = 86_400_000;

pub(crate) const REPEATS: i64 = 1;
pub(crate) const PEOPLE: i64 = 1 << 1;
pub(crate) const ONLINE: i64 = 1 << 2;
pub(crate) const FILES: i64 = 1 << 3;
pub(crate) const OWN: i64 = 1 << 4;
pub(crate) const CANCELLED: i64 = 1 << 5;
pub(crate) const TENTATIVE: i64 = 1 << 6;
pub(crate) const WANTS_ANSWER: i64 = 1 << 7;
pub(crate) const CAN_JOIN: i64 = 1 << 8;

pub(crate) fn calendar_id(db: Db<'_>, raw: i64) -> Result<CalendarId, StoreError> {
    CalendarId::from_raw(raw).ok_or_else(|| db.invalid("calendars", "id"))
}

pub(crate) fn event_id(db: Db<'_>, raw: i64) -> Result<EventId, StoreError> {
    EventId::from_raw(raw).ok_or_else(|| db.invalid("events", "id"))
}

pub(crate) fn change_id(db: Db<'_>, raw: i64) -> Result<ItemChangeId, StoreError> {
    ItemChangeId::from_raw(raw).ok_or_else(|| db.invalid("item_changes", "id"))
}

pub(crate) fn remote(db: Db<'_>, text: &str) -> Result<RemoteId, StoreError> {
    text.parse().map_err(|_| db.invalid("events", "remote_id"))
}

pub(crate) const fn show_as_code(show_as: ShowAs) -> i64 {
    match show_as {
        ShowAs::Free => 0,
        ShowAs::Tentative => 1,
        ShowAs::Busy => 2,
        ShowAs::Away => 3,
        ShowAs::Elsewhere => 4,
    }
}

pub(crate) const fn show_as_of(code: i64) -> Option<ShowAs> {
    Some(match code {
        0 => ShowAs::Free,
        1 => ShowAs::Tentative,
        2 => ShowAs::Busy,
        3 => ShowAs::Away,
        4 => ShowAs::Elsewhere,
        _ => return None,
    })
}

pub(crate) const fn privacy_code(privacy: Privacy) -> i64 {
    match privacy {
        Privacy::Normal => 0,
        Privacy::Private => 1,
        Privacy::Confidential => 2,
    }
}

pub(crate) const fn privacy_of(code: i64) -> Option<Privacy> {
    Some(match code {
        0 => Privacy::Normal,
        1 => Privacy::Private,
        2 => Privacy::Confidential,
        _ => return None,
    })
}

pub(crate) const fn answer_code(answer: Answer) -> i64 {
    match answer {
        Answer::None => 0,
        Answer::Accepted => 1,
        Answer::Tentative => 2,
        Answer::Declined => 3,
    }
}

pub(crate) const fn answer_of(code: i64) -> Option<Answer> {
    Some(match code {
        0 => Answer::None,
        1 => Answer::Accepted,
        2 => Answer::Tentative,
        3 => Answer::Declined,
        _ => return None,
    })
}

/// What a view says of an event by a sign.
pub(crate) fn signs(event: &EventRecord) -> i64 {
    [
        (!matches!(event.kind, EventKind::Single), REPEATS),
        (event.has_people(), PEOPLE),
        (event.online != Online::No, ONLINE),
        (event.online.join_link().is_some(), CAN_JOIN),
        (event.has_files, FILES),
        (event.is_own, OWN),
        (event.is_cancelled, CANCELLED),
        (event.is_tentative, TENTATIVE),
        (event.wants_answer, WANTS_ANSWER),
    ]
    .into_iter()
    .filter_map(|(is_so, sign)| is_so.then_some(sign))
    .sum()
}

/// A time as the tables have it: whether on whole days, from, until.
pub(crate) fn numbers(time: OccurrenceTime) -> (bool, i64, i64) {
    match time {
        OccurrenceTime::Timed(from, until) => (false, from.unix_millis(), until.unix_millis()),
        OccurrenceTime::AllDay(first, until) => (
            true,
            i64::from(first.epoch_days()),
            i64::from(until.epoch_days()),
        ),
    }
}

pub(crate) const fn is_long((all_day, from, until): (bool, i64, i64)) -> bool {
    let day = if all_day { 1 } else { DAY };
    until.saturating_sub(from) > LONG_DAYS * day
}

/// The account of a calendar.
pub(crate) fn account_of(db: Db<'_>, calendar: i64) -> Result<AccountId, StoreError> {
    let account: Option<String> = db.first(
        "SELECT account_id FROM calendars WHERE id = ?1",
        [calendar],
        |row| row.get(0),
    )?;
    let account = account.and_then(|account| account.parse().ok());
    account.ok_or_else(|| db.invalid("calendars", "account_id"))
}

/// A row of `events`, without the columns that say what is shown.
#[derive(Debug, Clone)]
pub(crate) struct EventRow {
    pub(crate) id: i64,
    pub(crate) calendar: i64,
    pub(crate) remote: String,
    /// `''` for a single event and a series.
    pub(crate) key: String,
    pub(crate) series: Option<String>,
    /// The number of our call its server still has to answer for; 0 for none.
    pub(crate) ours: i64,
}

const EVENT: &str = "SELECT id, calendar_id, remote_id, key, series, is_ours FROM events";

impl EventRow {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            calendar: row.get(1)?,
            remote: row.get(2)?,
            key: row.get(3)?,
            series: row.get(4)?,
            ours: row.get(5)?,
        })
    }

    /// The id everything of its series goes by; its own for a single event.
    pub(crate) fn family(&self) -> &str {
        self.series.as_deref().unwrap_or(&self.remote)
    }

    /// An occurrence whose series we changed since the server said something of it.
    pub(crate) const fn is_set_aside(&self) -> bool {
        self.ours > 0 && !self.key.is_empty()
    }

    pub(crate) fn of(db: Db<'_>, id: i64) -> Result<Option<Self>, StoreError> {
        db.first(&format!("{EVENT} WHERE id = ?1"), [id], Self::read)
    }

    /// A single event or a series.
    pub(crate) fn root(
        db: Db<'_>,
        calendar: i64,
        remote: &str,
    ) -> Result<Option<Self>, StoreError> {
        db.first(
            &format!("{EVENT} WHERE calendar_id = ?1 AND remote_id = ?2 AND key = ''"),
            params![calendar, remote],
            Self::read,
        )
    }

    /// One occurrence with a row of its own.
    pub(crate) fn part(
        db: Db<'_>,
        calendar: i64,
        series: &str,
        key: &str,
    ) -> Result<Option<Self>, StoreError> {
        db.first(
            &format!("{EVENT} WHERE calendar_id = ?1 AND series = ?2 AND key = ?3"),
            params![calendar, series, key],
            Self::read,
        )
    }

    pub(crate) fn parts(db: Db<'_>, calendar: i64, series: &str) -> Result<Vec<Self>, StoreError> {
        db.all(
            &format!("{EVENT} WHERE calendar_id = ?1 AND series = ?2 ORDER BY key"),
            params![calendar, series],
            Self::read,
        )
    }

    /// Every row a server's id names, the one that is no occurrence first.
    pub(crate) fn named(db: Db<'_>, calendar: i64, remote: &str) -> Result<Vec<Self>, StoreError> {
        db.all(
            &format!("{EVENT} WHERE calendar_id = ?1 AND remote_id = ?2 ORDER BY key"),
            params![calendar, remote],
            Self::read,
        )
    }

    pub(crate) fn occurrence(&self, db: Db<'_>) -> Result<Option<OccurrenceKey>, StoreError> {
        if self.key.is_empty() {
            return Ok(None);
        }
        let key = self.key.parse().map_err(|_| db.invalid("events", "key"))?;
        Ok(Some(key))
    }
}

/// The server's word about an event. Its record is without the description, which stands beside it.
#[derive(Debug, Clone)]
pub(crate) struct Text {
    pub(crate) event: EventRecord,
    /// The version the description was read at; empty where the server has none.
    pub(crate) description_of: String,
    pub(crate) print: Vec<u8>,
}

impl Text {
    /// Whether the description is that of an older version.
    pub(crate) fn is_old(&self) -> bool {
        self.event.description.is_some() && self.description_of != version(&self.event)
    }
}

fn version(event: &EventRecord) -> String {
    let version = event.version.as_ref();
    version.map_or_else(String::new, |version| version.as_str().to_owned())
}

pub(crate) fn text(db: Db<'_>, event: i64) -> Result<Option<Text>, StoreError> {
    let found = db.first(
        "SELECT record, description, description_of, print FROM event_texts WHERE event_id = ?1",
        [event],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get(3)?,
            ))
        },
    )?;
    let Some((record, description, description_of, print)) = found else {
        return Ok(None);
    };
    let mut event =
        EventRecord::from_stored(&record).map_err(|_| db.invalid("event_texts", "record"))?;
    event.description = description
        .map(|text| serde_json::from_str::<Description>(&text))
        .transpose()
        .map_err(|_| db.invalid("event_texts", "description"))?;
    Ok(Some(Text {
        event,
        description_of: description_of.unwrap_or_default(),
        print,
    }))
}

/// The kept text that goes with a call about an event: its own, or that of the event in the same file that has it.
pub(crate) fn kept(db: Db<'_>, event: &EventRow) -> Result<Option<Kept>, StoreError> {
    let own = db.first(
        "SELECT kept, kept_file, kept_with FROM event_texts WHERE event_id = ?1 AND NOT ?2",
        params![event.id, event.is_set_aside()],
        |row| {
            Ok((
                from_columns(row.get(0)?, row.get(1)?),
                row.get::<_, Option<String>>(2)?,
            ))
        },
    )?;
    let with = match own {
        Some((Some(kept), _)) => return Ok(Some(kept)),
        Some((None, Some(with))) => with,
        Some((None, None)) => return Ok(None),
        // One that is only counted out is changed by its series.
        None => match &event.series {
            Some(series) => series.clone(),
            None => return Ok(None),
        },
    };
    let kept = db.first(
        "SELECT t.kept, t.kept_file FROM events AS e JOIN event_texts AS t ON t.event_id = e.id \
         WHERE e.calendar_id = ?1 AND e.remote_id = ?2 AND (t.kept IS NOT NULL OR t.kept_file IS NOT NULL) ORDER BY e.key LIMIT 1",
        params![event.calendar, with],
        |row| Ok(from_columns(row.get(0)?, row.get(1)?)),
    )?;
    Ok(kept.flatten())
}

/// Writes the server's word. A description that was not read stays what it was, with the version it was read at. Says whether
/// anything is different.
pub(crate) fn write_text(db: Db<'_>, event: i64, stored: &StoredEvent) -> Result<bool, StoreError> {
    let mut record = stored.event.clone();
    let description = record.description.take();
    let read_at = description.is_some().then(|| version(&record));
    let description = description
        .map(|text| serde_json::to_string(&text))
        .transpose()
        .map_err(|_| db.invalid("event_texts", "description"))?;
    let record = record
        .to_stored()
        .map_err(|_| db.invalid("event_texts", "record"))?;
    let kept = stored.kept.as_ref().map(Kept::as_str);
    let kept_with = stored.kept_with.as_ref().map(RemoteId::as_str);
    let print = print_of(&[Some(&record), description.as_deref(), kept, kept_with]);
    let before: Option<Vec<u8>> = db.first(
        "SELECT print FROM event_texts WHERE event_id = ?1",
        [event],
        |row| row.get(0),
    )?;
    if before.as_deref() == Some(print.as_slice()) {
        return Ok(false);
    }
    let (text, file) = columns(stored.kept.as_ref());
    db.run(
        "INSERT INTO event_texts (event_id, record, description, description_of, kept_with, print, kept, \
         kept_file, uid) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) ON CONFLICT (event_id) DO UPDATE SET record = excluded.record, \
         description = coalesce(excluded.description, description), \
         description_of = coalesce(excluded.description_of, description_of), \
         kept_with = excluded.kept_with, print = excluded.print, kept = excluded.kept, \
         kept_file = excluded.kept_file, uid = excluded.uid",
        params![
            event,
            record,
            description,
            read_at,
            kept_with,
            print,
            text,
            file,
            super::by_mail::hash_of(&stored.event.uid)
        ],
    )?;
    Ok(true)
}

/// A hash of some texts, each apart from the next.
pub(crate) fn print_of(texts: &[Option<&str>]) -> Vec<u8> {
    let mut hash = Sha256::new();
    for text in texts {
        match text {
            Some(text) => {
                hash.update([1]);
                hash.update((text.len() as u64).to_le_bytes());
                hash.update(text.as_bytes());
            }
            None => hash.update([0]),
        }
    }
    hash.finalize().to_vec()
}

/// A row of `item_changes`.
#[derive(Debug, Clone)]
pub(crate) struct ChangeRow {
    pub(crate) id: i64,
    pub(crate) step: i64,
    pub(crate) account: AccountId,
    pub(crate) calendar: Option<i64>,
    pub(crate) other: Option<i64>,
    pub(crate) event: Option<i64>,
    pub(crate) makes: Option<i64>,
    /// The address book of a change of contacts, and the contact or group it is about or makes.
    pub(crate) place: Option<i64>,
    pub(crate) contact: Option<i64>,
    pub(crate) group: Option<i64>,
    pub(crate) call: ItemCall,
    pub(crate) state: ItemState,
    pub(crate) due_at: Option<Timestamp>,
    /// The call as it stands was handed out to be asked.
    pub(crate) has_begun: bool,
    /// Something was handed out with it, so something of it may have been done. Whether it is asked for as something new is another
    /// question, which `handed::before` answers.
    pub(crate) may_be_done: bool,
    /// How often another call took the place of the one before.
    pub(crate) plan: i64,
    /// How many stages of this plan are over.
    pub(crate) stage: i64,
    pub(crate) retry_at: Option<Timestamp>,
    pub(crate) problem: Option<String>,
}

const CHANGE: &str = "SELECT id, step, account_id, calendar_id, other_calendar_id, event_id, makes_id, kind, call, state, \
     due_at, retry_at, problem, began, plan, stage, \
     EXISTS (SELECT 1 FROM handed_out AS h WHERE h.change_id = item_changes.id), \
     place_id, contact_id, group_id FROM item_changes";

impl ChangeRow {
    fn read(db: Db<'_>, row: &Row<'_>) -> rusqlite::Result<Result<Self, StoreError>> {
        let bad = |column| db.invalid("item_changes", column);
        let at = |index| -> rusqlite::Result<Option<Timestamp>> {
            let at: Option<i64> = row.get(index)?;
            Ok(at.map(Timestamp::from_unix_millis))
        };
        let account: String = row.get(2)?;
        let (kind, call): (String, String) = (row.get(7)?, row.get(8)?);
        let state_name: String = row.get(9)?;
        let Ok(account) = account.parse() else {
            return Ok(Err(bad("account_id")));
        };
        let Some(call) = ItemCall::from_text(&kind, &call) else {
            return Ok(Err(bad("call")));
        };
        let Some(state) = ItemState::from_name(&state_name) else {
            return Ok(Err(bad("state")));
        };
        Ok(Ok(Self {
            id: row.get(0)?,
            step: row.get(1)?,
            account,
            calendar: row.get(3)?,
            other: row.get(4)?,
            event: row.get(5)?,
            makes: row.get(6)?,
            call,
            state,
            due_at: at(10)?,
            retry_at: at(11)?,
            problem: row.get(12)?,
            has_begun: row.get(13)?,
            plan: row.get(14)?,
            stage: row.get(15)?,
            may_be_done: row.get(16)?,
            place: row.get(17)?,
            contact: row.get(18)?,
            group: row.get(19)?,
        }))
    }

    /// It was asked for, and can't be asked for in the same words again: nobody knows what became of it.
    pub(crate) fn is_lost(&self) -> bool {
        self.has_begun
            && self.state == ItemState::Failed
            && self.problem.as_deref() == Some(super::KEPT_LOST)
    }

    /// Whether it is a move from or to an account that is being removed. The user can still take the removal back.
    pub(crate) fn goes_with_removed(&self, db: Db<'_>) -> Result<bool, StoreError> {
        if !matches!(self.call, ItemCall::Move(_)) {
            return Ok(false);
        }
        db.exists(
            "SELECT 1 FROM calendars AS c JOIN accounts AS a ON a.id = c.account_id \
             WHERE c.id IN (?1, ?2) AND a.removal_pending = 1",
            params![self.calendar, self.other],
        )
    }

    fn some(
        db: Db<'_>,
        condition: &str,
        values: impl rusqlite::Params,
    ) -> Result<Vec<Self>, StoreError> {
        let sql = format!("{CHANGE} WHERE {condition} ORDER BY id");
        let rows = db.all(&sql, values, |row| Self::read(db, row))?;
        rows.into_iter().collect()
    }

    pub(crate) fn all(db: Db<'_>) -> Result<Vec<Self>, StoreError> {
        Self::some(db, "TRUE", [])
    }

    pub(crate) fn of(db: Db<'_>, id: i64) -> Result<Option<Self>, StoreError> {
        Ok(Self::some(db, "id = ?1", [id])?.pop())
    }

    pub(crate) fn of_event(db: Db<'_>, event: i64) -> Result<Vec<Self>, StoreError> {
        Self::some(db, "event_id = ?1", [event])
    }

    /// The changes to a contact itself.
    pub(crate) fn of_contact(db: Db<'_>, contact: i64) -> Result<Vec<Self>, StoreError> {
        Self::some(db, "contact_id = ?1", [contact])
    }

    /// The changes to a group itself.
    pub(crate) fn of_group(db: Db<'_>, group: i64) -> Result<Vec<Self>, StoreError> {
        Self::some(db, "group_id = ?1", [group])
    }

    /// Those to a contact, and those of groups that name it.
    pub(crate) fn naming_contact(db: Db<'_>, contact: i64) -> Result<Vec<Self>, StoreError> {
        Self::some(
            db,
            "(contact_id = ?1 OR id IN (SELECT change_id FROM item_change_links WHERE contact_id = ?1))",
            [contact],
        )
    }

    /// Those to a group, and new contacts that are to be in it.
    pub(crate) fn naming_group(db: Db<'_>, group: i64) -> Result<Vec<Self>, StoreError> {
        Self::some(
            db,
            "(group_id = ?1 OR id IN (SELECT change_id FROM item_change_links WHERE group_id = ?1))",
            [group],
        )
    }

    pub(crate) fn of_place(db: Db<'_>, place: i64) -> Result<Vec<Self>, StoreError> {
        Self::some(db, "place_id = ?1", [place])
    }

    pub(crate) fn maker(db: Db<'_>, event: i64) -> Result<Option<Self>, StoreError> {
        Ok(Self::some(db, "makes_id = ?1", [event])?.pop())
    }

    pub(crate) fn of_calendar(db: Db<'_>, calendar: i64) -> Result<Vec<Self>, StoreError> {
        Self::some(
            db,
            "(calendar_id = ?1 OR other_calendar_id = ?1)",
            [calendar],
        )
    }

    /// Writes another call in its place. **Only of one that was never asked.**
    pub(crate) fn set_call(&self, db: Db<'_>, call: &ItemCall) -> Result<(), StoreError> {
        let text = call
            .to_text()
            .ok_or_else(|| db.invalid("item_changes", "call"))?;
        db.run(
            "UPDATE item_changes SET call = ?2 WHERE id = ?1 AND began = 0",
            params![self.id, text],
        )?;
        Ok(())
    }
}

/// A calendar as it stands in its table; none for one that is only still to be deleted ([`super::list::leave`]).
pub(crate) struct CalendarRow {
    pub(crate) id: i64,
    pub(crate) account: AccountId,
    pub(crate) remote: String,
    pub(crate) record: CalendarRecord,
    /// The server counts out its series. It is Microsoft's, which also puts back what differs in a series when that takes place otherwise.
    pub(crate) is_counted_there: bool,
    /// Everything of a series is one file (`CalDAV`), so a meeting that differs is written with what is wished of its series.
    pub(crate) is_in_files: bool,
}

pub(crate) fn calendar(db: Db<'_>, id: i64) -> Result<Option<CalendarRow>, StoreError> {
    let found = db.first(
        "SELECT c.remote_id, c.record, a.access = 'graph', a.access = 'imap', c.account_id FROM calendars AS c \
         JOIN accounts AS a ON a.id = c.account_id WHERE c.id = ?1 AND substr(c.remote_id, 1, 1) <> char(1)",
        [id],
        |row| {
            Ok((
                row.get(0)?,
                row.get::<_, String>(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get::<_, String>(4)?,
            ))
        },
    )?;
    let Some((remote, record, is_counted_there, is_in_files, account)) = found else {
        return Ok(None);
    };
    let record =
        CalendarRecord::from_stored(&record).map_err(|_| db.invalid("calendars", "record"))?;
    Ok(Some(CalendarRow {
        id,
        account: account
            .parse()
            .map_err(|_| db.invalid("calendars", "account_id"))?,
        remote,
        record,
        is_counted_there,
        is_in_files,
    }))
}
