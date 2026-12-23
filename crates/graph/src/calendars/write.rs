//! Creating, changing, cancelling and deleting events, and handing invitations on, so that nobody is told
//! anything twice and nobody's change is written over unseen.
//!
//! <https://learn.microsoft.com/graph/api/calendar-post-events>, `event-update`, `event-cancel`,
//! `event-delete`, `event-forward` (read 2026-12-23). All of it needs `Calendars.ReadWrite`, for work and
//! personal accounts; a colleague's calendar needs
//! [`SHARED_CALENDARS_PERMISSION`](crate::SHARED_CALENDARS_PERMISSION).
//!
//! **Everything goes out at once.** Saving a meeting with people in Graph sends its invitations, changing it
//! sends an update, deleting it sends a cancellation. There is no draft on the server: the 10 seconds of "Undo"
//! and an unfinished event live in my-mail.
//!
//! **When the answer is lost**, nothing is sent again by itself:
//!
//! | What | How it is found out |
//! | --- | --- |
//! | a new event | [`GraphClient::settle_new_event`], by its [`TransactionId`]; if it is not there it may be created again **with the same id**, which Exchange recognises |
//! | a change | [`GraphClient::settle_change`] compares what is there |
//! | a cancellation | [`GraphClient::settle_cancellation`] |
//! | an invitation handed on | nobody can tell: the user is told so |
//!
//! **Changed elsewhere meanwhile.** Microsoft documents no `If-Match` for events, but a `changeKey` that
//! changes with every change. So an event is read right before it is changed, and the change leaves within
//! [`CHECK_HOLDS`](crate::CHECK_HOLDS) of that or not at all. An answer that came in meanwhile changes the key
//! too; it is no reason to stop.

use my_mail_model::Timestamp;
use serde_json::json;

use super::draft::{EventChanges, EventDraft, TransactionId, has_link, moments, with_own_words};
use super::list::CalendarPlace;
use super::record::{EventRecord, parse_record};
use crate::calendar::{EventId, EventKind, IN_UTC, MeetingTime, TimeSpan};
use crate::client::{Call, GraphClient, IMMUTABLE_IDS, Repeat, unexpected};
use crate::drafts::in_doubt;
use crate::error::GraphError;
use crate::messages::Mailbox;
use crate::organise::email_address;
use crate::tokens::AccessTokens;

/// How often an event is looked at again when a change could not leave in time.
const LOOKS: u32 = 3;
const DAY: i64 = 86_400_000;

/// What became of a change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeOutcome {
    /// Done; the event as it is now.
    Changed(Box<EventRecord>),
    /// Not done: somebody, or the user elsewhere, changed the event since it was read. This is how it is now.
    /// "Keep mine" is asking again with this one as the known event; "Take that over" is showing it.
    ChangedElsewhere(Box<EventRecord>),
    /// Not done: the event is not there any more.
    Gone,
}

/// What an answer that was lost had said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Settled {
    /// It was done; the event as it is now.
    Done(Box<EventRecord>),
    /// It was not done, or not yet; the event as it is now.
    NotDone(Box<EventRecord>),
    /// The event is not there.
    Gone,
}

/// What became of deleting an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventDeletion {
    /// It is gone, or was already.
    Deleted,
    /// Not done: these are meetings of the user's own with people in them, who would all get a cancellation. The event
    /// itself, or single meetings of a series that has nobody otherwise. Cancel them
    /// ([`GraphClient::cancel_event`]); the series can be deleted then.
    HasPeople(Vec<EventRecord>),
    /// Not done: Outlook did not say which meetings of this series differ, and it goes on for longer than its
    /// meetings can be read one by one. Nobody was found in those of the next ten years; whether anybody is
    /// invited to a later one, and would get a cancellation, is not known. Say so, and ask
    /// [`GraphClient::delete_series_anyway`] if the user wants it gone.
    NotKnown,
}

/// Why Outlook does not keep an event as it was asked to, where the user can do something about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum EventProblem {
    /// One meeting of a series would be on or beyond the day of the one before or after it
    /// (`ErrorOccurrenceCrossingBoundary`).
    MeetsNeighbour,
    /// It was changed by somebody else in the same moment (`412`, `ErrorIrresolvableConflict`): read it again.
    ChangedMeanwhile,
    /// Somebody's calendar has more than 1,000 entries in the span that was asked about (`5006`): ask for a
    /// shorter one.
    TooManyEntries,
}

impl GraphError {
    /// What about an event is wrong, when Outlook said so with a code.
    #[must_use]
    pub fn event_problem(&self) -> Option<EventProblem> {
        let answer = self.service_error()?;
        if answer.has_code("ErrorOccurrenceCrossingBoundary") {
            Some(EventProblem::MeetsNeighbour)
        } else if answer.status() == 412
            || answer.has_code("ErrorIrresolvableConflict")
            || answer.has_code("ErrorStaleObject")
        {
            Some(EventProblem::ChangedMeanwhile)
        } else if answer.has_code("5006") {
            Some(EventProblem::TooManyEntries)
        } else {
            None
        }
    }
}

impl<T: AccessTokens> GraphClient<T> {
    /// Creates an event in a calendar. **With people in it, they are invited.**
    ///
    /// `transaction` is stored before this is called, and stays that event's until it is known to be there.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]: [`GraphError::InvalidInput`] for what makes no sense ([`EventDraft::check`]), and
    /// nothing was sent; [`GraphError::OutcomeUnknown`] when nobody knows whether it was created: ask
    /// [`GraphClient::settle_new_event`].
    pub async fn create_event(
        &self,
        calendar: &CalendarPlace,
        event: &EventDraft,
        transaction: &TransactionId,
    ) -> Result<EventRecord, GraphError> {
        let mut body = event.to_json()?;
        body["transactionId"] = json!(transaction.as_str());
        let call = Call::post(self.calendar_url(calendar, &["events"]), Repeat::Never)
            .prefer(IMMUTABLE_IDS)
            .prefer(IN_UTC)
            .json(&body);
        self.answer(&call, parse_record).await
    }

    /// Whether an event whose answer was lost was created after all: looks for its [`TransactionId`] where it
    /// would be. `None` when it is not there; it may then be created again with the same id.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]. When something in the calendar at that time cannot be read, nobody can say that the
    /// event is not there, and this is an error too.
    pub async fn settle_new_event(
        &self,
        calendar: &CalendarPlace,
        event: &EventDraft,
        transaction: &TransactionId,
    ) -> Result<Option<EventRecord>, GraphError> {
        let start = match moments(&event.time) {
            Some(MeetingTime::Timed(span)) => span.start(),
            Some(MeetingTime::AllDay { first, .. }) => first.utc_midnight(),
            None => return Err(GraphError::InvalidInput("an event without a time")),
        };
        let around =
            |days: i64| Timestamp::from_unix_millis(start.unix_millis().saturating_add(days * DAY));
        let span = TimeSpan::new(around(-1), around(2)).unwrap_or_else(|| unreachable!("in order"));
        let found = self.events_in(calendar, span).await?;
        let is_it =
            |record: &EventRecord| record.transaction.as_deref() == Some(transaction.as_str());
        let mut series: Vec<EventId> = Vec::new();
        for record in found.events {
            if record.event.series_id.is_none() && is_it(&record) {
                return Ok(Some(record));
            }
            // The name is the series' own; whether its meetings carry it is said nowhere.
            if let Some(of) = record.event.series_id
                && !series.contains(&of)
            {
                series.push(of);
            }
        }
        if event.rule.is_some() {
            for id in series {
                if let Some(record) = self.whole_event(calendar, &id).await?
                    && is_it(&record)
                {
                    return Ok(Some(record));
                }
            }
        }
        if found.unreadable > 0 {
            return Err(unexpected(200, "an event of the calendar makes no sense"));
        }
        Ok(None)
    }

    /// Changes an event, a whole series, or one meeting of a series (each by its own id). With people in it,
    /// they get an update.
    ///
    /// `known` is the event as the user saw it when they began to change it: what somebody else changed since
    /// is not written over but returned ([`ChangeOutcome::ChangedElsewhere`]).
    ///
    /// - In a body, what Teams put there is kept; the words above it are the user's.
    /// - A meeting held online stays so, whatever is asked.
    /// - Changing a series puts back meetings that differed from it, as Outlook does when its time or pattern
    ///   changes; [`GraphClient::series_exceptions`] says which there are.
    /// - The description can be changed only when `known` has the old one ([`EventRecord::body`]; a list brings
    ///   none): nobody could say otherwise what is written over. The people only when all of them could be read
    ///   ([`EventRecord::unread_people`]); the places likewise ([`EventRecord::unread_places`]).
    /// - Of somebody else's meeting only what is the user's own can be changed ([`EventChanges::is_own`]).
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]: [`GraphError::InvalidInput`] for what makes no sense, and nothing was sent;
    /// [`GraphError::CheckAgain`] when the change could not leave in time after the look, several times;
    /// a throttled change ([`ErrorKind::Throttled`](crate::ErrorKind::Throttled)) was not made and may be asked
    /// for again after the wait;
    /// [`GraphError::OutcomeUnknown`] when nobody knows whether it was done
    /// ([`GraphClient::settle_change`]). [`GraphError::event_problem`] says more about a refusal.
    pub async fn change_event(
        &self,
        calendar: &CalendarPlace,
        known: &EventRecord,
        changes: &EventChanges,
    ) -> Result<ChangeOutcome, GraphError> {
        check_change(known, changes)?;
        let mut body = changes.to_json()?;
        for look in 1.. {
            let Some(now) = self.whole_event(calendar, &known.event.id).await? else {
                return Ok(ChangeOutcome::Gone);
            };
            // Before the key is trusted to be the same: it is not always said.
            let is_same = known.change_key.is_some() && known.change_key == now.change_key;
            if !is_same && known.was_changed_in(&now) {
                return Ok(ChangeOutcome::ChangedElsewhere(Box::new(now)));
            }
            if changes.body.is_some() && now.body.is_none() {
                return Err(unexpected(200, "the event came without its description"));
            }
            if let Some(kept) = body_to_send(&now, changes)? {
                body["body"] = kept;
            }
            let url = self.event_url(calendar, &known.event.id, &[]);
            let call = Call::patch(url, Repeat::Checked)
                .prefer(IMMUTABLE_IDS)
                .prefer(IN_UTC)
                .json(&body);
            match self.answer(&call, parse_record).await {
                Ok(record) => return Ok(ChangeOutcome::Changed(Box::new(record))),
                Err(GraphError::CheckAgain) if look < LOOKS => {}
                Err(error) if error.is_missing_item() => return Ok(ChangeOutcome::Gone),
                Err(error) => return Err(in_doubt(error)),
            }
        }
        unreachable!("the last look ends it")
    }

    /// Whether a change whose answer was lost was made after all. Of a description only the words are compared.
    /// [`Settled::NotDone`] can be wrong about one Exchange wrote anew; changing it again does no harm but another
    /// update.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`].
    pub async fn settle_change(
        &self,
        calendar: &CalendarPlace,
        event: &EventId,
        changes: &EventChanges,
    ) -> Result<Settled, GraphError> {
        Ok(match self.whole_event(calendar, event).await? {
            None => Settled::Gone,
            Some(record) if changes.are_in(&record) => Settled::Done(Box::new(record)),
            Some(record) => Settled::NotDone(Box::new(record)),
        })
    }

    /// Cancels a meeting the user organises, or one meeting of a series, and tells everybody, with a few words
    /// or none. Exchange moves it to Deleted Items.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]: [`GraphError::InvalidInput`] when the user does not organise it;
    /// [`GraphError::OutcomeUnknown`] when nobody knows whether everybody was told
    /// ([`GraphClient::settle_cancellation`]).
    pub async fn cancel_event(
        &self,
        calendar: &CalendarPlace,
        event: &EventRecord,
        comment: &str,
    ) -> Result<(), GraphError> {
        if !event.is_own() {
            return Err(GraphError::InvalidInput(
                "only its organiser can cancel a meeting",
            ));
        }
        let url = self.event_url(calendar, &event.event.id, &["cancel"]);
        let call = Call::post(url, Repeat::Never)
            .prefer(IMMUTABLE_IDS)
            .json(&json!({ "Comment": comment }));
        self.done(&call).await
    }

    /// Whether a cancellation whose answer was lost was made after all: the meeting is gone, or says that it
    /// is cancelled.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`].
    pub async fn settle_cancellation(
        &self,
        calendar: &CalendarPlace,
        event: &EventId,
    ) -> Result<Settled, GraphError> {
        Ok(match self.whole_event(calendar, event).await? {
            None => Settled::Gone,
            Some(record) if record.event.is_cancelled => Settled::Done(Box::new(record)),
            Some(record) => Settled::NotDone(Box::new(record)),
        })
    }

    /// Deletes an event of the user's own without people, one meeting of such a series, or somebody else's
    /// meeting from the user's calendar without a word to its organiser. One that is gone is a success.
    ///
    /// **Not a meeting of the user's own with people**: Exchange would send everybody a cancellation, so
    /// that is [`GraphClient::cancel_event`]. Whether there are any is looked at right before, in the single
    /// meetings of a series too: somebody may have been invited on another device. Everything else that changed
    /// meanwhile is no reason to stop; the event is to go. Somebody else's meeting is better declined
    /// ([`GraphClient::answer_meeting`]), which takes it out of the calendar as well and tells them.
    ///
    /// Microsoft's pages do not say whether a series without changed meetings comes with an empty list of them or with
    /// none. Without the list, the meetings themselves are read, for ten years from now; of a series that goes on for
    /// longer the answer is [`EventDeletion::NotKnown`].
    ///
    /// # Errors
    ///
    /// Any [`GraphError`] but "not found": [`GraphError::InvalidInput`] when Outlook does not say who is
    /// invited; [`GraphError::CheckAgain`] when it could not leave in time after the look, several times;
    /// [`GraphError::OutcomeUnknown`] when nobody knows whether it was done. After any of them it may be asked for
    /// again.
    pub async fn delete_event(
        &self,
        calendar: &CalendarPlace,
        event: &EventId,
    ) -> Result<EventDeletion, GraphError> {
        self.delete_looking(calendar, event, false).await
    }

    /// Deletes a series after [`EventDeletion::NotKnown`], when the user was told that somebody invited to a meeting
    /// more than ten years ahead would get a cancellation. Everything else is as with
    /// [`GraphClient::delete_event`]: people found by now still stop it.
    ///
    /// # Errors
    ///
    /// As [`GraphClient::delete_event`].
    pub async fn delete_series_anyway(
        &self,
        calendar: &CalendarPlace,
        series: &EventId,
    ) -> Result<EventDeletion, GraphError> {
        self.delete_looking(calendar, series, true).await
    }

    async fn delete_looking(
        &self,
        calendar: &CalendarPlace,
        event: &EventId,
        takes_the_unknown: bool,
    ) -> Result<EventDeletion, GraphError> {
        // The series whose meetings were read one by one, as it was then.
        let mut read_through: Option<EventRecord> = None;
        // One look more than for a change: reading a series through takes one.
        for _ in 0..=LOOKS {
            // The time it may take counts from before the first look.
            let url = self.event_url(calendar, event, &[]);
            let call = Call::delete_checked(url).prefer(IMMUTABLE_IDS);
            let Some(now) = self.whole_event(calendar, event).await? else {
                return Ok(EventDeletion::Deleted);
            };
            if now.is_bare {
                return Err(GraphError::InvalidInput(
                    "it is not known whether anybody is invited to this meeting",
                ));
            }
            if now.is_own() && tells(&now) {
                return Ok(EventDeletion::HasPeople(vec![now]));
            }
            if now.is_own() && now.event.kind == EventKind::Series {
                let Some(series) = self.with_exceptions(calendar, event).await? else {
                    return Ok(EventDeletion::Deleted);
                };
                let meetings = match self.changed_with_people(&series).await? {
                    Some(meetings) => meetings,
                    None if read_through.as_ref() == Some(&now) => Vec::new(),
                    None => {
                        let (found, is_all) = match self.meetings_with_people(calendar, &now).await
                        {
                            Err(error) if error.is_missing_item() => {
                                return Ok(EventDeletion::Deleted);
                            }
                            found => found?,
                        };
                        if found.is_empty() && !is_all && !takes_the_unknown {
                            return Ok(EventDeletion::NotKnown);
                        }
                        if found.is_empty() {
                            // That took its time: look again whether the series is still the same.
                            read_through = Some(now);
                            continue;
                        }
                        found
                    }
                };
                if !meetings.is_empty() {
                    return Ok(EventDeletion::HasPeople(meetings));
                }
            }
            match self.gone(&call).await {
                Ok(()) => return Ok(EventDeletion::Deleted),
                Err(GraphError::CheckAgain) => {}
                Err(error) => return Err(in_doubt(error)),
            }
        }
        Err(GraphError::CheckAgain)
    }

    /// Hands an invitation on to more people, with a few words or none. On a work account Exchange tells the
    /// organiser and puts them on their list ("not available when forwarding from an Outlook.com account").
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]: [`GraphError::InvalidInput`] without anybody to send it to;
    /// [`GraphError::OutcomeUnknown`] when nobody knows whether it was sent, and nothing can find out.
    pub async fn forward_event(
        &self,
        calendar: &CalendarPlace,
        event: &EventId,
        to: &[Mailbox],
        comment: &str,
    ) -> Result<(), GraphError> {
        if to.is_empty() {
            return Err(GraphError::InvalidInput(
                "an invitation is handed on to somebody",
            ));
        }
        let to = to
            .iter()
            .map(|person| Ok(json!({ "EmailAddress": email_address(person)? })))
            .collect::<Result<Vec<_>, GraphError>>()?;
        let call = Call::post(self.event_url(calendar, event, &["forward"]), Repeat::Never)
            .prefer(IMMUTABLE_IDS)
            .json(&json!({ "ToRecipients": to, "Comment": comment }));
        self.done(&call).await
    }
}

/// Whether deleting this event of the user's own tells anybody.
pub(super) fn tells(event: &EventRecord) -> bool {
    event.has_people() && !event.event.is_cancelled
}

/// Whether `changes` can be asked for of `known`.
fn check_change(known: &EventRecord, changes: &EventChanges) -> Result<(), GraphError> {
    let refused = |why| Err(GraphError::InvalidInput(why));
    if changes.is_empty() {
        return refused("nothing to change");
    }
    if known.is_bare {
        return refused("this meeting is not known well enough to change it");
    }
    if changes.body.is_some() && known.body.is_none() {
        return refused("the description that would be written over was never read");
    }
    if changes.people.is_some() && known.unread_people > 0 {
        return refused("somebody is invited who cannot be read, and would be uninvited");
    }
    if changes.places.is_some() && known.unread_places > 0 {
        return refused("this event has a place that cannot be read, and it would be lost");
    }
    if !known.is_own() && !changes.is_own() {
        return refused("only its organiser can change a meeting");
    }
    let is_series = known.event.kind == EventKind::Series;
    if matches!(
        known.event.kind,
        EventKind::Occurrence | EventKind::Exception
    ) && changes.rule.is_some()
    {
        return refused("one meeting of a series does not repeat");
    }
    if is_series
        && changes.rule.is_none()
        && let (Some(time), Some(rule)) = (&changes.time, &known.rule)
        && time.day() != Some(rule.recurrence.starts)
    {
        return refused("a series on other days needs its rule changed too");
    }
    if let Some(Some(rule)) = &changes.rule
        && changes.time.is_none()
        && known.clock().and_then(|time| time.day()) != Some(rule.recurrence.starts)
    {
        return refused("a series does not start on the day of its first meeting");
    }
    Ok(())
}

/// The body to send so that an online meeting can still be joined; `None` when the one asked for is right as it
/// is, or none is.
fn body_to_send(
    now: &EventRecord,
    changes: &EventChanges,
) -> Result<Option<serde_json::Value>, GraphError> {
    let (true, Some(new)) = (now.is_online, &changes.body) else {
        return Ok(None);
    };
    let link = now.event.join_link.as_ref();
    if link.is_some_and(|link| has_link(new, link)) {
        return Ok(None);
    }
    let kept = now.body.as_ref().and_then(|old| {
        let body = with_own_words(old, new)?;
        // Nothing of what was there is lost.
        let is_whole = link.is_none_or(|link| !has_link(old, link) || has_link(&body, link));
        is_whole.then_some(body)
    });
    let Some(kept) = kept else {
        return Err(GraphError::InvalidInput(
            "the words of this online meeting cannot be changed without losing the way to join it",
        ));
    };
    let written = EventChanges {
        body: Some(kept),
        ..EventChanges::default()
    };
    Ok(written.to_json()?.get("body").cloned())
}
