//! A whole calendar of Microsoft's: its events page by page, what differs in each series, and a last look for those the pages missed.

use std::collections::HashSet;

use my_mail_graph::{
    AccessTokens, CalendarPlace, EventId, EventIdsPage, EventKind as Kind, EventRecord as Record,
    EventsPage, GraphError, Importance, NextLink,
};
use my_mail_ical::{Address, CalendarTime, Rule};
use my_mail_model::{EmailAddress, EventField, EventKind, RemoteId, RepeatOn, RepeatRule, Repeats};

use super::moving::{lengths, other};
use super::{Microsoft, event, place};
use crate::calendar::error::{CalendarError, Refusal};
use crate::calendar::moving::cut_texts;
use crate::calendar::saving::{Context, Part, SaveLoss, SavedEvents, Whole, original, write_all};
use crate::calendar::{aside, rules, times};

/// So often the ids are read again when there were new ones among them.
const LOOKS: usize = 3;

/// A calendar that is being read.
#[derive(Debug)]
pub struct Reading<M> {
    client: Microsoft<M>,
    place: CalendarPlace,
    whose: Option<Address>,
    seen: HashSet<EventId>,
    /// The links that were followed: a list that leads back into itself has no end.
    links: HashSet<String>,
    stage: Stage,
}

#[derive(Debug)]
enum Stage {
    /// The events are read, from this page on.
    Pages(Option<NextLink<EventsPage>>),
    /// The ids are, to find those that moved from one page to another meanwhile. How often that was done before, and whether there was a new
    /// one this time.
    Ids(Option<NextLink<EventIdsPage>>, usize, bool),
    Over,
}

/// How a series repeats, as lines of a file. Microsoft holds a meeting of the 31st on the last day of a shorter month, a file leaves
/// it out there unless it says so.
fn lines(rule: &RepeatRule, start: &CalendarTime, own: &jiff::tz::TimeZone) -> Option<String> {
    let mut made: Rule = rules::to_ical(rule, start, own).ok()?;
    if let RepeatOn::MonthDay(day @ 29..) | RepeatOn::YearDay(2, day @ 29) = rule.on {
        made.month_days = (28..=i8::try_from(day).ok()?).collect();
        made.positions = vec![-1];
    }
    Some(format!("RRULE:{made}"))
}

fn part(record: &Record, series: Option<&CalendarTime>, own: &jiff::tz::TimeZone) -> Option<Part> {
    let said = event(record, own)?;
    let (start, end) = times::calendar_times(&said.time).ok()?;
    let mut losses: Vec<SaveLoss> = other(record)
        .into_iter()
        // That is its priority.
        .filter(|name| name != "importance")
        .map(SaveLoss::Detail)
        .collect();
    if record.unread_places > 0 {
        losses.push(SaveLoss::Detail("locations".to_owned()));
    }
    if cut_texts([lengths(record)]).contains(&EventField::Place) {
        losses.push(SaveLoss::Detail("location".to_owned()));
    }
    let original = match (&said.kind, series) {
        (EventKind::Occurrence { key, .. }, Some(series)) => Some(original(*key, series, own)?),
        _ => None,
    };
    Some(Part {
        title: record.event.subject.clone(),
        place: record.event.location.clone(),
        start,
        end,
        original,
        created: record.created_at.and_then(times::from_model),
        modified: record.modified_at.and_then(times::from_model),
        // As Outlook writes and reads them.
        priority: match record.importance {
            Importance::Low => Some(9),
            Importance::High => Some(1),
            _ => None,
        },
        links: Vec::new(),
        losses,
        event: said,
    })
}

/// What could not be read of an event is known, and every other one is read all the same.
fn makes_no_sense(error: &CalendarError) -> bool {
    matches!(
        error,
        CalendarError::Graph(GraphError::UnexpectedResponse { .. }) | CalendarError::Refused(_)
    )
}

impl<M> Microsoft<M> {
    pub(in crate::calendar) fn read_whole(
        &self,
        calendar: &RemoteId,
        whose: Option<&EmailAddress>,
    ) -> Result<Reading<M>, Refusal> {
        let place = place(calendar)?;
        let whose = match &place {
            CalendarPlace::Colleague(address) => Some(address),
            _ => whose,
        };
        Ok(Reading {
            client: self.clone(),
            whose: whose.map(|whose| Address::mailbox(whose.as_str())),
            place,
            seen: HashSet::new(),
            links: HashSet::new(),
            stage: Stage::Pages(None),
        })
    }
}

impl<M: AccessTokens> Reading<M> {
    /// The event with what belongs to it. `None` when it is gone meanwhile.
    async fn whole(&self, record: &Record) -> Result<Option<Whole>, CalendarError> {
        let own = &self.client.own;
        let id = &record.event.id;
        let mut main = part(record, None, own).ok_or(Refusal::NotReadWhole)?;
        if record.has_attachments {
            let files = self
                .client
                .client
                .event_attachments(&self.place, id)
                .await?;
            let names = files.iter().map(|file| file.name.as_str().to_owned());
            main.losses.extend(names.map(SaveLoss::File));
        }
        let mut whole = Whole {
            main,
            lines: Vec::new(),
            changed: Vec::new(),
            off: Vec::new(),
            unplaced: 0,
        };
        if record.event.kind != Kind::Series {
            return Ok(Some(whole));
        }
        let start = whole.main.start.clone();
        whole.lines = match &whole.main.event.kind {
            EventKind::Series(Repeats::By(rule)) => lines(rule, &start, own).into_iter().collect(),
            EventKind::Series(Repeats::OwnWay(lines)) => lines.clone(),
            EventKind::Single | EventKind::Occurrence { .. } => Vec::new(),
        };
        if whole.lines.is_empty() {
            whole.main.losses.push(SaveLoss::Repeats);
        }
        let there = self
            .client
            .client
            .series_exceptions(&self.place, id)
            .await?;
        let Some(there) = there else {
            return Ok(None);
        };
        let days = there.cancelled.into_iter();
        let keys: Vec<_> = days
            .map(|day| {
                let day = times::from_graph_date(day)?;
                self.client.key_on(&whole.main.event, day)
            })
            .collect();
        whole.call_off(keys);
        for one in there.changed {
            // A list says nothing of the description.
            let listed = part(&one, Some(&start), own);
            let has_files = one.has_attachments;
            let id = one.event.id.clone();
            let Some(one) = self.client.whole(&self.place, one).await? else {
                // It was called off meanwhile.
                let key = match listed.map(|one| one.event.kind) {
                    Some(EventKind::Occurrence { key, .. }) => Some(key),
                    _ => None,
                };
                whole.call_off([key]);
                continue;
            };
            let mut one = part(&one, Some(&start), own).ok_or(Refusal::NotReadWhole)?;
            if has_files {
                let files = self
                    .client
                    .client
                    .event_attachments(&self.place, &id)
                    .await?;
                let names = files.iter().map(|file| file.name.as_str().to_owned());
                one.losses.extend(names.map(SaveLoss::File));
            }
            whole.changed.push(one);
        }
        Ok(Some(whole))
    }

    /// Those with these ids, each asked for by itself.
    async fn by_id(&self, id: &EventId) -> Result<Option<Record>, CalendarError> {
        let found = self.client.client.whole_event(&self.place, id).await?;
        // One time of a series comes with the series.
        Ok(found.filter(|one| matches!(one.event.kind, Kind::Single | Kind::Series)))
    }

    async fn collect(
        &self,
        records: Vec<Record>,
        ids: Vec<EventId>,
        mut unreadable: usize,
    ) -> Result<SavedEvents, CalendarError> {
        let mut all = Vec::new();
        let mut taken = HashSet::new();
        for record in records {
            if self.seen.contains(&record.event.id) || !taken.insert(record.event.id.clone()) {
                continue;
            }
            match self.whole(&record).await {
                Ok(whole) => all.extend(whole),
                Err(error) if makes_no_sense(&error) => unreadable += 1,
                Err(error) => return Err(error),
            }
        }
        for id in ids {
            if self.seen.contains(&id) || !taken.insert(id.clone()) {
                continue;
            }
            let asked = async {
                Ok(match self.by_id(&id).await? {
                    Some(record) => self.whole(&record).await?,
                    None => None,
                })
            };
            match asked.await {
                Ok(whole) => all.extend(whole),
                Err(error) if makes_no_sense(&error) => unreadable += 1,
                Err(error) => return Err(error),
            }
        }
        let (own, whose) = (self.client.own.clone(), self.whose.clone());
        aside(move || {
            let context = Context {
                own: &own,
                // Microsoft says of every event which reminder it has.
                usual: &[],
                whose: whose.as_ref(),
            };
            write_all(all, unreadable, &context)
        })
        .await
    }

    fn follow<T>(&mut self, next: Option<&NextLink<T>>) -> Result<(), CalendarError> {
        match next {
            Some(link) if !self.links.insert(link.as_str().to_owned()) => {
                Err(GraphError::EndlessRound.into())
            }
            _ => Ok(()),
        }
    }

    pub(in crate::calendar) async fn next(&mut self) -> Result<Option<SavedEvents>, CalendarError> {
        match &self.stage {
            Stage::Over => Ok(None),
            Stage::Pages(from) => {
                let client = &self.client.client;
                let page = client.every_event(&self.place, from.as_ref()).await?;
                let nameless = page.unreadable.iter().filter(|id| id.is_none()).count();
                let known = page.events.iter().map(|one| one.event.id.clone());
                let named = page.unreadable.into_iter().flatten();
                let ids: Vec<EventId> = named.collect();
                let seen: Vec<EventId> = known.chain(ids.iter().cloned()).collect();
                let saved = self.collect(page.events, ids, nameless).await?;
                self.follow(page.next.as_ref())?;
                self.seen.extend(seen);
                self.stage = match page.next {
                    Some(next) => Stage::Pages(Some(next)),
                    None => Stage::Ids(None, 0, false),
                };
                Ok(Some(saved))
            }
            Stage::Ids(from, looks, was_new) => {
                let (looks, was_new) = (*looks, *was_new);
                let client = &self.client.client;
                let page = client.every_event_id(&self.place, from.as_ref()).await?;
                let new = page.ids.iter().filter(|id| !self.seen.contains(id));
                let new: Vec<EventId> = new.cloned().collect();
                let saved = self.collect(Vec::new(), new.clone(), 0).await?;
                self.follow(page.next.as_ref())?;
                let is_new = was_new || !new.is_empty();
                self.seen.extend(new);
                self.stage = match page.next {
                    Some(next) => Stage::Ids(Some(next), looks, is_new),
                    None if is_new && looks + 1 < LOOKS => {
                        self.links.clear();
                        Stage::Ids(None, looks + 1, false)
                    }
                    None => Stage::Over,
                };
                Ok(Some(saved))
            }
        }
    }
}
