//! "This one and all later ones" at Microsoft.
//!
//! Exchange has no call for it, and forgets in a new series which days were called off. **Nobody may be invited to a meeting
//! that was called off**, so the new series is made in this order, each step looked at before the next:
//!
//! 1. it is made without people, which tells nobody;
//! 2. the days that were called off are deleted from it, and read back;
//! 3. the files that are wished with it are attached;
//! 4. people are invited, and the days are read back once more;
//! 5. the old series is looked at again and ended.
//!
//! Until the last step everything can be taken back, and is when the series is not what the user agreed to any more, or when a step is
//! refused for good. A failure leaves the later meetings twice, never missing, and is then told as one nobody knows the outcome of. The same
//! call, made again, finds each step that was done.
//!
//! Whether Exchange puts back what differs **before** the cut when a series ends is said nowhere. So that is read
//! afterwards too: a day that was called off is called off again, and a meeting that lost what was its own is named.

use my_mail_graph::{
    AccessTokens, CalendarDate, CalendarPlace, ChangeOutcome, EventChanges, EventDeletion,
    EventDraft, EventId, EventRecord as Record, SeriesExceptions, SeriesRule, TimeSpan,
    TransactionId,
};
use my_mail_model::{
    CutLosses, CutPlan, CutSince, CutStart, Day, EventNews, EventOutcome, EventSaved, EventWish,
    Kept, LinkLoss, LostChange, NewItemKey, OccurrenceKey, SinceCut, Telling, Told, WholeLosses,
    WholeStart, stored,
};
use serde::{Deserialize, Serialize};

use super::{LOOKS, Microsoft, event, key_of, remote_id, service, told};
use crate::calendar::cut::{self, CUT, set};
use crate::calendar::error::{CalendarError, Refusal, ends_it, in_doubt};
use crate::calendar::files::Carried;
use crate::calendar::{Attempt, FORM, rules, times};
use crate::error::ErrorKind;

/// What is stored of a cut before its first call.
#[derive(Serialize, Deserialize)]
struct Agreed {
    /// The series as it was when the user agreed.
    series: String,
    /// What is lost.
    losses: CutLosses,
    /// What differed before the cut.
    earlier: Vec<LostChange>,
    /// Every day that was called off.
    called_off: Vec<Day>,
    /// Those from the cut on, by the names occurrences have.
    later: Vec<OccurrenceKey>,
}

/// A series as it is now.
struct Look {
    now: Record,
    losses: CutLosses,
    earlier: Vec<LostChange>,
    called_off: Vec<Day>,
    /// What differs from the cut on, by its ids.
    later: Vec<EventNews>,
    /// And as they are.
    differing: Vec<EventNews>,
}

enum Looked {
    /// It has meetings from the cut on.
    GoesOn(Box<Look>),
    /// It ends before the cut.
    Over(Box<Record>),
    Gone,
}

/// The new series as it is to be.
struct Following {
    draft: EventDraft,
    /// The days in it that stay called off.
    off: Vec<CalendarDate>,
    /// What was wished, to be looked for in it.
    wished: EventChanges,
}

/// The day an occurrence has in its series.
pub(super) fn day_of(series: &Record, key: OccurrenceKey) -> Option<CalendarDate> {
    let at = match key {
        OccurrenceKey::Day(day) => return times::graph_date(day),
        OccurrenceKey::Floating(_) => return None,
        OccurrenceKey::Utc(at) => at,
    };
    let named = series.rule.as_ref().and_then(|rule| rule.zone.as_deref());
    let zone = named
        .and_then(my_mail_graph::Zone::named)
        .unwrap_or_else(|| series.zone());
    zone.date(at.as_utc())
}

/// Whether a series has nothing on `day` or after it. Not known of one whose rule cannot be read.
fn is_over(series: &Record, day: CalendarDate) -> bool {
    let rule = series.rule.as_ref();
    rule.is_some_and(|rule| rule.dates().all(|date| date < day))
        || series.event.kind == my_mail_graph::EventKind::Single
}

fn has_day(rule: &SeriesRule, day: CalendarDate) -> bool {
    rule.dates().find(|date| *date >= day) == Some(day)
}

/// Whether something will not be otherwise when it is asked for again.
const fn is_final(kind: ErrorKind) -> bool {
    matches!(
        kind,
        ErrorKind::AccessDenied | ErrorKind::Unsupported | ErrorKind::Other
    )
}

/// The new series before it is made: the old one with what is wished.
fn overlay(draft: &mut EventDraft, wished: &EventChanges) {
    set(&mut draft.subject, wished.subject.as_ref());
    if wished.body.is_some() {
        draft.body.clone_from(&wished.body);
    }
    set(&mut draft.people, wished.people.as_ref());
    set(&mut draft.places, wished.places.as_ref());
    set(&mut draft.show_as, wished.show_as.as_ref());
    set(&mut draft.sensitivity, wished.sensitivity.as_ref());
    set(&mut draft.categories, wished.categories.as_ref());
    set(&mut draft.reminder, wished.reminder.as_ref());
}

/// Whether the new series is still what was made, and nobody else wrote anything in it. Its people may still have to be invited.
pub(super) fn is_ours(made: &EventDraft, now: &Record) -> bool {
    let changes = EventChanges {
        subject: Some(made.subject.clone()),
        body: made.body.clone(),
        time: Some(made.time.clone()),
        rule: Some(made.rule.clone()),
        people: now.has_people().then(|| made.people.clone()),
        places: Some(made.places.clone()),
        show_as: Some(made.show_as),
        sensitivity: Some(made.sensitivity),
        categories: Some(made.categories.clone()),
        ..EventChanges::default()
    };
    changes.are_in(now)
}

/// How far an earlier try came with the people of the new series.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Invited {
    /// Nobody is known to be, or somebody else changed who is.
    Not,
    /// Exactly those who are to be.
    All,
    /// As many as are to be, and nothing else was changed. Somebody among them can't be read.
    Perhaps,
}

/// Whether the people of `made`, which an earlier try made, are those of `draft`.
fn invited(draft: &EventDraft, made: &Record) -> Invited {
    if draft.people.is_empty() {
        return Invited::Not;
    }
    let invites = EventChanges {
        people: Some(draft.people.clone()),
        ..EventChanges::default()
    };
    if invites.are_in(made) {
        return Invited::All;
    }
    let is_there = |wanted: &str| {
        let mut there = made.people.iter();
        there.any(|one| {
            let address = one.mailbox.address.trim();
            address.eq_ignore_ascii_case(wanted.trim())
        })
    };
    // Those who can be read are to be nobody else, and those who can't exactly the rest.
    let mut found = draft.clone();
    found
        .people
        .retain(|person| is_there(&person.mailbox.address));
    let missing = draft.people.len() - found.people.len();
    let mut read = made.clone();
    read.unread_people = 0;
    if missing > 0 && missing == made.unread_people && is_ours(&found, &read) {
        Invited::Perhaps
    } else {
        Invited::Not
    }
}

/// A cut on its way.
struct Cut<'a> {
    place: &'a CalendarPlace,
    agreed: Agreed,
    /// The old series as the user saw it.
    series: Record,
    day: CalendarDate,
    following: Following,
    has_people: bool,
    /// The new series was there before this call.
    was_there: bool,
    /// It has somebody by now who can't be read, so nobody can say who was invited to it.
    is_unsure: bool,
    /// They go with the new series. Those of the old one stay there.
    files: &'a [Carried],
}

impl Cut<'_> {
    /// Who was told, once both series are there.
    fn told(&self) -> Told {
        if self.has_people && self.is_unsure {
            Told::Unknown
        } else {
            told(self.has_people)
        }
    }
}

/// Whether a cut goes on.
enum Check {
    /// Everything is as the user agreed to.
    GoesOn(Box<Look>),
    /// The old series is ended already.
    IsEnded(Box<Record>),
    /// It is over, with this.
    Stops(EventOutcome),
}

impl<M: AccessTokens> Microsoft<M> {
    /// What the cut of a series at an occurrence comes to.
    pub(in crate::calendar) async fn plan_cut(
        &self,
        calendar: &my_mail_model::RemoteId,
        kept: &Kept,
        key: OccurrenceKey,
        wish: Option<&EventWish>,
    ) -> Result<CutStart, CalendarError> {
        let place = super::place(calendar)?;
        let known = Record::from_stored(kept.as_str()).map_err(|_| Refusal::Kept)?;
        let day = Self::can_be_cut(&known, key)?;
        let look = match self.look(&place, &known.event.id, day).await? {
            Looked::Gone => return Ok(CutStart::Gone),
            Looked::Over(now) => return Ok(CutStart::ChangedElsewhere(self.news(&now))),
            Looked::GoesOn(look) => look,
        };
        if known.was_changed_in(&look.now) {
            return Ok(CutStart::ChangedElsewhere(self.news(&look.now)));
        }
        let on = times::from_graph_date(day).ok_or(Refusal::Kept)?;
        let split = look.now.rule.as_ref().and_then(|rule| rule.split_at(day));
        let Some(split) = split.filter(|_| !look.called_off.contains(&on)) else {
            return Ok(CutStart::Gone);
        };
        if split.before.is_none() {
            return Ok(CutStart::Whole(wish.cloned().map(Box::new)));
        }
        // Whatever cannot be done is said now.
        if let Some(wish) = wish {
            self.following(&place, &look.now, day, &look.called_off, wish)
                .await?;
        }
        let series = event(&look.now, &self.own).ok_or(Refusal::Kept)?;
        let called_off = self.keys(
            &series,
            look.called_off.iter().copied().filter(|day| *day >= on),
        )?;
        let agreed = Agreed {
            series: look.now.to_stored(),
            losses: look.losses,
            earlier: look.earlier,
            called_off: look.called_off,
            later: called_off.clone(),
        };
        let kept = stored::write(CUT, FORM, &agreed).map_err(|_| Refusal::Kept)?;
        Ok(CutStart::Cut(Box::new(CutPlan {
            losses: cut::asked_about(&agreed.losses, wish),
            called_off,
            later: look.differing,
            kept: Kept::new(kept),
        })))
    }

    /// What goes when the time of a whole series, or how it repeats, is changed.
    pub(in crate::calendar) async fn plan_whole(
        &self,
        calendar: &my_mail_model::RemoteId,
        kept: &Kept,
    ) -> Result<WholeStart, CalendarError> {
        let place = super::place(calendar)?;
        let known = Record::from_stored(kept.as_str()).map_err(|_| Refusal::Kept)?;
        let look = match self.look_at_all(&place, &known).await? {
            Looked::Gone => return Ok(WholeStart::Gone),
            Looked::Over(now) => return Ok(WholeStart::ChangedElsewhere(self.news(&now))),
            Looked::GoesOn(look) => look,
        };
        if known.was_changed_in(&look.now) {
            return Ok(WholeStart::ChangedElsewhere(self.news(&look.now)));
        }
        Ok(WholeStart::Ready(self.whole_losses(&known, &look)?))
    }

    /// What a change of a whole series would take from it now, when that is not what the user agreed to; to be asked right before the
    /// change. `None` when nothing goes unseen, or when the series is another one: then the change itself finds that out.
    ///
    /// Exchange has no condition for all meetings of a series together. What somebody writes between this look and the change is lost.
    pub(super) async fn unseen_losses(
        &self,
        place: &CalendarPlace,
        known: &Record,
        agreed: &WholeLosses,
    ) -> Result<Option<Vec<EventNews>>, CalendarError> {
        let look = match self.look_at_all(place, known).await? {
            Looked::GoesOn(look) if !known.was_changed_in(&look.now) => look,
            _ => return Ok(None),
        };
        let losses = self.whole_losses(known, &look)?;
        if losses.is_empty() || losses == *agreed {
            return Ok(None);
        }
        let series = remote_id(known.event.id.as_str()).ok_or(Refusal::Kept)?;
        let left_out = losses.called_off.into_iter().map(|key| {
            let series = series.clone();
            EventNews::LeftOut { series, key }
        });
        Ok(Some(look.differing.into_iter().chain(left_out).collect()))
    }

    /// The series as it is now, with everything that differs in it.
    async fn look_at_all(
        &self,
        place: &CalendarPlace,
        known: &Record,
    ) -> Result<Looked, CalendarError> {
        let series = event(known, &self.own).ok_or(Refusal::Kept)?;
        // From the first day on that is all of it.
        let first = times::graph_date(times::first_day(&series.time)).ok_or(Refusal::Kept)?;
        self.look(place, &known.event.id, first).await
    }

    fn whole_losses(&self, known: &Record, look: &Look) -> Result<WholeLosses, Refusal> {
        let series = event(known, &self.own).ok_or(Refusal::Kept)?;
        let mut called_off = look.called_off.clone();
        called_off.sort_unstable();
        Ok(WholeLosses {
            changed: look.losses.changed.clone(),
            called_off: self.keys(&series, called_off.into_iter())?,
        })
    }

    /// The names occurrences on these days have.
    pub(super) fn keys(
        &self,
        series: &my_mail_model::EventRecord,
        days: impl Iterator<Item = Day>,
    ) -> Result<Vec<OccurrenceKey>, Refusal> {
        days.map(|day| self.key_on(series, day).ok_or(Refusal::Kept))
            .collect()
    }

    /// The name the occurrence on this day has; `None` when it can have none.
    pub(super) fn key_on(
        &self,
        series: &my_mail_model::EventRecord,
        day: Day,
    ) -> Option<OccurrenceKey> {
        let first = times::first_day(&series.time);
        let time = times::moved(&series.time, cut::days_between(first, day))?;
        let (start, _) = times::calendar_times(&time).ok()?;
        times::key_at(&start, &self.own)
    }

    /// The day an occurrence is on in a series that can be cut, or ended, before it.
    fn can_be_cut(series: &Record, key: OccurrenceKey) -> Result<CalendarDate, Refusal> {
        if series.event.kind != my_mail_graph::EventKind::Series {
            return Err(Refusal::Invalid("no series"));
        }
        if !series.is_own() {
            return Err(Refusal::NotYours);
        }
        if series.is_bare || series.rule.is_none() {
            return Err(Refusal::NotReadWhole);
        }
        day_of(series, key).ok_or(Refusal::Invalid("no occurrence of this series"))
    }

    async fn look(
        &self,
        place: &CalendarPlace,
        id: &EventId,
        day: CalendarDate,
    ) -> Result<Looked, CalendarError> {
        let Some(now) = self.client.whole_event(place, id).await? else {
            return Ok(Looked::Gone);
        };
        if is_over(&now, day) {
            return Ok(Looked::Over(Box::new(now)));
        }
        let Some(exceptions) = self.client.series_exceptions(place, id).await? else {
            return Ok(Looked::Gone);
        };
        let SeriesExceptions { cancelled, changed } = exceptions;
        let series = event(&now, &self.own).ok_or(Refusal::Kept)?;
        let mut losses = CutLosses {
            answers: cut::answers(&series),
            online: now.is_online.then(|| {
                let service = now.online.and_then(service);
                service.map_or(LinkLoss::None(None), LinkLoss::Another)
            }),
            ..CutLosses::default()
        };
        if now.has_attachments {
            let files = self.client.event_attachments(place, id).await?;
            losses.files = files
                .iter()
                .map(|file| file.name.as_str().to_owned())
                .collect();
        }
        let (mut earlier, mut later) = (Vec::new(), Vec::new());
        let mut differing = Vec::new();
        for one in changed {
            let on = one.day_in(&now).ok_or(Refusal::Kept)?;
            let is_later = on >= day;
            let one = if is_later {
                // A list says nothing of the description.
                match self.whole(place, one).await? {
                    Some(one) => one,
                    None => continue,
                }
            } else {
                one
            };
            let (Some(key), Some(says), Some(on)) = (
                key_of(&one),
                event(&one, &self.own),
                times::from_graph_date(on),
            ) else {
                return Err(my_mail_graph::GraphError::CheckAgain.into());
            };
            let lost = cut::change(&series, &says, on, key);
            if is_later {
                later.extend(remote_id(one.event.id.as_str()).map(EventNews::Removed));
                differing.extend(
                    super::stored(&one, &self.own).map(|one| EventNews::Event(Box::new(one))),
                );
                losses.changed.push(lost);
            } else {
                earlier.push(lost);
            }
        }
        losses.changed.sort_by_key(|lost| lost.key);
        earlier.sort_by_key(|lost| lost.key);
        let called_off = cancelled.into_iter().filter_map(times::from_graph_date);
        Ok(Looked::GoesOn(Box::new(Look {
            called_off: called_off.collect(),
            now,
            losses,
            earlier,
            later,
            differing,
        })))
    }

    /// The new series: as the old one is from `day` on, with what is wished.
    async fn following(
        &self,
        place: &CalendarPlace,
        series: &Record,
        day: CalendarDate,
        called_off: &[Day],
        wish: &EventWish,
    ) -> Result<Following, CalendarError> {
        let rule = series.rule.as_ref().ok_or(Refusal::NotReadWhole)?;
        let split = rule.split_at(day).ok_or(Refusal::Kept)?;
        let mut draft = EventDraft::following(series, &split).ok_or(Refusal::NotReadWhole)?;
        draft.online = draft.online.filter(|known| service(*known).is_some());
        // When it is and how it repeats are said of the first occurrence, not of the series.
        let beside_time = EventWish {
            time: None,
            repeats: None,
            online: None,
            ..wish.clone()
        };
        let wished = self.changes(place, &beside_time, Some(series)).await?;
        match wish.online {
            None => {}
            // From an event that is there no link can be taken; the new one is made without.
            Some(false) => draft.online = None,
            Some(true) if draft.online.is_some() => {}
            Some(true) => {
                let online = EventWish {
                    online: Some(true),
                    ..EventWish::default()
                };
                draft.online = self.changes(place, &online, None).await?.online;
            }
        }
        let on = times::from_graph_date(day).ok_or(Refusal::Kept)?;
        let first = match &wish.time {
            None => on,
            Some(time) => {
                let zone = series.zone();
                let days_of = zone.microsoft().unwrap_or("UTC");
                draft.time = times::graph_time(time, days_of)?;
                times::first_day(time)
            }
        };
        match &wish.repeats {
            Some(None) => draft.rule = None,
            Some(Some(wished)) => {
                wished.check(first).map_err(Refusal::from)?;
                let mut made = rules::to_graph(wished, first)?;
                made.zone.clone_from(&rule.zone);
                draft.rule = Some(made);
            }
            None if first != on => {
                let moved = rules::moved(&split.after, on, first);
                let field = my_mail_model::EventField::Time;
                draft.rule = Some(moved.ok_or(Refusal::Unsupported(field))?);
            }
            None => {}
        }
        overlay(&mut draft, &wished);
        draft.check()?;
        let by = cut::days_between(on, first);
        let later = called_off.iter().filter(|off| **off > on);
        let moved = later.filter_map(|off| Some(times::graph_date(*off)?.plus_days(by)));
        let rule = draft.rule.as_ref();
        let off = moved.filter(|off| rule.is_some_and(|rule| has_day(rule, *off)));
        Ok(Following {
            off: off.collect(),
            draft,
            wished,
        })
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "what is stored for the call, each by its name"
    )]
    pub(super) async fn cut(
        &self,
        place: &CalendarPlace,
        kept: &Kept,
        seen: &my_mail_model::EventSeen,
        wish: &EventWish,
        key: &NewItemKey,
        telling: Telling,
        attempt: Attempt,
        files: &[Carried],
    ) -> Result<EventOutcome, CalendarError> {
        let (agreed, series, day) = Self::agreed(kept, seen)?;
        let following = self
            .following(place, &series, day, &agreed.called_off, wish)
            .await;
        let following = following.map_err(|error| match attempt {
            Attempt::First => error,
            // The new series of an earlier try may be there, and nobody looked yet.
            Attempt::Again => in_doubt(error),
        })?;
        let has_people = series.has_people() || !following.draft.people.is_empty();
        if has_people && !telling.is_wanted() {
            return Err(Refusal::WouldTell.into());
        }
        let name = TransactionId::from_stored(&key.id())
            .ok_or(Refusal::Invalid("no key of a new event"))?;
        let quiet = following.draft.without_people();
        let there = match attempt {
            Attempt::First => None,
            Attempt::Again => {
                // An earlier try may have made it.
                let there = self.client.settle_new_event(place, &quiet, &name).await;
                there.map_err(in_doubt)?
            }
        };
        let cut = Cut {
            place,
            agreed,
            series,
            day,
            following,
            has_people,
            was_there: there.is_some(),
            is_unsure: there.as_ref().is_some_and(|there| there.unread_people > 0),
            files,
        };
        let first = self.check(&cut, there.as_ref()).await?;
        let made = match (first, there) {
            (Check::Stops(outcome), _) => return Ok(outcome),
            (Check::IsEnded(first), Some(there)) => {
                return self.finish(&cut, *first, &there, None).await;
            }
            // Somebody else ended it, or deleted the new one since.
            (Check::IsEnded(first), None) => {
                return Ok(EventOutcome::ChangedElsewhere(self.news(&first)));
            }
            (Check::GoesOn(_), Some(there)) => there,
            (Check::GoesOn(_), None) => {
                let made = self.client.create_event(place, &quiet, &name).await;
                made.map_err(|error| match attempt {
                    Attempt::First => CalendarError::from(error),
                    // It was just looked for and is not there. An earlier try may have made it and deleted it again, and then it may be its
                    // name that is refused.
                    Attempt::Again => CalendarError::from(error).after_taking_back(),
                })?
            }
        };
        let Some(second) = self.make_ready(&cut, &made).await? else {
            self.take_back(place, &made.event.id).await?;
            return Ok(EventOutcome::WouldComeBack(cut.agreed.later).after_taking_back());
        };
        self.end(&cut, &second).await
    }

    /// Whether the old series is still what the user agreed to. What was made is taken back when it is not.
    async fn check(&self, cut: &Cut<'_>, second: Option<&Record>) -> Result<Check, CalendarError> {
        let looked = self.look(cut.place, &cut.series.event.id, cut.day).await;
        let looked = match second {
            // Both are there, and whether the old one goes on can't be seen: the new one stays until it can.
            Some(_) => looked.map_err(in_doubt)?,
            None => looked?,
        };
        let look = match looked {
            Looked::GoesOn(look) => look,
            Looked::Over(first) => return Ok(Check::IsEnded(first)),
            Looked::Gone => return Ok(Check::Stops(self.without_first(cut, second).await?)),
        };
        // Once people were asked again, one more answer is no reason to take that back: it is said afterwards.
        let has_new_answers = second.is_none() && look.losses.answers != cut.agreed.losses.answers;
        let is_other = has_new_answers
            || cut.series.was_changed_in(&look.now)
            || look.losses.changed != cut.agreed.losses.changed
            || look.losses.files != cut.agreed.losses.files
            || look.called_off != cut.agreed.called_off;
        if !is_other {
            return Ok(Check::GoesOn(look));
        }
        let changed = EventOutcome::ChangedElsewhere(self.news(&look.now));
        Ok(Check::Stops(match second {
            Some(second) => self.stopped(cut, second, changed).await?,
            None => changed,
        }))
    }

    /// Ends the old series.
    async fn end(&self, cut: &Cut<'_>, second: &Record) -> Result<EventOutcome, CalendarError> {
        let look = match self.check(cut, Some(second)).await? {
            Check::GoesOn(look) => look,
            Check::IsEnded(first) => return self.finish(cut, *first, second, None).await,
            Check::Stops(outcome) => return Ok(outcome),
        };
        let Some(ended) = ended_before(&look.now, cut.day) else {
            return Err(self.give_up(cut, second, Refusal::Kept.into()).await);
        };
        let change = self.client.change_event(cut.place, &look.now, &ended);
        let changed = match change.await {
            Ok(changed) => changed,
            Err(error) => return Err(self.give_up(cut, second, error.into()).await),
        };
        match changed {
            ChangeOutcome::Changed(first) => self.finish(cut, *first, second, Some(&look)).await,
            ChangeOutcome::ChangedElsewhere(first) if is_over(&first, cut.day) => {
                self.finish(cut, *first, second, Some(&look)).await
            }
            ChangeOutcome::ChangedElsewhere(now) => {
                let changed = EventOutcome::ChangedElsewhere(self.news(&now));
                self.stopped(cut, second, changed).await
            }
            ChangeOutcome::Gone => self.without_first(cut, Some(second)).await,
        }
    }

    /// The old series was deleted by somebody.
    async fn without_first(
        &self,
        cut: &Cut<'_>,
        second: Option<&Record>,
    ) -> Result<EventOutcome, CalendarError> {
        let Some(second) = second else {
            return Ok(EventOutcome::Gone);
        };
        if !cut.was_there {
            // It was there a moment ago: whoever deleted it meant the later meetings too.
            self.take_back(cut.place, &second.event.id).await?;
            return Ok(EventOutcome::Gone);
        }
        // Nobody knows whether it was ended before that. Then the later meetings are none of those that were deleted, and it
        // is better to have too many than too few.
        let first = remote_id(cut.series.event.id.as_str()).map(EventNews::Removed);
        Ok(EventOutcome::Cut {
            saved: EventSaved {
                news: first.into_iter().chain(self.news(second)).collect(),
                told: cut.told(),
                is_as_wished: true,
            },
            since: CutSince::CannotTell,
        })
    }

    /// Calls off in the new series what was called off, attaches its files, and invites its people. `None` when a day cannot be called off.
    async fn make_ready(
        &self,
        cut: &Cut<'_>,
        made: &Record,
    ) -> Result<Option<Record>, CalendarError> {
        let (place, off) = (cut.place, &cut.following.off);
        match self.keep_off(place, made, off).await {
            Ok(back) if back.is_empty() => {}
            Ok(_) => return Ok(None),
            Err(error) => return Err(self.give_up(cut, made, error).await),
        }
        let people = &cut.following.draft.people;
        let earlier = if cut.was_there {
            invited(&cut.following.draft, made)
        } else {
            Invited::Not
        };
        // They are invited last: a series that has them had its files, and its days were just seen to.
        if earlier == Invited::All || people.is_empty() && cut.files.is_empty() {
            return Ok(Some(made.clone()));
        }
        // Somebody who can't be read would be uninvited by asking the others once more. Whether it was this call that invited them is not
        // certain, so the files are looked for.
        let invites = if earlier == Invited::Perhaps {
            &people[..0]
        } else {
            &people[..]
        };
        // Before anybody is invited: they would get the files only with another update.
        let ready = self.attach_and_invite(place, &made.event.id, cut.files, invites);
        let ready = match ready.await {
            Ok(ready) => ready,
            Err(error) => return Err(self.give_up(cut, made, error).await),
        };
        if people.is_empty() {
            return Ok(Some(ready));
        }
        // Whether inviting people brings such days back is said nowhere.
        match self.keep_off(place, &ready, off).await {
            Ok(back) => Ok(back.is_empty().then_some(ready)),
            Err(error) => Err(self.give_up(cut, &ready, error).await),
        }
    }

    /// `error` stopped the cut while the old series still goes on. When it was refused for good the new one is taken back, or the user would
    /// have all later meetings twice. Returns what they are told: that nobody knows what is there, when the new one stays.
    async fn give_up(&self, cut: &Cut<'_>, second: &Record, error: CalendarError) -> CalendarError {
        if !ends_it(&error) {
            return error;
        }
        match self.take_back_unchanged(cut, second).await {
            // Also when nobody was invited yet: what Exchange does with the name of a deleted event is said nowhere.
            Ok(true) => error.after_taking_back(),
            Ok(false) => CalendarError::NotSeen,
            Err(doubt) => doubt,
        }
    }

    /// Sees to it that a series has nothing on these days. Returns those where that cannot be done.
    async fn keep_off(
        &self,
        place: &CalendarPlace,
        series: &Record,
        days: &[CalendarDate],
    ) -> Result<Vec<CalendarDate>, CalendarError> {
        if days.is_empty() {
            return Ok(Vec::new());
        }
        let mut refused = false;
        for _ in 0..=LOOKS {
            let back = self.still_on(place, series, days).await?;
            if back.is_empty() || refused {
                return Ok(back);
            }
            for day in back {
                match self.call_off(place, series, day).await {
                    Err(error) if is_final(error.kind()) => refused = true,
                    done => done?,
                }
            }
        }
        // It says that they are deleted, and showed some of them each time. Only those that are there now are named.
        self.still_on(place, series, days).await
    }

    /// Those of `days` on which a series has a meeting.
    async fn still_on(
        &self,
        place: &CalendarPlace,
        series: &Record,
        days: &[CalendarDate],
    ) -> Result<Vec<CalendarDate>, CalendarError> {
        let there = self.client.series_exceptions(place, &series.event.id);
        let there = there.await?.ok_or(my_mail_graph::GraphError::CheckAgain)?;
        let there = days.iter().filter(|day| !there.cancelled.contains(day));
        Ok(there.copied().collect())
    }

    /// Takes one day out of a series.
    async fn call_off(
        &self,
        place: &CalendarPlace,
        series: &Record,
        day: CalendarDate,
    ) -> Result<(), CalendarError> {
        let around = |days: i64| day.plus_days(days).utc_midnight();
        let span = TimeSpan::new(around(-1), around(2)).ok_or(Refusal::Kept)?;
        let id = &series.event.id;
        let near = self.client.meetings_of_series(place, id, span).await?;
        for one in near.events {
            if one.day_in(series) != Some(day) {
                continue;
            }
            let deletion = self.client.delete_event(place, &one.event.id).await?;
            if let EventDeletion::HasPeople(meetings) = deletion {
                for meeting in &meetings {
                    self.client.cancel_event(place, meeting, "").await?;
                }
            }
        }
        Ok(())
    }

    /// The cut ends with `outcome`, and the new series goes again. It says whether that one did.
    async fn stopped(
        &self,
        cut: &Cut<'_>,
        second: &Record,
        outcome: EventOutcome,
    ) -> Result<EventOutcome, CalendarError> {
        Ok(if self.take_back_unchanged(cut, second).await? {
            outcome.after_taking_back()
        } else {
            outcome
        })
    }

    /// Deletes the new series again, now that the old one was just seen and still has the meetings from the cut on. When an earlier try
    /// made it, somebody may work with it already: then both stay, and this is false.
    async fn take_back_unchanged(
        &self,
        cut: &Cut<'_>,
        second: &Record,
    ) -> Result<bool, CalendarError> {
        let id = &second.event.id;
        if cut.was_there {
            let now = self.client.whole_event(cut.place, id).await;
            let now = now.map_err(in_doubt)?;
            if now.is_some_and(|now| !is_ours(&cut.following.draft, &now)) {
                return Ok(false);
            }
        }
        self.take_back(cut.place, id).await?;
        Ok(true)
    }

    /// Deletes the new series again. Whoever was invited hears of it. When that is refused, both are there: [`CalendarError::NotSeen`].
    async fn take_back(&self, place: &CalendarPlace, id: &EventId) -> Result<(), CalendarError> {
        for _ in 0..LOOKS {
            let now = self.client.whole_event(place, id).await;
            let Some(now) = now.map_err(in_doubt)? else {
                return Ok(());
            };
            let deleted = self.delete(place, &now, "", Telling::People).await;
            match deleted.map_err(in_doubt) {
                Ok(EventOutcome::Done(_)) => return Ok(()),
                Ok(_) => {}
                // Its people may have their cancellation. Seen now, it is not made once more by the next try.
                Err(CalendarError::Graph(error))
                    if ErrorKind::from(error.kind()) == ErrorKind::OutcomeUnknown => {}
                Err(error) => return Err(error),
            }
        }
        Err(my_mail_graph::GraphError::CheckAgain.into())
    }

    /// Both series are there. `look` is what the old one was right before it ended, where that is known.
    async fn finish(
        &self,
        cut: &Cut<'_>,
        first: Record,
        second: &Record,
        look: Option<&Look>,
    ) -> Result<EventOutcome, CalendarError> {
        // The old one has ended: whatever is refused from here on, that is no refusal of the cut.
        let since = self.after_end(cut.place, &first, cut.day, &cut.agreed);
        let mut since = since.await.map_err(in_doubt)?;
        let says = event(&first, &self.own).ok_or_else(|| in_doubt(Refusal::Kept))?;
        since.answers = cut::new_answers(cut::answers(&says), &cut.agreed.losses.answers);
        let second = self.client.whole_event(cut.place, &second.event.id).await;
        let second = second.map_err(in_doubt)?;
        let mut wished = cut.following.wished.clone();
        if cut.is_unsure {
            // That is what [`Told::Unknown`] says.
            wished.people = None;
        }
        let is_as_wished = second.as_ref().is_some_and(|second| wished.are_in(second));
        let mut news = self.news(&first);
        news.extend(look.into_iter().flat_map(|look| look.later.clone()));
        news.extend(second.iter().flat_map(|second| self.news(second)));
        Ok(EventOutcome::Cut {
            saved: EventSaved {
                news,
                told: cut.told(),
                is_as_wished,
            },
            since: said(since),
        })
    }

    /// Looks after a series that was ended before `day`: what was called off before stays so. Says what was lost of the
    /// meetings before the end.
    async fn after_end(
        &self,
        place: &CalendarPlace,
        first: &Record,
        day: CalendarDate,
        agreed: &Agreed,
    ) -> Result<SinceCut, CalendarError> {
        let off = agreed.called_off.iter();
        let off = off.filter_map(|off| times::graph_date(*off));
        let off: Vec<_> = off.filter(|off| *off < day).collect();
        let back = self.keep_off(place, first, &off).await?;
        let mut since = SinceCut::default();
        if !back.is_empty() {
            let series = event(first, &self.own).ok_or(Refusal::Kept)?;
            let back = back.into_iter().filter_map(times::from_graph_date);
            since.came_back = self.keys(&series, back)?;
        }
        if !agreed.earlier.is_empty() {
            let there = self.client.series_exceptions(place, &first.event.id);
            let there = there.await?;
            let kept = there.iter().flat_map(|there| &there.changed);
            let kept: Vec<_> = kept.filter_map(key_of).collect();
            let mut lost = agreed.earlier.clone();
            lost.retain(|lost| !kept.contains(&lost.key));
            since.put_back = lost;
        }
        Ok(since)
    }

    /// Deletes an occurrence and all later ones.
    pub(super) async fn end_series(
        &self,
        place: &CalendarPlace,
        kept: &Kept,
        seen: &my_mail_model::EventSeen,
        telling: Telling,
        attempt: Attempt,
    ) -> Result<EventOutcome, CalendarError> {
        let (agreed, known, day) = Self::agreed(kept, seen)?;
        let ended = ended_before(&known, day).ok_or(Refusal::Kept)?;
        let looked = self.look(place, &known.event.id, day).await;
        let looked = looked.map_err(|error| match attempt {
            Attempt::First => error,
            // An earlier try may have ended it.
            Attempt::Again => in_doubt(error),
        })?;
        let (first, has_people, later) = match looked {
            Looked::Gone => return Ok(EventOutcome::Gone),
            // It has nothing from this day on because the whole of it was moved.
            Looked::Over(now) if now.event.time != known.event.time => {
                return Ok(EventOutcome::ChangedElsewhere(self.news(&now)));
            }
            // Somebody else did it, and told whom they told.
            Looked::Over(now) if attempt == Attempt::First => {
                return Ok(self.done(&now, Told::Nobody, true));
            }
            Looked::Over(now) => (now, known.has_people(), Vec::new()),
            Looked::GoesOn(look) => {
                let has_people = known.has_people() || look.now.has_people();
                if has_people && !telling.is_wanted() {
                    return Err(Refusal::WouldTell.into());
                }
                match self.client.change_event(place, &known, &ended).await? {
                    ChangeOutcome::Changed(first) => (first, has_people, look.later),
                    ChangeOutcome::ChangedElsewhere(now) => {
                        return Ok(EventOutcome::ChangedElsewhere(self.news(&now)));
                    }
                    ChangeOutcome::Gone => return Ok(EventOutcome::Gone),
                }
            }
        };
        // It has ended: whatever is refused from here on, that is no refusal of it.
        let since = self.after_end(place, &first, day, &agreed).await;
        let since = since.map_err(in_doubt)?;
        let mut news = self.news(&first);
        news.extend(later);
        let saved = EventSaved {
            news,
            told: told(has_people),
            is_as_wished: true,
        };
        Ok(match said(since) {
            CutSince::Nothing => EventOutcome::Done(saved),
            since => EventOutcome::Cut { saved, since },
        })
    }

    /// What was agreed to, the series as it was then, and the day it is to be cut on.
    fn agreed(
        kept: &Kept,
        seen: &my_mail_model::EventSeen,
    ) -> Result<(Agreed, Record, CalendarDate), Refusal> {
        let agreed: Agreed = stored::read(CUT, FORM, kept.as_str()).map_err(|_| Refusal::Kept)?;
        let series = Record::from_stored(&agreed.series).map_err(|_| Refusal::Kept)?;
        let key = seen.occurrence.ok_or(Refusal::Kept)?;
        if series.event.id.as_str() != seen.id.as_str() {
            return Err(Refusal::Kept);
        }
        let day = Self::can_be_cut(&series, key)?;
        Ok((agreed, series, day))
    }
}

/// The change that ends a series before `day`; `None` when nothing would be left of it.
fn ended_before(series: &Record, day: CalendarDate) -> Option<EventChanges> {
    Some(EventChanges {
        rule: Some(Some(series.rule.as_ref()?.before(day)?)),
        ..EventChanges::default()
    })
}

fn said(since: SinceCut) -> CutSince {
    if since == SinceCut::default() {
        CutSince::Nothing
    } else {
        CutSince::These(Box::new(since))
    }
}
