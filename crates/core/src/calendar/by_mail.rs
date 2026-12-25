//! What the calendars of an account have of a meeting that a mail is about (`docs/ARCHITECTURE.md` §9.8). It is for the card of the mail,
//! which judges the mail against it; nothing here changes anything.
//!
//! **"Not on this computer yet" is never "not there".** As long as a calendar was not read whole its server is asked for the meeting, and
//! where that gets no answer nobody can say. Google puts a meeting there by itself, and before my-mail reads it: there the server is asked
//! also when everything was read ([`Served`]).

use jiff::tz::TimeZone;
use my_mail_ical::Series;
use my_mail_model::{
    AccountId, Day, EventId, EventKind, EventNews, EventRecord, EventSeen, EventTime, ItemVersion,
    Kept, OccurrenceKey, OccurrenceTime, RemoteId, Timestamp,
};
use my_mail_provider::calendar::{google_meeting, meeting_of};
use my_mail_store::{OpenEvent, Store, StoreError, ViewRow, ViewSpan, Waits};

use super::clients::CalendarClients;
use super::days::Wall;
use super::drag::overlapping;
use super::pane;
use super::view::Meaning;
use crate::mail::Mailbox;
use crate::reading::BusyTime;

/// What there is of a meeting.
pub(crate) enum Looked {
    /// The account has no calendar, or none its owner can change.
    NoCalendar,
    /// Nobody can say yet, or which of several is meant.
    Unsure,
    /// It is in none of them. The calendar an invitation goes into once it is answered; `None` where the server puts them there itself.
    NotThere(Option<RemoteId>),
    /// This is it.
    There(Box<There>),
}

/// A meeting of a calendar.
pub(crate) struct There {
    /// Its number here: of a series the whole.
    pub(crate) event: EventId,
    /// The calendar, as its server calls it.
    pub(crate) calendar: RemoteId,
    /// The event as it is shown.
    pub(crate) record: EventRecord,
    /// What goes with a change of it.
    pub(crate) kept: Option<Kept>,
    /// The meeting for judging a mail against it.
    pub(crate) series: Series,
    /// The server judges such mails itself; `None` for a calendar of files.
    pub(crate) served: Option<Served>,
}

/// A meeting where the server judges the mails about it with its own copy of them, as at Google. The user's answer goes through it.
#[derive(Clone)]
pub(crate) struct Served {
    /// The events the meeting was read from, each with its version.
    versions: Vec<(RemoteId, Option<ItemVersion>)>,
    /// Days that were asked for and that the calendar doesn't have.
    gone: Vec<OccurrenceKey>,
    /// What was asked for, as a change of it names it, with what goes with that: all of it, or each of the days that are there.
    pub(crate) parts: Vec<(EventSeen, Option<Kept>)>,
    /// Somebody else invites the user to all that was asked for, and one answer is enough: the server takes it.
    pub(crate) is_invited: bool,
}

impl There {
    /// The first day it is on, where the user is.
    pub(crate) fn day(&self) -> Day {
        match (&self.record.time, self.record.moments) {
            (EventTime::AllDay { first, .. }, _) => *first,
            (EventTime::Timed { .. }, Some((start, _))) => {
                Wall::new(TimeZone::system()).day_of(start)
            }
            (EventTime::Timed { start, .. }, None) => start.0.day(),
        }
    }
}

/// What this computer can say.
pub(crate) enum Here {
    Looked(Looked),
    /// Nothing: the server has to be asked.
    Ask(ToAsk),
}

/// Some calendars were not read whole, and the meeting is in none of what is here.
pub(crate) struct ToAsk {
    calendars: Vec<RemoteId>,
    /// See [`Looked::NotThere`].
    pub(crate) place: Option<RemoteId>,
}

/// Looks for the meeting `uid` in the calendars of `account`, as far as they are on this computer. `days` are those of a series the mail
/// is about, if it isn't about all of it.
pub(crate) async fn look(
    store: &Store,
    account: AccountId,
    (uid, days): (&str, &[OccurrenceKey]),
) -> Result<Here, StoreError> {
    let mut own = store.calendars().await?;
    own.retain(|one| one.account == account && !one.is_opened && !one.is_going);
    let has_any = !own.is_empty();
    own.retain(|one| one.record.calendar.rights.change);
    // In files the mail is judged here; elsewhere the server does it with its own copy of the mail.
    let has_files = store.dav_servers(account).await?.calendars.is_some();
    if own.is_empty() {
        let is_to_come = !has_any && store.capabilities(account).await?.calendar;
        return Ok(Here::Looked(if is_to_come {
            Looked::Unsure
        } else {
            Looked::NoCalendar
        }));
    }
    let found = store.events_of_uid(account, uid.to_owned()).await?;
    let place = || {
        let id = pane::for_new_events(&own, &[account], None).filter(|_| has_files)?;
        let calendar = own.iter().find(|one| one.id == id)?;
        Some(calendar.record.calendar.id.clone())
    };
    let nowhere = || {
        // A server that puts them there itself may have done so a moment ago.
        if found.is_all && has_files {
            return Here::Looked(Looked::NotThere(place()));
        }
        Here::Ask(ToAsk {
            calendars: own
                .iter()
                .map(|one| one.record.calendar.id.clone())
                .collect(),
            place: place(),
        })
    };
    let [one] = &found.found[..] else {
        return Ok(if found.found.is_empty() {
            nowhere()
        } else {
            Here::Looked(Looked::Unsure)
        });
    };
    let calendar = own.iter().find(|own| own.id == one.calendar);
    let open = whole(store, one.event).await?;
    let (Some(calendar), Some(open)) = (calendar, open) else {
        return Ok(Here::Looked(Looked::Unsure));
    };
    if open.kept.is_none() && open.waits != Waits::Nothing {
        // It is on its way from this computer: the server has nothing of it yet.
        return Ok(nowhere());
    }
    let read = if has_files {
        let series = open.kept.as_ref().and_then(meeting_of);
        series.map(|series| (series, None))
    } else {
        let served = served(store, &open, days).await?;
        served.map(|(series, served)| (series, Some(served)))
    };
    let Some((series, served)) = read else {
        // It was not read whole, or can't be.
        return Ok(Here::Looked(Looked::Unsure));
    };
    Ok(Here::Looked(Looked::There(Box::new(There {
        event: open.id,
        calendar: calendar.record.calendar.id.clone(),
        record: open.event,
        kept: open.kept,
        series,
        served,
    }))))
}

/// The event, or its series where the server only says occurrences.
async fn whole(store: &Store, event: EventId) -> Result<Option<OpenEvent>, StoreError> {
    let open = store.open_event(event, None).await?;
    match open.as_ref().and_then(|open| open.series) {
        Some(series) => store.open_event(series, None).await,
        None => Ok(open),
    }
}

/// Asks the server of `account` for the meeting.
pub(crate) async fn ask<M: Mailbox>(
    clients: &CalendarClients<M>,
    (account, mailbox): (AccountId, &M),
    uid: &str,
    asked: ToAsk,
) -> Looked {
    let client = match clients.make(account, mailbox).await {
        Ok(client) => client,
        Err(error) => {
            tracing::debug!(%error, "nobody can be asked for a meeting");
            return Looked::Unsure;
        }
    };
    for calendar in &asked.calendars {
        match client.find(calendar, uid).await {
            Ok(found) if found.is_empty() => {}
            // It is there, and will be here soon.
            Ok(_) => return Looked::Unsure,
            Err(error) => {
                tracing::debug!(%error, "a calendar could not be asked for a meeting");
                return Looked::Unsure;
            }
        }
    }
    Looked::NotThere(asked.place)
}

/// The meeting as Google has it, with the `days` that are asked for as they are. `None` when it can't be read.
async fn served(
    store: &Store,
    open: &OpenEvent,
    days: &[OccurrenceKey],
) -> Result<Option<(Series, Served)>, StoreError> {
    let Some(kept) = open.kept.clone() else {
        return Ok(None);
    };
    let version = |event: &EventRecord| (event.id.clone(), event.version.clone());
    let is_invited = |event: &EventRecord| !event.is_own && event.answer.is_some();
    let seen = |event: &EventRecord, occurrence| EventSeen {
        id: event.id.clone(),
        occurrence,
    };
    let mut served = Served {
        versions: vec![version(&open.event)],
        gone: Vec::new(),
        parts: Vec::new(),
        is_invited: is_invited(&open.event) && days.len() < 2,
    };
    // One day alone is all there is of a series the user isn't invited to: it is an event of its own.
    let is_series = matches!(open.event.kind, EventKind::Series(_));
    let days = if is_series { days } else { &[] };
    if days.is_empty() {
        let whole = (seen(&open.event, None), Some(kept.clone()));
        served.parts.push(whole);
    }
    let mut all = vec![kept];
    for day in days {
        let one = store.open_event(open.id, Some(*day)).await?;
        let Some(one) = one.filter(|one| one.is_there) else {
            served.gone.push(*day);
            served.is_invited = false;
            continue;
        };
        // One that is as its series says has nothing of its own.
        if one.id != open.id {
            served.versions.push(version(&one.event));
            all.extend(one.kept.clone());
        }
        served.is_invited &= is_invited(&one.event);
        let part = (seen(&one.event, Some(*day)), one.kept);
        served.parts.push(part);
    }
    let (zone, gone) = (TimeZone::system(), served.gone.clone());
    let read = tokio::task::spawn_blocking(move || {
        let mut series = google_meeting(&all)?;
        for day in gone {
            series.leave_out(day.to_string().parse().ok()?, &zone);
        }
        Some(series)
    });
    let read = read.await.unwrap_or_else(|error| {
        tracing::error!(%error, "a meeting could not be read");
        None
    });
    Ok(read.map(|series| (series, served)))
}

/// Whether the server has the meeting now just as it was read here; `false` also when it doesn't say so.
pub(crate) async fn is_as_there<M: Mailbox>(
    clients: &CalendarClients<M>,
    (account, mailbox): (AccountId, &M),
    uid: &str,
    (calendar, served): (&RemoteId, &Served),
) -> bool {
    let client = match clients.make(account, mailbox).await {
        Ok(client) => client,
        Err(error) => {
            tracing::debug!(%error, "nobody can be asked for a meeting");
            return false;
        }
    };
    match client.find(calendar, uid).await {
        Ok(found) => is_same(&found, served),
        Err(error) => {
            tracing::debug!(%error, "a calendar could not be asked for a meeting");
            false
        }
    }
}

/// Whether all that was read here is there in the same version, and the days that were asked for are there or not as they were here.
fn is_same(found: &[EventNews], served: &Served) -> bool {
    let is_there = |(id, version): &(RemoteId, Option<ItemVersion>)| {
        found.iter().any(|news| {
            matches!(news, EventNews::Event(stored) if stored.event.id == *id && stored.event.version == *version)
        })
    };
    let is_known = |id: &RemoteId| served.versions.iter().any(|(known, _)| known == id);
    let is_there_here = |day: OccurrenceKey| {
        served
            .parts
            .iter()
            .any(|(seen, _)| seen.occurrence == Some(day))
    };
    let is_otherwise = |news: &EventNews| match news {
        EventNews::Event(stored) => {
            let day = stored.event.key();
            let is_asked = day.is_some_and(|day| is_there_here(day) || served.gone.contains(&day));
            is_asked && !is_known(&stored.event.id)
        }
        EventNews::LeftOut { key, .. } => is_there_here(*key),
        EventNews::Replaced(_) | EventNews::Removed(_) | EventNews::Unreadable(_) => false,
    };
    served.versions.iter().all(is_there) && !found.iter().any(is_otherwise)
}

/// Something at the time of a meeting.
pub(crate) struct Beside {
    pub(crate) title: String,
    pub(crate) from: Timestamp,
    pub(crate) until: Timestamp,
    pub(crate) is_tentative: bool,
}

impl From<Beside> for BusyTime {
    fn from(one: Beside) -> Self {
        Self {
            title: one.title,
            start: one.from,
            end: one.until,
            all_day: false,
            tentative: one.is_tentative,
        }
    }
}

/// What else takes the user's time then, by the calendars that are shown, of every account; `but` is the meeting itself. `None` when a
/// calendar was not read for these days, or there is none: then nothing is said.
pub(crate) async fn beside(
    store: &Store,
    (from, until): (Timestamp, Timestamp),
    but: Option<EventId>,
) -> Result<Option<Vec<Beside>>, StoreError> {
    if store.calendars().await?.iter().all(|one| one.is_hidden) {
        return Ok(None);
    }
    let wall = Wall::new(TimeZone::system());
    let until = until.max(Timestamp::from_unix_millis(
        from.unix_millis().saturating_add(1),
    ));
    let view = store.calendar_view(ViewSpan {
        from,
        until,
        first: wall.day_of(from),
        end: wall.day_of(until).plus(1),
    });
    let view = view.await?;
    if !view.not_here.is_empty() || !view.from_agenda.is_empty() || view.is_cut_off {
        return Ok(None);
    }
    let mut own = Vec::from_iter(but);
    if let Some(but) = but {
        // One that differs from its series has a row of its own.
        for row in view.rows.iter().filter(|row| row.key.is_some()) {
            let open = store.open_event(row.event, row.key).await?;
            if open.is_some_and(|open| open.series == Some(but)) {
                own.push(row.event);
            }
        }
    }
    let others: Vec<&ViewRow> = view
        .rows
        .iter()
        .filter(|row| !own.contains(&row.event) && meaning(row).takes_time())
        .collect();
    let times = others.iter().map(|row| row.time).enumerate();
    let there = overlapping(OccurrenceTime::Timed(from, until), times);
    Ok(Some(
        there
            .into_iter()
            .filter_map(|place| {
                let row = others.get(place)?;
                let OccurrenceTime::Timed(from, until) = row.time else {
                    return None;
                };
                Some(Beside {
                    title: row.title.as_str().to_owned(),
                    from,
                    until,
                    is_tentative: meaning(row) == Meaning::Maybe,
                })
            })
            .collect(),
    ))
}

const fn meaning(row: &ViewRow) -> Meaning {
    Meaning::of(
        row.show_as,
        row.answer,
        row.signs.is_tentative,
        row.signs.is_cancelled,
    )
}

#[cfg(test)]
mod tests {
    use my_mail_model::{EventDraft, EventWish, StoredEvent};

    use super::*;

    fn day(number: i32) -> Day {
        Day::EPOCH.plus(number)
    }

    fn event(id: &str, version: &str, key: Option<OccurrenceKey>) -> EventNews {
        let draft = EventDraft {
            time: EventTime::AllDay {
                first: day(1),
                until: day(2),
            },
            says: EventWish::default(),
        };
        let mut event = EventRecord::of_draft(id.parse().unwrap(), &draft, &[]);
        event.version = Some(version.parse().unwrap());
        if let Some(key) = key {
            event.kind = EventKind::Occurrence {
                series: "series".parse().unwrap(),
                key,
                differs: true,
            };
        }
        EventNews::Event(Box::new(StoredEvent {
            event,
            kept: None,
            kept_with: None,
        }))
    }

    fn served(versions: &[(&str, &str)]) -> Served {
        let versions = versions
            .iter()
            .map(|(id, version)| (id.parse().unwrap(), Some(version.parse().unwrap())));
        Served {
            versions: versions.collect(),
            gone: Vec::new(),
            parts: Vec::new(),
            is_invited: true,
        }
    }

    #[test]
    fn only_the_same_version_of_everything_is_the_same() {
        let here = served(&[("series", "1")]);
        assert!(is_same(&[event("series", "1", None)], &here));
        assert!(!is_same(&[event("series", "2", None)], &here));
        assert!(!is_same(&[], &here));
        let gone = EventNews::Removed("series".parse().unwrap());
        assert!(!is_same(&[gone], &here));
        let both = served(&[("series", "1"), ("one", "4")]);
        assert!(!is_same(&[event("series", "1", None)], &both));
    }

    #[test]
    fn the_day_that_was_asked_for_counts_and_no_other() {
        let (first, second) = (OccurrenceKey::Day(day(1)), OccurrenceKey::Day(day(2)));
        let mut here = served(&[("series", "1")]);
        let part = EventSeen {
            id: "series".parse().unwrap(),
            occurrence: Some(first),
        };
        here.parts = vec![(part, None)];
        let with = |more: EventNews| [event("series", "1", None), more];
        // It differs there by now, or was called off.
        assert!(!is_same(&with(event("one", "1", Some(first))), &here));
        let left_out = |key| EventNews::LeftOut {
            series: "series".parse().unwrap(),
            key,
        };
        assert!(!is_same(&with(left_out(first)), &here));
        assert!(is_same(&with(event("two", "1", Some(second))), &here));
        assert!(is_same(&with(left_out(second)), &here));
        // It was called off here, and is back there.
        here.parts.clear();
        here.gone = vec![first];
        assert!(!is_same(&with(event("one", "1", Some(first))), &here));
        assert!(is_same(&with(left_out(first)), &here));
    }
}
