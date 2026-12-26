//! "This one and all later ones": a series cut in two.
//!
//! Google has no call for it, and says what not to do: "Don't modify instances individually when you want to
//! modify the entire recurring event, or 'this and following' instances. This creates lots of exceptions …
//! sending a high number of change notifications"
//! (<https://developers.google.com/workspace/calendar/api/guides/recurringevents>, read 2026-12-23). So a second series
//! begins at the cut and the first one ends before it, in this order: if the second step fails, meetings
//! stand twice for a while; the other way round they would be missing.
//!
//! **What is lost**, because the later meetings are new ones, is [`CutLosses`]: the user has to know it and agree
//! before anything is done. What was called off stays called off, and that is no loss.

use my_mail_gmail::AccessTokens;
use my_mail_ical::CalendarTime;

use super::draft::EventDraft;
use super::losses::{CutLosses, Since, called_off};
use super::range::SeriesExceptions;
use super::record::{EventKind, EventRecord};
use super::repeats::Repeats;
use super::time::zone_of;
use super::write::{Attempt, Settled, TRIES, Tell};
use crate::client::CalendarClient;
use crate::error::{GoogleError, Service};
use crate::ids::{CalendarId, EventId};

/// What became of a cut.
#[derive(Debug, Clone, PartialEq)]
pub enum CutOutcome {
    /// It was made; the second series is [`SeriesCut::created`].
    Cut {
        /// The first series now.
        first: Box<EventRecord>,
        /// What happened in the meantime and is not in the cut: **tell the user** unless it is nothing.
        since: Since,
    },
    /// The series or its single meetings are not what the user saw and agreed to. The first series was not
    /// ended. Make a new cut of these, with a new id, and ask again.
    ///
    /// When [`SeriesCut::created`] is there, the second series was made before that and the later meetings stand
    /// twice: delete it first ([`CalendarClient::delete_event`]). That is right only as the direct answer to
    /// this outcome; for an error see [`CalendarClient::split_series`].
    Outdated {
        /// The series as it is now.
        series: Box<EventRecord>,
        /// What its single meetings have of their own now.
        exceptions: SeriesExceptions,
    },
    /// The first series is not there any more. Nothing was made if [`SeriesCut::created`] is `None`; otherwise the
    /// second one stands alone.
    Gone,
}

/// A series on its way to be cut. Store it before [`CalendarClient::split_series`] is called, its
/// [`SeriesCut::id`] above all, keep it when that fails, and call it again with it: it goes on where it
/// stopped.
#[derive(Debug, Clone, PartialEq)]
pub struct SeriesCut {
    /// The series as the user saw it.
    pub series: EventRecord,
    /// What its single meetings had of their own then.
    pub exceptions: SeriesExceptions,
    /// When the first meeting of the second part was to begin.
    pub at: CalendarTime,
    /// The second series: as the first is so far, to be changed before it is sent.
    pub following: EventDraft,
    /// Its id.
    pub id: EventId,
    /// The second series, once it is there.
    pub created: Option<EventRecord>,
    /// It was asked for and nobody knows whether it is there.
    pub in_doubt: bool,
}

impl SeriesCut {
    /// Cuts `series` at the meeting that was to begin at `at`. `exceptions` are those of the series
    /// ([`CalendarClient::series_exceptions`]): later meetings that were called off stay so.
    ///
    /// `None` when there is no such meeting or it is the first (then the whole series is meant), when the
    /// series cannot be counted, when it is of a kind that cannot be made a second time, and when something about it
    /// cannot be read: somebody would be missing among the invited, or a meeting that was called off would be
    /// back.
    #[must_use]
    pub fn new(
        series: EventRecord,
        exceptions: SeriesExceptions,
        at: CalendarTime,
        id: EventId,
    ) -> Option<Self> {
        if series.kind != EventKind::Series || exceptions.unreadable > 0 {
            return None;
        }
        let own = zone_of(&series.start);
        let repeats = series.repeats.as_ref()?;
        let counted = repeats.without(&series.start, &series.end, &exceptions.left_out)?;
        let cut_at = counted.id_of(&at, &own)?;
        let (_, after) =
            counted.split_at(cut_at, "following", jiff::Timestamp::UNIX_EPOCH, &own)?;
        let first = after.master()?;
        let mut following = EventDraft::again(&series)?;
        following.start = first.start()?;
        following.end = first.end()?;
        following.repeats = Repeats::of(&after);
        Some(Self {
            series,
            exceptions,
            at,
            following,
            id,
            created: None,
            in_doubt: false,
        })
    }

    /// What is lost when it is cut: to be shown to the user, and to be handed to
    /// [`CalendarClient::split_series`] once they agreed.
    #[must_use]
    pub fn losses(&self) -> CutLosses {
        CutLosses::of(&self.series, &self.exceptions, &self.at)
    }

    /// Moves the second series: its first meeting goes from `start` to `end`, and its end and the days left
    /// out go with it. `false`, and nothing done, when it cannot be counted.
    pub fn move_following(&mut self, start: CalendarTime, end: CalendarTime) -> bool {
        let following = &mut self.following;
        let repeats = match &following.repeats {
            None => None,
            Some(repeats) => {
                let from = (&following.start, &following.end);
                let Some(moved) = repeats.moved(from, (&start, &end)) else {
                    return false;
                };
                Some(moved)
            }
        };
        (following.start, following.end, following.repeats) = (start, end, repeats);
        true
    }

    /// Whether the cut made of `now` would be another one than the one the user agreed to.
    fn is_outdated(
        &self,
        now: &EventRecord,
        exceptions: &SeriesExceptions,
        agreed: &CutLosses,
    ) -> bool {
        let losses = CutLosses::of(now, exceptions, &self.at);
        // Once the second series is there, one more answer is no reason to take it back: it is said afterwards.
        let is_agreed = losses.has_same_changes(agreed)
            && (self.created.is_some()
                || (losses.has_same_answers(agreed)
                    && losses.other == agreed.other
                    && !self.series.is_held_elsewhere(now)));
        self.series.differs_from(now)
            || called_off(&self.exceptions, &self.at) != called_off(exceptions, &self.at)
            || !is_agreed
    }
}

/// How a look at the first series ended.
enum Look {
    /// It and its single meetings are as they were.
    Same {
        now: Box<EventRecord>,
        exceptions: SeriesExceptions,
    },
    /// It ends before the cut already.
    Ended(Box<EventRecord>),
    /// There is nothing to go on with.
    Over(CutOutcome),
}

impl<T: AccessTokens> CalendarClient<T> {
    /// Begins the second series and ends the first one before it. `agreed` is what [`SeriesCut::losses`] said and the
    /// user agreed to.
    ///
    /// The series and its single meetings are read again before the second one is made and before every attempt to
    /// end the first one. Google has no condition for the two together, so they are read once more afterwards:
    /// what was called off or changed in between is in [`CutOutcome::Cut`]. Nothing is put right by
    /// itself, as people would be told of it.
    ///
    /// **When this fails**, whatever the error, call it again with the same `cut`: it finds out first what is
    /// there. A second series that is there is not made again, and a first one that ends before the cut is left as
    /// it is. After an error the first may have been ended, and the second be the only one that has the later meetings.
    /// So it may be deleted only when the error is not [`ErrorKind::OutcomeUnknown`](my_mail_gmail::ErrorKind::OutcomeUnknown)
    /// **and** the first was read again since and is as it was.
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`]; [`GoogleError::InvalidInput`] when `agreed` is not what this cut loses, when the
    /// series is not the user's to change, when nothing is left of it before the cut, or when somebody deleted
    /// the second one meanwhile.
    pub async fn split_series(
        &self,
        calendar: &CalendarId,
        cut: &mut SeriesCut,
        agreed: &CutLosses,
        tell: Tell,
    ) -> Result<CutOutcome, GoogleError> {
        if *agreed != cut.losses() {
            return Err(GoogleError::InvalidInput(
                "the user has not agreed to what this cut loses",
            ));
        }
        if !cut.series.can_be_changed() || !cut.series.is_own() {
            return Err(GoogleError::InvalidInput(
                "only its organiser can change this event",
            ));
        }
        let zone = cut.series.start.zone().unwrap_or("UTC").to_owned();
        if cut.created.is_none() && cut.in_doubt {
            match self.settle_new_event(calendar, &cut.id, &zone).await? {
                Settled::Done(created) => cut.created = Some(*created),
                Settled::NotDone => cut.in_doubt = false,
                Settled::Gone => {
                    return Err(GoogleError::InvalidInput(
                        "the second series was deleted meanwhile",
                    ));
                }
            }
        }
        if cut.created.is_none() {
            let repeats = cut.series.repeats.as_ref();
            let ends = repeats
                .and_then(|repeats| repeats.before(&cut.series.start, &cut.series.end, &cut.at));
            if ends.is_none() {
                return Err(GoogleError::InvalidInput(
                    "nothing is left of the series before the cut",
                ));
            }
            // Not from an old record: people may have come since, or a meeting been called off.
            match self.look(calendar, cut, agreed, &zone).await? {
                Look::Same { .. } => {}
                Look::Over(outcome) => return Ok(outcome),
                Look::Ended(now) => {
                    let exceptions = self.series_exceptions(calendar, &cut.series).await?;
                    return Ok(CutOutcome::Outdated {
                        series: now,
                        exceptions,
                    });
                }
            }
            // Before asking, for a caller who does not wait for the answer.
            cut.in_doubt = true;
            let created = self
                .create_event(calendar, &cut.following, &cut.id, tell)
                .await;
            match created {
                Ok(created) => cut.created = Some(created),
                Err(error) => {
                    cut.in_doubt = error.kind() == my_mail_gmail::ErrorKind::OutcomeUnknown;
                    return Err(error);
                }
            }
        }
        cut.in_doubt = false;
        self.end_first(calendar, cut, agreed, tell, &zone).await
    }

    /// Ends the first series, looking at all of it again before every attempt.
    async fn end_first(
        &self,
        calendar: &CalendarId,
        cut: &SeriesCut,
        agreed: &CutLosses,
        tell: Tell,
        zone: &str,
    ) -> Result<CutOutcome, GoogleError> {
        let mut doubt: Option<GoogleError> = None;
        for _ in 0..TRIES {
            let now = match self.look(calendar, cut, agreed, zone).await {
                Ok(Look::Same { now, .. }) => now,
                Ok(Look::Ended(first)) => return self.made(calendar, cut, agreed, first).await,
                Ok(Look::Over(outcome)) => return Ok(outcome),
                // Of a request on its way nobody knows more than before.
                Err(error) => return Err(doubt.unwrap_or(error)),
            };
            match self.end_once(calendar, &now, &cut.at, tell).await {
                Ok(Attempt::Done(Some(first))) => {
                    return self.made(calendar, cut, agreed, first).await;
                }
                Ok(Attempt::Done(None)) => return Ok(CutOutcome::Gone),
                Ok(Attempt::Again(error)) => doubt = error.or(doubt),
                Err(error) => return Err(doubt.unwrap_or(error)),
            }
        }
        if let Some(doubt) = doubt {
            return Err(doubt);
        }
        match self.look(calendar, cut, agreed, zone).await? {
            Look::Ended(first) => self.made(calendar, cut, agreed, first).await,
            Look::Over(outcome) => Ok(outcome),
            // Somebody changes it all the time.
            Look::Same { now, exceptions } => Ok(CutOutcome::Outdated {
                series: now,
                exceptions,
            }),
        }
    }

    /// The first series is ended: what happened since the last look before that.
    async fn made(
        &self,
        calendar: &CalendarId,
        cut: &SeriesCut,
        agreed: &CutLosses,
        first: Box<EventRecord>,
    ) -> Result<CutOutcome, GoogleError> {
        let after = self.series_exceptions(calendar, &cut.series).await?;
        let since = Since::of(
            &cut.series,
            &cut.at,
            &cut.exceptions,
            agreed,
            &first,
            &after,
        );
        Ok(CutOutcome::Cut { first, since })
    }

    /// Whether the first series and its single meetings are still what the user agreed to.
    async fn look(
        &self,
        calendar: &CalendarId,
        cut: &SeriesCut,
        agreed: &CutLosses,
        zone: &str,
    ) -> Result<Look, GoogleError> {
        let Some(now) = self.event(calendar, &cut.series.id, zone).await? else {
            return Ok(Look::Over(CutOutcome::Gone));
        };
        let is_over = now.kind != EventKind::Series
            || now
                .repeats
                .as_ref()
                .is_none_or(|repeats| !repeats.goes_on_from(&now.start, &now.end, &cut.at));
        if is_over {
            return Ok(Look::Ended(Box::new(now)));
        }
        let exceptions = self.series_exceptions(calendar, &cut.series).await?;
        if exceptions.unreadable > 0 {
            return Err(GoogleError::UnexpectedAnswer {
                service: Service::Calendar,
                problem: "a meeting of the series cannot be read",
            });
        }
        Ok(if cut.is_outdated(&now, &exceptions, agreed) {
            Look::Over(CutOutcome::Outdated {
                series: Box::new(now),
                exceptions,
            })
        } else {
            Look::Same {
                now: Box::new(now),
                exceptions,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use my_mail_ical::MeetingService;
    use serde_json::{Value, json};

    use super::super::losses::{OnlineLoss, Part};
    use super::super::record::tests::event;
    use super::*;

    fn berlin(text: &str) -> CalendarTime {
        CalendarTime::parse(text, Some("Europe/Berlin")).unwrap()
    }

    fn weekly() -> EventRecord {
        event(&json!({
            "recurrence": ["RRULE:FREQ=WEEKLY;COUNT=8"], "hangoutLink": "https://meet.google.com/abc-defg-hij",
            "attendees": [{"email": "jonas@example.com", "responseStatus": "accepted"}]
        }))
    }

    #[test]
    fn the_later_part_keeps_clock_people_count_and_what_was_called_off() {
        let id = EventId::new("second").unwrap();
        let exceptions = SeriesExceptions {
            left_out: vec![berlin("20261222T130000"), berlin("20270112T130000")],
            ..SeriesExceptions::default()
        };
        let at = berlin("20270105T130000");
        let mut cut = SeriesCut::new(weekly(), exceptions, at.clone(), id.clone()).unwrap();
        assert_eq!(cut.following.start, at);
        assert_eq!(cut.following.end, berlin("20270105T140000"));
        assert_eq!(cut.following.people.len(), 1);
        assert!(cut.following.online);
        let lines = cut.following.repeats.as_ref().unwrap().lines().join("|");
        assert!(
            lines.contains("COUNT=5") && lines.contains("20270112T130000"),
            "{lines}"
        );
        assert!(!lines.contains("20261222"), "{lines}");
        assert!(cut.move_following(berlin("20270106T090000"), berlin("20270106T100000")));
        let lines = cut.following.repeats.as_ref().unwrap().lines().join("|");
        assert!(lines.contains("20270113T090000"), "{lines}");
        assert!(cut.following.check().is_ok());

        let cut = |series, exceptions: &SeriesExceptions, at| {
            SeriesCut::new(series, exceptions.clone(), at, id.clone())
        };
        let none = SeriesExceptions::default();
        assert!(
            cut(weekly(), &none, berlin("20261215T130000")).is_none(),
            "the first"
        );
        assert!(
            cut(weekly(), &none, berlin("20270106T130000")).is_none(),
            "no meeting"
        );
        assert!(
            cut(event(&json!({})), &none, at.clone()).is_none(),
            "no series"
        );
        let odd = SeriesExceptions {
            unreadable: 1,
            ..SeriesExceptions::default()
        };
        assert!(cut(weekly(), &odd, at.clone()).is_none());
        let unread = event(
            &json!({"recurrence": ["RRULE:FREQ=WEEKLY"], "attendees": [{"displayName": "?"}]}),
        );
        assert!(cut(unread, &none, at.clone()).is_none());
        for kind in ["birthday", "somethingNew"] {
            let odd = event(&json!({"recurrence": ["RRULE:FREQ=WEEKLY"], "eventType": kind}));
            assert!(cut(odd, &none, at.clone()).is_none(), "{kind}");
        }
    }

    fn meeting(day: &str, more: &Value) -> EventRecord {
        let mut raw = Value::Object(weekly().raw().clone());
        raw.as_object_mut().unwrap().remove("recurrence");
        raw["recurringEventId"] = raw["id"].clone();
        raw["id"] = json!(format!("one_{day}"));
        let time = |hour: &str| json!({"dateTime": format!("{day}T{hour}:00:00+01:00"), "timeZone": "Europe/Berlin"});
        raw["originalStartTime"] = time("13");
        raw["start"] = time("13");
        raw["end"] = time("14");
        for (name, value) in more.as_object().unwrap() {
            raw[name] = value.clone();
        }
        let stored = json!({"zone": "Europe/Berlin", "event": raw}).to_string();
        EventRecord::from_stored(&stored).unwrap()
    }

    fn losses(series: EventRecord, changed: Vec<EventRecord>) -> CutLosses {
        let exceptions = SeriesExceptions {
            changed,
            ..SeriesExceptions::default()
        };
        let at = berlin("20261229T130000");
        let cut = SeriesCut::new(series, exceptions, at, EventId::new("second").unwrap());
        cut.unwrap().losses()
    }

    #[test]
    fn what_is_lost_is_named() {
        let day = "2027-01-05";
        for (more, parts) in [
            (json!({}), &[][..]),
            (json!({"summary": "With the customer"}), &[Part::Title]),
            (json!({"description": "Bring it"}), &[Part::Description]),
            (json!({"location": "Room 9"}), &[Part::Place]),
            (
                json!({"end": {"dateTime": "2027-01-05T15:00:00+01:00", "timeZone": "Europe/Berlin"}}),
                &[Part::Time],
            ),
            (
                json!({"start": {"dateTime": "2027-01-06T13:00:00+01:00", "timeZone": "Europe/Berlin"},
                    "end": {"dateTime": "2027-01-06T14:00:00+01:00", "timeZone": "Europe/Berlin"}}),
                &[Part::Time],
            ),
            (json!({"attendees": []}), &[Part::People]),
            (
                json!({"attendees": [{"email": "jonas@example.com", "responseStatus": "declined"}]}),
                &[Part::Answers],
            ),
            (
                json!({"hangoutLink": "https://zoom.us/j/1"}),
                &[Part::Online],
            ),
            (json!({"transparency": "transparent"}), &[Part::Other]),
            (json!({"newerField": 1}), &[Part::Other]),
            (json!({"newerField": false}), &[Part::Other]),
            (json!({"organizer": {"newField": "x"}}), &[Part::Other]),
            (json!({"visibility": "public"}), &[Part::Other]),
            (
                json!({"start": {"dateTime": "2027-01-05T13:00:00+01:00", "timeZone": "Europe/Paris"}}),
                &[Part::Time],
            ),
            (
                json!({"attendees": [{"email": "jonas@example.com", "responseStatus": "accepted", "additionalGuests": 2}]}),
                &[Part::Answers],
            ),
            (
                json!({"attendees": [{"email": "jonas@example.com", "responseStatus": "accepted", "badge": "x"}]}),
                &[Part::People],
            ),
            (
                json!({"conferenceData": {"notes": "The code is 7"}}),
                &[Part::Online],
            ),
        ] {
            let lost = losses(weekly(), vec![meeting(day, &more)]).changed;
            let found = lost
                .first()
                .map(|lost| lost.parts.clone())
                .unwrap_or_default();
            assert_eq!(found, parts, "{more}");
            // What is before the cut stays.
            assert_eq!(
                losses(weekly(), vec![meeting("2026-12-22", &more)]).changed,
                []
            );
        }
        let two = ["2027-01-12", day].map(|day| meeting(day, &json!({"summary": "Own"})));
        let lost = losses(weekly(), two.to_vec()).changed;
        assert_eq!(lost.len(), 2);
        assert_eq!(lost[0].original, berlin("20270105T130000"), "in order");
    }

    #[test]
    fn answers_links_and_unknown_fields_are_lost() {
        let usual = losses(weekly(), Vec::new());
        assert_eq!(usual.answers.len(), 1);
        assert_eq!(usual.online, Some(OnlineLoss::AnotherMeet));
        assert_eq!((usual.other.len(), usual.is_empty()), (0, false));
        let series = |more: Value| {
            let mut more = more;
            more["recurrence"] = json!(["RRULE:FREQ=WEEKLY"]);
            losses(event(&more), Vec::new())
        };
        let own = json!([
            {"email": "ada@example.com", "self": true, "responseStatus": "accepted"},
            {"email": "jonas@example.com", "responseStatus": "needsAction"}
        ]);
        assert!(
            series(json!({"attendees": own, "status": "tentative", "locked": false})).is_empty()
        );
        let words = json!([{"email": "jonas@example.com", "responseStatus": "needsAction", "comment": "Perhaps"}]);
        assert_eq!(series(json!({"attendees": words})).answers.len(), 1);
        let zoom = |link: &str| {
            series(
                json!({"conferenceData": {"conferenceSolution": {"key": {"type": "addOn"}},
                "entryPoints": [{"entryPointType": "video", "uri": link}]}}),
            )
        };
        assert_eq!(
            zoom("https://zoom.us/j/1").online,
            Some(OnlineLoss::None(Some(MeetingService::Zoom)))
        );
        assert_eq!(
            zoom("https://meet.example.com/1").online,
            Some(OnlineLoss::None(None))
        );
        let pending = |kind: &str| {
            series(json!({"conferenceData": {"createRequest": {
                "conferenceSolutionKey": {"type": kind}, "status": {"statusCode": "pending"}}}}))
        };
        assert_eq!(
            pending("hangoutsMeet").online,
            Some(OnlineLoss::AnotherMeet)
        );
        assert_eq!(pending("addOn").online, Some(OnlineLoss::None(None)));
        let unknown = series(json!({
            "newerField": {"a": 1}, "privateCopy": true, "endTimeUnspecified": false,
            "attendees": [{"email": "jonas@example.com", "badge": "x"}]
        }));
        assert_eq!(
            unknown.other,
            ["newerField", "privateCopy", "attendees.badge"]
        );
    }

    #[test]
    fn nothing_vanishes_that_is_not_sent() {
        let lost = |more: Value| {
            let mut more = more;
            more["recurrence"] = json!(["RRULE:FREQ=WEEKLY"]);
            losses(event(&more), Vec::new())
        };
        // Joined by telephone, by a link that cannot be opened, or by a service nobody can make a link of.
        let addon = |point: Value| json!({"conferenceData": {"conferenceSolution": {"key": {"type": "addOn"}}, "entryPoints": [point]}});
        for more in [
            addon(json!({"entryPointType": "phone", "uri": "tel:+49-30-1"})),
            addon(json!({"entryPointType": "video", "uri": "https://meet.example.com:8443/x"})),
            json!({"conferenceData": {"notes": "The code is 7"}}),
            json!({"hangoutLink": "http://meet.google.com/abc-defg-hij"}),
        ] {
            assert_eq!(
                lost(more.clone()).online,
                Some(OnlineLoss::None(None)),
                "{more}"
            );
        }
        // Google could not make it: there never was one.
        let failed = json!({"conferenceData": {"createRequest": {"status": {"statusCode": "failure"}},
            "conferenceSolution": {"key": {"type": "hangoutsMeet"}}}});
        assert!(lost(failed).is_empty());

        // What people bring, and what of them nobody can read.
        let people = |more: Value| {
            let mut person = json!({"email": "jonas@example.com"});
            person
                .as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            lost(json!({"attendees": [person]}))
        };
        assert_eq!(people(json!({"additionalGuests": 3})).answers[0].guests, 3);
        for (more, name) in [
            (
                json!({"additionalGuests": "three"}),
                "attendees.additionalGuests",
            ),
            (
                json!({"responseStatus": "perhaps"}),
                "attendees.responseStatus",
            ),
            (json!({"optional": "yes"}), "attendees.optional"),
        ] {
            assert_eq!(people(more).other, [name]);
        }

        for (more, name) in [
            (
                json!({"reminders": {"useDefault": false, "overrides": [{"method": "sms", "minutes": 5}]}}),
                "reminders",
            ),
            (
                json!({"reminders": {"useDefault": false, "overrides": [{"method": "popup", "minutes": 5, "sound": "x"}]}}),
                "reminders",
            ),
            (json!({"visibility": "board-only"}), "visibility"),
            (json!({"transparency": "half"}), "transparency"),
            (json!({"guestsCanModify": "some"}), "guestsCanModify"),
            (json!({"gadget": {"title": "x"}}), "gadget"),
            (json!({"newSwitch": false}), "newSwitch"),
            (
                json!({"organizer": {"email": "ada@example.com", "self": true, "newField": "x"}}),
                "organizer",
            ),
            (json!({"creator": {"newField": false}}), "creator"),
            (json!({"endTimeUnspecified": true}), "endTimeUnspecified"),
            (
                json!({"start": {"dateTime": "2026-12-15T13:00:00+01:00", "timeZone": "Europe/Berlin", "precision": "day"}}),
                "start",
            ),
        ] {
            assert_eq!(lost(more).other, [name]);
        }

        // And all of this is sent.
        let kept = lost(json!({
            "visibility": "public", "transparency": "transparent", "status": "tentative", "colorId": "3",
            "summary": " Two  spaces ", "description": "Words\n", "location": "Room 4\nBerlin",
            "guestsCanInviteOthers": false, "guestsCanSeeOtherGuests": false, "guestsCanModify": true,
            "reminders": {"useDefault": false, "overrides": [{"method": "email", "minutes": 60}, {"method": "popup", "minutes": 5}]},
            "attachments": [{"fileUrl": "https://drive.example/1", "title": "Plan", "newer": 1}],
            "attendees": [
                {"email": "Ada@example.com", "id": "1", "self": true, "organizer": true, "displayName": "Ada", "responseStatus": "accepted", "comment": "Late", "additionalGuests": 1},
                {"email": "room@example.com", "resource": true}, {"email": "mira@example.com", "optional": true}
            ]
        }));
        assert!(kept.is_empty(), "{kept:?}");
    }

    #[test]
    fn a_special_series_stays_what_it_is() {
        for (kind, name, class) in [
            ("outOfOffice", "outOfOfficeProperties", "public"),
            ("focusTime", "focusTimeProperties", "public"),
            ("workingLocation", "workingLocationProperties", "public"),
        ] {
            let series = event(&json!({
                "eventType": kind, name: {"a": 1}, "status": "tentative", "visibility": "public",
                "recurrence": ["RRULE:FREQ=WEEKLY"],
                "attendees": [{"email": "ada@example.com", "self": true, "responseStatus": "accepted"}]
            }));
            let id = EventId::new("second").unwrap();
            let at = berlin("20261229T130000");
            let cut = SeriesCut::new(series, SeriesExceptions::default(), at, id.clone()).unwrap();
            assert!(cut.losses().is_empty(), "{kind}");
            let sent = cut.following.to_json(&id).unwrap();
            assert_eq!(
                (&sent["eventType"], &sent[name]["a"]),
                (&json!(kind), &json!(1))
            );
            assert_eq!(
                (&sent["status"], &sent["visibility"]),
                (&json!("tentative"), &json!(class))
            );
            assert_eq!(sent["attendees"][0]["responseStatus"], "accepted");
        }
        let sure = event(&json!({"status": "confirmed"}));
        assert!(
            !EventDraft::again(&sure)
                .unwrap()
                .to_json(&EventId::new("second").unwrap())
                .unwrap()
                .as_object()
                .unwrap()
                .contains_key("status")
        );
    }
}
