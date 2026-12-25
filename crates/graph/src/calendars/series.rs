//! "This one and all later ones": a series cut in two.
//!
//! Microsoft has no call for it. What Outlook does, and what is done here, is to begin a second series on the
//! day of the cut and to end the first one before it. In that order: if the second step fails, meetings stand
//! twice for a while; the other way round they would be missing.
//!
//! **What is lost**, whoever does it, because the later meetings are new ones:
//! - what single later meetings had of their own (another time, a cancelled day): they are as the series says;
//! - everybody's answers: they are invited again, and told that the old series ends earlier;
//! - the online meeting: the new series gets its own link, and the old link's chat and notes stay behind;
//! - attachments, and the place in the others' calendars (`iCalUId`).
//!
//! [`GraphClient::series_exceptions`] says beforehand which later meetings are affected.

use my_mail_model::address_key;
use serde::{Deserialize, Serialize};

use super::draft::{EventChanges, EventDraft, Invitee, TransactionId, own_part};
use super::list::CalendarPlace;
use super::record::{EventRecord, EventTime};
use super::rule::SeriesSplit;
use super::write::ChangeOutcome;
use crate::client::GraphClient;
use crate::error::GraphError;
use crate::recurrence::CalendarDate;
use crate::tokens::AccessTokens;
use crate::wall_time::WallTime;

/// A series on its way to be cut. Store it (its [`TransactionId`] above all) before
/// [`GraphClient::split_series`] is called, keep it when that fails, and call it again with it: it goes on where
/// it stopped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeriesCut {
    /// The series as the user saw it.
    pub series: EventRecord,
    /// The two parts.
    pub split: SeriesSplit,
    /// The second series.
    pub following: EventDraft,
    /// Its name.
    pub transaction: TransactionId,
    /// The second series, once it is there.
    pub created: Option<EventRecord>,
    /// It was asked for and nobody knows whether it is there.
    pub in_doubt: bool,
}

impl EventDraft {
    /// The series from the cut on, as the series is so far: change it and create it. Its people are invited,
    /// and an online meeting it had is one again, with another link: of its description only the user's own words are taken along, or
    /// nothing when they cannot be told from how to join. `None` when the series has no rule or its
    /// time no clock, when its description was not read ([`GraphClient::whole_event`]), and when somebody is invited who cannot be read
    /// ([`EventRecord::unread_people`]): the new series would lack them.
    #[must_use]
    pub fn following(series: &EventRecord, split: &SeriesSplit) -> Option<Self> {
        if series.unread_people > 0 {
            return None;
        }
        let mut draft = Self::copy_of(series)?;
        let day = split.after.recurrence.starts;
        draft.time = on_day(&draft.time, day)?;
        draft.rule = Some(split.after.clone());
        draft.online = series.online.filter(|_| series.is_online);
        if draft.online.is_some() {
            // The rest would say how to join the old one.
            draft.body = draft.body.as_ref().and_then(own_part);
        }
        draft.hides_people = series.hides_people;
        let organizer = series.event.organizer.as_ref();
        let organizer = organizer.map(|organizer| address_key(&organizer.address));
        draft.people = series
            .people
            .iter()
            .filter(|person| organizer.as_ref() != Some(&address_key(&person.mailbox.address)))
            .map(|person| Invitee {
                mailbox: person.mailbox.clone(),
                kind: person.kind,
            })
            .collect();
        Some(draft)
    }
}

/// The same time of day on another day; one that goes over midnight still does.
fn on_day(time: &EventTime, day: CalendarDate) -> Option<EventTime> {
    let by = day.days_since(time.day()?);
    let moved = |time: &WallTime| {
        let there = CalendarDate::parse(time.local())?.plus_days(by);
        let (year, month, day) = there.year_month_day();
        let clock = time.local().get(11..)?;
        let mut parts = clock.split(':').map(str::parse::<u8>);
        let mut part = || parts.next()?.ok();
        WallTime::new(
            (
                u16::try_from(year).ok()?,
                u8::try_from(month).ok()?,
                u8::try_from(day).ok()?,
            ),
            (part()?, part()?, part()?),
            time.zone(),
        )
    };
    Some(match time {
        EventTime::Timed { start, end } => EventTime::Timed {
            start: moved(start)?,
            end: moved(end)?,
        },
        EventTime::AllDay { first, until, zone } => EventTime::AllDay {
            first: first.plus_days(by),
            until: until.plus_days(by),
            zone: zone.clone(),
        },
    })
}

impl SeriesCut {
    /// Cuts `series` at the meeting of `day`, with everything later as it is so far;
    /// [`SeriesCut::following`] can then be changed. `None` when it has no meeting that day, or this is its
    /// first: then the whole series is meant ([`GraphClient::change_event`]). Also when
    /// [`EventDraft::following`] is.
    #[must_use]
    pub fn new(series: EventRecord, day: CalendarDate, transaction: TransactionId) -> Option<Self> {
        let split = series.rule.as_ref()?.split_at(day)?;
        split.before.as_ref()?;
        let following = EventDraft::following(&series, &split)?;
        Some(Self {
            series,
            split,
            following,
            transaction,
            created: None,
            in_doubt: false,
        })
    }
}

impl<T: AccessTokens> GraphClient<T> {
    /// Begins the second series and ends the first one before it; the answer is what became of the first.
    ///
    /// **When this fails**, whatever the error, nothing is known for certain: call it again with the same `cut`.
    /// It finds out first what is there. A second series that was created is not created again, and a first one that ends before the
    /// cut already is left as it is ([`ChangeOutcome::Changed`]). Do not delete the second series after an
    /// error: the first may have been ended, and all later meetings would be gone.
    ///
    /// **[`ChangeOutcome::ChangedElsewhere`]**: somebody changed the first series, and it still has its later
    /// meetings, so they stand twice. Either
    /// - put the newer series into [`SeriesCut::series`] and call this again: it is ended before the cut by its
    ///   **own** rule, and nothing of what was changed is written over. The second series stays as it was asked
    ///   for. (Should the newer one begin only at the cut, nothing would be left of it: an error, and the way is
    ///   the next one); or
    /// - give the cut up: cancel the second series ([`SeriesCut::created`], [`GraphClient::cancel_event`]). This is right
    ///   only as the direct answer to this outcome.
    ///
    /// [`ChangeOutcome::Gone`]: the first series was deleted; the second stands alone.
    ///
    /// Leaving out all later meetings needs none of this: that is a change of the rule
    /// ([`EventChanges::rule`] with [`SeriesRule::before`](crate::SeriesRule::before)).
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]; [`GraphError::InvalidInput`] when the user does not organise the series, or nothing
    /// is left of it before the cut, and nothing was sent.
    pub async fn split_series(
        &self,
        calendar: &CalendarPlace,
        cut: &mut SeriesCut,
    ) -> Result<ChangeOutcome, GraphError> {
        if !cut.series.is_own() {
            return Err(GraphError::InvalidInput(
                "only its organiser can change a meeting",
            ));
        }
        let day = cut.split.after.recurrence.starts;
        // Not `split.before`: the series may be a newer one than was cut first.
        let Some(before) = cut.series.rule.as_ref().and_then(|rule| rule.before(day)) else {
            return Err(GraphError::InvalidInput(
                "nothing is left of the series before the cut",
            ));
        };
        if cut.created.is_none() && cut.in_doubt {
            cut.created = self
                .settle_new_event(calendar, &cut.following, &cut.transaction)
                .await?;
        }
        if cut.created.is_none() {
            // Before asking, for a caller who does not wait for the answer.
            cut.in_doubt = true;
            let created = self
                .create_event(calendar, &cut.following, &cut.transaction)
                .await;
            if !matches!(created, Err(GraphError::OutcomeUnknown(_))) {
                cut.in_doubt = false;
            }
            cut.created = Some(created?);
        }
        let Some(now) = self.whole_event(calendar, &cut.series.event.id).await? else {
            return Ok(ChangeOutcome::Gone);
        };
        // This cut did so before and the answer was lost, or somebody else did.
        if ends_before(&now, day) {
            return Ok(ChangeOutcome::Changed(Box::new(now)));
        }
        let ended = EventChanges {
            rule: Some(Some(before)),
            ..EventChanges::default()
        };
        self.change_event(calendar, &cut.series, &ended).await
    }
}

/// Whether a series has no meeting on `day` or after it. Not known of one whose rule cannot be read.
fn ends_before(series: &EventRecord, day: CalendarDate) -> bool {
    let rule = series.rule.as_ref();
    rule.is_some_and(|rule| rule.dates().all(|date| date < day))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::calendars::record::parse_record;

    fn series(more: &serde_json::Value) -> EventRecord {
        let mut event = json!({
            "id": "FAKE-s", "subject": "Stand-up", "type": "seriesMaster", "isOrganizer": true,
            "organizer": {"emailAddress": {"address": "me@example.com"}},
            "attendees": [
                {"type": "required", "emailAddress": {"address": "ME@example.com"}},
                {"type": "optional", "emailAddress": {"address": "jonas@example.com"}, "status": {"response": "accepted"}}
            ],
            "originalStartTimeZone": "W. Europe Standard Time",
            "start": {"dateTime": "2026-10-05T21:30:00", "timeZone": "UTC"},
            "end": {"dateTime": "2026-10-05T22:30:00", "timeZone": "UTC"},
            "body": {"contentType": "text", "content": "Join the old one"},
            "recurrence": {
                "pattern": {"type": "weekly", "interval": 1, "daysOfWeek": ["monday"], "firstDayOfWeek": "monday"},
                "range": {"type": "numbered", "startDate": "2026-10-05", "numberOfOccurrences": 10}
            }
        });
        for (name, value) in more.as_object().unwrap() {
            event[name] = value.clone();
        }
        parse_record(&event).unwrap()
    }

    #[test]
    fn the_later_part_keeps_the_clock_and_the_people() {
        let transaction = TransactionId::from_stored("FAKE-t").unwrap();
        let day = CalendarDate::new(2026, 11, 2).unwrap();
        let cut = SeriesCut::new(series(&json!({})), day, transaction.clone()).unwrap();
        // From 23:30 to 0:30 on the clock, in summer time and after it.
        let EventTime::Timed { start, end } = &cut.following.time else {
            panic!("a timed event");
        };
        assert_eq!(
            (start.local(), end.local()),
            ("2026-11-02T23:30:00", "2026-11-03T00:30:00")
        );
        assert_eq!(cut.following.people.len(), 1);
        assert_eq!(cut.following.people[0].mailbox.address, "jonas@example.com");
        assert!(cut.following.body.is_some() && cut.following.check().is_ok());
        assert_eq!(cut.following.rule.as_ref().unwrap().dates().count(), 6);
        assert_eq!(cut.split.before.as_ref().unwrap().dates().count(), 4);

        // The organiser is not invited to the new one, however the address is written.
        let mut named =
            json!({"organizer": {"emailAddress": {"address": "me@m\u{fc}nchen.example"}}});
        named["attendees"] = json!([
            {"type": "required", "emailAddress": {"address": "ME@xn--mnchen-3ya.example"}},
            {"type": "required", "emailAddress": {"address": "me@munchen.example"}}
        ]);
        let cut = SeriesCut::new(series(&named), day, transaction.clone()).unwrap();
        let mut people = cut.following.people.iter();
        assert_eq!(people.next().unwrap().mailbox.address, "me@munchen.example");
        assert!(people.next().is_none());

        let online = json!({"isOnlineMeeting": true, "onlineMeetingProvider": "teamsForBusiness"});
        let cut = SeriesCut::new(series(&online), day, transaction.clone()).unwrap();
        assert!(cut.following.online.is_some() && cut.following.body.is_none());

        let whole_days = json!({
            "isAllDay": true, "start": {"dateTime": "2026-10-05T00:00:00", "timeZone": "UTC"},
            "end": {"dateTime": "2026-10-07T00:00:00", "timeZone": "UTC"}
        });
        let cut = SeriesCut::new(series(&whole_days), day, transaction.clone()).unwrap();
        assert_eq!(cut.following.time.day(), Some(day));
        assert!(cut.following.check().is_ok());

        let first = CalendarDate::new(2026, 10, 5).unwrap();
        assert_eq!(
            SeriesCut::new(series(&json!({})), first, transaction.clone()),
            None
        );
        assert_eq!(
            SeriesCut::new(series(&json!({})), first.plus_days(1), transaction.clone()),
            None
        );
        assert_eq!(
            SeriesCut::new(series(&json!({"recurrence": null})), day, transaction),
            None
        );
    }
}
