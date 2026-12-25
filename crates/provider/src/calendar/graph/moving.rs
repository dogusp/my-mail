//! What Microsoft says of an event that goes to another calendar. Graph has no call that moves one, so it is always made
//! there and deleted here.

use my_mail_graph::{
    AccessTokens, CalendarEvent, EventKind as Kind, EventRecord as Record, Importance,
    OrganizerAsks, Sensitivity, TransactionId,
};
use my_mail_model::{
    EventDraft, EventField, EventNews, Kept, MAX_SUBJECT_CHARS, NewItemKey, RemoteId,
};

use super::{Microsoft, event, new_event, place, stored};
use crate::calendar::error::{CalendarError, Refusal};
use crate::calendar::moving::{Look, cut_texts, named};
use crate::calendar::times;

/// Whether Outlook knows more of a place than its name.
fn has_details(details: &my_mail_graph::PlaceDetails) -> bool {
    let said = serde_json::to_value(details).unwrap_or_default();
    let properties = said
        .get("properties")
        .and_then(serde_json::Value::as_object);
    properties
        .into_iter()
        .flat_map(serde_json::Map::values)
        .any(|value| match value {
            serde_json::Value::Object(parts) => !parts.is_empty(),
            value => !value.is_null(),
        })
}

/// The most of a place that is read ([`my_mail_graph`] cuts there): one that long can be longer.
const LONGEST_PLACE: usize = 511;

/// What of an event has no word here, by Microsoft's names. Every field is named once: one that comes to the record has to
/// find its place here before this compiles.
pub(super) fn other(record: &Record) -> Vec<String> {
    let Record {
        event,
        importance,
        hides_people,
        places,
        sensitivity,
        // Said when the event cannot be made elsewhere at all.
        unread_people: _,
        unread_places: _,
        is_bare: _,
        // Read into the event of the model, where `copying.rs` looks at each.
        people: _,
        body: _,
        categories: _,
        reminder: _,
        has_attachments: _,
        online: _,
        is_online: _,
        rule: _,
        end_zone: _,
        // Of this copy of it alone: the new one has its own.
        change_key: _,
        preview: _,
        has_unsent_changes: _,
        original_start: _,
        transaction: _,
        created_at: _,
        modified_at: _,
    } = record;
    let CalendarEvent {
        asks,
        // Read into the event of the model.
        subject: _,
        time: _,
        time_zone: _,
        organizer: _,
        location: _,
        join_link: _,
        recurrence: _,
        show_as: _,
        is_organizer: _,
        is_cancelled: _,
        kind: _,
        // Of this copy of it alone.
        id: _,
        ical_uid: _,
        series_id: _,
        web_link: _,
        response: _,
    } = event;
    let OrganizerAsks {
        response_requested,
        allows_proposals,
    } = asks;
    // What the guests may do and see is nobody's concern as long as there are none.
    let has_people = record.has_people();
    [
        (*importance != Importance::Normal, "importance"),
        (*hides_people && has_people, "hideAttendees"),
        (!response_requested && has_people, "responseRequested"),
        (!allows_proposals && has_people, "allowNewTimeProposals"),
        // Shown to others as "private" is, and in no other calendar told apart from it.
        (*sensitivity == Sensitivity::Personal, "sensitivity"),
        (
            places.len() > 1 || places.iter().any(|place| has_details(&place.details)),
            "locations",
        ),
    ]
    .into_iter()
    .filter(|(is_lost, _)| *is_lost)
    .map(|(_, name)| name.to_owned())
    .collect()
}

pub(super) fn lengths(record: &Record) -> [(EventField, usize, usize); 2] {
    let length = |text: &str| text.chars().count();
    [
        (
            EventField::Title,
            length(&record.event.subject),
            MAX_SUBJECT_CHARS,
        ),
        (
            EventField::Place,
            length(&record.event.location),
            LONGEST_PLACE,
        ),
    ]
}

impl<M: AccessTokens> Microsoft<M> {
    /// An event with everything that belongs to it.
    pub(in crate::calendar) async fn look_whole(
        &self,
        calendar: &RemoteId,
        kept: &Kept,
    ) -> Result<Option<Look>, CalendarError> {
        let place = place(calendar)?;
        let seen = Record::from_stored(kept.as_str()).map_err(|_| Refusal::Kept)?;
        let id = &seen.event.id;
        let Some(now) = self.client.whole_event(&place, id).await? else {
            return Ok(None);
        };
        let says = event(&now, &self.own).ok_or(Refusal::NotReadWhole)?;
        let (mut changed, mut off) = (Vec::new(), Vec::new());
        let (mut unknown, mut texts) = (other(&now), vec![lengths(&now)]);
        if now.event.kind == Kind::Series {
            let Some(exceptions) = self.client.series_exceptions(&place, id).await? else {
                return Ok(None);
            };
            let days = exceptions.cancelled.into_iter();
            off = self.keys(&says, days.filter_map(times::from_graph_date))?;
            for one in exceptions.changed {
                // A list says nothing of the description.
                if let Some(one) = self.whole(&place, one).await? {
                    unknown.extend(other(&one));
                    texts.push(lengths(&one));
                    changed.push(event(&one, &self.own).ok_or(Refusal::NotReadWhole)?);
                }
            }
        }
        let files = if now.has_attachments {
            let files = self.client.event_attachments(&place, id).await?;
            files
                .iter()
                .map(|file| file.name.as_str().to_owned())
                .collect()
        } else {
            Vec::new()
        };
        let stored = stored(&now, &self.own).ok_or(Refusal::NotReadWhole)?;
        Ok(Some(Look {
            event: says,
            kept: Kept::new(now.to_stored()),
            changed,
            off,
            files,
            other: named(unknown),
            cut: cut_texts(texts),
            // Its occurrences are events of their own, and come with the next round.
            news: vec![EventNews::Event(Box::new(stored))],
            is_as_seen: !seen.was_changed_in(&now),
            is_ordinary: !now.is_bare && now.unread_places == 0,
        }))
    }

    /// What a call made, when it did.
    pub(in crate::calendar) async fn find_made(
        &self,
        calendar: &RemoteId,
        key: &NewItemKey,
        draft: &EventDraft,
    ) -> Result<Option<Kept>, CalendarError> {
        let place = place(calendar)?;
        let transaction = TransactionId::from_stored(&key.id())
            .ok_or(Refusal::Invalid("no key of a new event"))?;
        // It is found by when it is, so it has to be the very event that was sent.
        let mut says = draft.says.clone();
        says.time = Some(draft.time.clone());
        let changes = self.changes(&place, &says, None).await?;
        let new = new_event(&changes, &draft.time, &self.own)?;
        let found = self
            .client
            .settle_new_event(&place, &new, &transaction)
            .await?;
        Ok(found.map(|record| Kept::new(record.to_stored())))
    }
}
