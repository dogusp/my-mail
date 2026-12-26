//! Google's calendars: a series comes with its rule and with what is different about single meetings, and my-mail counts it
//! out. Whether people get a mail is the user's choice.
//!
//! - One meeting of a series has an id of its own that nobody stored unless it differs; it is looked for then.
//! - Google has no categories, no answer that proposes another time, no words with a cancellation, and only busy and free.
//! - What was lost on the way Google's client finds out by itself, with the version and the id of a new event.

mod asking;
mod cut;
mod invited;
mod managing;
mod moving;
mod saving;

use jiff::tz::TimeZone;
use my_mail_gmail::AccessTokens;
use my_mail_google::{
    CalendarClient, CalendarId, ChangeOutcome, Cursor as Token, EventChange, EventChanges, EventId,
    EventKind as Kind, EventRecord as Record, ReminderMethod, Settled, Tell,
};
use my_mail_ical::CalendarTime;
use my_mail_model::{
    Answer, CalendarAbilities, CalendarHabits, CalendarRecord, CalendarRights, Changeable,
    CountedBy, Description, EventCall, EventDraft, EventField, EventKind, EventNews, EventOutcome,
    EventRecord, EventSaved, EventSeen, EventWish, EventWork, Invitations, Kept, MeetingService,
    OccurrenceKey, Online, PlaceName, Reminder, ReminderAt, Reminders, RemoteCalendar, RemoteId,
    Repeats, Reply, Rgb, ShortMonths, ShowAs, StoredEvent, Subject, Telling, Timestamp, Told,
};
use serde::{Deserialize, Serialize};

use super::error::{CalendarError, Refusal};
use super::{
    Attempt, CalendarList, CalendarRound, Cursor, Span, aside, check_rule, remote_id, rules, times,
    words,
};
use crate::error::ErrorKind;

pub use invited::google_meeting;
pub(super) use saving::Reading;

pub(super) const HABITS: CalendarHabits = CalendarHabits {
    counted_by: CountedBy::Us,
    short_months: ShortMonths::None,
    series_change_resets: false,
    rich_text: true,
    moves_files: false,
};
const DAY: i64 = 86_400_000;

/// The calendars of a Google account.
#[derive(Debug)]
pub struct Google<G> {
    client: CalendarClient<G>,
    can: my_mail_google::CalendarAbilities,
    pub(super) own: TimeZone,
}

impl<G> Clone for Google<G> {
    fn clone(&self) -> Self {
        Self {
            client: self.client.clone(),
            can: self.can,
            own: self.own.clone(),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Mark {
    Google { token: String, since: Timestamp },
}

fn calendar_id(calendar: &RemoteId) -> Result<CalendarId, Refusal> {
    CalendarId::new(calendar.as_str()).ok_or(Refusal::Invalid("no calendar of Google's"))
}

const fn tell(telling: Telling) -> Tell {
    if telling.is_wanted() {
        Tell::Everybody
    } else {
        Tell::Nobody
    }
}

const fn told(is_told: bool) -> Told {
    if is_told {
        Told::ByServer {
            not_reached: Vec::new(),
        }
    } else {
        Told::Nobody
    }
}

/// Who heard of a deletion that this try found done: by an earlier try of it, or by somebody who told people or did not.
const fn told_before(is_wanted: bool, attempt: Attempt) -> Told {
    match attempt {
        Attempt::Again if is_wanted => Told::Unknown,
        Attempt::First | Attempt::Again => Told::Nobody,
    }
}

fn stored(record: &Record, own: &TimeZone) -> Option<StoredEvent> {
    Some(StoredEvent {
        event: event(record, own)?,
        kept: Some(Kept::new(record.to_stored())),
        kept_with: None,
    })
}

/// What a round says, and how much of it cannot be named here.
fn read(changes: &[EventChange], own: &TimeZone) -> (Vec<EventNews>, usize) {
    let mut unnamed = 0;
    let mut news = Vec::with_capacity(changes.len());
    for change in changes {
        let one = match change {
            EventChange::Upsert(record) => stored(record, own)
                .map(|stored| EventNews::Event(Box::new(stored)))
                .or_else(|| remote_id(record.id.as_str()).map(EventNews::Unreadable)),
            EventChange::Unreadable { id } => remote_id(id.as_str()).map(EventNews::Unreadable),
            EventChange::Removed { id } => {
                news.extend(remote_id(id.as_str()).map(EventNews::Removed));
                continue;
            }
            EventChange::LeftOut {
                id,
                series,
                original,
            } => {
                // It may have differed before, under this id.
                news.extend(remote_id(id.as_str()).map(EventNews::Removed));
                remote_id(series.as_str())
                    .zip(times::key_at(original, own))
                    .map(|(series, key)| EventNews::LeftOut { series, key })
            }
        };
        match one {
            Some(one) => news.push(one),
            None => unnamed += 1,
        }
    }
    (news, unnamed)
}

impl<G> Google<G> {
    pub(super) const fn new(
        client: CalendarClient<G>,
        can: my_mail_google::CalendarAbilities,
        own: TimeZone,
    ) -> Self {
        Self { client, can, own }
    }

    pub(super) const fn reads_working_hours(&self) -> bool {
        self.can.working_hours
    }

    pub(super) const fn client(&self) -> &CalendarClient<G> {
        &self.client
    }

    pub(super) fn abilities(&self) -> CalendarAbilities {
        CalendarAbilities {
            invitations: Invitations::ByServer,
            telling_is_a_choice: self.can.telling_is_a_choice,
            free_busy: self.can.free_busy,
            // One that somebody shares comes into the list by itself.
            colleagues_calendars: false,
            cancel_message: self.can.cancel_message,
            propose_time: self.can.propose_time,
            categories: self.can.categories,
            private: self.can.private,
            shared_reminders: self.can.shared_reminders,
            reminders: Some(self.can.reminders),
            files: self.can.files,
            new_calendars: true,
            show_as: self
                .can
                .show_as
                .iter()
                .map(|word| words::show_as(*word))
                .collect(),
        }
    }

    fn news(&self, record: &Record) -> Vec<EventNews> {
        let stored = stored(record, &self.own);
        stored
            .map(|stored| EventNews::Event(Box::new(stored)))
            .into_iter()
            .collect()
    }

    fn done(&self, record: &Record, told: Told, is_as_wished: bool) -> EventOutcome {
        EventOutcome::Done(EventSaved {
            news: self.news(record),
            told,
            is_as_wished,
        })
    }

    fn key_of(&self, record: &Record) -> Option<OccurrenceKey> {
        match &record.kind {
            Kind::Occurrence { original, .. } => times::key_at(original, &self.own),
            Kind::Single | Kind::Series => None,
        }
    }

    /// Something that was deleted.
    fn gone(&self, record: &Record) -> Vec<EventNews> {
        let id = remote_id(record.id.as_str()).map(EventNews::Removed);
        let left_out = match &record.kind {
            Kind::Occurrence { series, .. } => remote_id(series.as_str())
                .zip(self.key_of(record))
                .map(|(series, key)| EventNews::LeftOut { series, key }),
            Kind::Single | Kind::Series => None,
        };
        id.into_iter().chain(left_out).collect()
    }
}

impl<G: AccessTokens> Google<G> {
    pub(super) async fn calendars(&self) -> Result<CalendarList, CalendarError> {
        let found = self.client.calendars().await?;
        let calendars: Vec<_> = found.all.iter().filter_map(calendar).collect();
        Ok(CalendarList {
            unreadable: found.unreadable + found.all.len() - calendars.len(),
            calendars,
        })
    }

    pub(super) async fn round(
        &self,
        calendar: &RemoteId,
        cursor: Option<&Cursor>,
        span: Span,
    ) -> Result<CalendarRound, CalendarError> {
        let id = calendar_id(calendar)?;
        let known = cursor.and_then(Cursor::read).and_then(|mark| {
            let Mark::Google { token, since } = mark;
            Some((Token::new(&token)?, since)).filter(|(_, since)| *since <= span.from)
        });
        let start = self.client.event_round(&id, None, Some(span.from));
        let (round, since) = match known {
            None => (start.await?, span.from),
            Some((token, since)) => match self.client.event_round(&id, Some(&token), None).await {
                Err(error) if ErrorKind::from(error.kind()) == ErrorKind::CursorExpired => {
                    (start.await?, span.from)
                }
                round => (round?, since),
            },
        };
        let own = self.own.clone();
        let changes = round.changes;
        let (news, unnamed) = aside(move || read(&changes, &own)).await?;
        Ok(CalendarRound {
            news,
            cursor: Cursor::write(&Mark::Google {
                token: round.cursor.as_str().to_owned(),
                since,
            })?,
            is_full: round.is_full,
            begins: round.is_full,
            unnamed: unnamed + round.unnamed,
            has_more: false,
            stuck: Vec::new(),
        })
    }

    pub(super) async fn has_events(&self, calendar: &RemoteId) -> Result<bool, CalendarError> {
        Ok(self.client.has_events(&calendar_id(calendar)?).await?)
    }

    pub(super) async fn write(
        &self,
        call: &EventCall,
        from: Option<&Kept>,
        attempt: Attempt,
    ) -> Result<EventOutcome, CalendarError> {
        let at = calendar_id(&call.calendar)?;
        if let EventWork::Create { key, draft } = &call.work {
            let id = EventId::new(&key.id()).ok_or(Refusal::Invalid("no key of a new event"))?;
            return self.create(&at, draft, &id, call.telling, attempt).await;
        }
        let from = from.ok_or(Refusal::Kept)?;
        match &call.work {
            EventWork::Cut { seen, wish, key } => {
                let what = (seen, &**wish, key);
                // It takes many calls; the others need not carry them.
                return Box::pin(self.cut(&at, from, what, call.telling, attempt)).await;
            }
            EventWork::End { seen } => {
                // It takes many calls; the others need not carry them.
                return Box::pin(self.end_series(&at, from, seen, call.telling, attempt)).await;
            }
            _ => {}
        }
        let (Some(seen), Some(known)) = (call.work.seen(), Record::from_stored(from.as_str()))
        else {
            return Err(Refusal::Kept.into());
        };
        let Some(record) = self.meant(&at, known.clone(), seen).await? else {
            return self.not_there(&at, &known, seen, call, attempt).await;
        };
        if known.id != record.id
            && self.is_apart(&known, &record)
            && !self.has_it(&at, &record, &call.work).await?
        {
            return Ok(EventOutcome::ChangedElsewhere(self.news(&record)));
        }
        match &call.work {
            EventWork::Create { .. }
            | EventWork::Cut { .. }
            | EventWork::End { .. }
            | EventWork::Take { .. } => Err(Refusal::Kept.into()),
            EventWork::Change { wish, .. } => self.change(&at, &record, wish, call.telling).await,
            EventWork::Answer { reply, .. } => self.answer(&at, &record, reply, call.telling).await,
            EventWork::Delete { note, .. } => {
                self.delete(&at, &record, note, call.telling, attempt).await
            }
        }
    }

    /// Whether a meeting is another one than the user saw, who saw what its series says.
    fn is_apart(&self, series: &Record, one: &Record) -> bool {
        let says = event(series, &self.own).zip(event(one, &self.own));
        says.is_none_or(|(series, one)| super::cut::is_apart(&series, &one))
    }

    /// Whether a meeting is as it is wished already, or nothing is wished but what is the user's own: then nobody else's change
    /// is in the way.
    async fn has_it(
        &self,
        calendar: &CalendarId,
        one: &Record,
        work: &EventWork,
    ) -> Result<bool, CalendarError> {
        let EventWork::Change { wish, .. } = work else {
            return Ok(false);
        };
        let start = match &wish.time {
            Some(time) => times::calendar_times(time)?.0,
            None => one.start.clone(),
        };
        let changes = self.changes(calendar, wish, &start, Some(one)).await?;
        Ok(changes.is_own() || changes.are_in(one))
    }

    /// What a call about one meeting comes to when the series has none by that name: it was called off, or the series is another
    /// one than the user saw.
    async fn not_there(
        &self,
        calendar: &CalendarId,
        known: &Record,
        seen: &EventSeen,
        call: &EventCall,
        attempt: Attempt,
    ) -> Result<EventOutcome, CalendarError> {
        let key = seen.occurrence.ok_or(Refusal::Kept)?;
        let zone = known.start.zone().unwrap_or("UTC");
        let news = match self.client.event(calendar, &known.id, zone).await? {
            None => EventNews::Removed(seen.id.clone()),
            Some(now) => {
                let exceptions = self.client.series_exceptions(calendar, &now).await?;
                let mut off = exceptions.left_out.iter();
                let is_off = off.any(|time| times::key_at(time, &self.own) == Some(key));
                if !is_off && known.differs_from(&now) {
                    return Ok(EventOutcome::ChangedElsewhere(self.news(&now)));
                }
                let series = seen.id.clone();
                EventNews::LeftOut { series, key }
            }
        };
        if !matches!(call.work, EventWork::Delete { .. }) {
            return Ok(EventOutcome::Gone);
        }
        let is_told = call.telling.is_wanted() && known.has_people();
        Ok(EventOutcome::Done(EventSaved {
            news: vec![news],
            told: told_before(is_told, attempt),
            is_as_wished: true,
        }))
    }

    /// The event a call is about: the one that was kept, or one meeting of that series, which is looked for. `None` when the
    /// series has none like it.
    async fn meant(
        &self,
        calendar: &CalendarId,
        record: Record,
        seen: &EventSeen,
    ) -> Result<Option<Record>, CalendarError> {
        if record.id.as_str() != seen.id.as_str() {
            return Err(Refusal::Kept.into());
        }
        let Some(key) = seen.occurrence else {
            return Ok(Some(record));
        };
        if record.kind != Kind::Series {
            return if self.key_of(&record) == Some(key) {
                Ok(Some(record))
            } else {
                Err(Refusal::Kept.into())
            };
        }
        let day = match key {
            OccurrenceKey::Day(day) => day,
            OccurrenceKey::Utc(at) | OccurrenceKey::Floating(at) => at.day(),
        };
        let midnight = i64::from(day.epoch_days()) * DAY;
        let around = |days: i64| Timestamp::from_unix_millis(midnight + days * DAY);
        let is_it = |one: &Record| {
            matches!(&one.kind, Kind::Occurrence { series, .. } if *series == record.id)
                && self.key_of(one) == Some(key)
        };
        let near = self.client.events_in(calendar, around(-1), around(2));
        let near = near.await?;
        if let Some(one) = near.events.into_iter().find(|one| is_it(one)) {
            return Ok(Some(one));
        }
        // It was moved somewhere else.
        let exceptions = self.client.series_exceptions(calendar, &record).await?;
        let one = exceptions.changed.into_iter().find(|one| is_it(one));
        if one.is_none() && (near.unreadable > 0 || exceptions.unreadable > 0) {
            // It can be one of those: that it is not there is not known.
            return Err(Refusal::NotReadWhole.into());
        }
        Ok(one)
    }

    async fn create(
        &self,
        calendar: &CalendarId,
        draft: &EventDraft,
        id: &EventId,
        telling: Telling,
        attempt: Attempt,
    ) -> Result<EventOutcome, CalendarError> {
        let (start, end) = times::calendar_times(&draft.time)?;
        if let Some(Some(rule)) = &draft.says.repeats {
            check_rule(Some(rule), &draft.time)?;
        }
        let changes = self.changes(calendar, &draft.says, &start, None).await?;
        let zone = start.zone().unwrap_or("UTC").to_owned();
        let mut new =
            my_mail_google::EventDraft::new(changes.title.clone().unwrap_or_default(), start, end);
        new.description = changes.description.clone().unwrap_or_default();
        new.place = changes.place.clone().unwrap_or_default();
        new.repeats = changes
            .rule
            .as_ref()
            .and_then(Option::as_ref)
            .map(my_mail_google::Repeats::by);
        new.people = changes.people.clone().unwrap_or_default();
        new.show_as = changes.show_as.unwrap_or(new.show_as);
        new.class = changes.class.unwrap_or(new.class);
        new.reminders = changes.reminders.clone().unwrap_or(new.reminders);
        new.online = changes.online.unwrap_or(false);
        let is_told = telling.is_wanted() && !new.people.is_empty();
        if attempt == Attempt::Again {
            match self.client.settle_new_event(calendar, id, &zone).await? {
                Settled::Done(record) => {
                    let is_as_wished = changes.are_in(&record);
                    return Ok(self.done(&record, told(is_told), is_as_wished));
                }
                Settled::Gone => return Ok(EventOutcome::Gone),
                Settled::NotDone => {}
            }
        }
        let made = self.client.create_event(calendar, &new, id, tell(telling));
        match made.await {
            Ok(record) => {
                let is_as_wished = changes.are_in(&record);
                Ok(self.done(&record, told(is_told), is_as_wished))
            }
            // It was made and deleted since.
            Err(error) if ErrorKind::from(error.kind()) == ErrorKind::AlreadyExists => {
                Ok(EventOutcome::Gone)
            }
            Err(error) => Err(error.into()),
        }
    }

    async fn change(
        &self,
        calendar: &CalendarId,
        known: &Record,
        wish: &EventWish,
        telling: Telling,
    ) -> Result<EventOutcome, CalendarError> {
        let start = match &wish.time {
            Some(time) => times::calendar_times(time)?.0,
            None => known.start.clone(),
        };
        if let Some(Some(rule)) = &wish.repeats {
            let time = match &wish.time {
                Some(time) => time.clone(),
                None => {
                    times::event_time(&known.start, &known.end, None, &self.own)
                        .ok_or(Refusal::Kept)?
                        .0
                }
            };
            check_rule(Some(rule), &time)?;
        }
        let changes = self.changes(calendar, wish, &start, Some(known)).await?;
        if !changes.is_own() && !known.can_be_changed() {
            return Err(Refusal::NotYours.into());
        }
        if changes.people.is_some() && known.people_are_cut {
            return Err(Refusal::NotReadWhole.into());
        }
        let has_people =
            known.has_people() || changes.people.as_ref().is_some_and(|all| !all.is_empty());
        let is_told = telling.is_wanted() && has_people && !changes.is_own();
        let tell = if is_told {
            Tell::Everybody
        } else {
            Tell::Nobody
        };
        let made = self.client.change_event(calendar, known, &changes, tell);
        Ok(match made.await? {
            ChangeOutcome::Changed(now) => {
                let is_as_wished = changes.are_in(&now);
                self.done(&now, told(is_told), is_as_wished)
            }
            ChangeOutcome::ChangedElsewhere(now) => EventOutcome::ChangedElsewhere(self.news(&now)),
            ChangeOutcome::Gone => EventOutcome::Gone,
        })
    }

    async fn answer(
        &self,
        calendar: &CalendarId,
        known: &Record,
        reply: &Reply,
        telling: Telling,
    ) -> Result<EventOutcome, CalendarError> {
        if known.is_own() || known.answer.is_none() {
            return Err(Refusal::NotInvited.into());
        }
        if reply.proposes.is_some() {
            return Err(Refusal::Unsupported(EventField::Proposal).into());
        }
        if !reply.note.trim().is_empty() && !telling.is_wanted() {
            return Err(Refusal::WouldTell.into());
        }
        let answer = words::to_answer(reply.answer);
        let note = reply.note.trim();
        let given = self
            .client
            .answer_event(calendar, known, answer, note, tell(telling));
        Ok(match given.await? {
            ChangeOutcome::Changed(now) => {
                let is_there = now.answer == Some(answer);
                self.done(&now, told(telling.is_wanted()), is_there)
            }
            ChangeOutcome::ChangedElsewhere(now) => EventOutcome::ChangedElsewhere(self.news(&now)),
            ChangeOutcome::Gone => EventOutcome::Gone,
        })
    }

    async fn delete(
        &self,
        calendar: &CalendarId,
        known: &Record,
        note: &str,
        telling: Telling,
        attempt: Attempt,
    ) -> Result<EventOutcome, CalendarError> {
        if !note.trim().is_empty() && known.has_people() {
            return Err(Refusal::Unsupported(EventField::Note).into());
        }
        let is_told = telling.is_wanted() && known.has_people();
        let zone = known.start.zone().unwrap_or("UTC");
        if is_told
            && self
                .client
                .event(calendar, &known.id, zone)
                .await?
                .is_none()
        {
            return Ok(EventOutcome::Done(EventSaved {
                news: self.gone(known),
                told: told_before(is_told, attempt),
                is_as_wished: true,
            }));
        }
        let deleted = self.client.delete_event(calendar, known, tell(telling));
        Ok(match deleted.await? {
            ChangeOutcome::Gone => EventOutcome::Done(EventSaved {
                news: self.gone(known),
                told: told(is_told),
                is_as_wished: true,
            }),
            // There is no other success than that it is gone.
            ChangeOutcome::Changed(now) | ChangeOutcome::ChangedElsewhere(now) => {
                EventOutcome::ChangedElsewhere(self.news(&now))
            }
        })
    }

    /// A wish in Google's words, for an event that begins at `start`. Without `known` it is a new one.
    async fn changes(
        &self,
        calendar: &CalendarId,
        wish: &EventWish,
        start: &CalendarTime,
        known: Option<&Record>,
    ) -> Result<EventChanges, CalendarError> {
        let unsupported = |field| Err(Refusal::Unsupported(field).into());
        if wish.categories.as_ref().is_some_and(|all| !all.is_empty()) {
            return unsupported(EventField::Categories);
        }
        if !matches!(wish.show_as, None | Some(ShowAs::Busy | ShowAs::Free)) {
            return unsupported(EventField::ShowAs);
        }
        // Google would make the whole series private.
        let is_occurrence =
            known.is_some_and(|known| matches!(known.kind, Kind::Occurrence { .. }));
        if wish.privacy.is_some() && is_occurrence {
            return unsupported(EventField::Privacy);
        }
        let own_reminders = known.map(|known| &known.reminders);
        let needs_usual =
            wish.reminder.is_some() && own_reminders.is_none_or(|reminders| reminders.are_usual);
        let needs_meet = wish.online == Some(true)
            && known.is_none_or(|known| known.online == my_mail_google::Online::No);
        let about = if needs_usual || needs_meet {
            self.client.calendar(calendar).await?
        } else {
            None
        };
        if needs_meet && !about.as_ref().is_some_and(|about| about.has_meet) {
            return unsupported(EventField::Online);
        }
        let reminders = wish.reminder.map(|minutes| {
            let there: Vec<Reminder> = match own_reminders {
                Some(reminders) if !reminders.are_usual => &reminders.own,
                _ => about.as_ref().map_or(&[][..], |about| &about.reminders),
            }
            .iter()
            .map(|one| reminder(*one))
            .collect();
            my_mail_google::Reminders {
                are_usual: false,
                own: words::with_reminder(&there, minutes)
                    .into_iter()
                    .filter_map(to_reminder)
                    .collect(),
            }
        });
        let rule = match &wish.repeats {
            None => None,
            Some(None) => known
                .is_some_and(|known| known.kind == Kind::Series)
                .then_some(None),
            Some(Some(rule)) => Some(Some(rules::to_ical(rule, start, &self.own)?)),
        };
        Ok(EventChanges {
            title: wish.title.clone(),
            description: wish.description.as_ref().map(to_description),
            place: wish.place.clone(),
            time: wish.time.as_ref().map(times::calendar_times).transpose()?,
            rule,
            people: wish
                .people
                .as_ref()
                .map(|all| all.iter().map(words::attendee).collect()),
            show_as: wish.show_as.map(words::to_show_as),
            class: wish.privacy.map(words::to_class),
            reminders,
            online: wish.online,
            guests: None,
        })
    }
}

/// Google keeps one text and shows it as HTML.
fn to_description(words: &Description) -> String {
    match words {
        Description::Html(html) => html.clone(),
        Description::Plain(text) if text.contains(['<', '&']) => text
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;"),
        Description::Plain(text) => text.clone(),
    }
}

/// And in it a new line is one, as in plain text.
fn description(text: &str) -> Description {
    if words::is_html(text) {
        Description::Html(text.replace("\r\n", "\n").replace('\n', "<br>"))
    } else {
        Description::Plain(text.to_owned())
    }
}

fn reminder(one: my_mail_google::Reminder) -> Reminder {
    Reminder {
        at: ReminderAt::BeforeStart(i32::try_from(one.minutes).unwrap_or(i32::MAX)),
        by_mail: one.method == ReminderMethod::Email,
    }
}

fn to_reminder(one: Reminder) -> Option<my_mail_google::Reminder> {
    let ReminderAt::BeforeStart(minutes) = one.at else {
        return None;
    };
    Some(my_mail_google::Reminder {
        method: if one.by_mail {
            ReminderMethod::Email
        } else {
            ReminderMethod::Popup
        },
        minutes: u32::try_from(minutes).ok()?,
    })
}

fn calendar(said: &my_mail_google::Calendar) -> Option<CalendarRecord> {
    let rights = said.rights();
    Some(CalendarRecord {
        calendar: RemoteCalendar {
            id: remote_id(said.id.as_str())?,
            version: None,
            name: said.name.clone(),
            colour: said.colour.map(|colour| {
                let [_, red, green, blue] = colour.ground.to_be_bytes();
                Rgb([red, green, blue])
            }),
            is_main: said.is_primary,
            // Whoever may only write in it, or was given it to read, has it from somebody else.
            is_own: said.is_primary || rights.can_rename,
            rights: CalendarRights {
                see_details: rights.can_see_details,
                see_private: rights.can_see_private,
                add: rights.can_change,
                change: rights.can_change,
                delete: rights.can_change,
                rename: rights.can_rename,
                remove: rights.can_delete,
            },
        },
        keeps_colour: true,
        usual_reminders: said.reminders.iter().map(|one| reminder(*one)).collect(),
        makes_links: said.has_meet.then_some(MeetingService::GoogleMeet),
    })
}

fn event(record: &Record, own: &TimeZone) -> Option<EventRecord> {
    let (time, zone_is_guessed) = times::event_time(&record.start, &record.end, None, own)?;
    let is_own = record.is_own();
    let kind = match &record.kind {
        Kind::Single => EventKind::Single,
        Kind::Series => {
            let repeats = record.repeats.as_ref()?;
            let said = repeats
                .rule()
                .and_then(|rule| rules::from_ical(&rule, &record.start, own));
            let own_way = || rules::own_way(repeats.lines().iter().cloned());
            EventKind::Series(said.map_or_else(own_way, Repeats::By))
        }
        Kind::Occurrence { series, original } => EventKind::Occurrence {
            series: remote_id(series.as_str())?,
            key: times::key_at(original, own)?,
            differs: true,
        },
    };
    let organizer = record
        .organizer
        .as_ref()
        .filter(|_| !is_own || record.has_people());
    let answer = record.answer.filter(|_| !is_own);
    Some(EventRecord {
        id: remote_id(record.id.as_str())?,
        version: record.version.parse().ok(),
        uid: record.uid.clone(),
        kind,
        title: Subject::new(&record.title),
        description: Some(description(&record.description)),
        place: PlaceName::new(&record.place),
        time,
        moments: record.moments(),
        zone_is_guessed,
        organizer: organizer.map(|who| words::mailbox(&who.name, &who.address)),
        is_own,
        people: record.people.iter().map(words::invited).collect(),
        unread_people: record.unread_people + usize::from(record.people_are_cut),
        answer: answer.map(words::answer),
        wants_answer: answer.is_some_and(|given| words::answer(given) == Answer::None),
        takes_proposals: false,
        show_as: words::show_as(record.show_as),
        privacy: words::privacy(record.class),
        categories: Vec::new(),
        reminders: if record.reminders.are_usual {
            Reminders::Usual
        } else {
            Reminders::Own(
                record
                    .reminders
                    .own
                    .iter()
                    .map(|one| reminder(*one))
                    .collect(),
            )
        },
        online: match &record.online {
            my_mail_google::Online::Link { url, service } => Online::Link {
                url: url.clone(),
                service: *service,
            },
            my_mail_google::Online::Pending => Online::Pending,
            my_mail_google::Online::No | my_mail_google::Online::Failed => Online::No,
        },
        has_files: !record.files.is_empty(),
        is_cancelled: false,
        is_tentative: record.is_tentative,
        changeable: if record.can_be_changed() {
            Changeable::All
        } else {
            Changeable::OwnPart
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_plain_or_html_and_say_the_same_there() {
        let plain = |text: &str| Description::Plain(text.to_owned());
        assert_eq!(
            description("Bring\nthe drawings"),
            plain("Bring\nthe drawings")
        );
        assert_eq!(
            description("<b>Bring</b>\r\nthem"),
            Description::Html("<b>Bring</b><br>them".to_owned())
        );
        assert_eq!(
            to_description(&plain("Ben & Ann <3")),
            "Ben &amp; Ann &lt;3"
        );
        assert_eq!(to_description(&plain("a > b")), "a > b");
        let html = Description::Html("<i>x</i>".to_owned());
        assert_eq!(to_description(&html), "<i>x</i>");
    }

    #[test]
    fn a_reminder_after_the_start_is_none_of_googles() {
        for (at, minutes) in [
            (ReminderAt::BeforeStart(15), Some(15)),
            (ReminderAt::BeforeStart(-15), None),
            (ReminderAt::BeforeEnd(15), None),
        ] {
            let made = to_reminder(Reminder { at, by_mail: true });
            assert_eq!(made.map(|made| made.minutes), minutes);
            let back = made.map(reminder);
            assert_eq!(back.map(|back| back.by_mail), minutes.map(|_| true));
        }
    }
}
