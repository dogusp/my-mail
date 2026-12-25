//! A colleague's calendar at Microsoft: with its events, or only with the times they are busy.
//!
//! Many companies share only busy times unless somebody chooses otherwise. Those are read with `getSchedule` and become a
//! calendar of blocks. Microsoft says nothing of what changed in them, so every round is a full one.

use my_mail_graph::{AccessTokens, CalendarPlace, GraphError};
use my_mail_model::{
    CalendarRecord, CalendarRights, Changeable, Clock, Description, EmailAddress, EventKind,
    EventNews, EventRecord, EventTime, LocalTime, Online, PlaceName, Privacy, Reminders,
    RemoteCalendar, RemoteId, StoredEvent, Subject, Timestamp,
};

use super::asking::time_span;
use super::{BUSY, Microsoft, calendar, colleague};
use crate::calendar::busy::{BusyTime, joined, pieces};
use crate::calendar::error::{CalendarError, Refusal};
use crate::calendar::shared::Opened;
use crate::calendar::{CalendarRound, Cursor, Span, remote_id};
use crate::error::ErrorKind;

const DAY: i64 = 86_400_000;

/// What the answer to somebody else's calendar comes to: `None` when Microsoft says no, whatever its words.
fn or_no<T>(answer: Result<T, GraphError>) -> Result<Option<T>, GraphError> {
    match answer {
        Err(error)
            if matches!(
                ErrorKind::from(error.kind()),
                ErrorKind::NotFound | ErrorKind::AccessDenied | ErrorKind::MailboxUnavailable
            ) =>
        {
            Ok(None)
        }
        answer => answer.map(Some),
    }
}

/// A block of a colleague's day. Only one of its kind is there for the same time, so the time names it.
fn block(time: &BusyTime) -> Option<EventRecord> {
    let id = format!("{}-{}", time.from.unix_millis(), time.until.unix_millis());
    let on_clock = |at: Timestamp| Some((LocalTime::in_utc(at)?, Clock::Utc));
    Some(EventRecord {
        id: remote_id(&id)?,
        version: None,
        uid: String::new(),
        kind: EventKind::Single,
        title: Subject::new(""),
        // There are no words to be read.
        description: Some(Description::Plain(String::new())),
        place: PlaceName::new(""),
        time: EventTime::Timed {
            start: on_clock(time.from)?,
            end: on_clock(time.until)?,
        },
        moments: Some((time.from, time.until)),
        zone_is_guessed: false,
        organizer: None,
        is_own: false,
        people: Vec::new(),
        unread_people: 0,
        answer: None,
        wants_answer: false,
        takes_proposals: false,
        show_as: time.show_as,
        privacy: Privacy::Normal,
        categories: Vec::new(),
        reminders: Reminders::Own(Vec::new()),
        online: Online::No,
        has_files: false,
        is_cancelled: false,
        is_tentative: false,
        changeable: Changeable::Nothing,
    })
}

/// One block for each time: where several are at once, the one that says most.
fn blocks(times: Vec<BusyTime>) -> Vec<BusyTime> {
    use my_mail_model::ShowAs;
    let weight = |time: &BusyTime| match time.show_as {
        ShowAs::Free => 0,
        ShowAs::Elsewhere => 1,
        ShowAs::Tentative => 2,
        ShowAs::Busy => 3,
        ShowAs::Away => 4,
    };
    let mut kept: Vec<BusyTime> = Vec::with_capacity(times.len());
    for time in times {
        match kept
            .iter_mut()
            .find(|one| (one.from, one.until) == (time.from, time.until))
        {
            Some(one) if weight(&time) > weight(one) => *one = time,
            Some(_) => {}
            None => kept.push(time),
        }
    }
    kept
}

impl<M: AccessTokens> Microsoft<M> {
    pub(in crate::calendar) async fn open(
        &self,
        who: &EmailAddress,
    ) -> Result<Opened, CalendarError> {
        if !self.abilities().colleagues_calendars {
            return Err(Refusal::NotOffered.into());
        }
        let place = CalendarPlace::Colleague(who.clone());
        let now = Timestamp::now();
        let day = Span {
            from: now,
            until: Timestamp::from_unix_millis(now.unix_millis().saturating_add(DAY)),
        };
        if let Some(said) = or_no(self.client.calendar(&place).await)?.flatten() {
            // That there is a calendar does not mean that its events can be read.
            let events = self.client.events_in(&place, time_span(day)?).await;
            if or_no(events)?.is_some() {
                let id = colleague(who).ok_or(Refusal::Invalid("no address of a colleague"))?;
                let record =
                    calendar(&said).ok_or(Refusal::Invalid("a calendar that cannot be stored"))?;
                let owner = said.owner.as_ref().map(|owner| owner.name.trim());
                return Ok(Opened::Calendar(Box::new(theirs(record, id, owner, who))));
            }
        }
        let busy = self.busy(std::slice::from_ref(who), day).await?;
        if busy.into_iter().flatten().next().is_none() {
            return Ok(Opened::No);
        }
        let id = remote_id(&format!("{BUSY}{who}"));
        Ok(Opened::OnlyBusy(Box::new(CalendarRecord {
            calendar: RemoteCalendar {
                id: id.ok_or(Refusal::Invalid("no address of a colleague"))?,
                version: None,
                name: who.to_string(),
                colour: None,
                is_main: false,
                is_own: false,
                rights: CalendarRights {
                    see_details: false,
                    see_private: false,
                    add: false,
                    change: false,
                    delete: false,
                    rename: false,
                    remove: false,
                },
            },
            keeps_colour: false,
            usual_reminders: Vec::new(),
            makes_links: None,
        })))
    }

    /// Everything there is of a calendar of blocks.
    pub(super) async fn busy_round(
        &self,
        who: &str,
        span: Span,
    ) -> Result<CalendarRound, CalendarError> {
        let who: EmailAddress = who
            .parse()
            .map_err(|_| Refusal::Invalid("no calendar of Microsoft's"))?;
        let pieces = pieces(span)?;
        let mut all = Vec::new();
        for piece in &pieces {
            let busy = self.busy(std::slice::from_ref(&who), *piece).await?;
            let times = busy.into_iter().next().flatten();
            all.extend(times.ok_or(Refusal::NotShared)?);
        }
        let times = blocks(joined(all, span, &pieces));
        let news: Vec<_> = times
            .iter()
            .filter_map(block)
            .map(|event| {
                EventNews::Event(Box::new(StoredEvent {
                    event,
                    kept: None,
                    kept_with: None,
                }))
            })
            .collect();
        Ok(CalendarRound {
            unnamed: times.len() - news.len(),
            news,
            cursor: Cursor::write(&"busy times")?,
            is_full: true,
            begins: true,
            has_more: false,
            stuck: Vec::new(),
        })
    }
}

/// A colleague's calendar as it stands among the user's: with their name, as every main one is called "Calendar", and never
/// the main one here.
fn theirs(
    record: CalendarRecord,
    id: RemoteId,
    owner: Option<&str>,
    who: &EmailAddress,
) -> CalendarRecord {
    CalendarRecord {
        calendar: RemoteCalendar {
            id,
            name: owner
                .filter(|name| !name.is_empty())
                .map_or_else(|| who.to_string(), str::to_owned),
            is_main: false,
            is_own: false,
            rights: CalendarRights {
                rename: false,
                remove: false,
                ..record.calendar.rights
            },
            ..record.calendar
        },
        keeps_colour: false,
        ..record
    }
}
