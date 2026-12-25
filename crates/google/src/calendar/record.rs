//! An event with everything the calendar shows or changes. It keeps what Google sent beside it: that is what
//! a change is made on and what two versions are compared by, so that nothing my-mail does not read is
//! taken for unchanged or lost.
//!
//! <https://developers.google.com/workspace/calendar/api/v3/reference/events> (read 2026-12-23).

use std::fmt;

use my_mail_ical::{
    Address, Answer, Attendee, AttendeeKind, CalendarTime, Class, MeetingService, Role, ShowAs,
    meeting_service,
};
use my_mail_model::{Timestamp, address_key};
use serde_json::{Map, Value, json};

use super::repeats::Repeats;
use super::time::{self, Given, ReadTime};
use crate::ids::EventId;
use crate::text::{self, flag, line, timestamp};

/// Google's own limit is 200 people, more with some editions; whoever is beyond this is counted as unread.
const MAX_PEOPLE: usize = 5_000;
/// "There are at most 25 attachments per event".
const MAX_FILES: usize = 100;

/// What an event is to a series.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventKind {
    /// It takes place once.
    Single,
    /// The series itself. Its time is that of the first meeting.
    Series,
    /// One meeting of a series.
    Occurrence {
        /// The series.
        series: EventId,
        /// When it was to begin, which tells it from the others wherever it was moved to.
        original: CalendarTime,
    },
}

/// What Google made it for (`eventType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Special {
    /// An ordinary event.
    None,
    /// A birthday, mostly from a contact.
    Birthday,
    /// Time kept free of meetings.
    FocusTime,
    /// Read out of a mail by Gmail: only what is the user's own can be changed.
    FromMail,
    /// Out of the office.
    Away,
    /// Where the user works that day; it takes no time.
    WorkingPlace,
    /// Something newer than this version.
    Other,
}

/// Whose event it is. `Debug` shows neither name nor address.
#[derive(Clone, PartialEq, Eq)]
pub struct Organizer {
    /// The address; empty when Google does not say it.
    pub address: String,
    /// The name; may be empty.
    pub name: String,
    /// It is the calendar the event is in.
    pub is_this_calendar: bool,
}

impl fmt::Debug for Organizer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Organizer")
            .field("is_this_calendar", &self.is_this_calendar)
            .finish_non_exhaustive()
    }
}

/// How somebody is reminded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReminderMethod {
    /// By the calendar programs: my-mail too.
    Popup,
    /// By a mail from Google.
    Email,
}

/// One reminder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Reminder {
    /// How.
    pub method: ReminderMethod,
    /// How many minutes before the start, at most four weeks.
    pub minutes: u32,
}

impl Reminder {
    const MAX_MINUTES: u32 = 40_320;

    pub(crate) fn read(value: &Value) -> Option<Self> {
        Some(Self {
            method: match value["method"].as_str()? {
                "popup" => ReminderMethod::Popup,
                "email" => ReminderMethod::Email,
                _ => return None,
            },
            minutes: u32::try_from(value["minutes"].as_u64()?)
                .ok()
                .filter(|minutes| *minutes <= Self::MAX_MINUTES)?,
        })
    }

    pub(crate) fn is_usable(self) -> bool {
        self.minutes <= Self::MAX_MINUTES
    }
}

/// The user's own reminders of an event; nobody else sees them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Reminders {
    /// Those of the calendar ([`Calendar::reminders`](crate::Calendar::reminders)) count.
    pub are_usual: bool,
    /// Otherwise these, at most five.
    pub own: Vec<Reminder>,
}

impl Reminders {
    /// Those of the calendar.
    #[must_use]
    pub fn usual() -> Self {
        Self {
            are_usual: true,
            own: Vec::new(),
        }
    }

    /// One on the screen, `minutes` before; `None` for no reminder. Mails that were asked for stay.
    #[must_use]
    pub fn with_popup(&self, minutes: Option<u32>) -> Self {
        let mails = self.own.iter().copied();
        let mut own: Vec<Reminder> = mails
            .filter(|reminder| reminder.method == ReminderMethod::Email)
            .collect();
        own.extend(minutes.map(|minutes| Reminder {
            method: ReminderMethod::Popup,
            minutes,
        }));
        Self {
            are_usual: false,
            own,
        }
    }

    fn read(value: Option<&Value>) -> Self {
        let Some(value) = value else {
            return Self::default();
        };
        let own = value["overrides"].as_array().into_iter().flatten();
        Self {
            are_usual: value["useDefault"].as_bool().unwrap_or(false),
            own: own.filter_map(Reminder::read).take(5).collect(),
        }
    }

    pub(crate) fn to_json(&self) -> Value {
        let own: Vec<Value> = self
            .own
            .iter()
            .map(|reminder| {
                let method = match reminder.method {
                    ReminderMethod::Popup => "popup",
                    ReminderMethod::Email => "email",
                };
                json!({"method": method, "minutes": reminder.minutes})
            })
            .collect();
        if self.are_usual {
            json!({"useDefault": true})
        } else {
            json!({"useDefault": false, "overrides": own})
        }
    }
}

/// Whether and how an event is held online.
#[derive(Clone, PartialEq, Eq)]
pub enum Online {
    /// It is not.
    No,
    /// By this link. It is untrusted, as everything in an event.
    Link {
        /// Where to join: `https`.
        url: String,
        /// Who holds it, when the link itself shows it to be one of a service known here. Without it the user is
        /// to see where it leads: what the event calls it is not said to them, as it may be a lie.
        service: Option<MeetingService>,
    },
    /// Google is still making it: read the event again in a moment.
    Pending,
    /// Google could not make it, or what stands there has no link to join by.
    Failed,
}

impl fmt::Debug for Online {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::No => "No",
            Self::Link { .. } => "Link(…)",
            Self::Pending => "Pending",
            Self::Failed => "Failed",
        })
    }
}

/// A page that can be opened: `https`, a name and not a number, and no user name before it, which would look like
/// where it leads.
fn page(url: &str) -> Option<url::Url> {
    let url = url::Url::parse(url).ok()?;
    let is_plain = url.scheme() == "https"
        && matches!(url.host(), Some(url::Host::Domain(_)))
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url
            .host_str()
            .is_some_and(|host| host.trim_end_matches('.').contains('.'));
    is_plain.then_some(url)
}

impl Online {
    fn link(url: &str) -> Option<Self> {
        let url = page(url)?;
        Some(Self::Link {
            service: meeting_service(&url),
            url: url.into(),
        })
    }

    fn read(raw: &Map<String, Value>) -> Self {
        let conference = raw.get("conferenceData").and_then(Value::as_object);
        if let Some(conference) = conference {
            let points = conference.get("entryPoints").and_then(Value::as_array);
            let mut videos: Vec<Self> = points
                .into_iter()
                .flatten()
                .filter(|point| point["entryPointType"] == "video")
                .filter_map(|point| Self::link(point["uri"].as_str()?))
                .collect();
            // One of a service that is known here before any other.
            videos.sort_by_key(|link| matches!(link, Self::Link { service: None, .. }));
            if let Some(link) = videos.into_iter().next() {
                return link;
            }
        }
        let meet = raw.get("hangoutLink").and_then(Value::as_str);
        if let Some(link) = meet.and_then(Self::link) {
            return link;
        }
        let request = conference.map(|made| made.get("createRequest").unwrap_or(&Value::Null));
        match request.map(|request| &request["status"]["statusCode"]) {
            None => Self::No,
            Some(Value::String(status)) if status == "pending" => Self::Pending,
            Some(_) => Self::Failed,
        }
    }
}

/// A file on Google Drive that belongs to an event; Google's calendar has no other files. `Debug` does not
/// show what it is.
#[derive(Clone, PartialEq, Eq)]
pub struct AttachedFile {
    /// Its name.
    pub name: String,
    /// Where it is opened: `https`, and untrusted. `None` when it is nothing to be opened.
    pub url: Option<String>,
    /// Its media type; may be empty.
    pub media_type: String,
}

impl fmt::Debug for AttachedFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AttachedFile")
    }
}

/// What the invited may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuestRights {
    /// Change the event for everybody.
    pub can_change: bool,
    /// Invite more people.
    pub can_invite: bool,
    /// See who else is invited.
    pub can_see_others: bool,
}

impl Default for GuestRights {
    /// Google's own.
    fn default() -> Self {
        Self {
            can_change: false,
            can_invite: true,
            can_see_others: true,
        }
    }
}

/// An event, its people and all that belongs to it.
///
/// Its texts come from whoever made it: untrusted, cleaned for one line, and the description not at all.
/// `Debug` shows ids, states and times only.
#[derive(Clone, PartialEq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a fact of its own, as Google says it"
)]
pub struct EventRecord {
    /// Its id in its calendar.
    pub id: EventId,
    /// Its version (`etag`).
    pub version: String,
    /// What it is known by in every calendar and in mail (`iCalUID`). All meetings of a series have the
    /// same.
    pub uid: String,
    /// What it is to a series.
    pub kind: EventKind,
    /// What Google made it for.
    pub special: Special,
    /// The organiser is not sure yet that it takes place.
    pub is_tentative: bool,
    /// The title; may be empty.
    pub title: String,
    /// The description, as HTML or plain text: **not cleaned**.
    pub description: String,
    /// Where it is, in one text: name and address together.
    pub place: String,
    /// When it begins, on its own clock; of whole days the first.
    pub start: CalendarTime,
    /// When it ends; of whole days the one after the last.
    pub end: CalendarTime,
    /// It has no real end ([`EventRecord::end`] is made up by Google).
    pub has_no_end: bool,
    /// How it repeats, for a series.
    pub repeats: Option<Repeats>,
    /// Whose it is.
    pub organizer: Option<Organizer>,
    /// Everybody invited, rooms included. The organiser may be among them.
    pub people: Vec<Attendee>,
    /// How many more are invited of whom nobody can tell who they are. They stay invited whatever is changed.
    pub unread_people: usize,
    /// Google left people out. The list cannot be changed.
    pub people_are_cut: bool,
    /// What the user answered; `None` when they are not invited.
    pub answer: Option<Answer>,
    /// What the user wrote with it.
    pub answer_note: String,
    /// Busy or free: Google knows no more ([`EventRecord::show_as`] of [`Special::Away`] is away).
    pub show_as: ShowAs,
    /// Who may see what it is.
    pub class: Class,
    /// The user's reminders.
    pub reminders: Reminders,
    /// Held online.
    pub online: Online,
    /// Files on Google Drive.
    pub files: Vec<AttachedFile>,
    /// What the invited may do.
    pub guests: GuestRights,
    /// Nobody can change its time, title or place, not even its owner.
    pub is_locked: bool,
    /// Its page in Google's own calendar.
    pub page: Option<String>,
    /// When it was made.
    pub created_at: Option<Timestamp>,
    /// When it last changed. A change of the reminders alone does not count.
    pub modified_at: Option<Timestamp>,
    moments: Option<(jiff::Timestamp, jiff::Timestamp)>,
    raw: Map<String, Value>,
    usual_zone: String,
}

impl fmt::Debug for EventRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EventRecord")
            .field("id", &self.id)
            .field("version", &self.version)
            .field("kind", &self.kind)
            .field("special", &self.special)
            .field("start", &self.start)
            .field("end", &self.end)
            .field("people", &self.people.len())
            .field("unread_people", &self.unread_people)
            .field("answer", &self.answer)
            .field("show_as", &self.show_as)
            .field("class", &self.class)
            .finish_non_exhaustive()
    }
}

/// What Google says of something that is an event of the calendar no more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Cancelled {
    pub(crate) id: EventId,
    /// For one meeting of a series: which, and when it was to begin.
    pub(crate) of: Option<(EventId, CalendarTime)>,
}

/// One entry of a list of events.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Entry {
    Event(Box<EventRecord>),
    Cancelled(Cancelled),
    /// It is there and cannot be read.
    Unreadable(Option<EventId>),
}

/// Reads an entry. `usual_zone` is the calendar's.
pub(crate) fn parse(value: Value, usual_zone: &str) -> Entry {
    let Value::Object(raw) = value else {
        return Entry::Unreadable(None);
    };
    let Some(id) = raw.get("id").and_then(Value::as_str).and_then(EventId::new) else {
        return Entry::Unreadable(None);
    };
    let of = raw
        .get("recurringEventId")
        .and_then(Value::as_str)
        .and_then(EventId::new)
        .zip(
            raw.get("originalStartTime")
                .and_then(|at| time::read(at, usual_zone)),
        )
        .map(|(series, at)| (series, at.clock));
    if raw.get("status").and_then(Value::as_str) == Some("cancelled") {
        if of.is_none() && raw.contains_key("recurringEventId") {
            // One meeting of a series does not take place, and nobody can tell which.
            return Entry::Unreadable(Some(id));
        }
        return Entry::Cancelled(Cancelled { id, of });
    }
    read(raw, id.clone(), of, usual_zone).map_or(Entry::Unreadable(Some(id)), |event| {
        Entry::Event(Box::new(event))
    })
}

fn read(
    raw: Map<String, Value>,
    id: EventId,
    of: Option<(EventId, CalendarTime)>,
    usual_zone: &str,
) -> Option<EventRecord> {
    let time = |name: &str| raw.get(name).and_then(|at| time::read(at, usual_zone));
    let (start, end): (ReadTime, ReadTime) = (time("start")?, time("end")?);
    if start.clock.is_day() != end.clock.is_day() {
        return None;
    }
    let repeats = Repeats::read(raw.get("recurrence"));
    let kind = match (of, &repeats) {
        (Some((series, original)), _) => EventKind::Occurrence { series, original },
        // Of a series that is not said when it was to begin nothing can be told.
        (None, _) if raw.contains_key("recurringEventId") => return None,
        (None, Some(_)) => EventKind::Series,
        (None, None) => EventKind::Single,
    };
    let special = read_special(&raw);
    let free = raw.get("transparency").and_then(Value::as_str) == Some("transparent");
    let (people, unread_people) = read_people(raw.get("attendees"));
    let own = own_entry(&raw);
    let file = |file: &Value| {
        let file = file.as_object()?;
        Some(AttachedFile {
            name: line(file, "title"),
            url: file
                .get("fileUrl")
                .and_then(Value::as_str)
                .and_then(page)
                .map(String::from),
            media_type: line(file, "mimeType"),
        })
    };
    let files = raw.get("attachments").and_then(Value::as_array);
    let string = |name: &str| raw.get(name).and_then(Value::as_str);
    Some(EventRecord {
        id,
        version: string("etag").unwrap_or_default().to_owned(),
        uid: string("iCalUID").unwrap_or_default().to_owned(),
        kind,
        special,
        is_tentative: string("status") == Some("tentative"),
        title: line(&raw, "summary"),
        description: string("description").unwrap_or_default().to_owned(),
        place: line(&raw, "location"),
        moments: start.at.zip(end.at),
        start: start.clock,
        end: end.clock,
        has_no_end: flag(&raw, "endTimeUnspecified", false),
        repeats,
        organizer: raw
            .get("organizer")
            .and_then(Value::as_object)
            .map(|who| Organizer {
                address: line(who, "email"),
                name: line(who, "displayName"),
                is_this_calendar: flag(who, "self", false),
            }),
        people,
        unread_people,
        people_are_cut: flag(&raw, "attendeesOmitted", false),
        answer: own.map(read_answer),
        answer_note: own
            .and_then(|own| own["comment"].as_str())
            .map(text::many_lines)
            .unwrap_or_default(),
        show_as: match (free, special) {
            (true, _) => ShowAs::Free,
            (false, Special::Away) => ShowAs::Away,
            (false, _) => ShowAs::Busy,
        },
        class: match string("visibility") {
            None | Some("default" | "public") => Class::Public,
            Some("confidential") => Class::Confidential,
            // Something newer than this version is private: said to be open, it might be shown to somebody.
            Some(_) => Class::Private,
        },
        reminders: Reminders::read(raw.get("reminders")),
        online: Online::read(&raw),
        files: files
            .into_iter()
            .flatten()
            .filter_map(file)
            .take(MAX_FILES)
            .collect(),
        guests: GuestRights {
            can_change: flag(&raw, "guestsCanModify", false),
            can_invite: flag(&raw, "guestsCanInviteOthers", true),
            can_see_others: flag(&raw, "guestsCanSeeOtherGuests", true),
        },
        is_locked: flag(&raw, "locked", false),
        page: string("htmlLink")
            .and_then(page)
            .filter(|url| {
                matches!(
                    url.host_str(),
                    Some("www.google.com" | "calendar.google.com")
                )
            })
            .map(String::from),
        created_at: timestamp(raw.get("created")),
        modified_at: timestamp(raw.get("updated")),
        usual_zone: usual_zone.to_owned(),
        raw,
    })
}

fn read_special(raw: &Map<String, Value>) -> Special {
    match raw.get("eventType").and_then(Value::as_str) {
        None | Some("default") => Special::None,
        Some("birthday") => Special::Birthday,
        Some("focusTime") => Special::FocusTime,
        Some("fromGmail") => Special::FromMail,
        Some("outOfOffice") => Special::Away,
        Some("workingLocation") => Special::WorkingPlace,
        Some(_) => Special::Other,
    }
}

fn read_answer(entry: &Value) -> Answer {
    match entry["responseStatus"].as_str() {
        Some("accepted") => Answer::Accepted,
        Some("declined") => Answer::Declined,
        Some("tentative") => Answer::Tentative,
        _ => Answer::NeedsAction,
    }
}

/// The entry of the calendar the event is in.
fn own_entry(raw: &Map<String, Value>) -> Option<&Value> {
    let people = raw.get("attendees")?.as_array()?;
    people.iter().find(|person| person["self"] == true)
}

/// What the address of an entry is compared by ([`address_key`]).
pub(crate) fn address_of(entry: &Value) -> Option<String> {
    let address = entry["email"].as_str()?.trim();
    let mailbox = Address::mailbox(address).email()?;
    Some(address_key(&mailbox))
}

/// Everybody who can be read, and how many cannot.
fn read_people(value: Option<&Value>) -> (Vec<Attendee>, usize) {
    let entries = match value {
        None | Some(Value::Null) => return (Vec::new(), 0),
        Some(Value::Array(entries)) => entries,
        // Somebody may be invited.
        Some(_) => return (Vec::new(), 1),
    };
    let people: Vec<Attendee> = entries
        .iter()
        .take(MAX_PEOPLE)
        .filter_map(|entry| {
            address_of(entry)?;
            let fields = entry.as_object()?;
            let address = entry["email"].as_str()?.trim();
            let mut person = Attendee::new(Address::mailbox(address), &line(fields, "displayName"));
            person.role = if flag(fields, "optional", false) {
                Role::Optional
            } else {
                Role::Required
            };
            if flag(fields, "resource", false) {
                person.kind = AttendeeKind::Resource;
            }
            person.answer = read_answer(entry);
            person.comment = text::many_lines(entry["comment"].as_str().unwrap_or_default());
            Some(person)
        })
        .collect();
    let unread = entries.len() - people.len();
    (people, unread)
}

impl EventRecord {
    /// Whether somebody besides the calendar's owner is invited, or a room.
    #[must_use]
    pub fn has_people(&self) -> bool {
        let entries = self.raw.get("attendees").and_then(Value::as_array);
        self.people_are_cut
            || self.unread_people > 0
            || entries.is_some_and(|all| all.iter().any(|person| person["self"] != true))
    }

    /// Whether it is this calendar's own: changing it changes it for everybody, deleting it cancels it.
    #[must_use]
    pub fn is_own(&self) -> bool {
        self.organizer
            .as_ref()
            .is_none_or(|organizer| organizer.is_this_calendar)
    }

    /// Whether title, time, place, people and the like can be changed. If not, what is the user's own still
    /// can ([`EventChanges::is_own`](crate::EventChanges::is_own)).
    #[must_use]
    pub fn can_be_changed(&self) -> bool {
        !self.is_locked
            && self.special != Special::FromMail
            && (self.is_own() || self.guests.can_change)
    }

    /// How often its organiser changed it, as mails about it count (`SEQUENCE`).
    #[must_use]
    pub fn sequence(&self) -> u32 {
        let said = self.raw.get("sequence").and_then(Value::as_u64);
        said.and_then(|said| u32::try_from(said).ok()).unwrap_or(0)
    }

    /// The moments it begins and ends; `None` for whole days, which are days wherever one is.
    #[must_use]
    pub fn moments(&self) -> Option<(Timestamp, Timestamp)> {
        let millis = |at: jiff::Timestamp| Timestamp::from_unix_millis(at.as_millisecond());
        self.moments
            .map(|(start, end)| (millis(start), millis(end)))
    }

    /// Everything Google said of it, to be stored; read again with [`EventRecord::from_stored`].
    #[must_use]
    pub fn to_stored(&self) -> String {
        json!({"zone": self.usual_zone, "event": self.raw}).to_string()
    }

    /// An event stored with [`EventRecord::to_stored`]. `None` for anything else.
    #[must_use]
    pub fn from_stored(text: &str) -> Option<Self> {
        let mut stored: Value = serde_json::from_str(text).ok()?;
        let event = stored.get_mut("event")?.take();
        match parse(event, stored["zone"].as_str()?) {
            Entry::Event(event) => Some(*event),
            _ => None,
        }
    }

    /// What says how it is held online: the conference, its links and the request it came of.
    fn conference(&self) -> (Vec<&str>, Option<&str>) {
        let conference = self.raw.get("conferenceData").unwrap_or(&Value::Null);
        let points = conference["entryPoints"].as_array().into_iter().flatten();
        let links = points
            .filter_map(|point| point["uri"].as_str())
            .chain(conference["conferenceId"].as_str())
            .chain(self.raw.get("hangoutLink").and_then(Value::as_str))
            .collect();
        (links, conference["createRequest"]["requestId"].as_str())
    }

    /// Whether `other` is held online elsewhere than this one, or only now. A link that was still to come and
    /// came is the same.
    #[must_use]
    pub fn is_held_elsewhere(&self, other: &Self) -> bool {
        let ((links, request), (there, newer)) = (self.conference(), other.conference());
        let has_come = self.online == Online::Pending && request.is_some() && request == newer;
        links != there && !has_come
    }

    /// Its time as Google gave it.
    pub(crate) fn given(&self) -> Given {
        Given {
            start: self.start.clone(),
            end: self.end.clone(),
            moments: self.moments,
        }
    }

    /// Whether its online meeting is Google's own, or one Google is making.
    pub(crate) fn has_meet(&self) -> bool {
        let conference = self.raw.get("conferenceData").unwrap_or(&Value::Null);
        let kind = [
            &conference["conferenceSolution"]["key"]["type"],
            &conference["createRequest"]["conferenceSolutionKey"]["type"],
        ]
        .into_iter()
        .find_map(Value::as_str);
        match (&self.online, kind) {
            (Online::No, _) | (Online::Failed, None) => false,
            (_, Some(kind)) => kind == "hangoutsMeet",
            (Online::Link { service, .. }, None) => *service == Some(MeetingService::GoogleMeet),
            (Online::Pending, None) => true,
        }
    }

    pub(crate) fn raw(&self) -> &Map<String, Value> {
        &self.raw
    }

    pub(crate) fn own_entry(&self) -> Option<&Value> {
        own_entry(&self.raw)
    }

    /// Whether `other` says something else than this one: anything at all, read here or not, but for what
    /// changes by itself, what the invited answered, and how an online meeting is joined.
    #[must_use]
    pub fn differs_from(&self, other: &Self) -> bool {
        self.version != other.version && self.compared() != other.compared()
    }

    fn compared(&self) -> Value {
        /// The bookkeeping of Google, and what follows from something else.
        const NEVER: [&str; 9] = [
            "etag",
            "updated",
            "sequence",
            "kind",
            "htmlLink",
            "hangoutLink",
            "conferenceData",
            "creator",
            "created",
        ];
        let mut raw = self.raw.clone();
        raw.retain(|name, _| !NEVER.contains(&name.as_str()));
        for name in ["start", "end", "originalStartTime"] {
            if let Some(value) = raw.get_mut(name)
                && let Some(at) = value["dateTime"].as_str().and_then(text::moment)
            {
                // The same moment may be written with another offset.
                value["dateTime"] = json!(at.to_string());
            }
        }
        if let Some(Value::Array(people)) = raw.get_mut("attendees") {
            for person in people.iter_mut() {
                let address = address_of(person);
                if let (Some(address), Value::Object(person)) = (address, person) {
                    for name in [
                        "responseStatus",
                        "comment",
                        "additionalGuests",
                        "asyncOperation",
                        "displayName",
                        "id",
                    ] {
                        person.remove(name);
                    }
                    person.insert("email".to_owned(), json!(address));
                }
            }
            people.sort_by_cached_key(Value::to_string);
        }
        let mut value = Value::Object(raw);
        without_nothing(&mut value);
        value
    }
}

/// Takes out what says nothing: Google leaves out what is empty in one answer and writes it in another.
pub(super) fn without_nothing(value: &mut Value) {
    if let Value::Object(object) = value {
        object.retain(|name, value| {
            without_nothing(value);
            match value {
                Value::Null => false,
                // These two are "optional. The default is True": said to be false they say something.
                // Of these the page says "the default is False". Of any other nobody knows what its absence means.
                Value::Bool(false) => !matches!(
                    name.as_str(),
                    "anyoneCanAddSelf"
                        | "attendeesOmitted"
                        | "endTimeUnspecified"
                        | "guestsCanModify"
                        | "locked"
                        | "optional"
                        | "organizer"
                        | "privateCopy"
                        | "resource"
                        | "self"
                ),
                Value::Bool(true) => !matches!(
                    name.as_str(),
                    "guestsCanInviteOthers" | "guestsCanSeeOtherGuests"
                ),
                Value::String(text) => !text.is_empty(),
                Value::Array(list) => !list.is_empty(),
                Value::Object(object) => !object.is_empty(),
                _ => true,
            }
        });
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn event(more: &Value) -> EventRecord {
        let mut event = json!({
            "id": "made0up", "etag": "\"1\"", "status": "confirmed", "summary": "Design review",
            "iCalUID": "made0up@google.com",
            "start": {"dateTime": "2026-12-15T13:00:00+01:00", "timeZone": "Europe/Berlin"},
            "end": {"dateTime": "2026-12-15T14:00:00+01:00", "timeZone": "Europe/Berlin"},
            "organizer": {"email": "ada@example.com", "self": true},
        });
        for (name, value) in more.as_object().unwrap() {
            event[name] = value.clone();
        }
        match parse(event, "Europe/Berlin") {
            Entry::Event(event) => *event,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_right_taken_from_the_guests_is_a_difference_and_a_usual_one_is_none() {
        let version = |rights: Value| {
            let mut all = json!({"etag": format!("\"{rights}\"")});
            for (name, value) in rights.as_object().unwrap() {
                all[name] = value.clone();
            }
            event(&all)
        };
        let usual = version(json!({}));
        for (rights, differs) in [
            (json!({"guestsCanSeeOtherGuests": false}), true),
            (json!({"guestsCanInviteOthers": false}), true),
            (json!({"guestsCanModify": true}), true),
            (
                json!({"guestsCanInviteOthers": true, "guestsCanModify": false}),
                false,
            ),
        ] {
            assert_eq!(
                usual.differs_from(&version(rights.clone())),
                differs,
                "{rights}"
            );
        }
    }

    #[test]
    fn people_who_cannot_be_read_are_counted_and_never_forgotten() {
        let event = event(&json!({"attendees": [
            {"email": "ada@example.com", "self": true, "organizer": true, "responseStatus": "accepted"},
            {"email": "Jonas@example.com", "displayName": "Jonas\n Weber", "optional": true, "responseStatus": "tentative"},
            {"email": "room4@resource.example.com", "resource": true, "responseStatus": "needsAction"},
            {"displayName": "Somebody"}, {"email": "no address"}, 7
        ]}));
        assert_eq!((event.people.len(), event.unread_people), (3, 3));
        assert_eq!(event.people[1].name, "Jonas Weber");
        assert_eq!(event.people[1].role, Role::Optional);
        assert_eq!(event.people[1].answer, Answer::Tentative);
        assert_eq!(event.people[2].kind, AttendeeKind::Resource);
        assert_eq!(event.answer, Some(Answer::Accepted));
        assert!(event.has_people() && event.is_own() && event.can_be_changed());
        let odd = super::tests::event(&json!({"attendees": "many"}));
        assert_eq!(odd.unread_people, 1);
        assert!(odd.has_people());
    }

    #[test]
    fn what_is_private_or_new_is_never_said_to_be_open() {
        for (visibility, class) in [
            ("default", Class::Public),
            ("private", Class::Private),
            ("confidential", Class::Confidential),
            ("board-only", Class::Private),
        ] {
            assert_eq!(event(&json!({"visibility": visibility})).class, class);
        }
        let away = event(&json!({"eventType": "outOfOffice"}));
        assert_eq!((away.special, away.show_as), (Special::Away, ShowAs::Away));
        let mail = event(&json!({"eventType": "fromGmail"}));
        assert!(!mail.can_be_changed());
        assert_eq!(
            event(&json!({"eventType": "somethingNew"})).special,
            Special::Other
        );
    }

    #[test]
    fn an_online_meeting_is_a_link_pending_or_failed() {
        let made = |conference: Value| event(&json!({"conferenceData": conference})).online;
        let link = made(json!({
            "conferenceSolution": {"name": "Google Meet", "key": {"type": "hangoutsMeet"}},
            "entryPoints": [
                {"entryPointType": "phone", "uri": "tel:+1"},
                {"entryPointType": "video", "uri": "https://meet.google.com/aaa-bbbb-ccc"}
            ]
        }));
        assert!(
            matches!(&link, Online::Link { service, .. } if *service == Some(MeetingService::GoogleMeet))
        );
        let status =
            |status: &str| made(json!({"createRequest": {"status": {"statusCode": status}}}));
        assert_eq!(status("pending"), Online::Pending);
        assert_eq!(status("failure"), Online::Failed);
        let bad =
            json!({"entryPoints": [{"entryPointType": "video", "uri": "javascript:alert(1)"}]});
        assert_eq!(made(bad), Online::Failed);
        assert_eq!(
            event(&json!({"hangoutLink": "http://x.example"})).online,
            Online::No
        );
        assert!(!format!("{link:?}").contains("meet.google"));
    }

    #[test]
    fn versions_are_compared_by_all_they_say() {
        let people = |answer: &str| json!([{"email": "ada@example.com", "self": true}, {"email": "jonas@example.com", "responseStatus": answer}]);
        let seen = event(&json!({"attendees": people("needsAction")}));
        let same = |more: Value| {
            let mut more = more;
            more["etag"] = json!("\"2\"");
            !seen.differs_from(&event(&more))
        };
        // An answer, another order, another offset, Google's own bookkeeping.
        assert!(same(
            json!({"attendees": people("accepted"), "updated": "2026-12-15T10:00:00Z", "sequence": 1,
            "guestsCanModify": false, "location": "", "conferenceData": {"createRequest": {}},
            "start": {"dateTime": "2026-12-15T12:00:00Z", "timeZone": "Europe/Berlin"}})
        ));
        let mut turned = people("accepted");
        turned.as_array_mut().unwrap().reverse();
        assert!(same(json!({"attendees": turned})));
        // Somebody more is invited, a word in the description, something this version does not know.
        let mut more = people("accepted");
        more.as_array_mut()
            .unwrap()
            .push(json!({"displayName": "nobody can tell who"}));
        assert!(!same(json!({"attendees": more})));
        assert!(!same(
            json!({"attendees": people("accepted"), "description": "new"})
        ));
        assert!(!same(
            json!({"attendees": people("accepted"), "madeUpLater": 5})
        ));
        // The same version is the same event.
        assert!(!seen.differs_from(&event(&json!({"description": "new"}))));
    }

    #[test]
    fn what_is_no_event_is_said_to_be_there() {
        let entry = |value: Value| parse(value, "UTC");
        assert_eq!(entry(json!(7)), Entry::Unreadable(None));
        assert_eq!(entry(json!({"id": "../x y"})), Entry::Unreadable(None));
        let id = EventId::new("abcde").unwrap();
        for bad in [
            json!({"id": "abcde"}),
            json!({"id": "abcde", "start": {"date": "2026-12-15"}, "end": {"dateTime": "2026-12-16T00:00:00Z"}}),
            json!({"id": "abcde", "recurringEventId": "s", "start": {"date": "2026-12-15"}, "end": {"date": "2026-12-16"}}),
        ] {
            assert_eq!(entry(bad), Entry::Unreadable(Some(id.clone())));
        }
        let gone = json!({"id": "abcde", "status": "cancelled", "recurringEventId": "s",
            "originalStartTime": {"date": "2026-12-15"}});
        let of = Some((
            EventId::new("s").unwrap(),
            CalendarTime::parse("20261215", None).unwrap(),
        ));
        assert_eq!(
            entry(gone),
            Entry::Cancelled(Cancelled { id: id.clone(), of })
        );
        assert_eq!(
            entry(json!({"id": "abcde", "status": "cancelled"})),
            Entry::Cancelled(Cancelled { id, of: None })
        );
    }

    #[test]
    fn an_event_is_stored_whole() {
        let event = event(&json!({"madeUpLater": {"a": 1}, "recurrence": ["RRULE:FREQ=DAILY"]}));
        assert_eq!(
            EventRecord::from_stored(&event.to_stored()).as_ref(),
            Some(&event)
        );
        assert_eq!(event.kind, EventKind::Series);
        for bad in [
            "",
            "{}",
            r#"{"zone":"UTC","event":{"id":"abcde","status":"cancelled"}}"#,
        ] {
            assert_eq!(EventRecord::from_stored(bad), None);
        }
        let shown = format!("{event:?}");
        assert!(
            !shown.contains("review") && !shown.contains("example.com"),
            "{shown}"
        );
    }

    #[test]
    fn the_organisers_number_is_read_and_is_zero_without_one() {
        let number = |said: Value| event(&json!({"sequence": said})).sequence();
        assert_eq!(number(json!(3)), 3);
        for none in [Value::Null, json!("3"), json!(-1), json!(u64::MAX)] {
            assert_eq!(number(none), 0);
        }
    }

    #[test]
    fn reminders_are_the_calendars_or_ones_own() {
        let own = event(&json!({"reminders": {"useDefault": false, "overrides": [
            {"method": "email", "minutes": 60}, {"method": "popup", "minutes": 5}, {"method": "sms", "minutes": 5},
            {"method": "popup", "minutes": 999_999}
        ]}})).reminders;
        assert_eq!(own.own.len(), 2);
        let changed = own.with_popup(Some(15));
        assert_eq!(
            changed.to_json(),
            json!({"useDefault": false, "overrides": [
                {"method": "email", "minutes": 60}, {"method": "popup", "minutes": 15}
            ]})
        );
        assert_eq!(own.with_popup(None).own.len(), 1);
        assert_eq!(Reminders::usual().to_json(), json!({"useDefault": true}));
    }
}
