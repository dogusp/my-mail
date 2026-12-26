//! "This one and all later ones" at Google. Google's client cuts, and looks at both series before and after; here stand
//! what the user agrees to, what is wished of the new series, and what is said of it afterwards.
//!
//! What Google refuses for good while the old series goes on as it was takes the new one back. Its id is used up by that: Google never takes
//! one a second time. So the change ends there ([`CalendarError::TakenBack`]), with guests or without.

use my_mail_gmail::AccessTokens;
use my_mail_google::{
    CalendarId, ChangeOutcome, CutOutcome, EventId, EventKind as Kind, EventRecord as Record,
    LostAnswer as GoogleAnswer, LostChange as GoogleChange, OnlineLoss, Part, SeriesCut,
    SeriesExceptions, Settled, Since,
};
use my_mail_ical::CalendarTime;
use my_mail_model::{
    CutLosses, CutPart, CutPlan, CutSince, CutStart, EventField, EventNews, EventOutcome,
    EventSaved, EventSeen, EventWish, Kept, LinkLoss, LostAnswer, LostChange, MeetingService,
    NewItemKey, OccurrenceKey, SinceCut, Telling, stored,
};
use serde::{Deserialize, Serialize};

use super::{Google, calendar_id, remote_id, stored as stored_event, tell, told};
use crate::calendar::cut::{self, CUT, Standing, set};
use crate::calendar::error::{CalendarError, Refusal, ends_it, in_doubt};
use crate::calendar::occurrences::google_series;
use crate::calendar::{Attempt, FORM, rules, times, words};

/// How often something is deleted anew when somebody changes it meanwhile.
const LOOKS: usize = 3;

/// What is stored of a cut before its first call.
#[derive(Serialize, Deserialize)]
struct Agreed {
    /// The series as it was when the user agreed.
    series: String,
    /// The meetings that differed.
    changed: Vec<String>,
    /// When meetings were to begin that were called off, each with its zone.
    left_out: Vec<(String, Option<String>)>,
}

impl Agreed {
    fn of(series: &Record, exceptions: &SeriesExceptions) -> Self {
        Self {
            series: series.to_stored(),
            changed: exceptions.changed.iter().map(Record::to_stored).collect(),
            left_out: exceptions
                .left_out
                .iter()
                .map(|time| (time.value(), time.zone().map(str::to_owned)))
                .collect(),
        }
    }

    fn read(kept: &Kept, seen: &EventSeen) -> Option<(Record, SeriesExceptions, OccurrenceKey)> {
        let agreed: Self = stored::read(CUT, FORM, kept.as_str()).ok()?;
        let series = Record::from_stored(&agreed.series)?;
        let changed = agreed.changed.iter().map(|one| Record::from_stored(one));
        let left_out = agreed.left_out.iter();
        let left_out = left_out.map(|(at, zone)| CalendarTime::parse(at, zone.as_deref()));
        let exceptions = SeriesExceptions {
            changed: changed.collect::<Option<_>>()?,
            left_out: left_out.collect::<Option<_>>()?,
            unreadable: 0,
        };
        let is_it = series.id.as_str() == seen.id.as_str();
        is_it.then_some((series, exceptions, seen.occurrence?))
    }
}

/// When the occurrence `key` was to begin.
fn time_of(key: OccurrenceKey) -> Option<CalendarTime> {
    let (value, zone) = match key {
        OccurrenceKey::Day(day) => return times::date(day).map(CalendarTime::Day),
        OccurrenceKey::Utc(_) | OccurrenceKey::Floating(_) => (key.to_string(), None),
    };
    CalendarTime::parse(&value, zone)
}

const fn part(part: Part) -> CutPart {
    match part {
        Part::Title => CutPart::Title,
        Part::Description => CutPart::Description,
        Part::Place => CutPart::Place,
        Part::Time => CutPart::Time,
        Part::Rule => CutPart::Repeats,
        Part::People => CutPart::People,
        Part::Answers => CutPart::Answers,
        Part::Online => CutPart::Online,
        _ => CutPart::Other,
    }
}

fn answer(lost: &GoogleAnswer) -> LostAnswer {
    let person = words::invited(&lost.person);
    LostAnswer {
        who: person.who,
        answer: person.answer,
        note: person.note,
        guests: lost.guests,
    }
}

impl<G> Google<G> {
    fn lost(&self, series: &Record, lost: &GoogleChange) -> Option<LostChange> {
        let of_series = |who: &my_mail_ical::Attendee| {
            let mut people = series.people.iter();
            people.find(|known| known.address.is_same(&who.address))
        };
        let people = lost.meeting.people.iter();
        let invited = people.clone().filter(|who| of_series(who).is_none());
        let answers = people.filter(|who| {
            let usual = of_series(who).map_or(my_mail_ical::Answer::NeedsAction, |who| who.answer);
            who.answer != usual
        });
        Some(LostChange {
            key: times::key_at(&lost.original, &self.own)?,
            parts: lost.parts.iter().map(|one| part(*one)).collect(),
            invited: invited.map(|who| words::invited(who).who).collect(),
            answers: answers.count(),
            other: lost.other.clone(),
        })
    }

    fn changes_lost(&self, series: &Record, lost: &[GoogleChange]) -> Vec<LostChange> {
        let mut changed: Vec<_> = lost
            .iter()
            .filter_map(|lost| self.lost(series, lost))
            .collect();
        changed.sort_by_key(|lost| lost.key);
        changed
    }

    fn losses(&self, series: &Record, lost: &my_mail_google::CutLosses) -> CutLosses {
        CutLosses {
            changed: self.changes_lost(series, &lost.changed),
            answers: lost.answers.iter().map(answer).collect(),
            online: lost.online.map(|online| match online {
                OnlineLoss::None(service) => LinkLoss::None(service),
                _ => LinkLoss::Another(MeetingService::GoogleMeet),
            }),
            files: Vec::new(),
            other: lost.other.clone(),
        }
    }

    fn since(&self, series: &Record, since: Since) -> CutSince {
        let said = match since {
            Since::Nothing => return CutSince::Nothing,
            Since::CannotTell => return CutSince::CannotTell,
            Since::These(said) => *said,
        };
        let keys = |times: &[CalendarTime]| -> Vec<OccurrenceKey> {
            let times = times.iter();
            times
                .filter_map(|time| times::key_at(time, &self.own))
                .collect()
        };
        CutSince::These(Box::new(SinceCut {
            series: said.series.iter().map(|one| part(*one)).collect(),
            other: said.other,
            called_off: keys(&said.called_off),
            perhaps_called_off: keys(&said.perhaps_called_off),
            changed: self.changes_lost(series, &said.changed),
            answers: said.answers.iter().map(answer).collect(),
            put_back: Vec::new(),
            came_back: Vec::new(),
            may_be_more: said.may_be_more,
        }))
    }

    /// The meetings that differ from `key` on: once the series ends before it, they are none of it.
    fn later(&self, exceptions: &SeriesExceptions, key: OccurrenceKey) -> Vec<EventNews> {
        let changed = exceptions.changed.iter();
        changed
            .filter(|one| self.key_of(one).is_some_and(|its| its >= key))
            .filter_map(|one| remote_id(one.id.as_str()).map(EventNews::Removed))
            .collect()
    }
}

impl<G: AccessTokens> Google<G> {
    /// What the cut of a series at an occurrence comes to.
    pub(in crate::calendar) async fn plan_cut(
        &self,
        calendar: &my_mail_model::RemoteId,
        kept: &Kept,
        key: OccurrenceKey,
        wish: Option<&EventWish>,
    ) -> Result<CutStart, CalendarError> {
        let at = calendar_id(calendar)?;
        let known = Record::from_stored(kept.as_str()).ok_or(Refusal::Kept)?;
        if known.kind != Kind::Series {
            return Err(Refusal::Invalid("no series").into());
        }
        if !known.can_be_changed() || !known.is_own() {
            return Err(Refusal::NotYours.into());
        }
        let zone = known.start.zone().unwrap_or("UTC");
        let Some(now) = self.client.event(&at, &known.id, zone).await? else {
            return Ok(CutStart::Gone);
        };
        if known.differs_from(&now) || now.kind != Kind::Series {
            return Ok(CutStart::ChangedElsewhere(self.news(&now)));
        }
        let exceptions = self.client.series_exceptions(&at, &now).await?;
        if exceptions.unreadable > 0 || now.unread_people > 0 || now.people_are_cut {
            return Err(Refusal::NotReadWhole.into());
        }
        let first = time_of(key).ok_or(Refusal::Kept)?;
        let is_called_off = exceptions
            .left_out
            .iter()
            .any(|time| times::key_at(time, &self.own) == Some(key));
        if is_called_off {
            return Ok(CutStart::Gone);
        }
        let mut series = google_series(&now).ok_or(Refusal::NotReadWhole)?;
        for time in &exceptions.left_out {
            if let Some(id) = series.id_of(time, &self.own) {
                series.leave_out(id, &self.own);
            }
        }
        match cut::standing(&series, key, &self.own)? {
            Standing::Later => {}
            Standing::NoSuch => return Ok(CutStart::Gone),
            Standing::First(day, first) => {
                let wish = wish.map(|wish| cut::whole(wish, day, first)).transpose()?;
                return Ok(CutStart::Whole(wish));
            }
        }
        let agreed = Agreed::of(&now, &exceptions);
        let mut called_off: Vec<_> = exceptions
            .left_out
            .iter()
            .filter_map(|time| times::key_at(time, &self.own))
            .filter(|off| *off > key)
            .collect();
        called_off.sort_unstable();
        called_off.dedup();
        let differing = exceptions.changed.iter();
        let later = differing
            .filter(|one| self.key_of(one).is_some_and(|its| its >= key))
            .filter_map(|one| stored_event(one, &self.own))
            .map(|one| EventNews::Event(Box::new(one)))
            .collect();
        let id = EventId::new("planned").ok_or(Refusal::Kept)?;
        // It has no such meeting, or is of a kind that cannot be made a second time.
        let cut = SeriesCut::new(now.clone(), exceptions, first, id)
            .ok_or(Refusal::Unsupported(EventField::Repeats))?;
        let losses = self.losses(&now, &cut.losses());
        if let Some(wish) = wish {
            self.wished(&at, cut, wish).await?;
        }
        let kept = stored::write(CUT, FORM, &agreed).map_err(|_| Refusal::Kept)?;
        Ok(CutStart::Cut(Box::new(CutPlan {
            losses: cut::asked_about(&losses, wish),
            called_off,
            later,
            kept: Kept::new(kept),
        })))
    }

    /// The cut with what is wished of its second series.
    async fn wished(
        &self,
        calendar: &CalendarId,
        mut cut: SeriesCut,
        wish: &EventWish,
    ) -> Result<(SeriesCut, my_mail_google::EventChanges), CalendarError> {
        // When it is and how it repeats are said of the first meeting after the cut, not of the series.
        let beside_time = EventWish {
            time: None,
            repeats: None,
            ..wish.clone()
        };
        let start = cut.following.start.clone();
        let changes = self
            .changes(calendar, &beside_time, &start, Some(&cut.series))
            .await?;
        if let Some(time) = &wish.time {
            let (start, end) = times::calendar_times(time)?;
            if !cut.move_following(start, end) {
                return Err(Refusal::Unsupported(EventField::Time).into());
            }
        }
        let new = &mut cut.following;
        match &wish.repeats {
            None => {}
            Some(None) => new.repeats = None,
            Some(Some(rule)) => {
                rule.check(times::day(new.start.date()).ok_or(Refusal::Kept)?)
                    .map_err(Refusal::from)?;
                let made = rules::to_ical(rule, &new.start, &self.own)?;
                let mut lines = my_mail_google::Repeats::by(&made).lines().to_vec();
                // What was called off stays so by any rule.
                let there = new.repeats.iter().flat_map(my_mail_google::Repeats::lines);
                let is_day = |line: &&String| line.to_ascii_uppercase().starts_with("EXDATE");
                lines.extend(there.filter(is_day).cloned());
                new.repeats = Some(with_lines(&cut.series, &lines).ok_or(Refusal::Kept)?);
            }
        }
        set(&mut new.title, changes.title.as_ref());
        set(&mut new.description, changes.description.as_ref());
        set(&mut new.place, changes.place.as_ref());
        set(&mut new.people, changes.people.as_ref());
        set(&mut new.show_as, changes.show_as.as_ref());
        set(&mut new.class, changes.class.as_ref());
        set(&mut new.reminders, changes.reminders.as_ref());
        set(&mut new.online, changes.online.as_ref());
        new.check()?;
        Ok((cut, changes))
    }

    pub(super) async fn cut(
        &self,
        calendar: &CalendarId,
        kept: &Kept,
        (seen, wish, key): (&EventSeen, &EventWish, &NewItemKey),
        telling: Telling,
        attempt: Attempt,
    ) -> Result<EventOutcome, CalendarError> {
        let (series, exceptions, at) = Agreed::read(kept, seen).ok_or(Refusal::Kept)?;
        let id = EventId::new(&key.id()).ok_or(Refusal::Invalid("no key of a new event"))?;
        let first = time_of(at).ok_or(Refusal::Kept)?;
        let later = self.later(&exceptions, at);
        let cut = SeriesCut::new(series.clone(), exceptions, first, id.clone());
        let cut = cut.ok_or(Refusal::Unsupported(EventField::Repeats))?;
        let is_again = attempt == Attempt::Again;
        // The new series of an earlier try may be there: what is refused before that was looked at is no plain refusal.
        let doubted = |error: CalendarError| if is_again { in_doubt(error) } else { error };
        let wished = self.wished(calendar, cut, wish).await;
        let (mut cut, changes) = wished.map_err(doubted)?;
        let zone = series.start.zone().unwrap_or("UTC");
        if is_again {
            let there = self.client.settle_new_event(calendar, &id, zone).await;
            match there.map_err(in_doubt)? {
                Settled::Done(made) => cut.created = Some(*made),
                Settled::NotDone => {}
                Settled::Gone => return self.after_it_went(calendar, &series, zone).await,
            }
        }
        let was_there = cut.created.is_some();
        let has_people = series.has_people() || !cut.following.people.is_empty();
        let told = told(has_people && telling.is_wanted());
        let agreed = cut.losses();
        let made = self
            .client
            .split_series(calendar, &mut cut, &agreed, tell(telling));
        let made = match made.await {
            Ok(made) => made,
            Err(error) => {
                let refused = (&cut, was_there, zone);
                return Err(self.give_up(calendar, refused, telling, error.into()).await);
            }
        };
        let (first, since) = match made {
            CutOutcome::Cut { first, since } => (self.news(&first), self.since(&series, since)),
            CutOutcome::Outdated { series: now, .. } => {
                // The old one was just seen, and still has the meetings from here on. Somebody may work with the new one already: then
                // both stay.
                if let Some(made) = &cut.created
                    && (!was_there || is_ours(&cut.following, made))
                {
                    // Refused, both are there, and that is no plain refusal.
                    let taken = self.take_back(calendar, made, telling).await;
                    taken.map_err(in_doubt)?;
                    let elsewhere = EventOutcome::ChangedElsewhere(self.news(&now));
                    return Ok(elsewhere.after_taking_back());
                }
                return Ok(EventOutcome::ChangedElsewhere(self.news(&now)));
            }
            CutOutcome::Gone => {
                let gone = remote_id(series.id.as_str()).map(EventNews::Removed);
                match &cut.created {
                    None => return Ok(EventOutcome::Gone),
                    // It was there a moment ago: whoever deleted it meant the later meetings too.
                    Some(made) if !was_there => {
                        let taken = self.take_back(calendar, made, telling).await;
                        taken.map_err(in_doubt)?;
                        return Ok(EventOutcome::Gone);
                    }
                    // Nobody knows whether it was ended before that, and too many meetings are better than too few.
                    Some(_) => (gone.into_iter().collect(), CutSince::CannotTell),
                }
            }
        };
        // The cut is made: whatever is refused from here on, that is no refusal of it.
        let tidied = self.tidy(calendar, &series, at, telling).await;
        tidied.map_err(in_doubt)?;
        let second = cut.created.ok_or_else(|| in_doubt(Refusal::Kept))?;
        let mut news = first;
        news.extend(later);
        news.extend(stored_event(&second, &self.own).map(|one| EventNews::Event(Box::new(one))));
        Ok(EventOutcome::Cut {
            saved: EventSaved {
                news,
                told,
                is_as_wished: changes.are_in(&second),
            },
            since,
        })
    }

    /// The new series was made and is deleted: by an earlier try, whose answer was lost, or by somebody. Google never takes its id again. Where the
    /// old series is as it was seen, the cut was simply not made; the user has it tried again, under another key.
    async fn after_it_went(
        &self,
        calendar: &CalendarId,
        series: &Record,
        zone: &str,
    ) -> Result<EventOutcome, CalendarError> {
        let now = self.client.event(calendar, &series.id, zone).await;
        let now = now.map_err(|error| CalendarError::from(error).after_taking_back())?;
        match now {
            None => Ok(EventOutcome::Gone),
            Some(now) if series.differs_from(&now) => {
                Ok(EventOutcome::ChangedElsewhere(self.news(&now)).after_taking_back())
            }
            Some(_) => Err(CalendarError::from(Refusal::UsedUp).after_taking_back()),
        }
    }

    /// `error` stopped a cut. When it was refused for good and the old series goes on as it was, the new one is taken back, or the user would
    /// have all later meetings twice. Returns what they are told: that nobody knows what is there, when it can't be.
    async fn give_up(
        &self,
        calendar: &CalendarId,
        (cut, was_there, zone): (&SeriesCut, bool, &str),
        telling: Telling,
        error: CalendarError,
    ) -> CalendarError {
        let (true, Some(made)) = (ends_it(&error), &cut.created) else {
            return error;
        };
        match self
            .take_second_back(calendar, cut, made, was_there, zone, telling)
            .await
        {
            Ok(true) => CalendarError::TakenBack(Box::new(error)),
            Ok(false) => CalendarError::NotSeen,
            Err(doubt) => in_doubt(doubt),
        }
    }

    /// Deletes the new series again when it is as it was made, and the old one still has the meetings from the cut on. False when both stay.
    async fn take_second_back(
        &self,
        calendar: &CalendarId,
        cut: &SeriesCut,
        made: &Record,
        was_there: bool,
        zone: &str,
        telling: Telling,
    ) -> Result<bool, CalendarError> {
        let Some(second) = self.client.event(calendar, &made.id, zone).await? else {
            // Somebody was quicker.
            return Ok(true);
        };
        let is_as_made = if was_there {
            is_ours(&cut.following, &second)
        } else {
            !made.differs_from(&second)
        };
        // Last, right before the other one goes: whoever ended or deleted it since would lose these meetings.
        let old = self.client.event(calendar, &cut.series.id, zone).await?;
        if !is_as_made || old.is_none_or(|old| cut.series.differs_from(&old)) {
            return Ok(false);
        }
        self.take_back(calendar, &second, telling).await?;
        Ok(true)
    }

    /// Deletes what differs from `key` on when it is still there after its series ended. Google says that such meetings are
    /// "reset" and not whether they go; one that stays would stand beside the new one, and nobody could make it out.
    async fn tidy(
        &self,
        calendar: &CalendarId,
        series: &Record,
        key: OccurrenceKey,
        telling: Telling,
    ) -> Result<(), CalendarError> {
        let there = self.client.series_exceptions(calendar, series).await?;
        for one in &there.changed {
            if self.key_of(one).is_some_and(|its| its >= key) {
                self.take_back(calendar, one, telling).await?;
            }
        }
        Ok(())
    }

    /// Deletes one for good. Whoever was invited hears of it.
    pub(super) async fn take_back(
        &self,
        calendar: &CalendarId,
        made: &Record,
        telling: Telling,
    ) -> Result<(), CalendarError> {
        let mut made = made.clone();
        for _ in 0..LOOKS {
            let deleted = self.client.delete_event(calendar, &made, tell(telling));
            match deleted.await? {
                ChangeOutcome::Gone => return Ok(()),
                // Whatever it is now, it is a second one of something.
                ChangeOutcome::Changed(now) | ChangeOutcome::ChangedElsewhere(now) => made = *now,
            }
        }
        Err(my_mail_google::GoogleError::Unconfirmed {
            service: my_mail_google::Service::Calendar,
            problem: "what is to be deleted is changed all the time",
        }
        .into())
    }

    /// `error` refused to end a series that an earlier try may have ended. It is a plain refusal only where the series is seen to go on.
    async fn not_ended(
        &self,
        calendar: &CalendarId,
        series: &Record,
        error: CalendarError,
    ) -> CalendarError {
        let zone = series.start.zone().unwrap_or("UTC");
        match self.client.event(calendar, &series.id, zone).await {
            Ok(Some(now)) if !series.differs_from(&now) => error,
            _ => in_doubt(error),
        }
    }

    /// Deletes an occurrence and all later ones.
    pub(super) async fn end_series(
        &self,
        calendar: &CalendarId,
        kept: &Kept,
        seen: &EventSeen,
        telling: Telling,
        attempt: Attempt,
    ) -> Result<EventOutcome, CalendarError> {
        let (series, exceptions, key) = Agreed::read(kept, seen).ok_or(Refusal::Kept)?;
        let at = time_of(key).ok_or(Refusal::Kept)?;
        let is_told = series.has_people() && telling.is_wanted();
        let ended = self
            .client
            .end_series(calendar, &series, &at, tell(telling));
        let ended = match ended.await {
            Ok(ended) => ended,
            Err(error) if attempt == Attempt::Again => {
                return Err(self.not_ended(calendar, &series, error.into()).await);
            }
            Err(error) => return Err(error.into()),
        };
        Ok(match ended {
            // It has nothing by that name only because it was moved.
            ChangeOutcome::Changed(now) if now.start != series.start || now.end != series.end => {
                EventOutcome::ChangedElsewhere(self.news(&now))
            }
            ChangeOutcome::Changed(now) => {
                // It has ended: whatever is refused from here on, that is no refusal of it.
                let tidied = self.tidy(calendar, &series, key, telling).await;
                tidied.map_err(in_doubt)?;
                let mut news = self.news(&now);
                news.extend(self.later(&exceptions, key));
                EventOutcome::Done(EventSaved {
                    news,
                    told: told(is_told),
                    is_as_wished: true,
                })
            }
            ChangeOutcome::ChangedElsewhere(now) => EventOutcome::ChangedElsewhere(self.news(&now)),
            ChangeOutcome::Gone => EventOutcome::Gone,
        })
    }
}

/// Whether a new series an earlier try made is still that, and nobody else wrote anything in it.
fn is_ours(made: &my_mail_google::EventDraft, now: &Record) -> bool {
    let changes = my_mail_google::EventChanges {
        title: Some(made.title.clone()),
        description: Some(made.description.clone()),
        place: Some(made.place.clone()),
        time: Some((made.start.clone(), made.end.clone())),
        people: Some(made.people.clone()),
        show_as: Some(made.show_as),
        class: Some(made.class),
        ..my_mail_google::EventChanges::default()
    };
    let rules = |repeats: Option<&my_mail_google::Repeats>| -> Vec<String> {
        let lines = repeats.into_iter().flat_map(my_mail_google::Repeats::lines);
        let lines = lines.map(|line| line.to_ascii_uppercase());
        lines.filter(|line| line.starts_with("RRULE")).collect()
    };
    changes.are_in(now) && rules(made.repeats.as_ref()) == rules(now.repeats.as_ref())
}

/// Lines about repeating as Google would have them of an event.
fn with_lines(series: &Record, lines: &[String]) -> Option<my_mail_google::Repeats> {
    let mut stored: serde_json::Value = serde_json::from_str(&series.to_stored()).ok()?;
    *stored.get_mut("event")?.get_mut("recurrence")? = lines.into();
    Record::from_stored(&stored.to_string())?.repeats
}
