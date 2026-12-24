//! What only the server an event comes from has a word for: it is named before the event is moved.

use my_mail_model::EventField;
use serde_json::json;

use super::Pair;
use crate::world::BEN;

/// What each server knows of an event beyond what my-mail has a word for. (`other` in each `moving.rs` is complete by the type
/// of what is read, or names whatever it does not know.)
#[tokio::test]
async fn what_no_other_calendar_knows_is_named() {
    let microsoft = [
        (json!({"importance": "high"}), "importance"),
        (json!({"hideAttendees": true}), "hideAttendees"),
        (json!({"responseRequested": false}), "responseRequested"),
        (
            json!({"allowNewTimeProposals": false}),
            "allowNewTimeProposals",
        ),
        (json!({"sensitivity": "personal"}), "sensitivity"),
        (
            json!({"locations": [{"displayName": "Room 4"}, {"displayName": "Room 5"}]}),
            "locations",
        ),
    ];
    let google = [
        (json!({"guestsCanModify": true}), "guestsCanModify"),
        (
            json!({"guestsCanInviteOthers": false}),
            "guestsCanInviteOthers",
        ),
        (
            json!({"guestsCanSeeOtherGuests": false}),
            "guestsCanSeeOtherGuests",
        ),
        (json!({"visibility": "public"}), "visibility"),
        (json!({"colorId": "4"}), "colorId"),
        (
            json!({"attendees": [{"email": BEN, "responseStatus": "needsAction", "additionalGuests": 2}]}),
            "attendees",
        ),
    ];
    for (from, table) in [microsoft, google].into_iter().enumerate() {
        for (words, name) in table {
            let mut pair = Pair::of(from, Some(3)).await;
            let id = pair.here.put_review(true);
            pair.here.set_elsewhere(&id, &words);
            pair.here.read().await;
            let plan = pair.plan("Design review").await;
            assert_eq!(plan.losses.event.other, [name], "{}", pair.name());
        }
    }
    let mut pair = Pair::of(2, Some(3)).await;
    let id = pair.here.put_review(true);
    pair.here.add_line_elsewhere(&id, "PRIORITY:1");
    pair.here.read().await;
    let plan = pair.plan("Design review").await;
    assert_eq!(plan.losses.event.other, ["PRIORITY"]);
}

/// Only the beginning comes along.
#[tokio::test]
async fn a_title_and_a_place_that_are_too_long_are_named() {
    for from in 0..3 {
        let mut pair = Pair::of(from, Some(3)).await;
        let name = pair.name();
        let id = pair.here.put_review(false);
        let long = "x".repeat(1500);
        match from {
            0 => {
                let words = json!({"subject": long, "location": {"displayName": long}});
                pair.here.set_elsewhere(&id, &words);
            }
            1 => {
                let words = json!({"summary": long, "location": long});
                pair.here.set_elsewhere(&id, &words);
            }
            _ => pair.here.rename_elsewhere(&id, &long),
        }
        pair.here.read().await;
        // A title is read up to here.
        let plan = pair.plan(&"x".repeat(998)).await;
        assert!(plan.losses.fields.contains(&EventField::Title), "{name}");
        let has_place = plan.losses.fields.contains(&EventField::Place);
        assert_eq!(has_place, from < 2, "{name}");
    }
}
