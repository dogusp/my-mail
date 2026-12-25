//! What is written: a new event, and the changes of one.
//!
//! <https://developers.google.com/workspace/calendar/api/v3/reference/events/insert>, `…/patch`,
//! <https://developers.google.com/workspace/calendar/api/guides/create-events> (read 2026-12-23).

use std::fmt;

use my_mail_ical::{Attendee, AttendeeKind, CalendarTime, Class, Role, Rule, ShowAs};
use my_mail_model::address_key;
use serde_json::{Map, Value, json};

use super::range::SeriesExceptions;
use super::record::{EventKind, EventRecord, GuestRights, Online, Reminders, Special, address_of};
use super::repeats::Repeats;
use super::time::{self, Given};
use crate::error::GoogleError;
use crate::ids::EventId;
use crate::text::{MAX_LINE, one_line, words};

/// What the second part of a series says as the first does, besides what a draft has fields for. What is in neither
/// is named by [`CutLosses`](super::CutLosses).
const CARRIED: [&str; 11] = [
    "attachments",
    "extendedProperties",
    "colorId",
    "eventLabelId",
    "source",
    "anyoneCanAddSelf",
    "status",
    "eventType",
    "outOfOfficeProperties",
    "focusTimeProperties",
    "workingLocationProperties",
];

/// A new event. `Debug` shows none of its words.
#[derive(Clone, PartialEq)]
pub struct EventDraft {
    /// The title.
    pub title: String,
    /// The description, plain or as HTML.
    pub description: String,
    /// Where it is, in one text.
    pub place: String,
    /// When it begins; for a series the first meeting.
    pub start: CalendarTime,
    /// When it ends; of whole days the one after the last.
    pub end: CalendarTime,
    /// How it repeats.
    pub repeats: Option<Repeats>,
    /// Who is invited, rooms included; only address, name, role and kind count.
    pub people: Vec<Attendee>,
    /// Busy or free; anything else is busy at Google.
    pub show_as: ShowAs,
    /// Who may see what it is.
    pub class: Class,
    /// The user's reminders.
    pub reminders: Reminders,
    /// With a Google Meet of its own, where the calendar has them
    /// ([`Calendar::has_meet`](crate::Calendar::has_meet)).
    pub online: bool,
    /// What the invited may do.
    pub guests: GuestRights,
    /// What an event this one is made after said that my-mail does not read.
    kept: Map<String, Value>,
    /// The time of the event this one is made after.
    given: Option<Given>,
    /// The user's address among the people, and what they answered with their words and how many they bring.
    own_answer: Option<(String, Map<String, Value>)>,
}

impl fmt::Debug for EventDraft {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EventDraft")
            .field("start", &self.start)
            .field("end", &self.end)
            .field("people", &self.people.len())
            .field("online", &self.online)
            .finish_non_exhaustive()
    }
}

/// What to change of an event: what is `None` stays as it is. `Debug` shows what changes, not to what.
#[derive(Clone, Default, PartialEq)]
pub struct EventChanges {
    /// The title.
    pub title: Option<String>,
    /// The description.
    pub description: Option<String>,
    /// Where it is.
    pub place: Option<String>,
    /// When it begins and ends; for a series its first meeting. What was left out of a series and its end move
    /// with it.
    pub time: Option<(CalendarTime, CalendarTime)>,
    /// How it repeats; `Some(None)` makes a series a single event.
    pub rule: Option<Option<Rule>>,
    /// **Everybody** who is invited from now on: who is not here is invited no more. The organiser, and those
    /// who cannot be read, stay in any case.
    pub people: Option<Vec<Attendee>>,
    /// Busy or free.
    pub show_as: Option<ShowAs>,
    /// Who may see what it is. For one meeting of a series Google makes the whole series as private.
    pub class: Option<Class>,
    /// The user's reminders.
    pub reminders: Option<Reminders>,
    /// `true` for a Google Meet of its own unless it is online already, `false` for none any more.
    pub online: Option<bool>,
    /// What the invited may do.
    pub guests: Option<GuestRights>,
}

impl fmt::Debug for EventChanges {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EventChanges")
            .field("title", &self.title.is_some())
            .field("description", &self.description.is_some())
            .field("place", &self.place.is_some())
            .field("time", &self.time)
            .field("rule", &self.rule)
            .field("people", &self.people.as_ref().map(Vec::len))
            .field("show_as", &self.show_as)
            .field("class", &self.class)
            .field("reminders", &self.reminders)
            .field("online", &self.online)
            .field("guests", &self.guests)
            .finish()
    }
}

fn transparency(show_as: ShowAs) -> &'static str {
    if show_as == ShowAs::Free {
        "transparent"
    } else {
        "opaque"
    }
}

fn visibility(class: Class) -> &'static str {
    match class {
        Class::Public => "default",
        Class::Private => "private",
        Class::Confidential => "confidential",
    }
}

/// Somebody new among the invited.
fn invited(person: &Attendee) -> Result<(String, Value), GoogleError> {
    let address = person.address.email().ok_or(GoogleError::InvalidInput(
        "somebody without a mail address cannot be invited",
    ))?;
    let mut entry = json!({"email": address});
    let name = one_line(&person.name, MAX_LINE);
    if !name.is_empty() {
        entry["displayName"] = json!(name);
    }
    if person.role == Role::Optional {
        entry["optional"] = json!(true);
    }
    if matches!(person.kind, AttendeeKind::Room | AttendeeKind::Resource) {
        entry["resource"] = json!(true);
    }
    Ok((address_key(&address), entry))
}

fn check_reminders(reminders: &Reminders) -> Result<(), GoogleError> {
    if reminders.own.len() > 5 || !reminders.own.iter().all(|reminder| reminder.is_usable()) {
        return Err(GoogleError::InvalidInput(
            "Google has at most five reminders, at most four weeks before",
        ));
    }
    Ok(())
}

fn set_guests(guests: GuestRights, event: &mut Map<String, Value>) {
    event.insert("guestsCanModify".to_owned(), json!(guests.can_change));
    event.insert("guestsCanInviteOthers".to_owned(), json!(guests.can_invite));
    event.insert(
        "guestsCanSeeOtherGuests".to_owned(),
        json!(guests.can_see_others),
    );
}

/// A request for a Meet. "The client should generate a new ID for every new request. If an ID provided is the
/// same as for the previous request, the request is ignored": so it is made of what is asked for, and asking
/// twice for the same makes one.
fn meet(id: &EventId, version: &str) -> Value {
    let version: String = version
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    json!({"createRequest": {
        "requestId": format!("{}{version}", id.as_str()),
        "conferenceSolutionKey": {"type": "hangoutsMeet"},
    }})
}

impl EventDraft {
    /// An event with nothing said but its title and time: busy, with the calendar's reminders.
    #[must_use]
    pub fn new(title: String, start: CalendarTime, end: CalendarTime) -> Self {
        Self {
            title,
            description: String::new(),
            place: String::new(),
            start,
            end,
            repeats: None,
            people: Vec::new(),
            show_as: ShowAs::Busy,
            class: Class::Public,
            reminders: Reminders::usual(),
            online: false,
            guests: GuestRights::default(),
            kept: Map::new(),
            given: None,
            own_answer: None,
        }
    }

    /// An event like `record`, **without its people** and without its online meeting: "Copy to my
    /// calendar". Files on Google Drive stay with it. One meeting of a series becomes a single event.
    ///
    /// For a series `exceptions` are needed ([`CalendarClient::series_exceptions`](
    /// crate::CalendarClient::series_exceptions)), or its meetings that were called off would take place in the copy.
    /// Those with a time or words of their own are as the series in it: say so when there are any.
    ///
    /// # Errors
    ///
    /// [`GoogleError::InvalidInput`] for a series without its exceptions, with some that cannot be read, or that
    /// cannot be counted.
    pub fn copy_of(
        record: &EventRecord,
        exceptions: Option<&SeriesExceptions>,
    ) -> Result<Self, GoogleError> {
        let mut draft = Self::like(record);
        if record.kind == EventKind::Series {
            let exceptions = exceptions.filter(|exceptions| exceptions.unreadable == 0);
            let left_out = &exceptions
                .ok_or(GoogleError::InvalidInput(
                    "nobody can tell which meetings of the series were called off",
                ))?
                .left_out;
            let repeats = record.repeats.as_ref();
            let counted = repeats
                .and_then(|repeats| repeats.without(&record.start, &record.end, left_out))
                .ok_or(GoogleError::InvalidInput("a series that cannot be counted"))?;
            draft.repeats = Repeats::of(&counted);
        }
        Ok(draft)
    }

    /// What a copy has of one event.
    fn like(record: &EventRecord) -> Self {
        Self {
            title: record.title.clone(),
            description: record.description.clone(),
            place: record.place.clone(),
            start: record.start.clone(),
            end: record.end.clone(),
            repeats: None,
            people: Vec::new(),
            show_as: record.show_as,
            class: record.class,
            reminders: record.reminders.clone(),
            online: false,
            guests: GuestRights::default(),
            kept: Self::kept(record, &["attachments"]),
            given: Some(record.given()),
            own_answer: None,
        }
    }

    /// The same event a second time with its people and all it says: the later part of a series that is cut.
    /// Out of office, focus time and working place stay what they are, each with its own properties
    /// (<https://developers.google.com/workspace/calendar/api/guides/calendar-status>).
    ///
    /// `None` when somebody is invited who cannot be read: they would be missing from it. And `None` for a kind
    /// that cannot be made: it would become an ordinary event.
    pub(crate) fn again(record: &EventRecord) -> Option<Self> {
        let cannot_be_made = matches!(
            record.special,
            Special::Birthday | Special::FromMail | Special::Other
        );
        if record.unread_people > 0 || record.people_are_cut || cannot_be_made {
            return None;
        }
        let mut draft = Self::like(record);
        draft.people.clone_from(&record.people);
        draft.own_answer = record
            .own_entry()
            .and_then(|own| Some((address_of(own)?, own.as_object()?)))
            .map(|(address, own)| {
                let mut answer = own.clone();
                answer.retain(|name, _| {
                    matches!(
                        name.as_str(),
                        "responseStatus" | "comment" | "additionalGuests"
                    )
                });
                (address, answer)
            });
        draft.guests = record.guests;
        draft.online = record.has_meet();
        draft.kept = Self::kept(record, &CARRIED);
        if !record.is_tentative {
            draft.kept.remove("status");
        }
        // Said to be public it is so also where the calendar is not.
        if record.raw().get("visibility") == Some(&json!("public")) {
            draft.kept.insert("visibility".to_owned(), json!("public"));
        }
        Some(draft)
    }

    fn kept(record: &EventRecord, names: &[&str]) -> Map<String, Value> {
        let raw = record.raw().iter();
        raw.filter(|(name, _)| names.contains(&name.as_str()))
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect()
    }

    /// Whether it can be sent.
    ///
    /// # Errors
    ///
    /// [`GoogleError::InvalidInput`] says what is wrong.
    pub fn check(&self) -> Result<(), GoogleError> {
        let id = EventId::new("check").unwrap_or_else(|| unreachable!("a constant id"));
        self.to_json(&id).map(drop)
    }

    /// Whether its label has to be written in Google's newer way.
    pub(crate) fn has_label(&self) -> bool {
        self.kept.contains_key("eventLabelId")
    }

    /// Google's `event`.
    pub(crate) fn to_json(&self, id: &EventId) -> Result<Value, GoogleError> {
        if !id.is_ours() {
            return Err(GoogleError::InvalidInput("an id Google does not take"));
        }
        let (start, end) = time::write_span(&self.start, &self.end, self.given.as_ref(), false)?;
        check_reminders(&self.reminders)?;
        let mut event = self.kept.clone();
        event.insert("id".to_owned(), json!(id.as_str()));
        event.insert("summary".to_owned(), json!(one_line(&self.title, MAX_LINE)));
        for (name, text) in [
            ("description", self.description.trim()),
            ("location", self.place.trim()),
        ] {
            if !text.is_empty() {
                event.insert(name.to_owned(), json!(text));
            }
        }
        event.insert("start".to_owned(), start);
        event.insert("end".to_owned(), end);
        if let Some(repeats) = &self.repeats {
            let repeats = match repeats.rule() {
                Some(rule) => repeats.with_rule(&Repeats::fitted(&rule, &self.start)),
                None => None,
            }
            .unwrap_or_else(|| repeats.clone());
            if repeats.series(&self.start, &self.end).is_none() {
                return Err(GoogleError::InvalidInput("a series that cannot be counted"));
            }
            event.insert("recurrence".to_owned(), repeats.to_json());
        }
        let mut people: Vec<(String, Value)> = Vec::new();
        for person in &self.people {
            let (address, mut entry) = invited(person)?;
            if let Some((own, answer)) = &self.own_answer
                && *own == address
                && let Value::Object(entry) = &mut entry
            {
                entry.extend(answer.clone());
            }
            if !people.iter().any(|(known, _)| *known == address) {
                people.push((address, entry));
            }
        }
        if !people.is_empty() {
            let people: Vec<Value> = people.into_iter().map(|(_, entry)| entry).collect();
            event.insert("attendees".to_owned(), json!(people));
        }
        event.insert("transparency".to_owned(), json!(transparency(self.show_as)));
        // Of a working place: "Set the visibility field to 'public'."
        let is_public = self.kept.contains_key("workingLocationProperties")
            || (self.class == Class::Public && self.kept.contains_key("visibility"));
        let visibility = if is_public {
            "public"
        } else {
            visibility(self.class)
        };
        event.insert("visibility".to_owned(), json!(visibility));
        event.insert("reminders".to_owned(), self.reminders.to_json());
        set_guests(self.guests, &mut event);
        if self.online {
            event.insert("conferenceData".to_owned(), meet(id, ""));
        }
        Ok(Value::Object(event))
    }
}

impl EventChanges {
    /// Whether nothing would change.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Whether it is only about what is the user's own on somebody else's meeting: the reminders and whether
    /// it takes their time ("private … reminders, colorId, transparency",
    /// <https://developers.google.com/workspace/calendar/api/concepts/sharing>).
    #[must_use]
    pub fn is_own(&self) -> bool {
        Self {
            show_as: None,
            reminders: None,
            ..self.clone()
        }
        .is_empty()
    }

    /// Whether `record` is as these changes want it already: what became of a change whose answer was lost. Of
    /// a description only the words and links are compared, as Google writes HTML in its own way.
    #[must_use]
    pub fn are_in(&self, record: &EventRecord) -> bool {
        self.patch(record, true).is_ok_and(|patch| patch.is_empty())
    }

    /// What to send so that `now` becomes what is wanted: nothing that is so already, and lists made of
    /// what stands there. Empty when nothing is to be done.
    pub(crate) fn patch(
        &self,
        now: &EventRecord,
        by_words: bool,
    ) -> Result<Map<String, Value>, GoogleError> {
        let mut patch = Map::new();
        let mut set = |name: &str, value: Value| {
            patch.insert(name.to_owned(), value);
        };
        if let Some(title) = &self.title {
            let title = one_line(title, MAX_LINE);
            if title != now.title {
                set("summary", json!(title));
            }
        }
        if let Some(wanted) = &self.description {
            let is_same = if by_words {
                words(wanted) == words(&now.description)
            } else {
                *wanted == now.description
            };
            if !is_same {
                set("description", json!(wanted));
            }
        }
        if let Some(place) = &self.place
            && one_line(place, MAX_LINE) != now.place
        {
            set("location", json!(place.trim()));
        }
        if let Some((start, end)) = &self.time
            && (*start != now.start || *end != now.end)
        {
            let (start, end) = time::write_span(start, end, Some(&now.given()), true)?;
            set("start", start);
            set("end", end);
        }
        if let Some(repeats) = self.repeats(now)? {
            set("recurrence", repeats);
        }
        if let Some(wanted) = &self.people
            && let Some(people) = people(wanted, now)?
        {
            set("attendees", Value::Array(people));
        }
        if let Some(show_as) = self.show_as {
            let is_free = |show_as| show_as == ShowAs::Free;
            if is_free(show_as) != is_free(now.show_as) {
                set("transparency", json!(transparency(show_as)));
            }
        }
        if let Some(class) = self.class
            && class != now.class
        {
            set("visibility", json!(visibility(class)));
        }
        if let Some(reminders) = &self.reminders
            && *reminders != now.reminders
        {
            check_reminders(reminders)?;
            set("reminders", reminders.to_json());
        }
        let is_online = now.online != Online::No && now.online != Online::Failed;
        match self.online {
            Some(true) if !is_online => set("conferenceData", meet(&now.id, &now.version)),
            Some(false) if now.online != Online::No => set("conferenceData", Value::Null),
            _ => {}
        }
        if let Some(guests) = self.guests
            && guests != now.guests
        {
            set_guests(guests, &mut patch);
        }
        Ok(patch)
    }

    /// How it repeats afterwards, when that changes; `null` for not at all.
    fn repeats(&self, now: &EventRecord) -> Result<Option<Value>, GoogleError> {
        if matches!(now.kind, EventKind::Occurrence { .. }) {
            return if self.rule.is_some() {
                Err(GoogleError::InvalidInput(
                    "one meeting of a series does not repeat",
                ))
            } else {
                Ok(None)
            };
        }
        let cannot = GoogleError::InvalidInput("a series that cannot be counted");
        let (start, end) = match &self.time {
            Some((start, end)) => (start, end),
            None => (&now.start, &now.end),
        };
        let is_moved = (start, end) != (&now.start, &now.end);
        let there = match &now.repeats {
            // What was left out and the end follow the series.
            Some(repeats) if is_moved && self.rule != Some(None) => {
                Some(repeats.moved((&now.start, &now.end), (start, end)))
            }
            repeats => repeats.clone().map(Some),
        };
        let wanted = match (&self.rule, there) {
            (None, None) | (Some(None), _) => None,
            (None, Some(there)) => Some(there.ok_or(cannot)?),
            (Some(Some(rule)), there) => {
                let rule = Repeats::fitted(rule, start);
                // Extra dates, a second rule and lines nobody can read would be lost with a new one.
                let repeats = match there {
                    Some(there) => there.and_then(|there| there.with_rule(&rule)),
                    None => Some(Repeats::by(&rule)),
                }
                .ok_or(GoogleError::InvalidInput(
                    "a series that repeats by more than one rule: it cannot get another",
                ))?;
                if repeats.series(start, end).is_none() {
                    return Err(cannot);
                }
                Some(repeats)
            }
        };
        let is_same = match (&wanted, &now.repeats) {
            (Some(wanted), Some(there)) => wanted.is_same(there),
            (wanted, there) => wanted.is_none() && there.is_none(),
        };
        Ok((!is_same).then(|| wanted.map_or(Value::Null, |wanted| wanted.to_json())))
    }
}

/// Everybody who is invited when `wanted` are, made of the entries as they stand: who stays keeps their answer
/// and all that is said of them. `None` when nothing changes.
///
/// "Array fields, if specified, overwrite the existing arrays; this discards any previous array elements."
fn people(wanted: &[Attendee], now: &EventRecord) -> Result<Option<Vec<Value>>, GoogleError> {
    if now.people_are_cut {
        return Err(GoogleError::InvalidInput(
            "Google did not say who is invited: the list cannot be changed",
        ));
    }
    let there = match now.raw().get("attendees") {
        None | Some(Value::Null) => &Vec::new(),
        Some(Value::Array(entries)) => entries,
        Some(_) => {
            return Err(GoogleError::InvalidInput(
                "nobody can tell who is invited: the list cannot be changed",
            ));
        }
    };
    let mut left: Vec<(String, Value)> = Vec::new();
    for person in wanted {
        let (address, entry) = invited(person)?;
        if !left.iter().any(|(known, _)| *known == address) {
            left.push((address, entry));
        }
    }
    let mut people = Vec::new();
    for entry in there {
        let Some(address) = address_of(entry) else {
            people.push(entry.clone());
            continue;
        };
        if let Some(at) = left.iter().position(|(known, _)| *known == address) {
            let (_, wanted) = left.remove(at);
            let mut entry = entry.clone();
            if entry["optional"] == true && wanted.get("optional").is_none() {
                entry["optional"] = json!(false);
            } else if wanted.get("optional").is_some() {
                entry["optional"] = json!(true);
            }
            people.push(entry);
        } else if entry["organizer"] == true || (entry["self"] == true && now.is_own()) {
            people.push(entry.clone());
        }
    }
    people.extend(left.into_iter().map(|(_, entry)| entry));
    Ok((people != *there).then_some(people))
}

#[cfg(test)]
mod tests {
    use my_mail_ical::{Address, Answer, Frequency};

    use super::super::record::tests::event;
    use super::*;

    fn person(address: &str) -> Attendee {
        Attendee::new(Address::mailbox(address), "")
    }

    fn berlin(text: &str) -> CalendarTime {
        CalendarTime::parse(text, Some("Europe/Berlin")).unwrap()
    }

    fn patch(changes: &EventChanges, now: &EventRecord) -> Value {
        Value::Object(changes.patch(now, false).unwrap())
    }

    #[test]
    fn a_new_event_says_all_that_was_wanted() {
        let mut draft = EventDraft::new(
            " Retro\nspective ".to_owned(),
            berlin("20261216T110000"),
            berlin("20261216T120000"),
        );
        draft.description = "<b>What went well</b>".to_owned();
        draft.place = "Room 4, Hafenplatz 4, Berlin".to_owned();
        draft.people = vec![
            person("jonas@example.com"),
            person("JONAS@example.com"),
            person("lena@m\u{fc}nchen.example"),
            person("lena@xn--mnchen-3ya.example"),
        ];
        draft.people[0].role = Role::Optional;
        draft.class = Class::Private;
        draft.show_as = ShowAs::Free;
        draft.online = true;
        let mut rule = Rule::every(Frequency::Weekly);
        rule.until = CalendarTime::parse("20270331", None);
        draft.repeats = Some(Repeats::by(&rule));
        let id = EventId::new("abcde").unwrap();
        assert_eq!(
            draft.to_json(&id).unwrap(),
            json!({
                "id": "abcde", "summary": "Retro spective", "description": "<b>What went well</b>",
                "location": "Room 4, Hafenplatz 4, Berlin",
                "start": {"dateTime": "2026-12-16T11:00:00", "timeZone": "Europe/Berlin"},
                "end": {"dateTime": "2026-12-16T12:00:00", "timeZone": "Europe/Berlin"},
                "recurrence": ["RRULE:FREQ=WEEKLY;UNTIL=20270331T215959Z"],
                "attendees": [{"email": "jonas@example.com", "optional": true}, {"email": "lena@m\u{fc}nchen.example"}],
                "transparency": "transparent", "visibility": "private", "reminders": {"useDefault": true},
                "guestsCanModify": false, "guestsCanInviteOthers": true, "guestsCanSeeOtherGuests": true,
                "conferenceData": {"createRequest": {"requestId": "abcde", "conferenceSolutionKey": {"type": "hangoutsMeet"}}},
            })
        );
        assert!(draft.to_json(&EventId::new("XYZ_").unwrap()).is_err());
        assert!(!format!("{draft:?}").contains("Retro"));
        draft
            .people
            .push(Attendee::new(Address::mailbox("nobody"), ""));
        assert!(draft.check().is_err());
    }

    #[test]
    fn only_what_is_different_is_sent() {
        let now = event(&json!({"location": "Room 4, Hafenplatz 4", "description": "<p>a</p>"}));
        let same = EventChanges {
            title: Some("Design  review".to_owned()),
            description: Some("<p>a</p>".to_owned()),
            place: Some("Room 4, Hafenplatz 4".to_owned()),
            time: Some((now.start.clone(), now.end.clone())),
            rule: Some(None),
            people: Some(Vec::new()),
            show_as: Some(ShowAs::Busy),
            class: Some(Class::Public),
            reminders: Some(Reminders::default()),
            online: Some(false),
            guests: Some(GuestRights::default()),
        };
        assert_eq!(patch(&same, &now), json!({}));
        assert!(same.are_in(&now) && !same.is_empty() && !same.is_own());
        let words = EventChanges {
            description: Some("a".to_owned()),
            ..EventChanges::default()
        };
        assert!(words.are_in(&now));
        assert_eq!(patch(&words, &now), json!({"description": "a"}));
        let days = EventChanges {
            time: Some((
                CalendarTime::parse("20261215", None).unwrap(),
                CalendarTime::parse("20261216", None).unwrap(),
            )),
            ..EventChanges::default()
        };
        assert_eq!(
            patch(&days, &now),
            json!({
                "start": {"date": "2026-12-15", "dateTime": null, "timeZone": null},
                "end": {"date": "2026-12-16", "dateTime": null, "timeZone": null},
            })
        );
        let own = EventChanges {
            show_as: Some(ShowAs::Free),
            ..EventChanges::default()
        };
        assert!(own.is_own());
    }

    #[test]
    fn nobody_is_uninvited_who_was_not_taken_off() {
        let raw = json!([
            {"email": "ada@example.com", "self": true, "organizer": true, "responseStatus": "accepted"},
            {"email": "Jonas@example.com", "responseStatus": "accepted", "additionalGuests": 2, "comment": "with two"},
            {"email": "lena@example.com", "responseStatus": "declined", "optional": true},
            {"displayName": "nobody can tell who"}
        ]);
        let now = event(&json!({"attendees": raw}));
        let wanted = |people: Vec<Attendee>| EventChanges {
            people: Some(people),
            ..EventChanges::default()
        };
        // The same people, without the organiser and without the one nobody can read.
        let mut lena = person("lena@example.com");
        lena.role = Role::Optional;
        let same = wanted(vec![person("jonas@example.com"), lena.clone()]);
        assert_eq!(patch(&same, &now), json!({}));
        // One goes, one comes: the others keep all that is said of them.
        let changed = wanted(vec![person("jonas@example.com"), person("sam@example.com")]);
        assert_eq!(
            patch(&changed, &now),
            json!({"attendees": [
                raw[0], raw[1], raw[3], {"email": "sam@example.com"}
            ]})
        );
        lena.role = Role::Required;
        let needed = wanted(vec![person("jonas@example.com"), lena]);
        assert_eq!(patch(&needed, &now)["attendees"][2]["optional"], false);
        assert_eq!(
            patch(&needed, &now)["attendees"][2]["responseStatus"],
            "declined"
        );
        for odd in [
            json!({"attendees": raw, "attendeesOmitted": true}),
            json!({"attendees": 7}),
        ] {
            assert!(changed.patch(&event(&odd), false).is_err());
        }
        assert_eq!(now.people[1].answer, Answer::Accepted);
    }

    #[test]
    fn a_series_moves_with_its_end_and_what_was_left_out() {
        let now = event(&json!({"recurrence": [
            "RRULE:FREQ=WEEKLY;BYDAY=TU;UNTIL=20270202T120000Z", "EXDATE;TZID=Europe/Berlin:20261222T130000"
        ]}));
        let moved = EventChanges {
            time: Some((berlin("20261216T150000"), berlin("20261216T160000"))),
            ..EventChanges::default()
        };
        let lines = patch(&moved, &now)["recurrence"].to_string();
        assert!(
            lines.contains("BYDAY=WE")
                && lines.contains("20261223T150000")
                && lines.contains("20270203T140000Z"),
            "{lines}"
        );
        // A longer meeting: the rule stays.
        let longer = EventChanges {
            time: Some((now.start.clone(), berlin("20261215T150000"))),
            ..EventChanges::default()
        };
        assert_eq!(longer.repeats(&now).unwrap(), None);
        let daily = EventChanges {
            rule: Some(Some(Rule::every(Frequency::Daily))),
            ..EventChanges::default()
        };
        assert_eq!(
            patch(&daily, &now)["recurrence"],
            json!([
                "RRULE:FREQ=DAILY",
                "EXDATE;TZID=Europe/Berlin:20261222T130000"
            ])
        );
        let once = EventChanges {
            rule: Some(None),
            ..EventChanges::default()
        };
        assert_eq!(patch(&once, &now), json!({"recurrence": null}));
        // Written in another way it is still the same rule.
        let same = now.repeats.as_ref().unwrap().rule();
        assert_eq!(
            patch(
                &EventChanges {
                    rule: Some(same),
                    ..EventChanges::default()
                },
                &now
            ),
            json!({})
        );
        let single =
            event(&json!({"recurringEventId": "s", "originalStartTime": {"date": "2026-12-15"}}));
        assert!(daily.patch(&single, false).is_err());
        // What cannot be counted cannot be moved, but renamed.
        let odd = event(&json!({"recurrence": ["RRULE:FREQ=SOMETIMES"]}));
        assert!(moved.patch(&odd, false).is_err());
        let renamed = EventChanges {
            title: Some("x".to_owned()),
            ..EventChanges::default()
        };
        assert_eq!(patch(&renamed, &odd), json!({"summary": "x"}));
    }

    #[test]
    fn a_meet_is_asked_for_once() {
        let on = EventChanges {
            online: Some(true),
            ..EventChanges::default()
        };
        let off = EventChanges {
            online: Some(false),
            ..EventChanges::default()
        };
        let now = event(&json!({}));
        assert_eq!(
            patch(&on, &now)["conferenceData"]["createRequest"]["requestId"],
            "made0up1"
        );
        assert_eq!(patch(&on, &now), patch(&on, &now));
        let pending = event(
            &json!({"conferenceData": {"createRequest": {"status": {"statusCode": "pending"}}}}),
        );
        assert_eq!(patch(&on, &pending), json!({}));
        assert_eq!(patch(&off, &pending), json!({"conferenceData": null}));
    }

    #[test]
    fn a_copy_has_no_people_and_a_second_one_has_them_all() {
        let now = event(&json!({
            "attendees": [{"email": "jonas@example.com"}], "attachments": [{"fileUrl": "https://drive.example/1", "title": "Plan"}],
            "extendedProperties": {"private": {"a": "b"}}, "colorId": "3", "hangoutLink": "https://meet.google.com/abc-defg-hij"
        }));
        let copy = EventDraft::copy_of(&now, None).unwrap();
        assert!(copy.people.is_empty() && !copy.online && copy.kept.len() == 1);
        let again = EventDraft::again(&now).unwrap();
        assert!(again.people.len() == 1 && again.online && again.kept.len() == 3);
        assert_eq!(EventDraft::again(&event(&json!({"attendees": [{}]}))), None);
        assert_eq!(
            EventDraft::again(&event(&json!({"attendeesOmitted": true}))),
            None
        );
    }
}
