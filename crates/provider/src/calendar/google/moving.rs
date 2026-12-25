//! An event that goes to another calendar at Google. Within an account Google moves it, a series with all its meetings;
//! people stay invited, and the other calendar holds it from then on. Google would write to them only "about the change of the
//! event's organizer" (<https://developers.google.com/workspace/calendar/api/v3/reference/events/move>, read 2026-12-23), and is
//! asked not to: nothing changes for them. As everywhere it says that "some emails might still be sent".

use my_mail_gmail::AccessTokens;
use my_mail_google::{
    ChangeOutcome, EventId, EventKind as Kind, EventRecord as Record, Settled, Special,
};
use my_mail_model::{
    EventCall, EventDraft, EventField, EventNews, Kept, MAX_SUBJECT_CHARS, MoveCall, MoveOutcome,
    Moved, NewItemKey, RemoteId, Telling, Told,
};

use super::{Google, calendar_id, event, stored, tell};
use crate::calendar::Attempt;
use crate::calendar::error::{CalendarError, Refusal};
use crate::calendar::moving::{Look, Parts, cut_texts, named};
use crate::calendar::times;
use crate::error::ErrorKind;

/// What is read of an event, or follows from it. Anything else in it has no word here.
const KNOWN: [&str; 28] = [
    "attachments",
    "attendees",
    "attendeesOmitted",
    "conferenceData",
    "created",
    "creator",
    "description",
    "end",
    "etag",
    "eventType",
    "hangoutLink",
    "htmlLink",
    "iCalUID",
    "id",
    "kind",
    "location",
    "organizer",
    "originalStartTime",
    "recurrence",
    "recurringEventId",
    "reminders",
    "sequence",
    "start",
    "status",
    "summary",
    "transparency",
    "updated",
    "visibility",
];

/// What of an event has no word here, by Google's names.
pub(super) fn other(record: &Record) -> Vec<String> {
    let stored: Option<serde_json::Value> = serde_json::from_str(&record.to_stored()).ok();
    let said = stored.as_ref().and_then(|stored| stored.get("event"));
    let said = said.and_then(serde_json::Value::as_object);
    said.into_iter()
        .flatten()
        .filter(|(name, value)| match name.as_str() {
            // As Google has them of every event, or of nobody's concern as long as nobody is invited.
            "guestsCanInviteOthers" | "guestsCanSeeOtherGuests" => {
                record.has_people() && *value != true
            }
            "guestsCanModify" => record.has_people() && *value != false,
            // Everybody may see it, whatever the calendar says; there is no word for that.
            "visibility" => *value == "public",
            // How many more somebody brings.
            "attendees" => value.as_array().into_iter().flatten().any(|one| {
                one.get("additionalGuests")
                    .and_then(serde_json::Value::as_u64)
                    > Some(0)
            }),
            name => !KNOWN.contains(&name) && *value != false,
        })
        .map(|(name, _)| name.clone())
        .collect()
}

/// The most of a place that is read ([`my_mail_google`] cuts there): one that long can be longer.
const LONGEST_PLACE: usize = 1_023;

pub(super) fn lengths(record: &Record) -> [(EventField, usize, usize); 2] {
    let length = |text: &str| text.chars().count();
    [
        (EventField::Title, length(&record.title), MAX_SUBJECT_CHARS),
        (EventField::Place, length(&record.place), LONGEST_PLACE),
    ]
}

impl<G: AccessTokens> Google<G> {
    /// An event with everything that belongs to it.
    pub(in crate::calendar) async fn look_whole(
        &self,
        calendar: &RemoteId,
        kept: &Kept,
    ) -> Result<Option<Look>, CalendarError> {
        let at = calendar_id(calendar)?;
        let seen = Record::from_stored(kept.as_str()).ok_or(Refusal::Kept)?;
        let zone = seen.start.zone().unwrap_or("UTC");
        let Some(now) = self.client.event(&at, &seen.id, zone).await? else {
            return Ok(None);
        };
        let mut news = self.news(&now);
        let (mut changed, mut off) = (Vec::new(), Vec::new());
        let (mut unknown, mut texts) = (other(&now), vec![lengths(&now)]);
        if now.kind == Kind::Series {
            let exceptions = self.client.series_exceptions(&at, &now).await?;
            unknown.extend(exceptions.changed.iter().flat_map(other));
            texts.extend(exceptions.changed.iter().map(lengths));
            if exceptions.unreadable > 0 {
                return Err(Refusal::NotReadWhole.into());
            }
            for one in &exceptions.changed {
                let one = stored(one, &self.own).ok_or(Refusal::NotReadWhole)?;
                changed.push(one.event.clone());
                news.push(EventNews::Event(Box::new(one)));
            }
            let keys = exceptions.left_out.iter();
            off = keys
                .filter_map(|time| times::key_at(time, &self.own))
                .collect();
            let series = crate::calendar::remote_id(now.id.as_str()).ok_or(Refusal::Kept)?;
            news.extend(off.iter().map(|key| EventNews::LeftOut {
                series: series.clone(),
                key: *key,
            }));
        }
        Ok(Some(Look {
            event: event(&now, &self.own).ok_or(Refusal::NotReadWhole)?,
            kept: Kept::new(now.to_stored()),
            changed,
            off,
            files: now.files.iter().map(|file| file.name.clone()).collect(),
            other: named(unknown),
            cut: cut_texts(texts),
            news,
            is_as_seen: !seen.differs_from(&now),
            is_ordinary: now.special == Special::None && !now.is_locked,
        }))
    }

    /// What a call made, when it did.
    pub(in crate::calendar) async fn find_made(
        &self,
        calendar: &RemoteId,
        key: &NewItemKey,
        draft: &EventDraft,
    ) -> Result<Option<Kept>, CalendarError> {
        let at = calendar_id(calendar)?;
        let id = EventId::new(&key.id()).ok_or(Refusal::Invalid("no key of a new event"))?;
        let (start, _) = times::calendar_times(&draft.time)?;
        let zone = start.zone().unwrap_or("UTC");
        Ok(match self.client.settle_new_event(&at, &id, zone).await? {
            Settled::Done(record) => Some(Kept::new(record.to_stored())),
            Settled::NotDone | Settled::Gone => None,
        })
    }

    pub(in crate::calendar) async fn move_within(
        &self,
        call: &MoveCall,
        seen: &Kept,
        parts: &Parts<'_>,
        attempt: Attempt,
    ) -> Result<MoveOutcome, CalendarError> {
        let (from, to) = (calendar_id(&call.from)?, calendar_id(&call.to)?);
        let known = Record::from_stored(seen.as_str()).ok_or(Refusal::Kept)?;
        if known.id.as_str() != call.event.as_str() {
            return Err(Refusal::Kept.into());
        }
        let zone = known.start.zone().unwrap_or("UTC");
        if attempt == Attempt::Again {
            match self.client.settle_move(&from, &known.id, &to, zone).await? {
                Settled::Done(now) => return self.moved(call, &known, &now, parts).await,
                Settled::Gone => return Ok(MoveOutcome::Gone),
                Settled::NotDone => {}
            }
        }
        let moved = self
            .client
            .move_event(&from, &known, &to, tell(Telling::Nobody));
        let error = match moved.await {
            Ok(ChangeOutcome::Changed(now)) => return self.moved(call, &known, &now, parts).await,
            Ok(ChangeOutcome::ChangedElsewhere(now)) => {
                return Ok(MoveOutcome::ChangedElsewhere(self.news(&now)));
            }
            Ok(ChangeOutcome::Gone) => None,
            Err(error) if ErrorKind::from(error.kind()) == ErrorKind::NotFound => Some(error),
            Err(error) => return Err(error.into()),
        };
        // It is not where it was: deleted, or moved, by somebody else or by this very call before an older database was put back.
        match self.client.settle_move(&from, &known.id, &to, zone).await? {
            Settled::Done(now) => self.moved(call, &known, &now, parts).await,
            Settled::Gone => Ok(MoveOutcome::Gone),
            // It is the other calendar that is not there; or it is back, which the next try sees.
            Settled::NotDone => Err(error.map_or(CalendarError::Unsettled, Into::into)),
        }
    }

    /// Deletes what is left of single meetings once their series is not there any more: Google does not say that they go too,
    /// and one that stays would stand there without a series.
    pub(in crate::calendar) async fn tidy_after(
        &self,
        calendar: &RemoteId,
        series: &Kept,
    ) -> Result<(), CalendarError> {
        let at = calendar_id(calendar)?;
        let series = Record::from_stored(series.as_str()).ok_or(Refusal::Kept)?;
        if series.kind != Kind::Series {
            return Ok(());
        }
        let there = self.client.series_exceptions(&at, &series).await?;
        for one in &there.changed {
            self.take_back(&at, one, Telling::Nobody).await?;
        }
        Ok(())
    }

    /// An event in its new calendar. Whether the meetings of a series that differ go with it, Google says nowhere: those
    /// that did not are changed and left out there again, which nobody hears of.
    async fn moved(
        &self,
        call: &MoveCall,
        known: &Record,
        now: &Record,
        parts: &Parts<'_>,
    ) -> Result<MoveOutcome, CalendarError> {
        let kept = Kept::new(now.to_stored());
        let gone = || MoveOutcome::Gone;
        let Some(mut there) = self.look_whole(&call.to, &kept).await? else {
            return Ok(gone());
        };
        if !parts.are_in(&there) {
            for work in parts.missing(&there) {
                let call = EventCall {
                    calendar: call.to.clone(),
                    work,
                    telling: Telling::Nobody,
                    at: call.at,
                };
                // It takes several calls each; the others need not carry them.
                match Box::pin(self.write(&call, Some(&there.kept), Attempt::Again)).await {
                    // It is moved all the same, and is said to be another one.
                    Err(CalendarError::Refused(_)) => {}
                    written => drop(written?),
                }
            }
            match self.look_whole(&call.to, &kept).await? {
                Some(look) => there = look,
                None => return Ok(gone()),
            }
        }
        self.tidy_after(&call.from, &Kept::new(known.to_stored()))
            .await?;
        Ok(MoveOutcome::Done(Box::new(Moved {
            here: vec![EventNews::Removed(call.event.clone())],
            is_as_wished: parts.are_in(&there),
            there: there.news,
            told_here: Told::Nobody,
            told_there: Told::Nobody,
        })))
    }
}
