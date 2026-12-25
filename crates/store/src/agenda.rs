//! The coming days of each account's calendar, as they were read last, for the agenda and the
//! next-meeting card without a connection (milestone D1).
//!
//! A reading replaces the one before it in one transaction, so what is kept is always one whole
//! answer of the server with the span it covers and the time it was read ([`KeptAgenda`]). How a
//! series repeats is asked for separately and kept beside it ([`Store::keep_series`]) for as long
//! as a meeting of the series is in the agenda.

use std::fmt;

use my_mail_model::{AccountId, ClaimedAddress, Day, DisplayName, Mailbox, ServerId, Timestamp};
use rusqlite::{Row, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use crate::db::Db;
use crate::{Store, StoreError, folders};

/// When something in the calendar is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CalendarTime {
    /// From one moment to another, never backwards.
    Timed {
        /// Its start.
        start: Timestamp,
        /// Its end.
        end: Timestamp,
    },
    /// On whole days, the same dates in every time zone.
    AllDay {
        /// The first day.
        first: Day,
        /// The day after the last.
        until: Day,
    },
}

/// Somebody's answer to a meeting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CalendarAnswer {
    /// None yet, or none that is known.
    #[default]
    None,
    /// It is their own meeting.
    Organiser,
    /// Accepted.
    Accepted,
    /// Said maybe.
    Tentative,
    /// Declined.
    Declined,
}

impl CalendarAnswer {
    const ALL: [Self; 5] = [
        Self::None,
        Self::Organiser,
        Self::Accepted,
        Self::Tentative,
        Self::Declined,
    ];

    fn column(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Organiser => 1,
            Self::Accepted => 2,
            Self::Tentative => 3,
            Self::Declined => 4,
        }
    }

    fn from_column(value: u8) -> Option<Self> {
        Self::ALL.get(usize::from(value)).copied()
    }
}

/// Somebody invited to a meeting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarPerson {
    /// Who.
    pub mailbox: Mailbox,
    /// Their answer, as far as this calendar knows it.
    pub answer: CalendarAnswer,
    /// Whether the meeting goes on without them.
    pub optional: bool,
}

/// What is true or not of something in the calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
pub struct CalendarFacts {
    /// It was cancelled.
    pub cancelled: bool,
    /// It takes the user's time: it is not shown as free.
    pub busy: bool,
    /// The user marked it as private.
    pub private: bool,
    /// It is one meeting of a series.
    pub repeats: bool,
}

/// Something in the calendar. Its words come from whoever sent the invitation, already cleaned for
/// one line; `Debug` shows none of them.
#[derive(Clone, PartialEq, Eq)]
pub struct CalendarEntry {
    /// The server's id of it.
    pub server_id: ServerId,
    /// The server's id of its series.
    pub series: Option<ServerId>,
    /// Its id in everybody's calendar (`iCalUId`).
    pub uid: Option<String>,
    /// The title; may be empty.
    pub title: String,
    /// When it is.
    pub time: CalendarTime,
    /// Where it is, in the organiser's words; may be empty.
    pub location: String,
    /// The address to join it online, checked by whoever keeps it.
    pub join_link: Option<String>,
    /// The event in Outlook on the web.
    pub web_link: Option<String>,
    /// The first words of its description; may be empty.
    pub preview: String,
    /// Who organises it.
    pub organiser: Option<Mailbox>,
    /// Who is invited.
    pub people: Vec<CalendarPerson>,
    /// The user's answer.
    pub answer: CalendarAnswer,
    /// The rest.
    pub facts: CalendarFacts,
}

impl fmt::Debug for CalendarEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CalendarEntry")
            .field("server_id", &self.server_id)
            .field("time", &self.time)
            .field("answer", &self.answer)
            .field("facts", &self.facts)
            .field("people", &self.people.len())
            .finish_non_exhaustive()
    }
}

/// What an account's calendar had in a span of time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptAgenda {
    /// The account.
    pub account: AccountId,
    /// The start of the span that was read.
    pub from: Timestamp,
    /// The end of the span that was read.
    pub until: Timestamp,
    /// When it was read.
    pub read_at: Timestamp,
    /// Everything in it, the earliest first as the server's times say.
    pub entries: Vec<CalendarEntry>,
}

/// How a series repeats, as it was kept.
#[derive(Clone, PartialEq, Eq)]
pub struct KeptSeries {
    /// What the caller wrote with [`Store::keep_series`]; `None` when the server did not tell.
    pub pattern: Option<String>,
    /// When it was read.
    pub read_at: Timestamp,
}

impl fmt::Debug for KeptSeries {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeptSeries")
            .field("known", &self.pattern.is_some())
            .field("read_at", &self.read_at)
            .finish()
    }
}

/// Somebody, as a column holds them: name, address, answer, optional.
#[derive(Serialize, Deserialize)]
struct Person(String, String, u8, bool);

impl Person {
    fn of(mailbox: &Mailbox, answer: CalendarAnswer, optional: bool) -> Self {
        Self(
            mailbox.name.as_str().to_owned(),
            mailbox.address.as_str().to_owned(),
            answer.column(),
            optional,
        )
    }

    fn mailbox(&self) -> Mailbox {
        Mailbox {
            name: DisplayName::new(&self.0),
            address: ClaimedAddress::new(&self.1),
        }
    }
}

const COLUMNS: &str = "account_id, server_id, series_id, uid, title, all_day, starts, ends, \
location, join_link, web_link, preview, organiser, people, answer, cancelled, busy, private, \
repeats";

/// A row with its account, or `None` when it holds what my-mail never writes.
fn read(row: &Row<'_>) -> rusqlite::Result<Option<(AccountId, CalendarEntry)>> {
    let (starts, ends): (i64, i64) = (row.get(6)?, row.get(7)?);
    let time = if row.get::<_, bool>(5)? {
        match (Day::from_epoch_days(starts), Day::from_epoch_days(ends)) {
            (Some(first), Some(until)) => CalendarTime::AllDay { first, until },
            _ => return Ok(None),
        }
    } else {
        CalendarTime::Timed {
            start: Timestamp::from_unix_millis(starts),
            end: Timestamp::from_unix_millis(ends),
        }
    };
    let organiser = row
        .get::<_, Option<String>>(12)?
        .map(|text| serde_json::from_str::<Person>(&text))
        .transpose();
    let people = serde_json::from_str::<Vec<Person>>(&row.get::<_, String>(13)?);
    let series = row
        .get::<_, Option<String>>(2)?
        .map(|id| id.parse())
        .transpose();
    let (Ok(account), Ok(server_id), Ok(series), Ok(organiser), Ok(people), Some(answer)) = (
        row.get::<_, String>(0)?.parse(),
        row.get::<_, String>(1)?.parse(),
        series,
        organiser,
        people,
        CalendarAnswer::from_column(row.get(14)?),
    ) else {
        return Ok(None);
    };
    let people = people
        .iter()
        .map(|person| {
            Some(CalendarPerson {
                mailbox: person.mailbox(),
                answer: CalendarAnswer::from_column(person.2)?,
                optional: person.3,
            })
        })
        .collect::<Option<Vec<_>>>();
    let Some(people) = people else {
        return Ok(None);
    };
    let entry = CalendarEntry {
        server_id,
        series,
        uid: row.get(3)?,
        title: row.get(4)?,
        time,
        location: row.get(8)?,
        join_link: row.get(9)?,
        web_link: row.get(10)?,
        preview: row.get(11)?,
        organiser: organiser.map(|person| person.mailbox()),
        people,
        answer,
        facts: CalendarFacts {
            cancelled: row.get(15)?,
            busy: row.get(16)?,
            private: row.get(17)?,
            repeats: row.get(18)?,
        },
    };
    Ok(Some((account, entry)))
}

fn write(db: Db<'_>, account: &str, entry: &CalendarEntry) -> Result<(), StoreError> {
    let (all_day, starts, ends) = match entry.time {
        CalendarTime::Timed { start, end } => (false, start.unix_millis(), end.unix_millis()),
        CalendarTime::AllDay { first, until } => (
            true,
            i64::from(first.epoch_days()),
            i64::from(until.epoch_days()),
        ),
    };
    let people: Vec<Person> = entry
        .people
        .iter()
        .map(|person| Person::of(&person.mailbox, person.answer, person.optional))
        .collect();
    let organiser = entry
        .organiser
        .as_ref()
        .map(|mailbox| Person::of(mailbox, CalendarAnswer::Organiser, false));
    // Text, numbers and booleans can always be written as JSON.
    let people = serde_json::to_string(&people).unwrap_or_else(|_| "[]".to_owned());
    let organiser = organiser.and_then(|person| serde_json::to_string(&person).ok());
    db.run(
        &format!(
            "INSERT OR REPLACE INTO agenda_events ({COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, \
             ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)"
        ),
        params![
            account,
            entry.server_id.as_str(),
            entry.series.as_ref().map(ServerId::as_str),
            entry.uid,
            entry.title,
            all_day,
            starts,
            ends,
            entry.location,
            entry.join_link,
            entry.web_link,
            entry.preview,
            organiser,
            people,
            entry.answer.column(),
            entry.facts.cancelled,
            entry.facts.busy,
            entry.facts.private,
            entry.facts.repeats,
        ],
    )?;
    Ok(())
}

impl Store {
    /// What is kept of every account's calendar.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn agendas(&self) -> Result<Vec<KeptAgenda>, StoreError> {
        self.call(|connection, path| {
            let transaction = connection
                .transaction()
                .map_err(|error| StoreError::from_sqlite(path, error))?;
            let db = Db::new(&transaction, path);
            let time = |row: &Row<'_>, column| -> rusqlite::Result<Timestamp> {
                Ok(Timestamp::from_unix_millis(row.get(column)?))
            };
            let mut kept = db
                .all(
                    "SELECT account_id, starts, ends, read_at FROM agendas ORDER BY account_id",
                    [],
                    |row| {
                        let account = row.get::<_, String>(0)?.parse().ok();
                        Ok(account.zip(Some((time(row, 1)?, time(row, 2)?, time(row, 3)?))))
                    },
                )?
                .into_iter()
                .map(|row| {
                    let (account, (from, until, read_at)) = row?;
                    Some(KeptAgenda {
                        account,
                        from,
                        until,
                        read_at,
                        entries: Vec::new(),
                    })
                })
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| db.invalid("agendas", "account_id"))?;
            let entries = db.all(
                &format!(
                    "SELECT {COLUMNS} FROM agenda_events \
                     ORDER BY account_id, all_day DESC, starts, ends, server_id"
                ),
                [],
                read,
            )?;
            for entry in entries {
                let (account, entry) =
                    entry.ok_or_else(|| db.invalid("agenda_events", "server_id"))?;
                if let Some(agenda) = kept.iter_mut().find(|kept| kept.account == account) {
                    agenda.entries.push(entry);
                }
            }
            Ok(kept)
        })
        .await
    }

    /// Keeps what was read of an account's calendar, in place of what was kept before, and
    /// forgets how series repeat that are no longer in it.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] when there is no such account, and the write errors of
    /// [`Store::add_account`].
    pub async fn keep_agenda(&self, agenda: KeptAgenda) -> Result<(), StoreError> {
        self.call(move |connection, path| {
            let sqlite = |error| StoreError::from_sqlite(path, error);
            let transaction = connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(sqlite)?;
            folders::require_account(&transaction, path, agenda.account)?;
            let db = Db::new(&transaction, path);
            let account = agenda.account.to_string();
            if crate::calendars::has_taken_over(db, &account)? {
                // A reading that was on its way when the calendar itself was read through.
                return Ok(());
            }
            // Its events go with it.
            db.run("DELETE FROM agendas WHERE account_id = ?1", [&account])?;
            db.run(
                "INSERT INTO agendas (account_id, starts, ends, read_at) VALUES (?1, ?2, ?3, ?4)",
                params![
                    account,
                    agenda.from.unix_millis(),
                    agenda.until.unix_millis(),
                    agenda.read_at.unix_millis()
                ],
            )?;
            for entry in &agenda.entries {
                write(db, &account, entry)?;
            }
            db.run(
                "DELETE FROM agenda_series WHERE account_id = ?1 AND server_id NOT IN \
                 (SELECT series_id FROM agenda_events \
                  WHERE account_id = ?1 AND series_id IS NOT NULL)",
                [&account],
            )?;
            transaction.commit().map_err(sqlite)
        })
        .await
    }

    /// Forgets what is kept of an account's calendar: it has none any more, or may not read it.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn forget_agenda(&self, account: AccountId) -> Result<(), StoreError> {
        self.call(move |connection, path| {
            let account = account.to_string();
            let db = Db::new(connection, path);
            for table in ["agendas", "agenda_series"] {
                db.run(
                    &format!("DELETE FROM {table} WHERE account_id = ?1"),
                    [&account],
                )?;
            }
            Ok(())
        })
        .await
    }

    /// How a series repeats, if it was kept.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn series(
        &self,
        account: AccountId,
        series: ServerId,
    ) -> Result<Option<KeptSeries>, StoreError> {
        self.call(move |connection, path| {
            Db::new(connection, path).first(
                "SELECT pattern, read_at FROM agenda_series \
                 WHERE account_id = ?1 AND server_id = ?2",
                [account.to_string().as_str(), series.as_str()],
                |row| {
                    Ok(KeptSeries {
                        pattern: row.get(0)?,
                        read_at: Timestamp::from_unix_millis(row.get(1)?),
                    })
                },
            )
        })
        .await
    }

    /// Keeps how a series repeats, until no meeting of it is in the account's agenda any more.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] when there is no such account, and the write errors of
    /// [`Store::add_account`].
    pub async fn keep_series(
        &self,
        account: AccountId,
        series: ServerId,
        kept: KeptSeries,
    ) -> Result<(), StoreError> {
        self.call(move |connection, path| {
            folders::require_account(connection, path, account)?;
            Db::new(connection, path).run(
                "INSERT OR REPLACE INTO agenda_series (account_id, server_id, pattern, read_at) \
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    account.to_string(),
                    series.as_str(),
                    kept.pattern,
                    kept.read_at.unix_millis()
                ],
            )?;
            Ok(())
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use my_mail_model::{AppRegistration, IdentityKey, NewAccount};
    use proptest::prelude::*;

    use super::*;

    fn at(millis: i64) -> Timestamp {
        Timestamp::from_unix_millis(millis)
    }

    fn person(name: &str) -> Mailbox {
        Mailbox {
            name: DisplayName::new(name),
            address: ClaimedAddress::new("person@example.com"),
        }
    }

    fn entry(id: &str, start: i64) -> CalendarEntry {
        CalendarEntry {
            server_id: id.parse().unwrap(),
            series: None,
            uid: None,
            title: "Stand-up".to_owned(),
            time: CalendarTime::Timed {
                start: at(start),
                end: at(start + 10),
            },
            location: String::new(),
            join_link: None,
            web_link: None,
            preview: String::new(),
            organiser: None,
            people: Vec::new(),
            answer: CalendarAnswer::None,
            facts: CalendarFacts::default(),
        }
    }

    fn full(id: &str) -> CalendarEntry {
        CalendarEntry {
            series: Some("series".parse().unwrap()),
            uid: Some("uid".to_owned()),
            time: CalendarTime::AllDay {
                first: Day::new(2026, 12, 22).unwrap(),
                until: Day::new(2026, 12, 24).unwrap(),
            },
            location: "Room 4".to_owned(),
            join_link: Some("https://teams.microsoft.com/l/x".to_owned()),
            web_link: Some("https://outlook.office.com/x".to_owned()),
            preview: "What moved".to_owned(),
            organiser: Some(person("Mara")),
            people: CalendarAnswer::ALL
                .into_iter()
                .map(|answer| CalendarPerson {
                    mailbox: person("Lena"),
                    answer,
                    optional: answer == CalendarAnswer::Tentative,
                })
                .collect(),
            answer: CalendarAnswer::Accepted,
            facts: CalendarFacts {
                cancelled: true,
                busy: true,
                private: true,
                repeats: true,
            },
            ..entry(id, 0)
        }
    }

    async fn store(accounts: u8) -> (tempfile::TempDir, Store, Vec<AccountId>) {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).await.unwrap();
        let mut ids = Vec::new();
        for n in 1..=accounts {
            let guid = |tail: u8| format!("00000000-0000-4000-8000-0000000000{tail:02x}");
            let new = NewAccount::microsoft(
                IdentityKey {
                    tenant_id: guid(0xaa).parse().unwrap(),
                    object_id: guid(n).parse().unwrap(),
                },
                "me@example.com".parse().unwrap(),
                DisplayName::new("Test Person"),
                AppRegistration::MyMail,
            );
            ids.push(store.add_account(new).await.unwrap().id);
        }
        ids.sort_unstable();
        (directory, store, ids)
    }

    fn agenda(account: AccountId, entries: Vec<CalendarEntry>) -> KeptAgenda {
        KeptAgenda {
            account,
            from: at(1),
            until: at(2),
            read_at: at(3),
            entries,
        }
    }

    fn series(pattern: Option<&str>) -> KeptSeries {
        KeptSeries {
            pattern: pattern.map(str::to_owned),
            read_at: at(5),
        }
    }

    #[tokio::test]
    async fn a_reading_replaces_the_one_before_and_no_other_account_s() {
        let (_directory, store, ids) = store(2).await;
        assert_eq!(store.agendas().await.unwrap(), []);
        let mine = agenda(ids[0], vec![full("a"), entry("b", 5), entry("c", 6)]);
        let other = agenda(ids[1], vec![entry("b", 1)]);
        store.keep_agenda(mine.clone()).await.unwrap();
        store.keep_agenda(other.clone()).await.unwrap();
        assert_eq!(store.agendas().await.unwrap(), [mine, other.clone()]);
        let empty = agenda(ids[0], Vec::new());
        store.keep_agenda(empty.clone()).await.unwrap();
        assert_eq!(store.agendas().await.unwrap(), [empty, other.clone()]);
        for _ in 0..2 {
            store.forget_agenda(ids[0]).await.unwrap();
            assert_eq!(store.agendas().await.unwrap(), std::slice::from_ref(&other));
        }
    }

    #[tokio::test]
    async fn a_series_is_known_while_a_meeting_of_it_is() {
        let (_directory, store, ids) = store(1).await;
        let id = || "series".parse::<ServerId>().unwrap();
        let known = || store.series(ids[0], id());
        assert_eq!(known().await.unwrap(), None);
        store
            .keep_agenda(agenda(ids[0], vec![full("a")]))
            .await
            .unwrap();
        for pattern in [None, Some("weekly")] {
            let kept = series(pattern);
            store.keep_series(ids[0], id(), kept.clone()).await.unwrap();
            assert_eq!(known().await.unwrap(), Some(kept));
        }
        store
            .keep_agenda(agenda(ids[0], vec![full("b")]))
            .await
            .unwrap();
        assert!(known().await.unwrap().is_some());
        store
            .keep_agenda(agenda(ids[0], vec![entry("c", 1)]))
            .await
            .unwrap();
        assert_eq!(known().await.unwrap(), None);
    }

    #[tokio::test]
    async fn an_account_that_is_gone_keeps_nothing() {
        let (_directory, store, ids) = store(1).await;
        store
            .keep_agenda(agenda(ids[0], vec![full("a")]))
            .await
            .unwrap();
        store.remove_account(ids[0]).await.unwrap();
        assert_eq!(store.agendas().await.unwrap(), []);
        let refused = store.keep_agenda(agenda(ids[0], Vec::new())).await;
        assert!(matches!(refused, Err(StoreError::NotFound { .. })));
        let refused = store
            .keep_series(ids[0], "s".parse().unwrap(), series(None))
            .await;
        assert!(matches!(refused, Err(StoreError::NotFound { .. })));
    }

    #[tokio::test]
    async fn a_row_my_mail_never_wrote_is_an_error() {
        let (_directory, store, ids) = store(1).await;
        for change in [
            "people = 'x'",
            "people = '[[\"a\",\"b\",9,false]]'",
            "organiser = '[]'",
            "answer = 4, server_id = 'ö'",
            "all_day = 1, ends = 99999999999",
        ] {
            store
                .keep_agenda(agenda(ids[0], vec![entry("a", 1)]))
                .await
                .unwrap();
            store
                .call(move |connection, _| {
                    connection
                        .execute(&format!("UPDATE agenda_events SET {change}"), [])
                        .unwrap();
                    Ok(())
                })
                .await
                .unwrap();
            let read = store.agendas().await;
            assert!(
                matches!(read, Err(StoreError::InvalidRow { .. })),
                "{change}: {read:?}"
            );
        }
    }

    #[test]
    fn debug_shows_no_words() {
        let shown = format!("{:?} {:?}", full("a"), series(Some("secret")));
        for word in [
            "Stand-up",
            "Room 4",
            "Mara",
            "Lena",
            "example.com",
            "secret",
        ] {
            assert!(!shown.contains(word), "{shown}");
        }
    }

    proptest! {
        #[test]
        fn an_answer_is_read_as_it_was_written(column in any::<u8>()) {
            let read = CalendarAnswer::from_column(column);
            prop_assert_eq!(read.is_some(), column < 5);
            if let Some(answer) = read {
                prop_assert_eq!(answer.column(), column);
            }
        }
    }
}
