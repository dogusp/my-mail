//! The parsers of untrusted input for the fuzz target (`fuzz/`). Not for the app.

use my_mail_ical::CalendarTime;
use serde_json::Value;

use crate::calendar::{
    Calendar, EventChanges, EventDraft, EventRecord, SeriesCut, SeriesExceptions, parse_event,
};
use crate::contacts::{ContactRecord, parse_contact};
use crate::ids::EventId;

/// Any JSON as an event, a calendar and a contact: what is read is stored and read again the same, and a
/// change that says what is there changes nothing.
pub fn answers(value: &Value) {
    let _ = parse_event(value.clone(), "Europe/Berlin");
    let stored = serde_json::json!({"zone": "Europe/Berlin", "event": value}).to_string();
    if let Some(event) = EventRecord::from_stored(&stored) {
        assert_eq!(
            EventRecord::from_stored(&event.to_stored()).as_ref(),
            Some(&event)
        );
        assert!(!event.differs_from(&event));
        let same = EventChanges {
            title: Some(event.title.clone()),
            description: Some(event.description.clone()),
            place: Some(event.place.clone()),
            time: Some((event.start.clone(), event.end.clone())),
            show_as: Some(event.show_as),
            class: Some(event.class),
            reminders: Some(event.reminders.clone()),
            guests: Some(event.guests),
            ..EventChanges::default()
        };
        assert!(same.are_in(&event));
        let _ = EventDraft::copy_of(&event, Some(&SeriesExceptions::default()))
            .and_then(|draft| draft.check());
        let at: CalendarTime = event.end.clone();
        if let Some(id) = EventId::new("fuzzed") {
            // The event stands for one that was changed alone, too.
            let exceptions = SeriesExceptions {
                changed: vec![event.clone()],
                ..SeriesExceptions::default()
            };
            if let Some(cut) = SeriesCut::new(event, exceptions, at, id) {
                assert_eq!(cut.losses(), cut.losses());
            }
        }
    }
    let _ = Calendar::read(value);
    let _ = parse_contact(value.clone(), true);
    let stored = serde_json::json!({"in_part": false, "person": value}).to_string();
    if let Some(contact) = ContactRecord::from_stored(&stored) {
        assert_eq!(
            ContactRecord::from_stored(&contact.to_stored()).as_ref(),
            Some(&contact)
        );
        let _ = contact.card.shown_name();
        assert_eq!(contact.card.differences(&contact.card), []);
    }
}
