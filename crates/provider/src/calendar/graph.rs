//! Microsoft's calendars: Microsoft counts out series itself, tells people of everything that changes, and can never take
//! an online meeting back.
//!
//! - Every occurrence within the span is an event with an id of its own; the series stands behind them.
//! - Whether people hear of a change is nobody's choice: what they would hear of is refused unless they are to.
//! - What was lost on the way is found out by reading the event, and by the `transactionId` of a new one.

mod asking;
mod cut;
mod files;
mod managing;
mod moving;
mod saving;
mod shared;

use jiff::tz::TimeZone;
use my_mail_graph::{
    AccessTokens, BodyContent, CalendarId, CalendarPlace, ChangeOutcome, DeltaLink, EventChange,
    EventChanges, EventDeletion, EventDelta, EventId, EventRecord as Record, GraphClient,
    MeetingAnswer, MeetingReply, MeetingTime, OnlineMeetingProvider, ResponseState, Sensitivity,
    TimeSpan, TransactionId, Zone,
};
use my_mail_model::{
    AccountKind, Answer, AttendeeKind, CalendarAbilities, CalendarHabits, CalendarRecord,
    CalendarRights, CategoryName, Changeable, CountedBy, Description, EmailAddress, EventCall,
    EventDraft, EventField, EventKind, EventNews, EventOutcome, EventRecord, EventSaved, EventSeen,
    EventTime, EventWish, EventWork, Invitations, Invited, Kept, MeetingService, OccurrenceKey,
    Online, PlaceName, Privacy, Reminder, ReminderAt, Reminders, RemoteCalendar, RemoteId, Reply,
    Rgb, ShortMonths, ShowAs, StoredEvent, Subject, Telling, Timestamp, Told, WholeLosses,
};
use serde::{Deserialize, Serialize};

use super::error::{CalendarError, Refusal};
use super::files::Carried;
use super::{
    Attempt, CalendarList, CalendarRound, Cursor, Span, aside, check_rule, remote_id, rules, times,
    words,
};
use crate::error::ErrorKind;

pub(super) use saving::Reading;

pub(super) const HABITS: CalendarHabits = CalendarHabits {
    counted_by: CountedBy::Server,
    short_months: ShortMonths::LastDay,
    series_change_resets: true,
    rich_text: true,
    moves_files: false,
};
/// What stands before the address of a colleague whose calendar was opened by it. No id of Microsoft's has a colon.
const COLLEAGUE: &str = "colleague:";
/// What stands before the address of one who shares only when they are busy.
const BUSY: &str = "busy:";
const DAY: i64 = 86_400_000;
/// How often the meetings of a series are called off one by one before it is deleted: more come only from others who go on
/// inviting people meanwhile.
const LOOKS: usize = 3;

/// The calendars of a Microsoft account.
#[derive(Debug)]
pub struct Microsoft<M> {
    client: GraphClient<M>,
    account: AccountKind,
    pub(super) own: TimeZone,
}

impl<M> Clone for Microsoft<M> {
    fn clone(&self) -> Self {
        Self {
            client: self.client.clone(),
            account: self.account,
            own: self.own.clone(),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Mark {
    Microsoft { link: String, span: Span },
}

fn place(calendar: &RemoteId) -> Result<CalendarPlace, Refusal> {
    let text = calendar.as_str();
    if text.starts_with(BUSY) {
        // There is nothing in it but the times.
        return Err(Refusal::NotShared);
    }
    let place = match text.strip_prefix(COLLEAGUE) {
        Some(address) => address
            .parse::<EmailAddress>()
            .ok()
            .map(CalendarPlace::Colleague),
        None => CalendarId::from_stored(text).map(CalendarPlace::One),
    };
    place.ok_or(Refusal::Invalid("no calendar of Microsoft's"))
}

fn stored(record: &Record, own: &TimeZone) -> Option<StoredEvent> {
    Some(StoredEvent {
        event: event(record, own)?,
        kept: Some(Kept::new(record.to_stored())),
        kept_with: None,
    })
}

/// What a round says, and how much in it does not say what it is about.
fn read(changes: &[EventChange], own: &TimeZone) -> (Vec<EventNews>, usize) {
    let mut unnamed = 0;
    let mut news = Vec::with_capacity(changes.len());
    for change in changes {
        let one = match change {
            EventChange::Upsert(record) => stored(record, own)
                .map(|stored| EventNews::Event(Box::new(stored)))
                .or_else(|| remote_id(record.event.id.as_str()).map(EventNews::Unreadable)),
            EventChange::Unreadable { id } => id
                .as_ref()
                .and_then(|id| remote_id(id.as_str()))
                .map(EventNews::Unreadable),
            EventChange::Removed { id, .. } => {
                news.extend(remote_id(id.as_str()).map(EventNews::Removed));
                continue;
            }
        };
        match one {
            Some(one) => news.push(one),
            None => unnamed += 1,
        }
    }
    (news, unnamed)
}

impl<M> Microsoft<M> {
    pub(super) const fn new(client: GraphClient<M>, account: AccountKind, own: TimeZone) -> Self {
        Self {
            client,
            account,
            own,
        }
    }

    pub(super) const fn client(&self) -> &GraphClient<M> {
        &self.client
    }

    pub(super) fn abilities(&self) -> CalendarAbilities {
        let can = my_mail_graph::CalendarAbilities::of(self.account);
        CalendarAbilities {
            invitations: Invitations::ByServer,
            telling_is_a_choice: false,
            free_busy: can.free_busy,
            colleagues_calendars: can.colleagues_calendars,
            cancel_message: can.cancel_message,
            propose_time: can.propose_time,
            categories: can.categories,
            private: can.private,
            shared_reminders: can.shared_reminders,
            reminders: Some(can.reminders),
            files: true,
            new_calendars: true,
            show_as: can.show_as.iter().map(|word| show_as(*word)).collect(),
        }
    }

    /// What is told of an event after a change. It is there, so an id that cannot be stored is no reason to call the change
    /// a failure: the next round says that it is there and unreadable.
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
}

impl<M: AccessTokens> Microsoft<M> {
    pub(super) async fn calendars(&self) -> Result<CalendarList, CalendarError> {
        let all = self.client.calendars().await?;
        let calendars: Vec<_> = all.iter().filter_map(calendar).collect();
        Ok(CalendarList {
            unreadable: all.len() - calendars.len(),
            calendars,
        })
    }

    pub(super) async fn round(
        &self,
        calendar: &RemoteId,
        cursor: Option<&Cursor>,
        span: Span,
    ) -> Result<CalendarRound, CalendarError> {
        if let Some(who) = calendar.as_str().strip_prefix(BUSY) {
            return self.busy_round(who, span).await;
        }
        let place = place(calendar)?;
        let link = cursor.and_then(Cursor::read).and_then(|mark| {
            let Mark::Microsoft { link, span: of } = mark;
            let link = DeltaLink::from_stored(&link).ok()?;
            (of == span).then_some(link)
        });
        let start = EventDelta::Start {
            calendar: &place,
            span: TimeSpan::new(span.from, span.until)
                .ok_or(Refusal::Invalid("a time that ends before it begins"))?,
        };
        let mut is_full = link.is_none();
        let mut round = match &link {
            Some(link) => {
                self.client
                    .event_round(&place, EventDelta::Resume(link))
                    .await
            }
            None => self.client.event_round(&place, start).await,
        };
        if !is_full
            && let Err(error) = &round
            && ErrorKind::from(error.kind()) == ErrorKind::CursorExpired
        {
            is_full = true;
            round = self.client.event_round(&place, start).await;
        }
        let round = round?;
        let own = self.own.clone();
        let changes = round.changes;
        let (news, unnamed) = aside(move || read(&changes, &own)).await?;
        Ok(CalendarRound {
            news,
            cursor: Cursor::write(&Mark::Microsoft {
                link: round.delta_link.as_str().to_owned(),
                span,
            })?,
            is_full,
            begins: is_full,
            unnamed,
            has_more: false,
            stuck: Vec::new(),
        })
    }

    pub(super) async fn has_events(&self, calendar: &RemoteId) -> Result<bool, CalendarError> {
        Ok(self.client.has_events(&place(calendar)?).await?)
    }

    pub(super) async fn write(
        &self,
        call: &EventCall,
        from: Option<&Kept>,
        attempt: Attempt,
        files: &[Carried],
    ) -> Result<EventOutcome, CalendarError> {
        let at = place(&call.calendar)?;
        if let EventWork::Create { key, draft } = &call.work {
            let transaction = TransactionId::from_stored(&key.id())
                .ok_or(Refusal::Invalid("no key of a new event"))?;
            return self
                .create(&at, draft, &transaction, call.telling, attempt, files)
                .await;
        }
        let from = from.ok_or(Refusal::Kept)?;
        match &call.work {
            EventWork::Cut { seen, wish, key } => {
                // It takes many calls; the others need not carry them.
                let cut = self.cut(&at, from, seen, wish, key, call.telling, attempt, files);
                return Box::pin(cut).await;
            }
            EventWork::End { seen } => {
                // It takes many calls; the others need not carry them.
                return Box::pin(self.end_series(&at, from, seen, call.telling, attempt)).await;
            }
            _ => {}
        }
        let (Some(seen), Ok(known)) = (call.work.seen(), Record::from_stored(from.as_str())) else {
            return Err(Refusal::Kept.into());
        };
        let Some(record) = self.meant(&at, known.clone(), seen).await? else {
            return self.not_there(&at, &known, seen, call, attempt).await;
        };
        if known.event.id != record.event.id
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
            EventWork::Change { wish, loses, .. } => {
                let what = (&**wish, &**loses);
                self.change(&at, &record, what, call.telling, attempt, files)
                    .await
            }
            EventWork::Answer { reply, .. } => {
                self.answer(&at, &record, reply, call.telling, attempt)
                    .await
            }
            EventWork::Delete { note, .. } => self.delete(&at, &record, note, call.telling).await,
        }
    }

    /// Whether an occurrence is another one than the user saw, who saw what its series says.
    fn is_apart(&self, series: &Record, one: &Record) -> bool {
        let says = event(series, &self.own).zip(event(one, &self.own));
        says.is_none_or(|(series, one)| super::cut::is_apart(&series, &one))
    }

    /// Whether an occurrence is as it is wished already, or nothing is wished but what is the user's own: then nobody else's
    /// change is in the way.
    async fn has_it(
        &self,
        place: &CalendarPlace,
        one: &Record,
        work: &EventWork,
    ) -> Result<bool, CalendarError> {
        let EventWork::Change { wish, .. } = work else {
            return Ok(false);
        };
        Ok(wish.is_own_part() || self.changes(place, wish, Some(one)).await?.are_in(one))
    }

    /// What a call about one occurrence comes to when the series has none by that name: it was called off, or the series is
    /// another one than the user saw.
    async fn not_there(
        &self,
        place: &CalendarPlace,
        known: &Record,
        seen: &EventSeen,
        call: &EventCall,
        attempt: Attempt,
    ) -> Result<EventOutcome, CalendarError> {
        let (id, key) = (&known.event.id, seen.occurrence.ok_or(Refusal::Kept)?);
        let news = match self.client.whole_event(place, id).await? {
            None => EventNews::Removed(seen.id.clone()),
            Some(now) => {
                let exceptions = self.client.series_exceptions(place, id).await?;
                let day = cut::day_of(&now, key);
                let is_off = |day| exceptions.is_some_and(|all| all.cancelled.contains(&day));
                // Within the same day the series can have been moved: then the day says nothing of this name.
                let is_moved = known.event.time != now.event.time;
                let is_off = !is_moved && day.is_some_and(is_off);
                if !is_off && known.was_changed_in(&now) {
                    return Ok(EventOutcome::ChangedElsewhere(self.news(&now)));
                }
                let series = seen.id.clone();
                EventNews::LeftOut { series, key }
            }
        };
        if !matches!(call.work, EventWork::Delete { .. }) {
            return Ok(EventOutcome::Gone);
        }
        // Exchange tells people whoever deletes it; of an earlier try nobody knows whether it was that.
        let was_told = call.telling.is_wanted() && known.is_own() && known.has_people();
        Ok(EventOutcome::Done(EventSaved {
            news: vec![news],
            told: told(was_told && attempt == Attempt::Again),
            is_as_wished: true,
        }))
    }

    /// The event a call is about: the one that was kept, or one occurrence of that series, which is looked for. `None` when
    /// the series has none like it.
    async fn meant(
        &self,
        place: &CalendarPlace,
        record: Record,
        seen: &EventSeen,
    ) -> Result<Option<Record>, CalendarError> {
        if record.event.id.as_str() != seen.id.as_str() {
            return Err(Refusal::Kept.into());
        }
        let Some(key) = seen.occurrence else {
            return Ok(Some(record));
        };
        if record.event.kind != my_mail_graph::EventKind::Series {
            return if key_of(&record) == Some(key) {
                Ok(Some(record))
            } else {
                Err(Refusal::Kept.into())
            };
        }
        match self.occurrence_of(place, &record.event.id, key).await? {
            Some(one) => self.whole(place, one).await,
            None => Ok(None),
        }
    }

    /// One occurrence of a series, as a list has it: without its description. `None` when the series has none like it.
    async fn occurrence_of(
        &self,
        place: &CalendarPlace,
        of: &EventId,
        key: OccurrenceKey,
    ) -> Result<Option<Record>, CalendarError> {
        let day = match key {
            OccurrenceKey::Day(day) => day,
            OccurrenceKey::Utc(at) | OccurrenceKey::Floating(at) => at.day(),
        };
        let midnight = i64::from(day.epoch_days()) * DAY;
        let around = |days: i64| Timestamp::from_unix_millis(midnight + days * DAY);
        let span = TimeSpan::new(around(-1), around(2))
            .ok_or(Refusal::Invalid("an occurrence beyond every calendar"))?;
        let found = self.client.meetings_of_series(place, of, span).await;
        let found = match found {
            Err(error) if ErrorKind::from(error.kind()) == ErrorKind::NotFound => return Ok(None),
            found => found?,
        };
        let has_unreadable = found.unreadable > 0;
        let is_it = |one: &Record| key_of(one) == Some(key);
        if let Some(one) = found.events.into_iter().find(is_it) {
            return Ok(Some(one));
        }
        // It was moved somewhere else.
        let Some(exceptions) = self.client.series_exceptions(place, of).await? else {
            return Ok(None);
        };
        match exceptions.changed.into_iter().find(is_it) {
            Some(one) => Ok(Some(one)),
            // It can be one of those: that it is not there is not known.
            None if has_unreadable => Err(Refusal::NotReadWhole.into()),
            None => Ok(None),
        }
    }

    /// The same with its description, which a list does not have and without which nobody can tell what is changed.
    async fn whole(
        &self,
        place: &CalendarPlace,
        record: Record,
    ) -> Result<Option<Record>, CalendarError> {
        Ok(self.client.whole_event(place, &record.event.id).await?)
    }

    async fn create(
        &self,
        place: &CalendarPlace,
        draft: &EventDraft,
        transaction: &TransactionId,
        telling: Telling,
        attempt: Attempt,
        files: &[Carried],
    ) -> Result<EventOutcome, CalendarError> {
        let mut says = draft.says.clone();
        says.time = Some(draft.time.clone());
        let changes = self.changes(place, &says, None).await?;
        let new = new_event(&changes, &draft.time, &self.own)?;
        let has_people = !new.people.is_empty();
        if has_people && !telling.is_wanted() {
            return Err(Refusal::WouldTell.into());
        }
        if !files.is_empty() {
            let what = (&new, &changes);
            let made = self.create_with_files(place, what, transaction, files, attempt);
            return Box::pin(made).await;
        }
        let there = match attempt {
            Attempt::First => None,
            Attempt::Again => {
                self.client
                    .settle_new_event(place, &new, transaction)
                    .await?
            }
        };
        let record = match there {
            Some(record) => record,
            None => self.client.create_event(place, &new, transaction).await?,
        };
        let is_as_wished = changes.are_in(&record);
        Ok(self.done(&record, told(has_people), is_as_wished))
    }

    async fn change(
        &self,
        place: &CalendarPlace,
        known: &Record,
        (wish, agreed): (&EventWish, &WholeLosses),
        telling: Telling,
        attempt: Attempt,
        files: &[Carried],
    ) -> Result<EventOutcome, CalendarError> {
        let is_own_part = wish.is_own_part();
        if !known.is_own() && !is_own_part {
            return Err(Refusal::NotYours.into());
        }
        if known.is_bare
            || (wish.people.is_some() && known.unread_people > 0)
            || (wish.place.is_some() && known.unread_places > 0)
        {
            return Err(Refusal::NotReadWhole.into());
        }
        let changes = self.changes(place, wish, Some(known)).await?;
        let has_people =
            known.has_people() || changes.people.as_ref().is_some_and(|all| !all.is_empty());
        let is_heard_of = has_people && !is_own_part;
        if is_heard_of && !telling.is_wanted() {
            return Err(Refusal::WouldTell.into());
        }
        if let Some(wished) = &wish.files {
            let what = (wished, files, agreed);
            let whole = self.change_with_files(place, known, changes, what, is_heard_of, attempt);
            return Box::pin(whole).await;
        }
        if attempt == Attempt::Again
            && let my_mail_graph::Settled::Done(now) = self
                .client
                .settle_change(place, &known.event.id, &changes)
                .await?
        {
            return Ok(self.done(&now, told(is_heard_of), true));
        }
        if changes.is_empty() {
            // Everything that was wished is so already.
            return Ok(self.done(known, Told::Nobody, true));
        }
        if known.event.kind == my_mail_graph::EventKind::Series
            && (changes.time.is_some() || changes.rule.is_some())
            && let Some(news) = Box::pin(self.unseen_losses(place, known, agreed)).await?
        {
            return Ok(EventOutcome::WouldLose(news));
        }
        Ok(
            match self.client.change_event(place, known, &changes).await? {
                ChangeOutcome::Changed(now) => {
                    let is_as_wished = changes.are_in(&now);
                    self.done(&now, told(is_heard_of), is_as_wished)
                }
                // By us before an answer was lost, or by somebody who wanted the same.
                ChangeOutcome::ChangedElsewhere(now) if changes.are_in(&now) => {
                    self.done(&now, told(is_heard_of), true)
                }
                ChangeOutcome::ChangedElsewhere(now) => {
                    EventOutcome::ChangedElsewhere(self.news(&now))
                }
                ChangeOutcome::Gone => EventOutcome::Gone,
            },
        )
    }

    async fn answer(
        &self,
        place: &CalendarPlace,
        known: &Record,
        reply: &Reply,
        telling: Telling,
        attempt: Attempt,
    ) -> Result<EventOutcome, CalendarError> {
        if known.is_own() || matches!(place, CalendarPlace::Colleague(_)) {
            return Err(Refusal::NotInvited.into());
        }
        let has_words = !reply.note.trim().is_empty() || reply.proposes.is_some();
        if has_words && !telling.is_wanted() {
            return Err(Refusal::WouldTell.into());
        }
        if reply.proposes.is_some() && !known.event.takes_proposals() {
            return Err(Refusal::Unsupported(EventField::Proposal).into());
        }
        let tell_organizer =
            has_words || (telling.is_wanted() && known.event.asks.response_requested);
        let (id, told) = (&known.event.id, told(tell_organizer));
        let is_declined = reply.answer == Answer::Declined;
        let removed = |told: Told| {
            EventOutcome::Done(EventSaved {
                news: gone(known),
                told,
                is_as_wished: true,
            })
        };
        let Some(now) = self.client.whole_event(place, id).await? else {
            // Exchange takes out what was declined.
            return Ok(if is_declined && attempt == Attempt::Again {
                removed(told)
            } else {
                EventOutcome::Gone
            });
        };
        if attempt == Attempt::Again && answer(now.event.response) == reply.answer {
            let was_so = answer(known.event.response) == reply.answer;
            if !(tell_organizer && was_so) {
                return Ok(self.done(&now, told, true));
            }
            // The same was answered before, so the answer proves nothing of the words. With nothing changed at all they
            // never arrived, and go now; otherwise nobody can tell.
            if known.change_key.is_none() || known.change_key != now.change_key {
                return Ok(self.done(&now, Told::Unknown, true));
            }
        }
        if known.was_changed_in(&now) {
            return Ok(EventOutcome::ChangedElsewhere(self.news(&now)));
        }
        // It may have waited long for a connection.
        let is_over = |(from, _)| from <= Timestamp::now();
        if reply.proposes.is_some_and(is_over) {
            return Err(Refusal::ProposalPassed.into());
        }
        let propose = reply
            .proposes
            .and_then(|(from, until)| TimeSpan::new(from, until));
        let given = MeetingAnswer {
            reply: match reply.answer {
                Answer::Accepted => MeetingReply::Accept,
                Answer::Tentative => MeetingReply::Tentative { propose },
                Answer::Declined => MeetingReply::Decline { propose },
                Answer::None => return Err(Refusal::Invalid("an answer that is none").into()),
            },
            comment: reply.note.trim().to_owned(),
            tell_organizer,
        };
        match self.client.answer_meeting(id, &given).await {
            Err(error) if ErrorKind::from(error.kind()) == ErrorKind::NotFound => {
                return Ok(EventOutcome::Gone);
            }
            answered => answered?,
        }
        // The answer was given: that it cannot be read again now is no reason to give it once more.
        Ok(match self.client.whole_event(place, id).await {
            Ok(Some(now)) => {
                let is_there = answer(now.event.response) == reply.answer;
                self.done(&now, told, is_there)
            }
            Ok(None) => removed(told),
            Err(_) => EventOutcome::Done(EventSaved {
                news: Vec::new(),
                told,
                is_as_wished: true,
            }),
        })
    }

    async fn delete(
        &self,
        place: &CalendarPlace,
        known: &Record,
        note: &str,
        telling: Telling,
    ) -> Result<EventOutcome, CalendarError> {
        let id = &known.event.id;
        let is_wanted = telling.is_wanted();
        if !known.is_own() && !note.trim().is_empty() {
            return Err(Refusal::Unsupported(EventField::Note).into());
        }
        let done = |told: Told| {
            Ok(EventOutcome::Done(EventSaved {
                news: gone(known),
                told,
                is_as_wished: true,
            }))
        };
        // What was called off by an earlier try of this call is gone, and its people heard of it.
        let mut is_told = false;
        let was_told = is_wanted && known.is_own() && known.has_people();
        match self.client.whole_event(place, id).await? {
            None => return done(told(was_told)),
            Some(now) if now.event.is_cancelled => is_told = was_told,
            Some(now) if known.was_changed_in(&now) => {
                return Ok(EventOutcome::ChangedElsewhere(self.news(&now)));
            }
            Some(_) => {}
        }
        for _ in 0..LOOKS {
            let deletion = match self.client.delete_event(place, id).await? {
                EventDeletion::NotKnown if is_wanted => {
                    self.client.delete_series_anyway(place, id).await?
                }
                deletion => deletion,
            };
            let meetings = match deletion {
                EventDeletion::Deleted => return done(told(is_told)),
                EventDeletion::HasPeople(meetings) if is_wanted => meetings,
                EventDeletion::HasPeople(_) | EventDeletion::NotKnown => {
                    return Err(Refusal::WouldTell.into());
                }
            };
            for meeting in &meetings {
                match self.client.cancel_event(place, meeting, note.trim()).await {
                    Err(error) if ErrorKind::from(error.kind()) == ErrorKind::NotFound => {}
                    cancelled => cancelled?,
                }
                is_told = true;
            }
        }
        Err(my_mail_graph::GraphError::CheckAgain.into())
    }

    /// A wish in Microsoft's words. `known` is the event it is about; without one it is new.
    async fn changes(
        &self,
        place: &CalendarPlace,
        wish: &EventWish,
        known: Option<&Record>,
    ) -> Result<EventChanges, CalendarError> {
        let there = known
            .map(|known| event(known, &self.own).ok_or(Refusal::Kept))
            .transpose()?;
        let days_of = match known {
            Some(known) => known.zone(),
            None => self
                .own
                .iana_name()
                .and_then(Zone::named)
                .unwrap_or_else(Zone::utc),
        };
        let days_of = days_of.microsoft().unwrap_or("UTC").to_owned();
        let mut changes = EventChanges {
            subject: wish.title.clone(),
            body: wish.description.as_ref().map(|words| match words {
                Description::Plain(text) => BodyContent::Text(text.clone()),
                Description::Html(html) => BodyContent::Html(html.clone()),
            }),
            time: wish
                .time
                .as_ref()
                .map(|time| times::graph_time(time, &days_of))
                .transpose()?,
            people: wish
                .people
                .as_ref()
                .map(|all| all.iter().map(invitee).collect()),
            places: wish.place.as_ref().map(|name| places(name, known)),
            show_as: wish.show_as.map(to_show_as),
            sensitivity: wish.privacy.map(|wished| to_sensitivity(wished, known)),
            categories: wish
                .categories
                .as_ref()
                .map(|all| all.iter().map(|name| name.as_str().to_owned()).collect()),
            reminder: wish.reminder,
            ..EventChanges::default()
        };
        Self::set_rule(
            &mut changes,
            wish,
            known,
            there.as_ref().map(|there| &there.time),
        )?;
        let is_online = known.is_some_and(|known| known.is_online);
        if wish.online.is_some_and(|wished| wished != is_online) {
            let calendar = if is_online {
                // Microsoft never takes one back.
                None
            } else {
                self.client.calendar(place).await?
            };
            let made_by = calendar.and_then(|calendar| calendar.online_meeting());
            let made_by = made_by.filter(|made_by| service(*made_by).is_some());
            changes.online = Some(made_by.ok_or(Refusal::Unsupported(EventField::Online))?);
        }
        Ok(changes)
    }

    /// How it repeats from now on. A series that begins on another day needs its rule said again, or the two would
    /// contradict each other.
    fn set_rule(
        changes: &mut EventChanges,
        wish: &EventWish,
        known: Option<&Record>,
        there: Option<&EventTime>,
    ) -> Result<(), Refusal> {
        let time = wish.time.as_ref().or(there).ok_or(Refusal::Kept)?;
        let first = times::first_day(time);
        let series = known.filter(|known| known.event.kind == my_mail_graph::EventKind::Series);
        match (&wish.repeats, series, there) {
            (Some(None), series, _) => changes.rule = series.map(|_| None),
            (Some(Some(rule)), series, _) => {
                check_rule(Some(rule), time)?;
                let mut made = rules::to_graph(rule, first)?;
                made.zone = series.and_then(|series| series.rule.as_ref()?.zone.clone());
                changes.rule = Some(Some(made));
            }
            (None, Some(series), Some(there)) if times::first_day(there) != first => {
                let rule = series.rule.as_ref();
                let moved =
                    rule.and_then(|rule| rules::moved(rule, times::first_day(there), first));
                let moved = moved.ok_or(Refusal::Unsupported(EventField::Time))?;
                changes.rule = Some(Some(moved));
            }
            (None, ..) => {}
        }
        Ok(())
    }
}

/// The one that was deleted.
fn gone(known: &Record) -> Vec<EventNews> {
    let id = remote_id(known.event.id.as_str());
    let id = id.map(EventNews::Removed);
    let series = known.event.series_id.as_ref();
    let of = series.and_then(|series| remote_id(series.as_str()));
    let left_out = of
        .zip(key_of(known))
        .map(|(series, key)| EventNews::LeftOut { series, key });
    id.into_iter().chain(left_out).collect()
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

fn new_event(
    changes: &EventChanges,
    time: &EventTime,
    own: &TimeZone,
) -> Result<my_mail_graph::EventDraft, Refusal> {
    let days_of = own.iana_name().and_then(Zone::named);
    let days_of = days_of.as_ref().and_then(Zone::microsoft).unwrap_or("UTC");
    let time = match &changes.time {
        Some(time) => time.clone(),
        None => times::graph_time(time, days_of)?,
    };
    let subject = changes.subject.clone().unwrap_or_default();
    let mut new = my_mail_graph::EventDraft::new(subject, time);
    new.body.clone_from(&changes.body);
    new.rule = changes.rule.clone().flatten();
    new.people = changes.people.clone().unwrap_or_default();
    new.places = changes.places.clone().unwrap_or_default();
    new.show_as = changes.show_as.unwrap_or(new.show_as);
    new.sensitivity = changes.sensitivity.unwrap_or(new.sensitivity);
    new.categories = changes.categories.clone().unwrap_or_default();
    new.reminder = changes.reminder.flatten();
    new.online = changes.online;
    Ok(new)
}

fn invitee(who: &my_mail_model::Invitee) -> my_mail_graph::Invitee {
    my_mail_graph::Invitee {
        mailbox: my_mail_graph::Mailbox {
            name: who.name.clone(),
            address: who.address.as_str().to_owned(),
        },
        kind: match who.kind {
            AttendeeKind::Required => my_mail_graph::AttendeeKind::Required,
            AttendeeKind::Optional => my_mail_graph::AttendeeKind::Optional,
            AttendeeKind::Resource => my_mail_graph::AttendeeKind::Resource,
        },
    }
}

/// The places called `name`: those that are there, when they are called so together, with all that Outlook knows of them.
fn places(name: &str, known: Option<&Record>) -> Vec<my_mail_graph::Place> {
    let name = PlaceName::new(name);
    if name.as_str().is_empty() {
        return Vec::new();
    }
    if let Some(known) = known
        && PlaceName::new(&known.event.location) == name
        && !known.places.is_empty()
    {
        return known.places.clone();
    }
    vec![my_mail_graph::Place {
        name: name.as_str().to_owned(),
        address: None,
        is_room: false,
        details: my_mail_graph::PlaceDetails::default(),
    }]
}

const fn show_as(said: my_mail_graph::ShowAs) -> ShowAs {
    use my_mail_graph::ShowAs as Graph;
    match said {
        Graph::Free => ShowAs::Free,
        Graph::Tentative => ShowAs::Tentative,
        Graph::OutOfOffice => ShowAs::Away,
        Graph::WorkingElsewhere => ShowAs::Elsewhere,
        Graph::Busy | Graph::Unknown => ShowAs::Busy,
    }
}

const fn to_show_as(wished: ShowAs) -> my_mail_graph::ShowAs {
    use my_mail_graph::ShowAs as Graph;
    match wished {
        ShowAs::Free => Graph::Free,
        ShowAs::Tentative => Graph::Tentative,
        ShowAs::Busy => Graph::Busy,
        ShowAs::Away => Graph::OutOfOffice,
        ShowAs::Elsewhere => Graph::WorkingElsewhere,
    }
}

const fn privacy(said: Sensitivity) -> Privacy {
    match said {
        Sensitivity::Normal => Privacy::Normal,
        Sensitivity::Personal | Sensitivity::Private => Privacy::Private,
        Sensitivity::Confidential => Privacy::Confidential,
    }
}

/// "Personal" is private in the model and stays what it is.
fn to_sensitivity(wished: Privacy, known: Option<&Record>) -> Sensitivity {
    match (wished, known.map(|known| known.sensitivity)) {
        (Privacy::Private, Some(Sensitivity::Personal)) => Sensitivity::Personal,
        (Privacy::Normal, _) => Sensitivity::Normal,
        (Privacy::Private, _) => Sensitivity::Private,
        (Privacy::Confidential, _) => Sensitivity::Confidential,
    }
}

const fn answer(said: ResponseState) -> Answer {
    match said {
        ResponseState::Accepted => Answer::Accepted,
        ResponseState::Tentative => Answer::Tentative,
        ResponseState::Declined => Answer::Declined,
        ResponseState::None | ResponseState::Organizer => Answer::None,
    }
}

/// The services Outlook makes meetings with. Those of Skype were closed and can only be shown by their address.
const fn service(known: OnlineMeetingProvider) -> Option<MeetingService> {
    match known {
        OnlineMeetingProvider::Teams => Some(MeetingService::Teams),
        OnlineMeetingProvider::SkypeForBusiness | OnlineMeetingProvider::Skype => None,
    }
}

/// Which occurrence of its series an event is.
fn key_of(record: &Record) -> Option<OccurrenceKey> {
    use my_mail_graph::EventKind as Graph;
    if !matches!(record.event.kind, Graph::Occurrence | Graph::Exception) {
        return None;
    }
    match (record.event.time, record.original_start) {
        (MeetingTime::AllDay { .. }, _) => {
            times::from_graph_date(record.original_day()?).map(OccurrenceKey::Day)
        }
        (MeetingTime::Timed(span), original) => {
            OccurrenceKey::at(original.unwrap_or_else(|| span.start()))
        }
    }
}

fn calendar(said: &my_mail_graph::Calendar) -> Option<CalendarRecord> {
    let rights = said.rights;
    Some(CalendarRecord {
        calendar: RemoteCalendar {
            id: remote_id(said.id.as_str())?,
            version: said.change_key.as_ref().and_then(|key| key.parse().ok()),
            name: said.name.clone(),
            colour: said.exact_color.map(Rgb).or_else(|| colour(said.color)),
            is_main: said.is_main,
            // One that is subscribed to can't be edited.
            is_own: said.is_main || (rights.edit && !said.is_shared),
            rights: CalendarRights {
                see_details: true,
                see_private: rights.see_private,
                add: rights.edit,
                change: rights.edit,
                delete: rights.edit,
                rename: rights.edit && !said.is_shared,
                remove: rights.remove && !said.is_main && !said.is_shared,
            },
        },
        keeps_colour: rights.edit && !said.is_shared,
        usual_reminders: Vec::new(),
        makes_links: said.online_meeting().and_then(service),
    })
}

/// Outlook's nine colours, as Outlook on the web draws them.
fn colour(named: my_mail_graph::CalendarColor) -> Option<Rgb> {
    use my_mail_graph::CalendarColor as Named;
    Some(Rgb(match named {
        Named::Auto => return None,
        Named::Blue => [0x00, 0x78, 0xd4],
        Named::Green => [0x10, 0x7c, 0x10],
        Named::Orange => [0xca, 0x50, 0x10],
        Named::Gray => [0x69, 0x79, 0x7e],
        Named::Yellow => [0xff, 0xb9, 0x00],
        Named::Teal => [0x03, 0x83, 0x87],
        Named::Pink => [0xe3, 0x00, 0x8c],
        Named::Brown => [0x8e, 0x56, 0x2e],
        Named::Red => [0xd1, 0x34, 0x38],
    }))
}

fn kind(record: &Record) -> Option<EventKind> {
    use my_mail_graph::EventKind as Graph;
    Some(match record.event.kind {
        Graph::Single => EventKind::Single,
        Graph::Series => EventKind::Series(rules::from_graph(record.rule.as_ref())),
        Graph::Occurrence | Graph::Exception => EventKind::Occurrence {
            series: remote_id(record.event.series_id.as_ref()?.as_str())?,
            key: key_of(record)?,
            differs: record.event.kind == Graph::Exception,
        },
    })
}

/// When it is, and whether its zone is a guess.
fn time(record: &Record, own: &TimeZone) -> Option<(EventTime, bool)> {
    let said = &record.event;
    match said.time {
        MeetingTime::AllDay { first, until } => {
            let first = times::from_graph_date(first)?;
            let until = times::from_graph_date(until)?;
            Some((EventTime::AllDay { first, until }, false))
        }
        MeetingTime::Timed(span) => {
            let zone = said.time_zone.as_str();
            let end_zone = record.end_zone.as_deref().unwrap_or(zone);
            let (start, start_clock, is_guess) = times::from_graph_moment(span.start(), zone, own)?;
            let (end, end_clock, _) = times::from_graph_moment(span.end(), end_zone, own)?;
            let time = EventTime::Timed {
                start: (start, start_clock),
                end: (end, end_clock),
            };
            Some((time, is_guess))
        }
    }
}

fn event(record: &Record, own: &TimeZone) -> Option<EventRecord> {
    let said = &record.event;
    let (time, zone_is_guessed) = time(record, own)?;
    let is_own = record.is_own();
    let person = |who: &my_mail_graph::Mailbox| words::mailbox(&who.name, &who.address);
    let online = match (&said.join_link, record.is_online) {
        (Some(link), _) => Online::Link {
            url: link.to_string(),
            service: my_mail_model::meeting_service(link)
                .or_else(|| record.online.and_then(service)),
        },
        (None, true) => Online::Pending,
        (None, false) => Online::No,
    };
    let reminder = record.reminder.map(|minutes| Reminder {
        at: ReminderAt::BeforeStart(i32::try_from(minutes).unwrap_or(i32::MAX)),
        by_mail: false,
    });
    Some(EventRecord {
        id: remote_id(said.id.as_str())?,
        version: record.change_key.as_ref().and_then(|key| key.parse().ok()),
        uid: said.ical_uid.clone().unwrap_or_default(),
        kind: kind(record)?,
        title: Subject::new(&said.subject),
        description: record.body.as_ref().map(|body| match body {
            BodyContent::Html(html) => Description::Html(html.clone()),
            BodyContent::Text(text) => Description::Plain(text.clone()),
        }),
        place: PlaceName::new(&said.location),
        time,
        moments: match said.time {
            MeetingTime::Timed(span) => Some((span.start(), span.end())),
            MeetingTime::AllDay { .. } => None,
        },
        zone_is_guessed,
        organizer: said
            .organizer
            .as_ref()
            .filter(|_| !is_own || record.has_people())
            .map(person),
        is_own,
        people: record
            .people
            .iter()
            .map(|one| invited(one, person))
            .collect(),
        unread_people: record.unread_people,
        answer: (!is_own).then(|| answer(said.response)),
        wants_answer: !is_own && said.asks.response_requested,
        takes_proposals: !is_own && said.takes_proposals(),
        show_as: show_as(said.show_as),
        privacy: privacy(record.sensitivity),
        categories: record
            .categories
            .iter()
            .filter_map(|name| CategoryName::new(name))
            .collect(),
        reminders: Reminders::Own(reminder.into_iter().collect()),
        online,
        has_files: record.has_attachments,
        is_cancelled: said.is_cancelled,
        is_tentative: false,
        changeable: match (record.is_bare, is_own) {
            (true, _) => Changeable::Nothing,
            (false, true) => Changeable::All,
            (false, false) => Changeable::OwnPart,
        },
    })
}

fn invited(
    one: &my_mail_graph::Attendee,
    person: impl Fn(&my_mail_graph::Mailbox) -> my_mail_model::Mailbox,
) -> Invited {
    Invited {
        who: person(&one.mailbox),
        kind: match one.kind {
            my_mail_graph::AttendeeKind::Required => AttendeeKind::Required,
            my_mail_graph::AttendeeKind::Optional => AttendeeKind::Optional,
            my_mail_graph::AttendeeKind::Resource => AttendeeKind::Resource,
        },
        answer: if one.answer == ResponseState::Organizer {
            Answer::Accepted
        } else {
            answer(one.answer)
        },
        note: String::new(),
        proposes: one.proposes.map(|span| (span.start(), span.end())),
    }
}

/// The id of a colleague's calendar, for one that is opened by their address.
#[must_use]
pub fn colleague(address: &EmailAddress) -> Option<RemoteId> {
    remote_id(&format!("{COLLEAGUE}{address}"))
}

/// Whose calendar one is that was opened by a colleague's address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Colleague {
    /// Their address, as it was opened by.
    pub who: EmailAddress,
    /// It has the times they are busy, and none of their events.
    pub only_busy: bool,
}

/// Whose calendar this is. `None` for every one that was not opened by an address.
#[must_use]
pub fn whose(calendar: &RemoteId) -> Option<Colleague> {
    let text = calendar.as_str();
    let (address, only_busy) = match text.strip_prefix(COLLEAGUE) {
        Some(address) => (address, false),
        None => (text.strip_prefix(BUSY)?, true),
    };
    let who = address.parse().ok()?;
    Some(Colleague { who, only_busy })
}
