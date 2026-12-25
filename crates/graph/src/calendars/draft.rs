//! What is written: a new event, and the changes of one.
//!
//! <https://learn.microsoft.com/graph/api/calendar-post-events>, `event-update`,
//! <https://learn.microsoft.com/graph/outlook-calendar-online-meetings> (read 2026-12-23).

use std::fmt;

use my_mail_model::address_key;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::list::OnlineMeetingProvider;
use super::record::{AttendeeKind, EventRecord, EventTime, Place, Sensitivity};
use super::rule::{SeriesRule, written};
use super::zones::Zone;
use crate::actions::check_category;
use crate::agenda::{MAX_INVITED, RULE};
use crate::bodies::BodyContent;
use crate::calendar::{EventKind, MeetingTime, OrganizerAsks, ShowAs, TimeSpan};
use crate::error::GraphError;
use crate::folders::MAX_ID_LEN;
use crate::messages::{Importance, MAX_SUBJECT_CHARS, Mailbox};
use crate::organise::email_address;
use crate::text;
use crate::wall_time::WallTime;

/// The longest name of a place sent, in characters.
const MAX_PLACE_CHARS: usize = 512;
/// The longest reminder sent: a year.
const MAX_REMINDER_MINUTES: u32 = 366 * 24 * 60;

/// The name a new event is given before it is sent (`transactionId`): "a custom identifier specified by a
/// client app for the server to avoid redundant POST operations in case of client retries to create the same
/// event".
///
/// Make one when the user presses Send, **store it before the event is sent**, and use the same one for
/// whatever is done about that event until it is known to be there.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TransactionId(String);

impl TransactionId {
    /// A new one, from the operating system's random numbers.
    ///
    /// # Errors
    ///
    /// [`GraphError::InvalidInput`] when the system has none to give.
    pub fn random() -> Result<Self, GraphError> {
        let mut bytes = [0_u8; 16];
        getrandom::fill(&mut bytes)
            .map_err(|_| GraphError::InvalidInput("the system has no random numbers"))?;
        // A UUID of version 4 (RFC 9562), as in Microsoft's examples.
        bytes[6] = bytes[6] & 0x0f | 0x40;
        bytes[8] = bytes[8] & 0x3f | 0x80;
        let digits = format!("{:032x}", u128::from_be_bytes(bytes));
        Ok(Self(format!(
            "{}-{}-{}-{}-{}",
            &digits[..8],
            &digits[8..12],
            &digits[12..16],
            &digits[16..20],
            &digits[20..]
        )))
    }

    /// One stored earlier with [`TransactionId::as_str`].
    #[must_use]
    pub fn from_stored(id: &str) -> Option<Self> {
        text::identifier(id, MAX_ID_LEN).map(Self)
    }

    /// The id as text, to store it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Somebody to invite, or a room. `Debug` shows no name and no address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invitee {
    /// Who.
    pub mailbox: Mailbox,
    /// Needed or not, or a room.
    pub kind: AttendeeKind,
}

/// A new event. `Debug` shows none of its words.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventDraft {
    /// The title.
    pub subject: String,
    /// The description.
    pub body: Option<BodyContent>,
    /// When it is. For a series, when its first meeting is.
    pub time: EventTime,
    /// How it repeats.
    pub rule: Option<SeriesRule>,
    /// Who is invited, rooms included. **With anybody here, creating the event sends the invitations.**
    pub people: Vec<Invitee>,
    /// Where it is. A room is asked for by inviting it ([`AttendeeKind::Resource`]); standing here only says
    /// where to go.
    pub places: Vec<Place>,
    /// How it shows the user to others.
    pub show_as: ShowAs,
    /// How much others see of it.
    pub sensitivity: Sensitivity,
    /// How important it is.
    pub importance: Importance,
    /// The names of its categories.
    pub categories: Vec<String>,
    /// How many minutes before the start the user is reminded; `None` for no reminder.
    pub reminder: Option<u32>,
    /// Hold it online, with one of the calendar's
    /// [`online_meetings`](crate::Calendar::online_meetings). It can never be taken back.
    pub online: Option<OnlineMeetingProvider>,
    /// What is wanted of the invited.
    pub asks: OrganizerAsks,
    /// The invited do not see each other.
    pub hides_people: bool,
}

impl fmt::Debug for EventDraft {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EventDraft")
            .field("time", &self.time)
            .field("rule", &self.rule)
            .field("people", &self.people.len())
            .field("online", &self.online)
            .finish_non_exhaustive()
    }
}

/// What to change of an event: what is `None` stays as it is. `Debug` shows what changes, not to what.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct EventChanges {
    /// The title.
    pub subject: Option<String>,
    /// The description. What joins an online meeting is kept in it
    /// ([`GraphClient::change_event`](crate::GraphClient::change_event)).
    pub body: Option<BodyContent>,
    /// When it is. The series' own time is that of its first meeting.
    pub time: Option<EventTime>,
    /// How it repeats; `Some(None)` to make a series a single event.
    pub rule: Option<Option<SeriesRule>>,
    /// **Everybody** who is invited from now on: who is not here is told that it is off for them. When nothing
    /// else changes, only those who came or went get a mail.
    pub people: Option<Vec<Invitee>>,
    /// Every place.
    pub places: Option<Vec<Place>>,
    /// How it shows the user to others.
    pub show_as: Option<ShowAs>,
    /// How much others see of it.
    pub sensitivity: Option<Sensitivity>,
    /// How important it is.
    pub importance: Option<Importance>,
    /// Every category.
    pub categories: Option<Vec<String>>,
    /// The reminder; `Some(None)` for none.
    pub reminder: Option<Option<u32>>,
    /// Hold it online from now on.
    pub online: Option<OnlineMeetingProvider>,
    /// What is wanted of the invited.
    pub asks: Option<OrganizerAsks>,
    /// The invited do not see each other.
    pub hides_people: Option<bool>,
}

impl fmt::Debug for EventChanges {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EventChanges")
            .field("subject", &self.subject.is_some())
            .field("body", &self.body.is_some())
            .field("time", &self.time)
            .field("rule", &self.rule)
            .field("people", &self.people.as_ref().map(Vec::len))
            .field("places", &self.places.as_ref().map(Vec::len))
            .field("show_as", &self.show_as)
            .field("sensitivity", &self.sensitivity)
            .field("reminder", &self.reminder)
            .field("online", &self.online)
            .finish_non_exhaustive()
    }
}

impl EventDraft {
    /// An event with nothing said but its title and time: busy, seen by others as the calendar allows, with
    /// Outlook's usual wishes and no reminder.
    #[must_use]
    pub fn new(subject: String, time: EventTime) -> Self {
        Self {
            subject,
            body: None,
            time,
            rule: None,
            people: Vec::new(),
            places: Vec::new(),
            show_as: ShowAs::Busy,
            sensitivity: Sensitivity::Normal,
            importance: Importance::Normal,
            categories: Vec::new(),
            reminder: None,
            online: None,
            asks: OrganizerAsks {
                response_requested: true,
                allows_proposals: true,
            },
            hides_people: false,
        }
    }

    /// An event like `record`, on the same clock, **without its people** and without its online meeting: "Copy
    /// to my calendar", and what is created elsewhere when an event is moved to another calendar.
    ///
    /// Microsoft has no way to move an event. Moving one is creating this and then deleting the other, which
    /// is only right for an event without people: those would get a cancellation and an invitation. What a copy
    /// does not have is its attachments, and in a series what single meetings had of their own.
    ///
    /// `None` for one whose time no clock shows, and for one whose description was not read (it came in a list, or
    /// [bare](EventRecord::is_bare)): the copy would lack it. Read it whole first
    /// ([`GraphClient::whole_event`](crate::GraphClient::whole_event)).
    #[must_use]
    pub fn copy_of(record: &EventRecord) -> Option<Self> {
        if record.body.is_none() || record.is_bare {
            return None;
        }
        // A meeting held online says how to join it in its body: that stays true.
        let single = matches!(
            record.event.kind,
            EventKind::Occurrence | EventKind::Exception
        );
        Some(Self {
            subject: record.event.subject.clone(),
            body: record.body.clone(),
            time: record.clock()?,
            rule: if single { None } else { record.rule.clone() },
            people: Vec::new(),
            places: record.places.clone(),
            show_as: match record.event.show_as {
                ShowAs::Unknown => ShowAs::Busy,
                show_as => show_as,
            },
            sensitivity: record.sensitivity,
            importance: record.importance,
            categories: record.categories.clone(),
            reminder: record.reminder,
            online: None,
            asks: record.event.asks,
            hides_people: false,
        })
    }

    /// The same event with nobody invited yet: **the way to send files with an invitation**. An event cannot be
    /// created with attachments, and one with people sends its invitations at once. So: create this, attach the
    /// files, and then invite everybody with a change of [`EventChanges::people`].
    #[must_use]
    pub fn without_people(&self) -> Self {
        Self {
            people: Vec::new(),
            ..self.clone()
        }
    }

    /// Whether it can be sent.
    ///
    /// # Errors
    ///
    /// [`GraphError::InvalidInput`] says what is wrong.
    pub fn check(&self) -> Result<(), GraphError> {
        self.to_json().map(drop)
    }

    /// Graph's `event`.
    pub(super) fn to_json(&self) -> Result<Value, GraphError> {
        let whole = EventChanges {
            subject: Some(self.subject.clone()),
            body: self.body.clone(),
            time: Some(self.time.clone()),
            rule: self.rule.clone().map(Some),
            people: (!self.people.is_empty()).then(|| self.people.clone()),
            places: (!self.places.is_empty()).then(|| self.places.clone()),
            show_as: Some(self.show_as),
            sensitivity: Some(self.sensitivity),
            importance: Some(self.importance),
            categories: (!self.categories.is_empty()).then(|| self.categories.clone()),
            reminder: Some(self.reminder),
            online: self.online,
            asks: Some(self.asks),
            hides_people: self.hides_people.then_some(true),
        };
        whole.to_json()
    }
}

impl EventChanges {
    /// Only another time, on the clock the event is on: a drag in the calendar, or somebody's proposal
    /// ([`Attendee::proposes`](crate::Attendee::proposes)) that is taken, which Microsoft's guide has the
    /// organiser do just so. `None` for a time no clock shows.
    #[must_use]
    pub fn moved(record: &EventRecord, to: TimeSpan) -> Option<Self> {
        Some(Self {
            time: Some(EventTime::timed(to, &record.zone())?),
            ..Self::default()
        })
    }

    /// Whether nothing would change.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Whether it is only about what is the user's own on somebody else's meeting: the reminder, the
    /// categories, how private it is and how it shows the user.
    #[must_use]
    pub fn is_own(&self) -> bool {
        let others = Self {
            show_as: None,
            sensitivity: None,
            categories: None,
            reminder: None,
            ..self.clone()
        };
        others.is_empty()
    }

    /// Whether `record` is as these changes want it: what became of a change whose answer was lost. Of a description
    /// only the words are compared, as Exchange writes everything else in its own way.
    #[must_use]
    pub fn are_in(&self, record: &EventRecord) -> bool {
        fn is<V: PartialEq>(wanted: Option<&V>, found: &V) -> bool {
            wanted.is_none_or(|wanted| wanted == found)
        }
        let places = |places: &[Place]| -> Vec<String> {
            places
                .iter()
                .map(|place| text::one_line(&place.name, MAX_PLACE_CHARS))
                .filter(|name| !name.is_empty())
                .collect()
        };
        let sorted = |mut words: Vec<String>| {
            words.sort_unstable();
            words
        };
        let address = |mailbox: &Mailbox| address_key(mailbox.address.trim());
        let organizer = record.event.organizer.as_ref().map(address);
        let is_there = |people: &Vec<Invitee>| {
            let wanted = people.iter().map(|person| address(&person.mailbox));
            let found = record.people.iter().map(|person| address(&person.mailbox));
            // Exchange may put the organiser among the invited.
            let without = |people: Vec<String>| {
                let mut people = sorted(people);
                people.dedup();
                people.retain(|person| Some(person) != organizer.as_ref());
                people
            };
            record.unread_people == 0 && without(wanted.collect()) == without(found.collect())
        };
        is(
            self.subject
                .as_ref()
                .map(|subject| text::one_line(subject, MAX_SUBJECT_CHARS))
                .as_ref(),
            &record.event.subject,
        ) && self
            .time
            .as_ref()
            .is_none_or(|time| moments(time).as_ref() == Some(&record.event.time))
            && self.rule.as_ref().is_none_or(|rule| {
                rule.as_ref().map(|rule| &rule.recurrence)
                    == record.rule.as_ref().map(|rule| &rule.recurrence)
            })
            && self.people.as_ref().is_none_or(is_there)
            && self
                .places
                .as_ref()
                .is_none_or(|wanted| places(wanted) == places(&record.places))
            && is(self.show_as.as_ref(), &record.event.show_as)
            && is(self.sensitivity.as_ref(), &record.sensitivity)
            && is(self.importance.as_ref(), &record.importance)
            && self
                .categories
                .as_ref()
                .is_none_or(|wanted| sorted(wanted.clone()) == sorted(record.categories.clone()))
            && is(self.reminder.as_ref(), &record.reminder)
            && (self.online.is_none() || record.is_online)
            && is(self.asks.as_ref(), &record.event.asks)
            && is(self.hides_people.as_ref(), &record.hides_people)
            && self.body.as_ref().is_none_or(|wanted| {
                let there = record.body.as_ref();
                there.is_some_and(|there| words_of(there) == words_of(wanted))
            })
    }

    /// Graph's `event` with what changes.
    pub(super) fn to_json(&self) -> Result<Value, GraphError> {
        let mut event = json!({});
        if let Some(subject) = &self.subject {
            event["subject"] = json!(text::one_line(subject, MAX_SUBJECT_CHARS));
        }
        if let Some(body) = &self.body {
            event["body"] = match body {
                BodyContent::Html(html) => json!({"contentType": "html", "content": html}),
                BodyContent::Text(text) => json!({"contentType": "text", "content": text}),
            };
        }
        if let Some(time) = &self.time {
            write_time(time, &mut event)?;
        }
        if let Some(rule) = &self.rule {
            event["recurrence"] = match rule {
                None => Value::Null,
                Some(rule) => {
                    rule.check()?;
                    if let Some(time) = &self.time
                        && time.day() != Some(rule.recurrence.starts)
                    {
                        // "MUST correspond to the date value of the start property on the event".
                        return Err(GraphError::InvalidInput(
                            "a series that does not start on the day of its first meeting",
                        ));
                    }
                    rule.to_json()
                }
            };
        }
        if let Some(people) = &self.people {
            if people.len() > MAX_INVITED {
                return Err(GraphError::InvalidInput(
                    "more people than an event of Outlook can have",
                ));
            }
            event["attendees"] = people
                .iter()
                .map(|person| {
                    Ok(json!({
                        "type": person.kind.graph_name(),
                        "emailAddress": email_address(&person.mailbox)?,
                    }))
                })
                .collect::<Result<Vec<_>, GraphError>>()?
                .into();
        }
        if let Some(places) = &self.places {
            write_places(places, &mut event);
        }
        if let Some(show_as) = self.show_as {
            event["showAs"] = json!(status(show_as).ok_or(GraphError::InvalidInput(
                "an event cannot be made to show nothing",
            ))?);
        }
        if let Some(sensitivity) = self.sensitivity {
            event["sensitivity"] = json!(sensitivity.graph_name());
        }
        if let Some(importance) = self.importance {
            event["importance"] = json!(match importance {
                Importance::Low => "low",
                Importance::Normal => "normal",
                Importance::High => "high",
            });
        }
        if let Some(categories) = &self.categories {
            for category in categories {
                check_category(category)?;
            }
            event["categories"] = json!(categories);
        }
        if let Some(reminder) = self.reminder {
            event["isReminderOn"] = json!(reminder.is_some());
            if let Some(minutes) = reminder {
                if minutes > MAX_REMINDER_MINUTES {
                    return Err(GraphError::InvalidInput(
                        "a reminder more than a year before",
                    ));
                }
                event["reminderMinutesBeforeStart"] = json!(minutes);
            }
        }
        if let Some(online) = self.online {
            event["isOnlineMeeting"] = json!(true);
            event["onlineMeetingProvider"] = json!(online.graph_name());
        }
        if let Some(asks) = self.asks {
            event["responseRequested"] = json!(asks.response_requested);
            event["allowNewTimeProposals"] = json!(asks.allows_proposals);
        }
        if let Some(hides) = self.hides_people {
            event["hideAttendees"] = json!(hides);
        }
        Ok(event)
    }
}

/// A `freeBusyStatus`.
fn status(show_as: ShowAs) -> Option<&'static str> {
    Some(match show_as {
        ShowAs::Free => "free",
        ShowAs::Tentative => "tentative",
        ShowAs::Busy => "busy",
        ShowAs::OutOfOffice => "oof",
        ShowAs::WorkingElsewhere => "workingElsewhere",
        ShowAs::Unknown => return None,
    })
}

const UNKNOWN_ZONE: GraphError = GraphError::InvalidInput("a time zone nobody knows");

/// The moments of a time. `None` when a zone is not known or a time is none.
pub(super) fn moments(time: &EventTime) -> Option<MeetingTime> {
    match time {
        EventTime::Timed { start, end } => {
            let moment = |time: &WallTime| Zone::named(time.zone())?.moment(time);
            TimeSpan::new(moment(start)?, moment(end)?).map(MeetingTime::Timed)
        }
        EventTime::AllDay { first, until, .. } => (first < until).then_some(MeetingTime::AllDay {
            first: *first,
            until: *until,
        }),
    }
}

/// `start`, `end` and `isAllDay`, the zones by the names Microsoft gives them.
fn write_time(time: &EventTime, event: &mut Value) -> Result<(), GraphError> {
    let zone = |name: &str| {
        let zone = Zone::named(name).ok_or(UNKNOWN_ZONE)?;
        zone.microsoft().map(str::to_owned).ok_or(UNKNOWN_ZONE)
    };
    let (start, end, all_day) = match time {
        EventTime::Timed { start, end } => (
            json!({"dateTime": start.local(), "timeZone": zone(start.zone())?}),
            json!({"dateTime": end.local(), "timeZone": zone(end.zone())?}),
            false,
        ),
        EventTime::AllDay {
            first,
            until,
            zone: name,
        } => {
            // "Start and end time must be set to midnight and be in the same time zone."
            let zone = zone(name)?;
            let midnight =
                |day| json!({"dateTime": format!("{}T00:00:00", written(day)), "timeZone": zone});
            (midnight(*first), midnight(*until), true)
        }
    };
    if moments(time).is_none() {
        return Err(GraphError::InvalidInput(
            "an event that ends before it starts",
        ));
    }
    event["start"] = start;
    event["end"] = end;
    event["isAllDay"] = json!(all_day);
    Ok(())
}

/// `location` for one place or none, `locations` for more: "The location and locations properties always
/// correspond with each other".
fn write_places(places: &[Place], event: &mut Value) {
    let mut written = places.iter().filter_map(|place| {
        let name = text::one_line(&place.name, MAX_PLACE_CHARS);
        let mut value = json!({ "displayName": name });
        for (name, detail) in place.details.of(&place.name).into_iter().flatten() {
            value[name] = detail.clone();
        }
        if let Some(address) = place.address.as_deref().and_then(|a| text::address(a, 512)) {
            value["locationEmailAddress"] = json!(address);
        }
        (!name.is_empty()).then_some(value)
    });
    match (written.next(), written.next()) {
        (None, _) => event["location"] = json!({ "displayName": "" }),
        (Some(one), None) => event["location"] = one,
        (Some(one), Some(two)) => {
            event["locations"] = [one, two].into_iter().chain(written).collect();
        }
    }
}

/// Where in an HTML description Teams' part begins: the element the rule is in.
fn teams_part(html: &str) -> Option<usize> {
    let at = html.find(RULE)?;
    let lower = html[..at].to_ascii_lowercase();
    let begins = ["<div", "<p", "<span", "<"]
        .iter()
        .find_map(|tag| lower.rfind(tag));
    Some(begins.unwrap_or(at))
}

/// The organiser's own words, without what Teams put under them; `None` without any, or when nothing divides
/// them.
pub(super) fn own_part(body: &BodyContent) -> Option<BodyContent> {
    let own = match body {
        BodyContent::Text(text) => {
            BodyContent::Text(text[..text.find(RULE)?].trim_end().to_owned())
        }
        BodyContent::Html(html) => BodyContent::Html(html[..teams_part(html)?].to_owned()),
    };
    (!words_of(&own).is_empty()).then_some(own)
}

/// `new` in place of the organiser's own words in `old`, with everything Teams put under them kept.
///
/// "Preserve the meeting blob for online meeting. Inadvertently removing the meeting blob from the body would
/// disable meeting online." What the blob looks like is documented nowhere; it begins with a rule of
/// underscores in every invitation. `None` when there is no such rule: then the words cannot be changed safely.
pub(super) fn with_own_words(old: &BodyContent, new: &BodyContent) -> Option<BodyContent> {
    match old {
        BodyContent::Text(old) => {
            let BodyContent::Text(new) = new else {
                return None;
            };
            let at = old.find(RULE)?;
            Some(BodyContent::Text(format!("{new}\r\n{}", &old[at..])))
        }
        BodyContent::Html(old) => {
            let kept = &old[teams_part(old)?..];
            let kept = match kept.to_ascii_lowercase().rfind("</body") {
                Some(end) => &kept[..end],
                None => kept,
            };
            let new = match new {
                BodyContent::Html(html) => html.clone(),
                BodyContent::Text(text) => as_html(text),
            };
            let end = new
                .to_ascii_lowercase()
                .rfind("</body")
                .unwrap_or(new.len());
            Some(BodyContent::Html(format!(
                "{}{kept}{}",
                &new[..end],
                &new[end..]
            )))
        }
    }
}

/// The letters of a description, without white space, markup and what Teams adds: the same before and after
/// Exchange wrote it in its own way. Two that differ in nothing else are told apart nowhere here.
fn words_of(body: &BodyContent) -> String {
    let text = match body {
        BodyContent::Text(text) => text.clone(),
        BodyContent::Html(html) => {
            let lower = html.to_ascii_lowercase();
            let mut text = String::with_capacity(html.len());
            let mut at = 0;
            while let Some(open) = html[at..].find('<').map(|open| at + open) {
                text.push_str(&html[at..open]);
                // What stands in these is no text.
                let silent = [("<style", "</style"), ("<head", "</head"), ("<!--", "-->")]
                    .into_iter()
                    .find(|(start, _)| {
                        lower[open..].strip_prefix(start).is_some_and(|rest| {
                            *start == "<!--"
                                || rest.starts_with(|c: char| c == '>' || c.is_ascii_whitespace())
                        })
                    })
                    .and_then(|(_, end)| lower[open..].find(end));
                let from = open + silent.unwrap_or(0);
                at = html[from..]
                    .find('>')
                    .map_or(html.len(), |close| from + close + 1);
            }
            text.push_str(&html[at..]);
            for (name, character) in [
                ("&nbsp;", " "),
                ("&lt;", "<"),
                ("&gt;", ">"),
                ("&quot;", "\""),
                ("&#39;", "'"),
                ("&amp;", "&"),
            ] {
                text = text.replace(name, character);
            }
            text
        }
    };
    let own = text.split(RULE).next().unwrap_or_default();
    own.chars().filter(|c| !c.is_whitespace()).collect()
}

/// Plain text as HTML that reads the same.
fn as_html(text: &str) -> String {
    let mut html = String::with_capacity(text.len() + 32);
    for character in text.replace("\r\n", "\n").chars() {
        match character {
            '&' => html.push_str("&amp;"),
            '<' => html.push_str("&lt;"),
            '>' => html.push_str("&gt;"),
            '\n' => html.push_str("<br>"),
            other => html.push(other),
        }
    }
    format!("<html><body>{html}</body></html>")
}

/// Whether the address to join a meeting is in a body, as text or in HTML.
pub(super) fn has_link(body: &BodyContent, link: &url::Url) -> bool {
    let (BodyContent::Html(body) | BodyContent::Text(body)) = body;
    body.contains(link.as_str()) || body.contains(&link.as_str().replace('&', "&amp;"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendars::record::{PlaceDetails, parse_record};
    use crate::recurrence::{CalendarDate, Recurrence, RecurrenceEnd, RecurrencePattern, Weekday};

    fn timed(start: &str, end: &str, zone: &str) -> EventTime {
        let wall = |local: &str| {
            WallTime::from_json(&json!({"dateTime": local, "timeZone": zone})).unwrap()
        };
        EventTime::Timed {
            start: wall(start),
            end: wall(end),
        }
    }

    fn draft() -> EventDraft {
        EventDraft::new(
            "Design\nreview".to_owned(),
            timed(
                "2026-12-15T13:00:00",
                "2026-12-15T14:00:00",
                "Europe/Berlin",
            ),
        )
    }

    fn person(address: &str) -> Invitee {
        Invitee {
            mailbox: Mailbox {
                name: "Jonas Weber".to_owned(),
                address: address.to_owned(),
            },
            kind: AttendeeKind::Optional,
        }
    }

    fn place(name: &str, address: Option<&str>) -> Place {
        Place {
            name: name.to_owned(),
            address: address.map(str::to_owned),
            is_room: false,
            details: PlaceDetails::default(),
        }
    }

    fn daily(starts: &str) -> SeriesRule {
        let recurrence = Recurrence {
            pattern: RecurrencePattern::Daily,
            interval: 1,
            starts: CalendarDate::parse(starts).unwrap(),
            ends: RecurrenceEnd::After(3),
        };
        SeriesRule::new(recurrence, Weekday::Monday)
    }

    #[test]
    fn a_plain_event_says_what_it_is_in_microsofts_words() {
        assert_eq!(
            draft().to_json().unwrap(),
            json!({
                "subject": "Design review",
                "start": {"dateTime": "2026-12-15T13:00:00", "timeZone": "W. Europe Standard Time"},
                "end": {"dateTime": "2026-12-15T14:00:00", "timeZone": "W. Europe Standard Time"},
                "isAllDay": false, "showAs": "busy", "sensitivity": "normal", "importance": "normal",
                "isReminderOn": false, "responseRequested": true, "allowNewTimeProposals": true
            })
        );
    }

    #[test]
    fn a_full_event_has_everything() {
        let mut full = draft();
        full.body = Some(BodyContent::Text("Hello".to_owned()));
        full.rule = Some(daily("2026-12-15"));
        full.people = vec![person("jonas@example.com")];
        full.places = vec![
            place("Room 4", Some("room4@example.com")),
            place(" ", None),
            place("Online", None),
        ];
        full.show_as = ShowAs::OutOfOffice;
        full.sensitivity = Sensitivity::Private;
        full.importance = Importance::High;
        full.categories = vec!["Blue category".to_owned()];
        full.reminder = Some(15);
        full.online = Some(OnlineMeetingProvider::Teams);
        full.hides_people = true;
        let event = full.to_json().unwrap();
        assert_eq!(
            event["body"],
            json!({"contentType": "text", "content": "Hello"})
        );
        assert_eq!(event["recurrence"]["range"]["startDate"], "2026-12-15");
        assert_eq!(
            event["attendees"],
            json!([{"type": "optional", "emailAddress": {"address": "jonas@example.com", "name": "Jonas Weber"}}])
        );
        assert_eq!(
            event["locations"],
            json!([{"displayName": "Room 4", "locationEmailAddress": "room4@example.com"}, {"displayName": "Online"}])
        );
        assert_eq!(
            (&event["showAs"], &event["sensitivity"]),
            (&json!("oof"), &json!("private"))
        );
        assert_eq!(event["reminderMinutesBeforeStart"], 15);
        assert_eq!(
            (&event["isOnlineMeeting"], &event["onlineMeetingProvider"]),
            (&json!(true), &json!("teamsForBusiness"))
        );
        assert_eq!(
            (&event["hideAttendees"], &event["importance"]),
            (&json!(true), &json!("high"))
        );
        assert_eq!(event["categories"], json!(["Blue category"]));
        let shown = format!("{full:?}");
        assert!(
            !shown.contains("Design") && !shown.contains("jonas"),
            "{shown}"
        );
        assert!(
            full.without_people()
                .to_json()
                .unwrap()
                .get("attendees")
                .is_none()
        );
    }

    #[test]
    fn whole_days_are_midnights_of_one_zone() {
        let all_day = |first: &str, until: &str, zone: &str| EventTime::AllDay {
            first: CalendarDate::parse(first).unwrap(),
            until: CalendarDate::parse(until).unwrap(),
            zone: zone.to_owned(),
        };
        let mut day = draft();
        day.time = all_day("2026-12-24", "2026-12-27", "Europe/Istanbul");
        let event = day.to_json().unwrap();
        assert_eq!(event["isAllDay"], true);
        assert_eq!(
            event["start"],
            json!({"dateTime": "2026-12-24T00:00:00", "timeZone": "Turkey Standard Time"})
        );
        assert_eq!(event["end"]["dateTime"], "2026-12-27T00:00:00");
        for bad in [
            all_day("2026-12-24", "2026-12-24", "UTC"),
            all_day("2026-12-24", "2026-12-23", "UTC"),
            all_day("2026-12-24", "2026-12-25", "Mars/Olympus"),
        ] {
            day.time = bad;
            assert!(day.check().is_err());
        }
    }

    #[test]
    fn what_makes_no_sense_is_not_sent() {
        let with = |change: fn(&mut EventDraft)| {
            let mut draft = draft();
            change(&mut draft);
            draft.check()
        };
        assert!(draft().check().is_ok());
        let changes: [fn(&mut EventDraft); 9] = [
            |d| d.time = timed("2026-12-15T13:00:00", "2026-12-15T12:59:59", "UTC"),
            |d| {
                d.time = timed(
                    "2026-12-15T13:00:00",
                    "2026-12-15T14:00:00",
                    "tzone://Microsoft/Custom",
                );
            },
            |d| d.rule = Some(daily("2026-12-16")),
            |d| {
                let mut rule = daily("2026-12-15");
                rule.recurrence.interval = 0;
                d.rule = Some(rule);
            },
            |d| d.people = vec![person("jonas@exam\u{200b}ple.com")],
            |d| d.people = vec![person("jonas@example.com"); MAX_INVITED + 1],
            |d| d.show_as = ShowAs::Unknown,
            |d| d.categories = vec![" ".to_owned()],
            |d| d.reminder = Some(u32::MAX),
        ];
        for (number, change) in changes.into_iter().enumerate() {
            assert!(
                matches!(with(change), Err(GraphError::InvalidInput(_))),
                "{number}"
            );
        }
        // A flight west may land, by the clocks, before it left.
        let mut flight = draft();
        let EventTime::Timed { end, .. } = timed(
            "2026-12-15T12:30:00",
            "2026-12-15T12:30:00",
            "America/New_York",
        ) else {
            panic!("a timed event");
        };
        let EventTime::Timed { start, .. } = flight.time else {
            panic!("a timed event");
        };
        flight.time = EventTime::Timed { start, end };
        assert!(flight.check().is_ok());
    }

    #[test]
    fn a_change_says_only_what_changes() {
        let changes = EventChanges {
            reminder: Some(None),
            places: Some(vec![]),
            rule: Some(None),
            ..EventChanges::default()
        };
        assert_eq!(
            changes.to_json().unwrap(),
            json!({"isReminderOn": false, "location": {"displayName": ""}, "recurrence": null})
        );
        assert!(!changes.is_own() && !changes.is_empty());
        let own = EventChanges {
            reminder: Some(Some(5)),
            categories: Some(vec![]),
            show_as: Some(ShowAs::Free),
            sensitivity: Some(Sensitivity::Private),
            ..EventChanges::default()
        };
        assert!(own.is_own());
        assert_eq!(own.to_json().unwrap()["categories"], json!([]));
        assert!(EventChanges::default().is_empty());
        assert!(
            !format!(
                "{:?}",
                EventChanges {
                    subject: Some("Secret".to_owned()),
                    ..own
                }
            )
            .contains("Secret")
        );
        let one = EventChanges {
            places: Some(vec![place("Room 4", None)]),
            ..EventChanges::default()
        };
        assert_eq!(
            one.to_json().unwrap(),
            json!({"location": {"displayName": "Room 4"}})
        );
    }

    fn written_down(draft: &EventDraft) -> EventRecord {
        let mut event = draft.to_json().unwrap();
        event["id"] = json!("FAKE-1");
        event["originalStartTimeZone"] = event["start"]["timeZone"].clone();
        event["originalEndTimeZone"] = event["end"]["timeZone"].clone();
        if let Some(MeetingTime::Timed(span)) = moments(&draft.time) {
            event["start"] = WallTime::utc(span.start()).to_json();
            event["end"] = WallTime::utc(span.end()).to_json();
        }
        parse_record(&event).unwrap()
    }

    #[test]
    fn a_change_that_arrived_is_recognised() {
        let mut draft = draft();
        draft.people = vec![person("jonas@example.com"), person("lena@example.com")];
        draft.places = vec![place("Room 4", None)];
        draft.rule = Some(daily("2026-12-15"));
        draft.reminder = Some(15);
        draft.body = Some(BodyContent::Text("Exchange rewrites it".to_owned()));
        let record = written_down(&draft);
        let whole = EventChanges {
            subject: Some(draft.subject.clone()),
            time: Some(draft.time.clone()),
            rule: Some(draft.rule.clone()),
            people: Some(vec![
                person("LENA@example.com"),
                person("jonas@example.com"),
            ]),
            places: Some(draft.places.clone()),
            show_as: Some(ShowAs::Busy),
            sensitivity: Some(Sensitivity::Normal),
            importance: Some(Importance::Normal),
            categories: Some(vec![]),
            reminder: Some(Some(15)),
            asks: Some(draft.asks),
            hides_people: Some(false),
            body: Some(BodyContent::Html(
                "<p>Exchange <b>rewrites</b>\r\nit</p>".to_owned(),
            )),
            online: None,
        };
        assert!(whole.are_in(&record));
        let mut there = record.clone();
        there.people[0].mailbox.address = "jonas@m\u{fc}nchen.example".to_owned();
        let invited = |address: &str| EventChanges {
            people: Some(vec![person("lena@example.com"), person(address)]),
            ..EventChanges::default()
        };
        assert!(invited("Jonas@xn--mnchen-3ya.example").are_in(&there));
        assert!(!invited("jonas@munchen.example").are_in(&there));
        let differing: [fn(&mut EventChanges); 13] = [
            |c| c.body = Some(BodyContent::Text("Exchange rewrote it".to_owned())),
            |c| c.subject = Some("Another".to_owned()),
            |c| c.time = Some(timed("2026-12-15T13:00:00", "2026-12-15T14:00:00", "UTC")),
            |c| c.rule = Some(None),
            |c| c.people = Some(vec![person("jonas@example.com")]),
            |c| c.places = Some(vec![]),
            |c| c.show_as = Some(ShowAs::Free),
            |c| c.sensitivity = Some(Sensitivity::Private),
            |c| c.importance = Some(Importance::Low),
            |c| c.categories = Some(vec!["Red".to_owned()]),
            |c| c.reminder = Some(None),
            |c| c.online = Some(OnlineMeetingProvider::Teams),
            |c| c.hides_people = Some(true),
        ];
        for (number, change) in differing.into_iter().enumerate() {
            let mut changes = EventChanges::default();
            change(&mut changes);
            assert!(!changes.are_in(&record), "{number}");
        }
    }

    #[test]
    fn the_own_words_of_an_online_meeting_can_be_taken_along() {
        let rule = "_".repeat(80);
        let text = |text: String| own_part(&BodyContent::Text(text));
        let html = |text: String| own_part(&BodyContent::Html(text));
        assert_eq!(
            text(format!("Bring plans\r\n\r\n{rule}\r\nJoin the old one")),
            Some(BodyContent::Text("Bring plans".to_owned()))
        );
        assert_eq!(
            html(format!(
                "<body><p>Bring plans</p><div class=x><span>{rule}</span><a>Join</a></div></body>"
            )),
            Some(BodyContent::Html("<body><p>Bring plans</p>".to_owned()))
        );
        // No words of one's own, and nothing that divides them from the rest.
        assert_eq!(text(format!("{rule}\r\nJoin")), None);
        assert_eq!(html(format!("<body><div>{rule}</div>")), None);
        assert_eq!(text("Join the old one".to_owned()), None);
    }

    #[test]
    fn a_copy_invites_nobody() {
        let mut draft = draft();
        draft.people = vec![person("jonas@example.com")];
        draft.rule = Some(daily("2026-12-15"));
        draft.online = Some(OnlineMeetingProvider::Teams);
        // Without its description a copy would be less than the event.
        assert!(EventDraft::copy_of(&written_down(&draft)).is_none());
        draft.body = Some(BodyContent::Text("Agenda".to_owned()));
        let record = written_down(&draft);
        let copy = EventDraft::copy_of(&record).unwrap();
        assert_eq!(copy.body, record.body);
        assert!(copy.people.is_empty() && copy.online.is_none());
        assert_eq!(
            copy.rule.as_ref().map(|rule| &rule.recurrence),
            draft.rule.as_ref().map(|rule| &rule.recurrence)
        );
        assert_eq!(
            copy.time,
            timed(
                "2026-12-15T13:00:00",
                "2026-12-15T14:00:00",
                "W. Europe Standard Time"
            )
        );
        assert!(copy.check().is_ok());
        let mut one = record.clone();
        one.event.kind = EventKind::Exception;
        one.event.show_as = ShowAs::Unknown;
        let copy = EventDraft::copy_of(&one).unwrap();
        assert_eq!((copy.rule, copy.show_as), (None, ShowAs::Busy));
        let MeetingTime::Timed(span) = record.event.time else {
            panic!("a timed event");
        };
        assert!(EventChanges::moved(&record, span).unwrap().are_in(&record));
    }

    #[test]
    fn new_words_leave_the_way_to_join() {
        let join = "https://teams.example.com/l/meetup-join/19%3ameeting?context=a&x=b";
        let link: url::Url = join.parse().unwrap();
        let blob = format!(
            "<div class=\"m\"><span>________________________________</span><a href=\"{}\">Join</a></div>",
            join.replace('&', "&amp;")
        );
        let old = BodyContent::Html(format!(
            "<html><body><div>Old words</div>{blob}</body></html>"
        ));
        let new = BodyContent::Html("<html><body><p>New words</p></body></html>".to_owned());
        let both = with_own_words(&old, &new).unwrap();
        assert_eq!(
            both,
            BodyContent::Html(format!("<html><body><p>New words</p>{blob}</body></html>"))
        );
        assert!(has_link(&both, &link) && !has_link(&new, &link));
        let text = BodyContent::Text("a < b\r\n& c".to_owned());
        assert_eq!(
            with_own_words(&old, &text),
            Some(BodyContent::Html(format!(
                "<html><body>a &lt; b<br>&amp; c{blob}</body></html>"
            )))
        );
        let plain = BodyContent::Text(format!("Old\r\n____________\r\nJoin: {join}"));
        let kept = with_own_words(&plain, &BodyContent::Text("New".to_owned())).unwrap();
        assert_eq!(
            kept,
            BodyContent::Text(format!("New\r\n____________\r\nJoin: {join}"))
        );
        assert!(has_link(&kept, &link));
        assert_eq!(with_own_words(&plain, &new), None);
        assert_eq!(with_own_words(&new, &new), None);
        // Bits of HTML without a body, and letters whose lower case is longer.
        let odd = BodyContent::Html("\u{130}\u{130}__________ Join".to_owned());
        let bit = BodyContent::Html("\u{130}New".to_owned());
        assert_eq!(
            with_own_words(&odd, &bit),
            Some(BodyContent::Html("\u{130}New__________ Join".to_owned()))
        );
    }

    #[test]
    fn every_event_has_a_name_of_its_own() {
        let one = TransactionId::random().unwrap();
        assert_eq!(one.as_str().len(), 36);
        assert_eq!(&one.as_str()[14..15], "4");
        assert_ne!(one, TransactionId::random().unwrap());
        assert_eq!(TransactionId::from_stored(one.as_str()), Some(one));
        assert_eq!(TransactionId::from_stored("a b"), None);
    }
}
