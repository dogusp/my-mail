//! Making, changing, answering, cancelling and moving an event.
//!
//! **Every change is made on what is there now.** The event is read again, compared with what the user saw,
//! and written with `If-Match`: "If the `ETag` has changed … the modification fails with a 412 status code"
//! (<https://developers.google.com/workspace/calendar/api/guides/version-resources>). So nothing of somebody
//! else's is written over, and a request that arrives twice does nothing the second time.
//!
//! **A lost answer is looked into**, by reading the event: a new one is found by the id it was given
//! beforehand (<https://developers.google.com/workspace/calendar/api/v3/reference/events/insert>).

use my_mail_gmail::service::ServiceRequest;
use my_mail_gmail::{AccessTokens, ErrorKind};
use my_mail_ical::Answer;
use reqwest::Method;
use serde_json::{Map, Value, json};

use super::draft::{EventChanges, EventDraft};
use super::range::{EventChange, change};
use super::record::{Entry, EventKind, EventRecord, Special, parse};
use super::repeats::Repeats;
use crate::client::CalendarClient;
use crate::error::{GoogleError, Service};
use crate::ids::{CalendarId, EventId};
use crate::text::many_lines;

/// How often a change is tried again on a newer version before it is given up.
pub(super) const TRIES: usize = 4;
/// "Note that each patch request consumes three quota units."
const PATCH_UNITS: u32 = 3;

/// Whether Google tells people about a change by mail (`sendUpdates`). It is the user's own choice each
/// time; there is no default.
///
/// Whatever is chosen, the event itself changes in the calendars of the invited who use Google, and "some
/// emails might still be sent".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tell {
    /// All the invited.
    Everybody,
    /// Only those who do not use Google's calendar, who would not hear of it otherwise.
    OnlyOutside,
    /// Nobody.
    Nobody,
}

impl Tell {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Everybody => "all",
            Self::OnlyOutside => "externalOnly",
            Self::Nobody => "none",
        }
    }
}

/// What became of a change.
#[derive(Debug, Clone, PartialEq)]
pub enum ChangeOutcome {
    /// It was made; this is the event now.
    Changed(Box<EventRecord>),
    /// Nothing was changed: the event is not what the user saw. Show them this one, and call again with it if
    /// they still want the change.
    ChangedElsewhere(Box<EventRecord>),
    /// The event is not there any more, whoever took it away. A calendar that cannot be reached any more is an
    /// error instead ([`ErrorKind::NotFound`]): of its events nothing is known.
    Gone,
}

/// What became of something whose answer was lost.
#[derive(Debug, Clone, PartialEq)]
pub enum Settled {
    /// It was done; this is the event.
    Done(Box<EventRecord>),
    /// It was not done: it may be asked for again, with the same id.
    NotDone,
    /// It was done and undone since. Not to be asked for again.
    Gone,
}

/// How one request for a change went.
pub(super) enum Attempt {
    /// It was made; this is the event now, `None` when it is there no more.
    Done(Option<Box<EventRecord>>),
    /// Look again: the event was another one meanwhile, or, with an error, nobody knows whether it was made.
    Again(Option<GoogleError>),
}

/// What the calendar has under an id.
enum Found {
    Event(Box<EventRecord>),
    /// It was there: "cancelled events … are returned" by their id for some time.
    Cancelled,
    Nothing,
}

impl<T: AccessTokens> CalendarClient<T> {
    pub(crate) fn events<'a>(
        &self,
        method: Method,
        calendar: &'a CalendarId,
        more: impl IntoIterator<Item = &'a str>,
    ) -> ServiceRequest {
        let segments = ["calendars", calendar.as_str(), "events"];
        self.service
            .request(method, segments.into_iter().chain(more))
    }

    /// A request that changes something: people are told as chosen, and nothing Google knows of is dropped
    /// because the client is thought not to know it.
    fn writing(request: ServiceRequest, tell: Tell) -> ServiceRequest {
        request
            .query("sendUpdates", tell.name())
            .query("conferenceDataVersion", "1")
            .query("supportsAttachments", "true")
    }

    async fn find(
        &self,
        calendar: &CalendarId,
        id: &EventId,
        zone: &str,
    ) -> Result<Found, GoogleError> {
        let Some(answer) = self.said(calendar, id).await? else {
            return Ok(Found::Nothing);
        };
        match parse(answer, zone) {
            Entry::Event(event) => Ok(Found::Event(event)),
            Entry::Cancelled(_) => Ok(Found::Cancelled),
            Entry::Unreadable(_) => Err(UNREADABLE),
        }
    }

    /// What Google says of an event; `None` when it is not there and its calendar is.
    async fn said(
        &self,
        calendar: &CalendarId,
        id: &EventId,
    ) -> Result<Option<Value>, GoogleError> {
        let request = self.events(Method::GET, calendar, [id.as_str()]);
        match self.json(request).await {
            Ok(answer) => Ok(Some(answer)),
            Err(error) if error.kind() == ErrorKind::NotFound => {
                // "404 … the user attempts to access a calendar that they don't have access to" reads the same. Of
                // an event nobody can look for nothing is known.
                let calendar = self
                    .events(Method::GET, calendar, [])
                    .query("maxResults", "1");
                self.json(calendar).await?;
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    /// One event as it is now; `None` when it is not there (any more). `zone` is the calendar's
    /// ([`Calendar::zone`](crate::Calendar::zone)), for an event that names none.
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`].
    pub async fn event(
        &self,
        calendar: &CalendarId,
        id: &EventId,
        zone: &str,
    ) -> Result<Option<EventRecord>, GoogleError> {
        Ok(match self.find(calendar, id, zone).await? {
            Found::Event(event) => Some(*event),
            Found::Cancelled | Found::Nothing => None,
        })
    }

    /// The same as a round would say it, one that was called off or cannot be read included. A meeting that differs from
    /// its series is one here; one that does not is said with the id Google gives it. `zone` as with [`Self::event`].
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`]; [`ErrorKind::NotFound`] is about the calendar.
    pub async fn event_now(
        &self,
        calendar: &CalendarId,
        id: &EventId,
        zone: &str,
    ) -> Result<EventChange, GoogleError> {
        let Some(answer) = self.said(calendar, id).await? else {
            return Ok(EventChange::Removed { id: id.clone() });
        };
        Ok(change(parse(answer, zone))
            .unwrap_or_else(|| EventChange::Unreadable { id: id.clone() }))
    }

    /// Makes an event with the id `id` ([`EventId::random`], stored beforehand). With people in it they are
    /// invited, and get a mail as `tell` says.
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`]. After [`ErrorKind::OutcomeUnknown`] call [`CalendarClient::settle_new_event`]
    /// before anything else. A second call with the same id never makes a second event.
    pub async fn create_event(
        &self,
        calendar: &CalendarId,
        draft: &EventDraft,
        id: &EventId,
        tell: Tell,
    ) -> Result<EventRecord, GoogleError> {
        let zone = draft.start.zone().unwrap_or("UTC");
        let request = self
            .events(Method::POST, calendar, [])
            .body(&draft.to_json(id)?);
        let mut request = Self::writing(request, tell).never_twice();
        if draft.has_label() {
            request = request.query("eventLabelVersion", "1");
        }
        match self.json(request).await {
            Ok(answer) => match parse(answer, zone) {
                Entry::Event(event) => Ok(*event),
                // It is there; what it says can be read again.
                _ => Err(UNREADABLE.in_doubt()),
            },
            // "409: The requested identifier already exists": an earlier request had arrived.
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                // It may be there, so a look that fails says nothing against it.
                let there = self.find(calendar, id, zone).await;
                match there.map_err(GoogleError::in_doubt)? {
                    Found::Event(event) => Ok(*event),
                    Found::Cancelled | Found::Nothing => Err(error),
                }
            }
            Err(error) => Err(error),
        }
    }

    /// What became of [`CalendarClient::create_event`] when its answer was lost.
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`]: then it is still not known.
    pub async fn settle_new_event(
        &self,
        calendar: &CalendarId,
        id: &EventId,
        zone: &str,
    ) -> Result<Settled, GoogleError> {
        Ok(match self.find(calendar, id, zone).await? {
            Found::Event(event) => Settled::Done(event),
            Found::Cancelled => Settled::Gone,
            Found::Nothing => Settled::NotDone,
        })
    }

    /// Changes an event, or one meeting of a series by its own id. `seen` is the event as the user saw it.
    ///
    /// Answers that came in meanwhile are no conflict, and what is the user's own ([`EventChanges::is_own`])
    /// is changed whatever else happened. A lost answer is looked into here.
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`]; [`GoogleError::InvalidInput`] when it is not the user's to change, and nothing
    /// was sent. After [`ErrorKind::OutcomeUnknown`] calling it again with the same `seen` is safe: it finds
    /// out first.
    pub async fn change_event(
        &self,
        calendar: &CalendarId,
        seen: &EventRecord,
        changes: &EventChanges,
        tell: Tell,
    ) -> Result<ChangeOutcome, GoogleError> {
        let is_own = changes.is_own();
        // An online meeting is no part of the comparison otherwise, as Google goes on making it by itself.
        let is_other = |now: &EventRecord| {
            (!is_own && seen.differs_from(now))
                || (changes.online.is_some() && seen.is_held_elsewhere(now))
        };
        self.guarded(calendar, seen, is_other, |now, in_doubt| {
            let patch = changes.patch(now, in_doubt)?;
            if !patch.is_empty() && !is_own && !now.can_be_changed() {
                return Err(GoogleError::InvalidInput(
                    "only its organiser can change this event",
                ));
            }
            Ok(self.patching(calendar, now, patch, tell))
        })
        .await
    }

    /// Answers an invitation, to one meeting or a whole series, with a few words for the organiser. Only the
    /// user's own entry is sent ("this can be used to only update the participant's response",
    /// `attendeesOmitted`).
    ///
    /// # Errors
    ///
    /// As [`CalendarClient::change_event`]; [`GoogleError::InvalidInput`] when the user is not among the
    /// invited: they may be through a group, which only a mail can answer.
    pub async fn answer_event(
        &self,
        calendar: &CalendarId,
        seen: &EventRecord,
        answer: Answer,
        note: &str,
        tell: Tell,
    ) -> Result<ChangeOutcome, GoogleError> {
        let answer_name = match answer {
            Answer::Accepted => "accepted",
            Answer::Declined => "declined",
            Answer::Tentative => "tentative",
            Answer::NeedsAction => "needsAction",
            Answer::Delegated => {
                return Err(GoogleError::InvalidInput(
                    "Google has no way to send somebody else",
                ));
            }
        };
        let note = many_lines(note);
        self.guarded(
            calendar,
            seen,
            |now| seen.differs_from(now),
            |now, _| {
                let mut entry = now
                    .own_entry()
                    .ok_or(GoogleError::InvalidInput("the user is not invited by name"))?
                    .clone();
                if now.answer == Some(answer) && now.answer_note == note {
                    return Ok(None);
                }
                entry["responseStatus"] = json!(answer_name);
                entry["comment"] = json!(note);
                let mut patch = Map::new();
                patch.insert("attendeesOmitted".to_owned(), json!(true));
                patch.insert("attendees".to_owned(), json!([entry]));
                Ok(self.patching(calendar, now, patch, tell))
            },
        )
        .await
    }

    /// Deletes an event or one meeting of a series. One's own is cancelled for everybody, somebody else's
    /// goes from this calendar alone. [`ChangeOutcome::Gone`] is the success, and there is no
    /// [`ChangeOutcome::Changed`].
    ///
    /// Google takes no words with it: they go by mail.
    ///
    /// # Errors
    ///
    /// As [`CalendarClient::change_event`].
    pub async fn delete_event(
        &self,
        calendar: &CalendarId,
        seen: &EventRecord,
        tell: Tell,
    ) -> Result<ChangeOutcome, GoogleError> {
        let deleted = |now: &EventRecord, _| {
            let request = self
                .events(Method::DELETE, calendar, [now.id.as_str()])
                .query("sendUpdates", tell.name());
            Ok(Some((request, false)))
        };
        self.guarded(calendar, seen, |now| seen.differs_from(now), deleted)
            .await
    }

    /// Takes the meeting that was to begin at `at`, and all later ones, out of a series.
    ///
    /// # Errors
    ///
    /// As [`CalendarClient::change_event`]; [`GoogleError::InvalidInput`] when there is no such meeting or it
    /// is the first: then the whole series is meant.
    pub async fn end_series(
        &self,
        calendar: &CalendarId,
        seen: &EventRecord,
        at: &my_mail_ical::CalendarTime,
        tell: Tell,
    ) -> Result<ChangeOutcome, GoogleError> {
        let repeats = seen.repeats.as_ref();
        let before = repeats.and_then(|repeats| repeats.before(&seen.start, &seen.end, at));
        if before.is_none() {
            return Err(GoogleError::InvalidInput(
                "nothing is left of the series before this meeting, or it has no such meeting",
            ));
        }
        self.guarded(
            calendar,
            seen,
            |now| seen.differs_from(now),
            |now, _| {
                let is_over = now
                    .repeats
                    .as_ref()
                    .is_some_and(|repeats| !repeats.goes_on_from(&now.start, &now.end, at));
                if is_over {
                    return Ok(None);
                }
                self.ending(calendar, now, at, tell).map(Some)
            },
        )
        .await
    }

    /// The request that ends a series before `at`.
    fn ending(
        &self,
        calendar: &CalendarId,
        now: &EventRecord,
        at: &my_mail_ical::CalendarTime,
        tell: Tell,
    ) -> Result<(ServiceRequest, bool), GoogleError> {
        if !now.can_be_changed() {
            return Err(GoogleError::InvalidInput(
                "only its organiser can change this event",
            ));
        }
        let repeats = now.repeats.as_ref();
        let before: Repeats = repeats
            .and_then(|repeats| repeats.before(&now.start, &now.end, at))
            .ok_or(GoogleError::InvalidInput(
                "the series has no such meeting any more",
            ))?;
        let mut patch = Map::new();
        patch.insert("recurrence".to_owned(), before.to_json());
        self.patching(calendar, now, patch, tell)
            .ok_or(GoogleError::InvalidInput("nothing to change"))
    }

    /// Asks once for the series as it is `now` to end before `at`, for a caller who looks at more than the
    /// series before every attempt.
    pub(super) async fn end_once(
        &self,
        calendar: &CalendarId,
        now: &EventRecord,
        at: &my_mail_ical::CalendarTime,
        tell: Tell,
    ) -> Result<Attempt, GoogleError> {
        let request = self.ending(calendar, now, at, tell)?;
        let zone = now.start.zone().unwrap_or("UTC");
        self.attempt(now, request, zone).await
    }

    /// Sends one request on condition that the event is still as it is `now`.
    async fn attempt(
        &self,
        now: &EventRecord,
        (request, has_answer): (ServiceRequest, bool),
        zone: &str,
    ) -> Result<Attempt, GoogleError> {
        if now.version.is_empty() {
            return Err(GoogleError::UnexpectedAnswer {
                service: Service::Calendar,
                problem: "an event has no version",
            });
        }
        let request = request
            .if_version(&now.version)
            .map_err(GoogleError::request(Service::Calendar))?
            .never_twice();
        let answer = if has_answer {
            self.json(request).await.map(Some)
        } else {
            self.done(request).await.map(|()| None)
        };
        match answer {
            Ok(None) => Ok(Attempt::Done(None)),
            Ok(Some(answer)) => Ok(match parse(answer, zone) {
                Entry::Event(event) => Attempt::Done(Some(event)),
                Entry::Cancelled(_) => Attempt::Done(None),
                // It was done; the next look says what it is now.
                Entry::Unreadable(_) => Attempt::Again(Some(UNREADABLE.in_doubt())),
            }),
            // Another version since it was read, which may be ours.
            Err(error) if error.status() == Some(412) => Ok(Attempt::Again(None)),
            Err(error) if error.kind() == ErrorKind::OutcomeUnknown => {
                Ok(Attempt::Again(Some(error)))
            }
            // The event is gone, or the calendar: the next look says which.
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Attempt::Again(None)),
            Err(error) => Err(error),
        }
    }

    fn patching(
        &self,
        calendar: &CalendarId,
        now: &EventRecord,
        patch: Map<String, Value>,
        tell: Tell,
    ) -> Option<(ServiceRequest, bool)> {
        if patch.is_empty() {
            return None;
        }
        let request = self
            .events(Method::PATCH, calendar, [now.id.as_str()])
            .units(PATCH_UNITS)
            .body(&Value::Object(patch));
        Some((Self::writing(request, tell), true))
    }

    /// Reads the event, compares it with what was seen, and sends what `plan` makes of it on condition that it
    /// is still that version; again on a newer version, and after a lost answer. `plan` gives nothing when
    /// all is as wanted, and gets to know whether a request may have arrived already.
    async fn guarded(
        &self,
        calendar: &CalendarId,
        seen: &EventRecord,
        is_other: impl Fn(&EventRecord) -> bool,
        plan: impl Fn(&EventRecord, bool) -> Result<Option<(ServiceRequest, bool)>, GoogleError>,
    ) -> Result<ChangeOutcome, GoogleError> {
        let zone = seen.start.zone().unwrap_or("UTC");
        let mut doubt: Option<GoogleError> = None;
        for _ in 0..TRIES {
            let now = match self.find(calendar, &seen.id, zone).await {
                Ok(Found::Event(now)) => now,
                Ok(Found::Cancelled | Found::Nothing) => return Ok(ChangeOutcome::Gone),
                // Of a request on its way nobody knows more than before.
                Err(error) => return Err(doubt.unwrap_or(error)),
            };
            let planned = plan(&now, doubt.is_some());
            // What was asked for is there: by us, or by somebody who wanted the same.
            if let Ok(None) = planned {
                return Ok(ChangeOutcome::Changed(now));
            }
            if is_other(&now) {
                return Ok(ChangeOutcome::ChangedElsewhere(now));
            }
            let Some(request) = planned? else {
                return Ok(ChangeOutcome::Changed(now));
            };
            match self.attempt(&now, request, zone).await {
                Ok(Attempt::Done(Some(event))) => return Ok(ChangeOutcome::Changed(event)),
                Ok(Attempt::Done(None)) => return Ok(ChangeOutcome::Gone),
                Ok(Attempt::Again(error)) => doubt = error.or(doubt),
                Err(error) => return Err(doubt.unwrap_or(error)),
            }
        }
        if let Some(doubt) = doubt {
            return Err(doubt);
        }
        match self.find(calendar, &seen.id, zone).await? {
            Found::Event(now) => Ok(ChangeOutcome::ChangedElsewhere(now)),
            Found::Cancelled | Found::Nothing => Ok(ChangeOutcome::Gone),
        }
    }

    /// Moves an event or a whole series to another of the user's calendars, which becomes its organiser.
    ///
    /// Google has no condition for it, so a change made in the instant between the look and the move moves
    /// too; nothing is lost by it.
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`]; [`GoogleError::InvalidInput`] for what cannot be moved. After
    /// [`ErrorKind::OutcomeUnknown`] call [`CalendarClient::settle_move`].
    pub async fn move_event(
        &self,
        from: &CalendarId,
        seen: &EventRecord,
        to: &CalendarId,
        tell: Tell,
    ) -> Result<ChangeOutcome, GoogleError> {
        let is_one_of_many = matches!(seen.kind, EventKind::Occurrence { .. });
        if is_one_of_many || seen.special != Special::None || !seen.is_own() || from == to {
            return Err(GoogleError::InvalidInput(
                "only an ordinary event of one's own can be moved, and a series only whole",
            ));
        }
        let zone = seen.start.zone().unwrap_or("UTC");
        let Some(now) = self.event(from, &seen.id, zone).await? else {
            return Ok(ChangeOutcome::Gone);
        };
        if seen.differs_from(&now) {
            return Ok(ChangeOutcome::ChangedElsewhere(Box::new(now)));
        }
        let request = self
            .events(Method::POST, from, [seen.id.as_str(), "move"])
            .query("destination", to.as_str())
            .query("sendUpdates", tell.name())
            .never_twice();
        match self.json(request).await {
            Ok(answer) => match parse(answer, zone) {
                Entry::Event(event) => Ok(ChangeOutcome::Changed(event)),
                _ => Err(UNREADABLE.in_doubt()),
            },
            Err(error) => Err(error),
        }
    }

    /// What became of [`CalendarClient::move_event`] when its answer was lost: [`Settled::Done`] with the event
    /// in its new calendar, [`Settled::NotDone`] when it is where it was.
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`]: then it is still not known.
    pub async fn settle_move(
        &self,
        from: &CalendarId,
        id: &EventId,
        to: &CalendarId,
        zone: &str,
    ) -> Result<Settled, GoogleError> {
        // The other calendar may have been invited to it: only what is its own was moved there.
        if let Some(event) = self.event(to, id, zone).await?
            && event.is_own()
        {
            return Ok(Settled::Done(Box::new(event)));
        }
        Ok(match self.event(from, id, zone).await? {
            Some(_) => Settled::NotDone,
            None => Settled::Gone,
        })
    }
}

const UNREADABLE: GoogleError = GoogleError::UnexpectedAnswer {
    service: Service::Calendar,
    problem: "the event cannot be read",
};
