//! What Google has of a meeting, as calendar text: what a mail about the meeting says is compared with that, as with a file of any
//! other server. Nothing is written from it. Google judges such mails itself, with its own copy of them.

use std::fmt::Write as _;

use my_mail_google::{EventKind as Kind, EventRecord as Record};
use my_mail_ical::{Address, Calendar, CalendarTime, Event, Organizer, Series, Status};
use my_mail_model::Kept;

const BEGINS: &str = "BEGIN:VEVENT\r\n";
const ENDS: &str = "END:VEVENT\r\n";

/// The meeting in what was kept of an event at Google: of a series what was kept of the series first, then what was kept of single
/// meetings of it that differ; anything else after the first is left out. `None` when the first is not Google's, or can't be read.
///
/// It has no `DTSTAMP`: Google's own time of the last change is also that of the user's answer, and a mail would look older than it is.
#[must_use]
pub fn google_meeting<'a>(kept: impl IntoIterator<Item = &'a Kept>) -> Option<Series> {
    let mut text = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:my-mail\r\n".to_owned();
    let mut is_first = true;
    for kept in kept {
        let record = Record::from_stored(kept.as_str());
        if is_first {
            text.push_str(&written(&record?)?);
        } else if let Some(record) = record.filter(is_occurrence) {
            text.push_str(&written(&record)?);
        }
        is_first = false;
    }
    text.push_str("END:VCALENDAR\r\n");
    let calendar = Calendar::read(text.as_bytes()).ok()?;
    calendar.series.into_iter().next()
}

const fn is_occurrence(record: &Record) -> bool {
    matches!(record.kind, Kind::Occurrence { .. })
}

/// One event as text.
fn written(record: &Record) -> Option<String> {
    if record.uid.is_empty() {
        return None;
    }
    let mut event = Event::new(
        &record.uid,
        &record.start,
        &record.end,
        jiff::Timestamp::UNIX_EPOCH,
    );
    event.set_summary(&record.title);
    event.set_location(&record.place);
    if record.is_tentative {
        event.set_status(Status::Tentative);
    }
    if let Some(holder) = &record.organizer {
        let address = Address::mailbox(&holder.address);
        event.set_organizer(Some(&Organizer::new(address, &holder.name)));
    }
    event.set_attendees(&record.people);

    let text = Series::new(event).to_calendar().to_text();
    let from = text.find(BEGINS)? + BEGINS.len();
    let lines = text.get(from..text.rfind(ENDS)?)?;
    let mut all = BEGINS.to_owned();
    // What Google says of its version is put in their place. A line that goes on from the one before begins with a space.
    let not_said = ["DTSTAMP", "CREATED", "LAST-MODIFIED", "SEQUENCE"];
    for line in lines.split_inclusive("\r\n") {
        if !not_said.iter().any(|name| line.starts_with(name)) {
            all.push_str(line);
        }
    }
    // Writing into a text can't fail.
    let _ = write!(all, "SEQUENCE:{}\r\n", record.sequence());
    if let Kind::Occurrence { original, .. } = &record.kind {
        let _ = write!(all, "RECURRENCE-ID{}\r\n", place_of(original)?);
    }
    for line in record
        .repeats
        .iter()
        .flat_map(my_mail_google::Repeats::lines)
    {
        // Each is one line, and a rule or a list of days: anything else was left out when it was read.
        let _ = write!(all, "{line}\r\n");
    }
    all.push_str(ENDS);
    Some(all)
}

/// A time as it stands behind the name of a property.
fn place_of(time: &CalendarTime) -> Option<String> {
    let value = time.value();
    Some(match time.zone() {
        _ if time.is_day() => format!(";VALUE=DATE:{value}"),
        // No zone is called so.
        Some(zone) if zone.contains(['"', ';', ':', ',']) || zone.contains(char::is_control) => {
            return None;
        }
        Some(zone) => format!(";TZID={zone}:{value}"),
        None => format!(":{value}"),
    })
}

#[cfg(test)]
mod tests {
    use jiff::tz::TimeZone;
    use my_mail_ical::Answer;
    use serde_json::{Value, json};

    use super::*;

    fn kept(event: &Value) -> Kept {
        Kept::new(json!({"zone": "Europe/Berlin", "event": event}).to_string())
    }

    fn planning(more: &Value) -> Value {
        let mut event = json!({
            "id": "planning", "etag": "\"7\"", "iCalUID": "m1@example.com", "sequence": 3,
            "updated": "2026-12-20T10:00:00Z", "summary": "Q1; planning, all of it", "location": "Room 4",
            "start": {"dateTime": "2026-12-22T10:00:00+01:00", "timeZone": "Europe/Berlin"},
            "end": {"dateTime": "2026-12-22T11:00:00+01:00", "timeZone": "Europe/Berlin"},
            "organizer": {"email": "priya@example.com", "displayName": "Priya Raman"},
            "attendees": [
                {"email": "priya@example.com", "organizer": true, "responseStatus": "accepted"},
                {"email": "me@example.com", "self": true, "responseStatus": "tentative"}
            ]
        });
        let fields = event.as_object_mut().unwrap();
        for (name, value) in more.as_object().unwrap() {
            fields.insert(name.clone(), value.clone());
        }
        event
    }

    fn meeting(events: &[Value]) -> Option<Series> {
        let all: Vec<Kept> = events.iter().map(kept).collect();
        google_meeting(&all)
    }

    #[test]
    fn a_meeting_reads_as_google_has_it() {
        let series = meeting(&[planning(&json!({}))]).unwrap();
        let event = series.master().unwrap();
        assert_eq!(event.uid(), "m1@example.com");
        assert_eq!(event.summary(), "Q1; planning, all of it");
        assert_eq!(event.location(), "Room 4");
        assert_eq!(event.sequence(), 3);
        assert_eq!(event.stamp(), None, "the user's answer made it no newer");
        let me = Address::mailbox("me@example.com");
        let people = event.attendees();
        let own = people.iter().find(|one| one.address.is_same(&me)).unwrap();
        assert_eq!(own.answer, Answer::Tentative);
        let priya = event.organizer().unwrap();
        assert!(
            priya
                .address
                .is_same(&Address::mailbox("priya@example.com"))
        );
        let start = series
            .zones()
            .moment(&event.start().unwrap(), &TimeZone::UTC);
        assert_eq!(start.unwrap().to_string(), "2026-12-22T09:00:00Z");
        assert!(!series.repeats());
    }

    #[test]
    fn a_series_has_its_rule_and_the_days_that_differ() {
        let weekly = planning(&json!({
            "recurrence": ["RRULE:FREQ=WEEKLY;COUNT=4", "EXDATE;TZID=Europe/Berlin:20270105T100000"]
        }));
        let moved = planning(&json!({
            "id": "planning_20261229T090000Z", "recurringEventId": "planning", "location": "Room 2",
            "originalStartTime": {"dateTime": "2026-12-29T10:00:00+01:00", "timeZone": "Europe/Berlin"},
            "start": {"dateTime": "2026-12-29T14:00:00+01:00", "timeZone": "Europe/Berlin"},
            "end": {"dateTime": "2026-12-29T15:00:00+01:00", "timeZone": "Europe/Berlin"}
        }));
        // What is no meeting of a series doesn't belong to it.
        let series = meeting(&[weekly.clone(), moved, weekly]).unwrap();
        assert!(series.repeats());
        assert_eq!(series.changed().len(), 1);
        assert_eq!(series.changed()[0].location(), "Room 2");
        let zone = TimeZone::UTC;
        let there = |value: &str| {
            let time = CalendarTime::parse(value, Some("Europe/Berlin")).unwrap();
            let id = series.id_of(&time, &zone).unwrap();
            series.instance(id, &zone).is_some()
        };
        assert!(there("20261222T100000"));
        assert!(there("20261229T100000"));
        assert!(!there("20270105T100000"), "it is left out");
        assert!(there("20270112T100000"));
    }

    #[test]
    fn one_day_of_somebody_elses_series_stands_alone() {
        let one = planning(&json!({
            "id": "planning_20261222", "recurringEventId": "planning",
            "originalStartTime": {"date": "2026-12-22"},
            "start": {"date": "2026-12-22"}, "end": {"date": "2026-12-23"}
        }));
        let series = meeting(&[one]).unwrap();
        assert!(series.master().is_none());
        let [event] = series.changed() else {
            panic!("one meeting");
        };
        assert!(event.occurrence().unwrap().original.is_day());
    }

    #[test]
    fn what_is_not_googles_is_none() {
        assert!(google_meeting(&[]).is_none());
        assert!(google_meeting(&[Kept::new("{}".to_owned())]).is_none());
        assert!(google_meeting(&[Kept::new("BEGIN:VCALENDAR".to_owned())]).is_none());
        assert!(meeting(&[planning(&json!({"iCalUID": ""}))]).is_none());
        // A series is judged by all of it that can be read.
        let all = [kept(&planning(&json!({}))), Kept::new("nothing".to_owned())];
        assert!(google_meeting(&all).is_some());
    }

    #[test]
    fn a_text_stays_a_text() {
        let title = "Planning\r\nSEQUENCE:99\r\nATTENDEE:mailto:eve@example.org";
        let series = meeting(&[planning(&json!({"summary": title, "location": title}))]).unwrap();
        let event = series.master().unwrap();
        assert_eq!(event.sequence(), 3);
        assert_eq!(event.attendees().len(), 2);
    }
}
