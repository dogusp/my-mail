//! A whole calendar of Google's: one reading of everything brings the series, the meetings that differ and those left out.

use std::collections::HashMap;

use my_mail_gmail::AccessTokens;
use my_mail_google::{CalendarId, EventChange, EventId, EventKind as Kind, EventRecord as Record};
use my_mail_ical::{CalendarTime, Class};
use my_mail_model::{EventField, RemoteId};

use super::moving::{lengths, other};
use super::{Google, calendar_id, event, reminder};
use crate::calendar::error::{CalendarError, Refusal};
use crate::calendar::moving::cut_texts;
use crate::calendar::saving::{Context, Part, SaveLoss, SavedEvents, Whole, write_all};
use crate::calendar::{aside, times};

/// A calendar that is being read.
#[derive(Debug)]
pub struct Reading<G> {
    client: Google<G>,
    at: CalendarId,
    is_over: bool,
}

/// An event of Google's as a file needs it; `None` when it makes no sense.
fn part(record: &Record, own: &jiff::tz::TimeZone) -> Option<Part> {
    let said = event(record, own)?;
    let mut losses: Vec<SaveLoss> = other(record)
        .into_iter()
        // A file has a word for that.
        .filter(|name| name != "visibility" || record.class != Class::Public)
        .map(SaveLoss::Detail)
        .collect();
    if cut_texts([lengths(record)]).contains(&EventField::Place) {
        losses.push(SaveLoss::Detail("location".to_owned()));
    }
    if record.online == my_mail_google::Online::Failed {
        losses.push(SaveLoss::Detail("conferenceData".to_owned()));
    }
    let mut links = Vec::new();
    for file in &record.files {
        match &file.url {
            Some(link) => links.push((file.name.clone(), link.clone())),
            None => losses.push(SaveLoss::File(file.name.clone())),
        }
    }
    let original = match &record.kind {
        Kind::Occurrence { original, .. } => Some(original.clone()),
        Kind::Single | Kind::Series => None,
    };
    Some(Part {
        event: said,
        title: record.title.clone(),
        place: record.place.clone(),
        start: record.start.clone(),
        end: record.end.clone(),
        original,
        created: record.created_at.and_then(times::from_model),
        modified: record.modified_at.and_then(times::from_model),
        priority: None,
        links,
        losses,
    })
}

/// What is said of single meetings of a series.
#[derive(Default)]
struct Apart {
    changed: Vec<Record>,
    off: Vec<CalendarTime>,
}

/// The events as they are written, and how many cannot be.
fn wholes(changes: Vec<EventChange>, own: &jiff::tz::TimeZone) -> (Vec<Whole>, usize) {
    let mut unreadable = 0;
    let mut apart: HashMap<EventId, Apart> = HashMap::new();
    let mut events = Vec::new();
    for change in changes {
        match change {
            EventChange::Upsert(record) => match &record.kind {
                Kind::Occurrence { series, .. } => {
                    let series = series.clone();
                    apart.entry(series).or_default().changed.push(*record);
                }
                Kind::Single | Kind::Series => events.push(record),
            },
            EventChange::LeftOut {
                series, original, ..
            } => apart.entry(series).or_default().off.push(original),
            EventChange::Unreadable { .. } => unreadable += 1,
            EventChange::Removed { .. } => {}
        }
    }
    let mut all = Vec::with_capacity(events.len());
    for record in events {
        let of = apart.remove(&record.id).unwrap_or_default();
        let Some(main) = part(&record, own) else {
            // With all that is said of its single meetings.
            unreadable += 1;
            continue;
        };
        let mut others = Vec::with_capacity(of.changed.len());
        for one in &of.changed {
            match part(one, own) {
                Some(one) => others.push(one),
                None => unreadable += 1,
            }
        }
        let lines = record.repeats.as_ref();
        let mut whole = Whole {
            main,
            lines: lines.map(|own| own.lines().to_vec()).unwrap_or_default(),
            changed: others,
            off: Vec::new(),
            unplaced: 0,
        };
        whole.call_off(of.off.iter().map(|at| times::key_at(at, own)));
        all.push(whole);
    }
    // The user is invited to these meetings only and not to the series, which nobody gave us.
    for one in apart.into_values().flat_map(|of| of.changed) {
        match part(&one, own) {
            Some(main) => all.push(Whole {
                main,
                lines: Vec::new(),
                changed: Vec::new(),
                off: Vec::new(),
                unplaced: 0,
            }),
            None => unreadable += 1,
        }
    }
    (all, unreadable)
}

impl<G> Google<G> {
    pub(in crate::calendar) fn read_whole(
        &self,
        calendar: &RemoteId,
    ) -> Result<Reading<G>, Refusal> {
        Ok(Reading {
            client: self.clone(),
            at: calendar_id(calendar)?,
            is_over: false,
        })
    }
}

impl<G: AccessTokens> Reading<G> {
    pub(in crate::calendar) async fn next(&mut self) -> Result<Option<SavedEvents>, CalendarError> {
        if self.is_over {
            return Ok(None);
        }
        let round = self.client.client.event_round(&self.at, None, None).await?;
        let own = self.client.own.clone();
        let saved = aside(move || {
            let usual: Vec<_> = round.reminders.iter().map(|one| reminder(*one)).collect();
            let (all, unreadable) = wholes(round.changes, &own);
            let context = Context {
                own: &own,
                usual: &usual,
                whose: None,
            };
            write_all(all, unreadable + round.unnamed, &context)
        })
        .await?;
        self.is_over = true;
        Ok(Some(saved))
    }
}
