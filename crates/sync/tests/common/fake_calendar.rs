//! The calendars of the fake mailbox, once a test opened them ([`State::calendar`]): events with people,
//! series with exceptions, the mails Exchange would send, delta rounds, others' free times, reminders.
//!
//! As Microsoft's pages say (`calendar-*`, `event-*`, `user-reminderview`, `delta-query-events`, read
//! 2026-12-23). Where they are silent, it does what makes my-mail's work hardest: meetings of a series come
//! bare in a delta round, everything that changes an event changes its `changeKey`, and a repeated
//! `transactionId` answers with the event there is. It counts series out day by day, in its own way, so that it
//! checks the client's counting instead of repeating it.

use std::collections::{BTreeMap, HashMap, VecDeque};

use my_mail_graph::{CalendarDate, WallTime, Weekday, Zone};
use serde_json::{Map, Value, json};
use wiremock::{Request, ResponseTemplate};

use super::files::{self, FileOn};
use super::writes::{Trouble, refused};
use super::{State, error};

type Answer = (u16, Value);
type Properties = Map<String, Value>;

/// The user of the mailbox.
const ME: &str = "me@example.com";
const DAY_MS: i64 = 86_400_000;
/// How far a series without an end is counted.
const MOST_DAYS: i64 = 4_000;
/// What is an attendee's own on somebody else's meeting: changing it tells nobody.
const OWN: [&str; 6] = [
    "categories",
    "isReminderOn",
    "reminderMinutesBeforeStart",
    "sensitivity",
    "showAs",
    "importance",
];
/// What `$select` leaves out unless it is named.
const ON_DEMAND: [&str; 2] = ["cancelledOccurrences", "exceptionOccurrences"];

/// A mail Exchange sent by itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Mail {
    /// `invitation`, `update`, `cancellation`, `forward` or an answer (`accepted`, `declined`, …).
    pub(crate) kind: String,
    pub(crate) to: String,
    pub(crate) subject: String,
    pub(crate) comment: String,
}

#[derive(Debug, Clone)]
struct Calendar {
    name: String,
    color: String,
    group: String,
    owner: String,
    can_edit: bool,
}

/// A time as it was written.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Time {
    day: CalendarDate,
    clock: (u8, u8, u8),
    zone: String,
}

impl Time {
    fn read(value: &Value) -> Option<Self> {
        let (date, clock) = value["dateTime"].as_str()?.split_once('T')?;
        let mut clock = clock.split(['.', ':']).map(|part| part.parse().ok());
        let zone = value["timeZone"].as_str()?;
        Zone::named(zone)?;
        Some(Self {
            day: day(date)?,
            clock: (clock.next()??, clock.next()??, clock.next()??),
            zone: zone.to_owned(),
        })
    }

    fn moment(&self) -> i64 {
        let (year, month, day) = self.day.year_month_day();
        let date = (
            u16::try_from(year).unwrap(),
            u8::try_from(month).unwrap(),
            u8::try_from(day).unwrap(),
        );
        let wall = WallTime::new(date, self.clock, "UTC").unwrap();
        let zone = Zone::named(&self.zone).unwrap();
        zone.moment(&wall).unwrap().unix_millis()
    }

    fn later(&self, days: i64) -> Self {
        Self {
            day: self.day.plus_days(days),
            ..self.clone()
        }
    }
}

#[derive(Debug, Clone)]
struct Event {
    calendar: String,
    /// Everything but the times and what is worked out.
    properties: Properties,
    start: Time,
    end: Time,
    version: u64,
    /// Meetings of a series that differ from it, by the day they had; `None` for one that is cancelled.
    apart: BTreeMap<CalendarDate, Option<Box<Event>>>,
    files: Vec<FileOn>,
    reminded: Reminded,
}

/// When the user is reminded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reminded {
    /// As the event says.
    AsUsual,
    /// At this moment instead.
    At(i64),
    /// They are done with it.
    Done,
}

impl Event {
    fn is_all_day(&self) -> bool {
        self.properties["isAllDay"] == true
    }

    /// The times in milliseconds; a whole day's are UTC's.
    fn span(&self) -> (i64, i64) {
        if self.is_all_day() {
            let midnight = |time: &Time| time.day.utc_midnight().unix_millis();
            (midnight(&self.start), midnight(&self.end))
        } else {
            (self.start.moment(), self.end.moment())
        }
    }

    fn on(&self, day: CalendarDate) -> Self {
        let by = day.days_since(self.start.day);
        let mut one = self.clone();
        one.start = self.start.later(by);
        one.end = self.end.later(by);
        one.apart = BTreeMap::new();
        one.properties.insert("recurrence".to_owned(), Value::Null);
        one
    }

    fn people(&self) -> Vec<String> {
        addresses(&self.properties["attendees"])
    }

    fn is_mine(&self) -> bool {
        self.properties["isOrganizer"] == true
    }

    fn subject(&self) -> String {
        self.properties["subject"].as_str().unwrap().to_owned()
    }
}

fn addresses(people: &Value) -> Vec<String> {
    let people = people.as_array().into_iter().flatten();
    people
        .map(|person| {
            person["emailAddress"]["address"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .filter(|address| !address.eq_ignore_ascii_case(ME))
        .collect()
}

/// One thing in a view: its id, what it is, and what it belongs to.
#[derive(Clone)]
struct Seen {
    id: String,
    kind: &'static str,
    series: Option<String>,
    /// The day it had in its series.
    day: Option<CalendarDate>,
    event: Event,
}

/// What a file is called at an event. At a meeting of a series it has another id than at the series, though it is the same file.
fn file_id(id: &str, day: Option<CalendarDate>) -> String {
    day.map_or_else(|| id.to_owned(), |day| format!("{id}.{}", day_text(day)))
}

impl Seen {
    fn files(&self) -> Vec<FileOn> {
        let files = self.event.files.iter().cloned().map(|mut file| {
            file.id = file_id(&file.id, self.day);
            file
        });
        files.collect()
    }
}

/// A round of changes that was begun.
struct Round {
    calendar: String,
    span: (i64, i64),
    items: Vec<Value>,
    /// What was there, by id, and in which version.
    known: BTreeMap<String, u64>,
    began: u64,
}

/// The fake mailbox's calendars.
pub(crate) struct Book {
    calendars: BTreeMap<String, Calendar>,
    groups: BTreeMap<String, String>,
    main: String,
    events: BTreeMap<String, Event>,
    rounds: Vec<Round>,
    /// Rounds before this one have expired.
    expired: usize,
    version: u64,
    created: u32,
    /// The mails Exchange sent for the user.
    pub(crate) mails: Vec<Mail>,
    /// The other times that were proposed with answers, as they came.
    pub(crate) proposed: Vec<Value>,
    /// Colleagues who let the user into their calendar, and which it is.
    colleagues: BTreeMap<String, String>,
    /// Calendars that can be looked at and whose events cannot.
    pub(crate) closed: std::collections::BTreeSet<String>,
    /// Others' busy times: start and end in milliseconds, and their status.
    pub(crate) busy: BTreeMap<String, Vec<(i64, i64, String)>>,
    /// Meetings of a series come in a delta round with their times alone.
    pub(crate) bare: bool,
    /// What comes back in a series each time one of its meetings is called off, one after the other: the day of another one that was.
    given_back: VecDeque<Option<CalendarDate>>,
    /// The mailbox's zone.
    pub(crate) zone: String,
}

fn day(text: &str) -> Option<CalendarDate> {
    let mut parts = text.split('-');
    CalendarDate::new(
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    )
}

fn day_text(day: CalendarDate) -> String {
    let (year, month, day) = day.year_month_day();
    format!("{year:04}-{month:02}-{day:02}")
}

fn utc(at: i64) -> Value {
    let time = WallTime::utc(my_mail_model::Timestamp::from_unix_millis(at));
    json!({"dateTime": format!("{}.0000000", time.local()), "timeZone": "UTC"})
}

/// A moment of a query: `2026-12-15T00:00:00Z`.
fn moment(text: &str) -> i64 {
    let local = text.trim_matches('\'').trim_end_matches('Z');
    let time = Time::read(&json!({"dateTime": local, "timeZone": "UTC"}));
    time.expect("a moment").moment()
}

fn weekday(name: &Value) -> Weekday {
    match name.as_str().unwrap() {
        "monday" => Weekday::Monday,
        "tuesday" => Weekday::Tuesday,
        "wednesday" => Weekday::Wednesday,
        "thursday" => Weekday::Thursday,
        "friday" => Weekday::Friday,
        "saturday" => Weekday::Saturday,
        "sunday" => Weekday::Sunday,
        other => panic!("no day of the week: {other}"),
    }
}

/// The days of a series up to `until`, found by looking at one day after another.
fn days_of(rule: &Value, until: CalendarDate) -> Vec<CalendarDate> {
    let (pattern, range) = (&rule["pattern"], &rule["range"]);
    let starts = day(range["startDate"].as_str().unwrap()).unwrap();
    let last = match range["type"].as_str().unwrap() {
        "endDate" => day(range["endDate"].as_str().unwrap()).unwrap().min(until),
        _ => until,
    };
    let most = match range["type"].as_str().unwrap() {
        "numbered" => range["numberOfOccurrences"].as_u64().unwrap(),
        _ => u64::MAX,
    };
    let interval = pattern["interval"].as_i64().unwrap();
    let days: Vec<Weekday> = pattern["daysOfWeek"]
        .as_array()
        .into_iter()
        .flatten()
        .map(weekday)
        .collect();
    let same_month = |day: CalendarDate, other: CalendarDate| {
        let (a, b) = (day.year_month_day(), other.year_month_day());
        (a.0, a.1) == (b.0, b.1)
    };
    let on_day = |date: CalendarDate| {
        let (_, _, number) = date.year_month_day();
        let wanted = pattern["dayOfMonth"].as_i64().unwrap();
        number == wanted || (number < wanted && !same_month(date, date.plus_days(1)))
    };
    let on_weekday = |date: CalendarDate| {
        let is_like = |step: i64| {
            (1..31)
                .map(|days| date.plus_days(days * step))
                .take_while(|other| same_month(*other, date))
                .filter(|other| days.contains(&other.weekday()))
                .count()
        };
        days.contains(&date.weekday())
            && match pattern["index"].as_str().unwrap_or("first") {
                "first" => is_like(-1) == 0,
                "second" => is_like(-1) == 1,
                "third" => is_like(-1) == 2,
                "fourth" => is_like(-1) == 3,
                _ => is_like(1) == 0,
            }
    };
    let in_month =
        |date: CalendarDate| date.year_month_day().1 == pattern["month"].as_i64().unwrap();
    let week_starts = match &pattern["firstDayOfWeek"] {
        Value::Null => Weekday::Sunday,
        day => weekday(day),
    };
    let week_of = |date: CalendarDate| {
        let mut first = date;
        while first.weekday() != week_starts {
            first = first.plus_days(-1);
        }
        first
    };
    let months = |date: CalendarDate| date.year_month_day().0 * 12 + date.year_month_day().1;
    let mut found: Vec<CalendarDate> = Vec::new();
    let mut anchor = None;
    let mut date = starts;
    while date <= last && date.days_since(starts) < MOST_DAYS && (found.len() as u64) < most {
        let kind = pattern["type"].as_str().unwrap();
        let fits = match kind {
            "daily" => true,
            "weekly" => days.contains(&date.weekday()),
            "absoluteMonthly" => on_day(date),
            "relativeMonthly" => on_weekday(date),
            "absoluteYearly" => in_month(date) && on_day(date),
            "relativeYearly" => in_month(date) && on_weekday(date),
            other => panic!("no pattern: {other}"),
        };
        if fits {
            let from = *anchor.get_or_insert(date);
            let apart = match kind {
                "daily" => date.days_since(starts),
                "weekly" => week_of(date).days_since(week_of(starts)) / 7,
                "absoluteMonthly" | "relativeMonthly" => months(date) - months(from),
                _ => (months(date) - months(from)) / 12,
            };
            if apart % interval == 0 {
                found.push(date);
            }
        }
        date = date.plus_days(1);
    }
    found
}

impl Book {
    fn new() -> Self {
        let mut book = Self {
            calendars: BTreeMap::new(),
            groups: BTreeMap::from([("g-mine".to_owned(), "My Calendars".to_owned())]),
            main: "c-main".to_owned(),
            events: BTreeMap::new(),
            rounds: Vec::new(),
            expired: 0,
            version: 0,
            created: 0,
            mails: Vec::new(),
            proposed: Vec::new(),
            colleagues: BTreeMap::new(),
            closed: std::collections::BTreeSet::new(),
            busy: BTreeMap::new(),
            bare: true,
            given_back: VecDeque::new(),
            zone: "W. Europe Standard Time".to_owned(),
        };
        book.add_calendar("c-main", "Calendar", ME, true);
        book
    }

    /// Another calendar in the user's list; one of somebody else's is a shared one.
    pub(crate) fn add_calendar(&mut self, id: &str, name: &str, owner: &str, can_edit: bool) {
        let calendar = Calendar {
            name: name.to_owned(),
            color: "auto".to_owned(),
            group: "g-mine".to_owned(),
            owner: owner.to_owned(),
            can_edit,
        };
        self.calendars.insert(id.to_owned(), calendar);
    }

    /// A colleague's own calendar, which the user may read, and write when `can_edit`. It is not in the user's
    /// list.
    pub(crate) fn add_colleague(&mut self, address: &str, can_edit: bool) {
        let id = format!("c-of-{address}");
        self.add_calendar(&id, "Calendar", address, can_edit);
        self.colleagues.insert(address.to_owned(), id);
    }

    /// Puts an event into a calendar without a mail to anybody, as something that was there or that somebody
    /// else made: Graph's own properties. Returns its id.
    pub(crate) fn put(&mut self, calendar: &str, event: &Value) -> String {
        let mails = self.mails.len();
        // Whoever made it may write there, whatever the user may.
        let theirs = self.calendars.get_mut(calendar).unwrap();
        let can_edit = std::mem::replace(&mut theirs.can_edit, true);
        let (status, answer) = self.create(calendar, event);
        self.calendars.get_mut(calendar).unwrap().can_edit = can_edit;
        assert_eq!(status, 201, "{answer}");
        self.mails.truncate(mails);
        let id = answer["id"].as_str().unwrap().to_owned();
        let stored = self.events.get_mut(&id).unwrap();
        for name in ["isOrganizer", "organizer", "responseStatus", "isCancelled"] {
            if let Some(value) = event.get(name) {
                stored.properties.insert(name.to_owned(), value.clone());
            }
        }
        id
    }

    /// Somebody changes an event elsewhere: these of Graph's properties, times included.
    pub(crate) fn change_elsewhere(&mut self, id: &str, changes: &Value) {
        let mails = self.mails.len();
        let (status, answer) = self.patch(id, changes);
        assert_eq!(status, 200, "{answer}");
        self.mails.truncate(mails);
    }

    /// Somebody deletes an event elsewhere, and nobody gets a mail.
    #[allow(dead_code, reason = "not every test that has this mailbox needs it")]
    pub(crate) fn remove_elsewhere(&mut self, id: &str) {
        let mails = self.mails.len();
        let (status, answer) = self.remove(id, "");
        assert_eq!(status, 204, "{answer}");
        self.mails.truncate(mails);
    }

    /// Somebody answers the user's invitation.
    pub(crate) fn answered(&mut self, id: &str, who: &str, response: &str) {
        self.version += 1;
        let event = self.events.get_mut(id).unwrap();
        event.version = self.version;
        let people = event.properties["attendees"].as_array_mut().unwrap();
        for person in people {
            if person["emailAddress"]["address"] == who {
                person["status"] = json!({"response": response, "time": "2026-12-14T09:00:00Z"});
            }
        }
    }

    /// A meeting of a series is said to be cancelled on this day, whether it has one then or not.
    #[allow(dead_code, reason = "not every test that has this mailbox needs it")]
    pub(crate) fn cancelled_elsewhere(&mut self, id: &str, day: CalendarDate) {
        self.events.get_mut(id).unwrap().apart.insert(day, None);
    }

    /// While the next meetings of series are called off, others come back: with each one the next of `days`, where that was called off.
    #[allow(dead_code, reason = "not every test that has this mailbox needs it")]
    pub(crate) fn gives_back(&mut self, days: &[Option<CalendarDate>]) {
        self.given_back.extend(days);
    }

    /// Every event and series of a calendar.
    fn all_of(&self, calendar: &str) -> Vec<Seen> {
        let own = self.events.iter();
        let own = own.filter(|(_, event)| event.calendar == calendar);
        own.filter_map(|(id, _)| self.find(id)).collect()
    }

    /// Every delta link given out so far has expired.
    pub(crate) fn expire(&mut self) {
        self.expired = self.rounds.len();
    }

    /// The id of the calendar with this name.
    pub(crate) fn named(&self, name: &str) -> Option<String> {
        let mut all = self.calendars.iter();
        let own = all.find(|(_, calendar)| calendar.name == name);
        own.map(|(id, _)| id.clone())
    }

    /// The id of a calendar's event with this title.
    pub(crate) fn event_named(&self, calendar: &str, title: &str) -> Option<String> {
        let mut all = self.events.iter();
        let own = all.find(|(_, own)| own.calendar == calendar && own.subject() == title);
        own.map(|(id, _)| id.clone())
    }

    /// The titles of a calendar's events and series, in the order they were made.
    pub(crate) fn subjects(&self, calendar: &str) -> Vec<String> {
        let events = self.events.values();
        events
            .filter(|event| event.calendar == calendar)
            .map(Event::subject)
            .collect()
    }

    /// The events and series of a calendar with this title, as Graph tells of them.
    #[allow(
        dead_code,
        reason = "not every test that has this mailbox reads it back"
    )]
    pub(crate) fn titled(&self, calendar: &str, title: &str) -> Vec<Value> {
        let is_it = |event: &Event| event.calendar == calendar && event.subject() == title;
        let ids = self.events.iter().filter(|(_, event)| is_it(event));
        ids.filter_map(|(id, _)| self.find(id))
            .map(|seen| self.whole(&seen))
            .collect()
    }

    /// The mails of a kind, by who got them.
    pub(crate) fn mailed(&self, kind: &str) -> Vec<&str> {
        let mails = self.mails.iter();
        mails
            .filter(|mail| mail.kind == kind)
            .map(|mail| mail.to.as_str())
            .collect()
    }

    fn mail(&mut self, kind: &str, to: &[String], subject: &str, comment: &str) {
        self.mails.extend(to.iter().map(|to| Mail {
            kind: kind.to_owned(),
            to: to.clone(),
            subject: subject.to_owned(),
            comment: comment.to_owned(),
        }));
    }

    // ----- What there is -----

    fn calendar_json(&self, id: &str) -> Value {
        let calendar = &self.calendars[id];
        let mine = calendar.owner == ME;
        json!({
            "id": id,
            "name": calendar.name,
            "color": calendar.color,
            "hexColor": "",
            "isDefaultCalendar": id == self.main,
            "changeKey": "FAKEcalendar==",
            "canShare": mine,
            "canViewPrivateItems": mine,
            "canEdit": calendar.can_edit,
            "allowedOnlineMeetingProviders": if mine { json!(["teamsForBusiness"]) } else { json!([]) },
            "defaultOnlineMeetingProvider": if mine { "teamsForBusiness" } else { "unknown" },
            "isRemovable": id != self.main,
            "isSharedWithMe": !mine,
            "owner": {"name": calendar.owner, "address": calendar.owner},
        })
    }

    /// The day in an id like `event-3_2026-12-16`.
    fn split(id: &str) -> (&str, Option<CalendarDate>) {
        match id.rsplit_once('_') {
            Some((series, date)) if day(date).is_some() => (series, day(date)),
            _ => (id, None),
        }
    }

    /// What has this id.
    fn find(&self, id: &str) -> Option<Seen> {
        let (of, on) = Self::split(id);
        let event = self.events.get(of)?;
        let is_series = !event.properties["recurrence"].is_null();
        let Some(on) = on else {
            return Some(Seen {
                id: id.to_owned(),
                kind: if is_series {
                    "seriesMaster"
                } else {
                    "singleInstance"
                },
                series: None,
                day: None,
                event: event.clone(),
            });
        };
        let is_there =
            is_series && days_of(&event.properties["recurrence"], on).last() == Some(&on);
        if !is_there {
            return None;
        }
        Self::meeting(of, event, on)
    }

    fn meeting(series: &str, event: &Event, on: CalendarDate) -> Option<Seen> {
        let (kind, event) = match event.apart.get(&on) {
            None => ("occurrence", event.on(on)),
            Some(None) => return None,
            Some(Some(own)) => ("exception", (**own).clone()),
        };
        Some(Seen {
            id: format!("{series}_{}", day_text(on)),
            kind,
            series: Some(series.to_owned()),
            day: Some(on),
            event,
        })
    }

    /// Everything of a calendar, or of one series, with some time between two moments, by its start.
    fn between(&self, within: (i64, i64), is_wanted: impl Fn(&str, &Event) -> bool) -> Vec<Seen> {
        let mut seen = Vec::new();
        for (id, event) in &self.events {
            if !is_wanted(id, event) {
                continue;
            }
            let rule = &event.properties["recurrence"];
            if rule.is_null() {
                seen.extend(self.find(id));
                continue;
            }
            let last = event.start.day.plus_days(MOST_DAYS);
            let (_, end) = within;
            let last = last.min(
                CalendarDate::new(1970, 1, 1)
                    .unwrap()
                    .plus_days(end / DAY_MS + 2),
            );
            for on in days_of(rule, last) {
                seen.extend(Self::meeting(id, event, on));
            }
            // One that was moved into the span from after it.
            for on in event.apart.keys().filter(|on| **on > last) {
                seen.extend(Self::meeting(id, event, *on));
            }
        }
        seen.retain(|seen| {
            let (start, end) = seen.event.span();
            start < within.1 && end > within.0
                || (start == end && start >= within.0 && start < within.1)
        });
        seen.sort_by_key(|seen| (seen.event.span(), seen.id.clone()));
        seen
    }

    fn whole(&self, seen: &Seen) -> Value {
        let Seen {
            id,
            kind,
            series,
            day,
            event,
        } = seen;
        let mut json = event.properties.clone();
        let (start, end) = event.span();
        let mut set = |name: &str, value: Value| {
            json.insert(name.to_owned(), value);
        };
        set("id", json!(id));
        set("@odata.etag", json!(format!("W/\"key-{}\"", event.version)));
        set("changeKey", json!(format!("key-{}", event.version)));
        set("type", json!(kind));
        set("seriesMasterId", json!(series));
        set(
            "iCalUId",
            json!(format!("FAKE-{}", series.as_ref().unwrap_or(id))),
        );
        set("start", utc(start));
        set("end", utc(end));
        set("originalStartTimeZone", json!(event.start.zone));
        set("originalEndTimeZone", json!(event.end.zone));
        set("hasAttachments", json!(!event.files.is_empty()));
        set("webLink", json!("https://outlook.example.com/owa/"));
        if let (Some(day), Some(series)) = (day, series) {
            let usual = self.events[series].on(*day).span().0;
            let usual = utc(usual)["dateTime"].as_str().unwrap().to_owned();
            set("originalStart", json!(format!("{usual}Z")));
        }
        if *kind == "seriesMaster" {
            let apart = |is_wanted: fn(&Option<Box<Event>>) -> bool| {
                let days = event.apart.iter().filter(move |(_, own)| is_wanted(own));
                days.map(|(day, _)| *day)
            };
            let cancelled = apart(Option::is_none).map(|day| format!("OID.{id}.{}", day_text(day)));
            set("cancelledOccurrences", json!(cancelled.collect::<Vec<_>>()));
            let changed = apart(Option::is_some)
                .filter_map(|day| Self::meeting(id, event, day))
                .map(|seen| self.whole(&seen));
            set("exceptionOccurrences", json!(changed.collect::<Vec<_>>()));
        }
        Value::Object(json)
    }

    fn selected(&self, seen: &Seen, query: &HashMap<String, String>) -> Value {
        let mut whole = self.whole(seen);
        let object = whole.as_object_mut().unwrap();
        match query.get("$select") {
            None => object.retain(|name, _| !ON_DEMAND.contains(&name.as_str())),
            Some(select) => {
                let names: Vec<&str> = select.split(',').collect();
                object.retain(|name, _| {
                    name == "id" || name.starts_with('@') || names.contains(&name.as_str())
                });
            }
        }
        whole
    }

    fn page(&self, seen: &[Seen], request: &Request, page: usize, base: &str) -> Value {
        let query: HashMap<String, String> = request.url.query_pairs().into_owned().collect();
        let skip = query.get("$skip").map_or(0, |skip| skip.parse().unwrap());
        let items: Vec<Value> = seen
            .iter()
            .skip(skip)
            .take(page)
            .map(|seen| self.selected(seen, &query))
            .collect();
        let mut body = json!({ "value": items });
        if skip + page < seen.len() {
            let mut url = request.url.clone();
            let kept = query.iter().filter(|(name, _)| *name != "$skip");
            url.query_pairs_mut()
                .clear()
                .extend_pairs(kept)
                .append_pair("$skip", &(skip + page).to_string());
            let path = url.path().trim_start_matches("/v1.0").to_owned();
            body["@odata.nextLink"] = json!(format!("{base}{path}?{}", url.query().unwrap()));
        }
        body
    }

    // ----- What changed -----

    fn delta(
        &mut self,
        calendar: &str,
        path: &str,
        request: &Request,
        page: usize,
        base: &str,
    ) -> Answer {
        let query: HashMap<String, String> = request.url.query_pairs().into_owned().collect();
        let forbidden = ["$select", "$expand", "$filter", "$orderby", "$search"];
        if forbidden.iter().any(|name| query.contains_key(*name)) {
            return refused(400, "ErrorInvalidUrlQuery");
        }
        let (round, at) = if let Some(token) = query.get("$skiptoken") {
            let (round, at) = token.split_once('-').unwrap();
            (round.parse().unwrap(), at.parse().unwrap())
        } else if let Some(token) = query.get("$deltatoken") {
            let last: usize = token.parse().unwrap();
            if last < self.expired {
                return refused(410, "SyncStateNotFound");
            }
            (self.begin(Some(last), calendar, (0, 0)), 0)
        } else {
            let span = (
                moment(&query["startDateTime"]),
                moment(&query["endDateTime"]),
            );
            (self.begin(None, calendar, span), 0)
        };
        if round < self.expired {
            return refused(410, "SyncStateNotFound");
        }
        let items = &self.rounds[round].items;
        let mut body = json!({"value": items.iter().skip(at).take(page).collect::<Vec<_>>()});
        if at + page < items.len() {
            let next = format!("{base}{path}?$skiptoken={round}-{}", at + page);
            body["@odata.nextLink"] = json!(next);
        } else {
            body["@odata.deltaLink"] = json!(format!("{base}{path}?$deltatoken={round}"));
        }
        (200, body)
    }

    fn begin(&mut self, last: Option<usize>, calendar: &str, span: (i64, i64)) -> usize {
        let (calendar, span) = match last {
            Some(last) => (self.rounds[last].calendar.clone(), self.rounds[last].span),
            None => (calendar.to_owned(), span),
        };
        let nothing = BTreeMap::new();
        let (known, since) = last.map_or((&nothing, None), |last| {
            (&self.rounds[last].known, Some(self.rounds[last].began))
        });
        let seen = self.between(span, |_, event| event.calendar == calendar);
        let mut now = BTreeMap::new();
        let mut items = Vec::new();
        let mut series: Vec<String> = Vec::new();
        for seen in &seen {
            now.insert(seen.id.clone(), seen.event.version);
            if known.get(&seen.id) == Some(&seen.event.version) {
                continue;
            }
            let mut item = self.selected(seen, &HashMap::new());
            if self.bare && seen.kind == "occurrence" {
                let bare = [
                    "id",
                    "type",
                    "seriesMasterId",
                    "start",
                    "end",
                    "@odata.etag",
                ];
                item.as_object_mut()
                    .unwrap()
                    .retain(|name, _| bare.contains(&name.as_str()));
            }
            items.push(item);
            series.extend(seen.series.clone().filter(|of| !series.contains(of)));
        }
        for of in series {
            if since.is_none_or(|since| self.events[&of].version > since) {
                items.push(self.selected(&self.find(&of).unwrap(), &HashMap::new()));
            }
        }
        let removed = |id: &String| json!({"id": id, "@removed": {"reason": "deleted"}});
        items.extend(
            known
                .keys()
                .filter(|id| !now.contains_key(*id))
                .map(removed),
        );
        // Events outside the span that changed come as removed, though they never were in it.
        if let Some(since) = since {
            let outside = self.events.iter().filter(|(id, event)| {
                event.calendar == calendar
                    && event.version > since
                    && event.properties["recurrence"].is_null()
                    && !now.contains_key(*id)
                    && !known.contains_key(*id)
            });
            items.extend(outside.map(|(id, _)| removed(id)));
        }
        self.rounds.push(Round {
            calendar,
            span,
            items,
            known: now,
            began: self.version,
        });
        self.rounds.len() - 1
    }

    // ----- What is written -----

    fn create(&mut self, calendar: &str, body: &Value) -> Answer {
        if !self.calendars[calendar].can_edit {
            return refused(403, "ErrorAccessDenied");
        }
        let name = &body["transactionId"];
        if !name.is_null()
            && let Some(id) = self
                .events
                .iter()
                .find_map(|(id, event)| (event.properties["transactionId"] == *name).then_some(id))
        {
            let seen = self.find(id).unwrap();
            return (201, self.selected(&seen, &HashMap::new()));
        }
        let (Some(start), Some(end)) = (Time::read(&body["start"]), Time::read(&body["end"]))
        else {
            return refused(400, "ErrorInvalidArgument");
        };
        let owner = self.calendars[calendar].owner.clone();
        let own = json!({"emailAddress": {"name": owner, "address": owner}});
        let properties = json!({
            "subject": "", "body": {"contentType": "html", "content": ""}, "bodyPreview": "",
            "importance": "normal", "sensitivity": "normal", "showAs": "busy", "isAllDay": false,
            "isCancelled": false, "isOrganizer": true, "isDraft": false, "responseRequested": true,
            "allowNewTimeProposals": true, "hideAttendees": false, "categories": [], "attendees": [],
            "isReminderOn": false, "reminderMinutesBeforeStart": 15, "recurrence": null,
            "location": {"displayName": ""}, "locations": [], "isOnlineMeeting": false,
            "onlineMeetingProvider": "unknown", "onlineMeeting": null, "transactionId": null,
            "organizer": own, "responseStatus": {"response": "organizer", "time": "0001-01-01T00:00:00Z"},
            "createdDateTime": "2026-12-01T09:00:00Z", "lastModifiedDateTime": "2026-12-01T09:00:00Z",
        });
        let Value::Object(properties) = properties else {
            unreachable!()
        };
        let mut event = Event {
            calendar: calendar.to_owned(),
            properties,
            start,
            end,
            version: 0,
            apart: BTreeMap::new(),
            files: Vec::new(),
            reminded: Reminded::AsUsual,
        };
        event
            .properties
            .insert("transactionId".to_owned(), name.clone());
        if let Err(refusal) = apply(&mut event, body) {
            return refusal;
        }
        self.version += 1;
        event.version = self.version;
        self.created += 1;
        let id = format!("event-{}", self.created);
        self.mail("invitation", &event.people(), &event.subject(), "");
        self.events.insert(id.clone(), event);
        (
            201,
            self.selected(&self.find(&id).unwrap(), &HashMap::new()),
        )
    }

    fn patch(&mut self, id: &str, body: &Value) -> Answer {
        let Some(Seen {
            mut event, day: on, ..
        }) = self.find(id)
        else {
            return refused(404, "ErrorItemNotFound");
        };
        if !self.calendars[&event.calendar].can_edit {
            return refused(403, "ErrorAccessDenied");
        }
        let before = event.clone();
        if let Err(refusal) = apply(&mut event, body) {
            return refusal;
        }
        let (of, _) = Self::split(id);
        if let Some(on) = on {
            let series = &self.events[of];
            let days = days_of(&series.properties["recurrence"], on.plus_days(400));
            let at = days.iter().position(|day| *day == on).unwrap();
            let after = at.checked_sub(1).map(|at| days[at]);
            let is_between = after.is_none_or(|after| event.start.day > after)
                && days.get(at + 1).is_none_or(|next| event.start.day < *next);
            if !is_between {
                return refused(400, "ErrorOccurrenceCrossingBoundary");
            }
        }
        self.version += 1;
        event.version = self.version;
        if before.is_mine() {
            self.tell(&before, &event, body);
        }
        let changes_days = ["start", "end", "recurrence"]
            .iter()
            .any(|name| body.get(name).is_some());
        if let Some(on) = on {
            let series = self.events.get_mut(of).unwrap();
            series.apart.insert(on, Some(Box::new(event)));
            series.version = self.version;
        } else {
            if changes_days {
                event.apart.clear();
            }
            self.events.insert(of.to_owned(), event);
        }
        (200, self.selected(&self.find(id).unwrap(), &HashMap::new()))
    }

    /// The files of an event, to change them: it is another version then, and a meeting of a series differs from it.
    fn files_of(&mut self, id: &str) -> Option<&mut Vec<FileOn>> {
        let Seen { event, day, .. } = self.find(id)?;
        self.version += 1;
        let (of, _) = Self::split(id);
        let stored = self.events.get_mut(of)?;
        stored.version = self.version;
        let Some(day) = day else {
            return Some(&mut stored.files);
        };
        let mut own = Box::new(event);
        own.version = self.version;
        stored.apart.insert(day, Some(own));
        let own = stored.apart.get_mut(&day)?.as_mut()?;
        Some(&mut own.files)
    }

    /// Somebody takes all files off an event.
    #[allow(dead_code, reason = "not every test that has this mailbox needs it")]
    pub(crate) fn remove_files(&mut self, id: &str) {
        self.files_of(id).unwrap().clear();
    }

    /// The names of the files of an event.
    #[allow(dead_code, reason = "not every test that has this mailbox needs it")]
    pub(crate) fn files_on(&self, id: &str) -> Vec<String> {
        let files = self
            .find(id)
            .map(|seen| seen.event.files)
            .unwrap_or_default();
        files.into_iter().map(|file| file.name).collect()
    }

    /// The ids and the names of the files of an event, as they come in a list.
    #[allow(dead_code, reason = "not every test that has this mailbox needs it")]
    pub(crate) fn files_with_ids(&self, id: &str) -> Vec<(String, String)> {
        let files = self.find(id).map(|seen| seen.files()).unwrap_or_default();
        files.into_iter().map(|file| (file.id, file.name)).collect()
    }

    /// The mails of a change.
    fn tell(&mut self, before: &Event, after: &Event, body: &Value) {
        let (were, are) = (before.people(), after.people());
        let changed: Vec<&String> = body.as_object().unwrap().keys().collect();
        let not_in = |people: &[String], others: &[String]| -> Vec<String> {
            people
                .iter()
                .filter(|who| !others.contains(who))
                .cloned()
                .collect()
        };
        let subject = after.subject();
        self.mail("cancellation", &not_in(&were, &are), &before.subject(), "");
        self.mail("invitation", &not_in(&are, &were), &subject, "");
        let is_quiet = |name: &&String| *name == "attendees" || OWN.contains(&name.as_str());
        if !changed.iter().all(is_quiet) {
            let stayed: Vec<String> = are.into_iter().filter(|who| were.contains(who)).collect();
            self.mail("update", &stayed, &subject, "");
        }
    }

    fn remove(&mut self, id: &str, comment: &str) -> Answer {
        let Some(seen) = self.find(id) else {
            return refused(404, "ErrorItemNotFound");
        };
        if !self.calendars[&seen.event.calendar].can_edit {
            return refused(403, "ErrorAccessDenied");
        }
        if seen.event.is_mine() {
            self.mail(
                "cancellation",
                &seen.event.people(),
                &seen.event.subject(),
                comment,
            );
        }
        self.version += 1;
        match (seen.series, seen.day) {
            (Some(series), Some(day)) => {
                let series = self.events.get_mut(&series).unwrap();
                series.apart.insert(day, None);
                if let Some(back) = self.given_back.pop_front().flatten()
                    && matches!(series.apart.get(&back), Some(None))
                {
                    series.apart.remove(&back);
                }
                series.version = self.version;
            }
            _ => drop(self.events.remove(id)),
        }
        (204, Value::Null)
    }

    fn act(&mut self, id: &str, verb: &str, body: &Value) -> Answer {
        let Some(seen) = self.find(id) else {
            return refused(404, "ErrorItemNotFound");
        };
        let comment = ["Comment", "comment"]
            .iter()
            .find_map(|name| body[*name].as_str())
            .unwrap_or_default()
            .to_owned();
        let (of, on) = Self::split(id);
        match verb {
            "cancel" if !seen.event.is_mine() => refused(400, "ErrorInvalidRequest"),
            "cancel" => {
                self.remove(id, &comment);
                (202, Value::Null)
            }
            "forward" => {
                let to = addresses(&json!(
                    body["ToRecipients"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(
                            |to| json!({"emailAddress": {"address": to["EmailAddress"]["address"]}})
                        )
                        .collect::<Vec<_>>()
                ));
                self.mail("forward", &to, &seen.event.subject(), &comment);
                (202, Value::Null)
            }
            "snoozeReminder" | "dismissReminder" => {
                let until = match verb {
                    "snoozeReminder" => match Time::read(&body["newReminderTime"]) {
                        Some(time) => Reminded::At(time.moment()),
                        None => return refused(400, "ErrorInvalidArgument"),
                    },
                    _ => Reminded::Done,
                };
                let mut event = seen.event;
                event.reminded = until;
                let stored = self.events.get_mut(of).unwrap();
                match on {
                    Some(on) => drop(stored.apart.insert(on, Some(Box::new(event)))),
                    None => stored.reminded = until,
                }
                (200, Value::Null)
            }
            "accept" | "tentativelyAccept" | "decline" => {
                let answer = match verb {
                    "accept" => "accepted",
                    "decline" => "declined",
                    _ => "tentativelyAccepted",
                };
                self.answer(&seen, answer, body, &comment)
            }
            _ => refused(400, "ErrorInvalidRequest"),
        }
    }

    fn answer(&mut self, seen: &Seen, answer: &str, body: &Value, comment: &str) -> Answer {
        let sends = body["sendResponse"].as_bool().unwrap_or(true);
        let proposes = body
            .get("proposedNewTime")
            .is_some_and(|time| !time.is_null());
        let allows = seen.event.properties["allowNewTimeProposals"] == true;
        if seen.event.is_mine() || (proposes && (!sends || !allows || answer == "accepted")) {
            return refused(400, "ErrorInvalidRequest");
        }
        if proposes {
            self.proposed.push(body["proposedNewTime"].clone());
        }
        if sends {
            let organizer = &seen.event.properties["organizer"];
            let to = addresses(&json!([organizer]));
            self.mail(answer, &to, &seen.event.subject(), comment);
        }
        if answer == "declined" {
            self.remove(&seen.id, "");
        } else {
            self.version += 1;
            let mut event = seen.event.clone();
            event.version = self.version;
            event.properties.insert(
                "responseStatus".to_owned(),
                json!({"response": answer, "time": "2026-12-14T09:00:00Z"}),
            );
            match (&seen.series, seen.day) {
                (Some(series), Some(day)) => {
                    let series = self.events.get_mut(series).unwrap();
                    series.apart.insert(day, Some(Box::new(event)));
                }
                _ => drop(self.events.insert(seen.id.clone(), event)),
            }
        }
        (202, Value::Null)
    }

    fn write_calendar(&mut self, method: &str, parts: &[&str], body: &Value) -> Option<Answer> {
        let name = || body["name"].as_str().unwrap().to_owned();
        let gone = || Some(refused(404, "ErrorItemNotFound"));
        Some(match (method, parts) {
            ("POST", ["calendars"] | ["calendarGroups", _, "calendars"]) => {
                self.created += 1;
                let id = format!("calendar-{}", self.created);
                self.add_calendar(&id, &name(), ME, true);
                let calendar = self.calendars.get_mut(&id).unwrap();
                if let Some(color) = body["color"].as_str() {
                    color.clone_into(&mut calendar.color);
                }
                if let ["calendarGroups", group, _] = parts {
                    (*group).clone_into(&mut calendar.group);
                }
                (201, self.calendar_json(&id))
            }
            ("PATCH", ["calendars", id]) => {
                let Some(calendar) = self.calendars.get_mut(*id) else {
                    return gone();
                };
                if body["name"].is_string() {
                    calendar.name = name();
                }
                if let Some(color) = body["color"].as_str() {
                    color.clone_into(&mut calendar.color);
                }
                if body["isDefaultCalendar"] == true {
                    (*id).clone_into(&mut self.main);
                }
                (200, self.calendar_json(id))
            }
            ("DELETE", ["calendars", id]) if *id == self.main => {
                refused(400, "ErrorDeleteDistinguishedFolder")
            }
            ("DELETE", ["calendars", id]) => {
                if self.calendars.remove(*id).is_none() {
                    return gone();
                }
                self.events.retain(|_, event| event.calendar != *id);
                (204, Value::Null)
            }
            ("POST", ["calendarGroups"]) => {
                self.created += 1;
                let id = format!("group-{}", self.created);
                self.groups.insert(id.clone(), name());
                (201, json!({"id": id, "name": name()}))
            }
            ("PATCH", ["calendarGroups", id]) => {
                let Some(group) = self.groups.get_mut(*id) else {
                    return gone();
                };
                *group = name();
                (200, json!({"id": id, "name": name()}))
            }
            ("DELETE", ["calendarGroups", id]) => {
                if self.groups.remove(*id).is_none() {
                    return gone();
                }
                (204, Value::Null)
            }
            _ => return None,
        })
    }

    /// `getSchedule`: whoever is not known is an error of its own.
    fn schedules(&self, body: &Value) -> Answer {
        let span = |name: &str| Time::read(&body[name]).unwrap().moment();
        let (from, until) = (span("startTime"), span("endTime"));
        let wanted = body["schedules"].as_array().unwrap();
        if wanted.len() > 20 || until - from >= 62 * DAY_MS {
            return refused(400, "ErrorInvalidRequest");
        }
        let answers = wanted.iter().map(|who| {
            let address = who.as_str().unwrap();
            let mine = || {
                let seen = self.between((from, until), |_, event| event.calendar == self.main);
                seen.iter()
                    .map(|seen| {
                        let (start, end) = seen.event.span();
                        let status = seen.event.properties["showAs"].as_str().unwrap();
                        (start, end, status.to_owned())
                    })
                    .collect::<Vec<_>>()
            };
            let busy = match self.busy.get(address) {
                Some(busy) => busy.clone(),
                None if address.eq_ignore_ascii_case(ME) => mine(),
                None => {
                    return json!({"scheduleId": who, "availabilityView": "", "error": {
                        "message": "A made-up message.", "responseCode": "ErrorMailRecipientNotFound"}});
                }
            };
            let busy: Vec<_> = busy
                .into_iter()
                .filter(|(start, end, _)| *start < until && *end > from)
                .collect();
            let step = body["availabilityViewInterval"].as_i64().unwrap_or(30) * 60_000;
            let mut view = String::new();
            let mut at = from;
            while at < until {
                let now = busy.iter().filter(|(start, end, _)| *start < at + step && *end > at);
                let code = now.map(|(_, _, status)| match status.as_str() {
                    "tentative" => '1',
                    "busy" => '2',
                    "oof" => '3',
                    _ => '0',
                });
                view.push(code.max().unwrap_or('0'));
                at += step;
            }
            let items: Vec<Value> = busy
                .iter()
                .map(|(start, end, status)| json!({"status": status, "start": utc(*start), "end": utc(*end)}))
                .collect();
            json!({"scheduleId": who, "availabilityView": view, "scheduleItems": items})
        });
        (200, json!({"value": answers.collect::<Vec<_>>()}))
    }

    /// `reminderView(startDateTime='…',endDateTime='…')`.
    fn reminders(&self, call: &str) -> Value {
        let inside = call
            .trim_start_matches("reminderView(")
            .trim_end_matches(')')
            .to_owned();
        let mut ends = inside
            .split(',')
            .map(|part| moment(part.split_once('=').unwrap().1));
        let span = (ends.next().unwrap(), ends.next().unwrap());
        let seen = self.between(span, |_, event| event.calendar == self.main);
        let reminders = seen.iter().filter_map(|seen| {
            let properties = &seen.event.properties;
            let (start, end) = seen.event.span();
            let usual = start - properties["reminderMinutesBeforeStart"].as_i64().unwrap() * 60_000;
            let at = match seen.event.reminded {
                Reminded::At(at) => at,
                Reminded::AsUsual if properties["isReminderOn"] == true => usual,
                Reminded::AsUsual | Reminded::Done => return None,
            };
            Some(json!({
                "eventId": seen.id, "changeKey": "FAKE", "eventSubject": properties["subject"],
                "eventWebLink": "", "eventStartTime": utc(start), "eventEndTime": utc(end),
                "eventLocation": properties["location"], "reminderFireTime": utc(at)
            }))
        });
        json!({"value": reminders.collect::<Vec<_>>()})
    }

    /// The calendar an address begins with, and the rest of it. `Err` for a colleague who shares nothing.
    fn place<'a>(&self, parts: &'a [&'a str]) -> Result<Option<(String, &'a [&'a str])>, Answer> {
        Ok(match parts {
            ["calendar", rest @ ..] => Some((self.main.clone(), rest)),
            ["calendars", id, rest @ ..] if self.calendars.contains_key(*id) => {
                Some(((*id).to_owned(), rest))
            }
            ["calendars", _, ..] => return Err(refused(404, "ErrorItemNotFound")),
            ["events" | "calendarView", ..] => Some((self.main.clone(), parts)),
            ["users", who, rest @ ..] => {
                let Some(calendar) = self.colleagues.get(*who) else {
                    return Err(refused(403, "ErrorAccessDenied"));
                };
                match rest {
                    ["calendar", rest @ ..] => Some((calendar.clone(), rest)),
                    _ => Some((calendar.clone(), rest)),
                }
            }
            _ => None,
        })
    }
}

/// What a request says about an event.
fn apply(event: &mut Event, body: &Value) -> Result<(), Answer> {
    let bad = || refused(400, "ErrorInvalidArgument");
    for (name, value) in body.as_object().unwrap() {
        match name.as_str() {
            "start" => event.start = Time::read(value).ok_or_else(bad)?,
            "end" => event.end = Time::read(value).ok_or_else(bad)?,
            "location" => {
                let has_name = value["displayName"]
                    .as_str()
                    .is_some_and(|name| !name.is_empty());
                let all = if has_name { json!([value]) } else { json!([]) };
                event.properties.insert("locations".to_owned(), all);
                event.properties.insert(name.clone(), value.clone());
            }
            "locations" => {
                let first = value.get(0).cloned();
                let first = first.unwrap_or_else(|| json!({"displayName": ""}));
                event.properties.insert("location".to_owned(), first);
                event.properties.insert(name.clone(), value.clone());
            }
            "attendees" => {
                let known = event.properties["attendees"].clone();
                let people = value.as_array().unwrap().iter().map(|person| {
                    let mut person = person.clone();
                    let address = &person["emailAddress"]["address"];
                    let mut known = known.as_array().unwrap().iter();
                    let status = known
                        .find(|known| known["emailAddress"]["address"] == *address)
                        .map(|known| known["status"].clone());
                    let unanswered = json!({"response": "none", "time": "0001-01-01T00:00:00Z"});
                    if person.get("status").is_none() {
                        person["status"] = status.unwrap_or(unanswered);
                    }
                    person
                });
                let people = people.collect::<Vec<_>>();
                event.properties.insert(name.clone(), json!(people));
            }
            "isOnlineMeeting" if value == false && event.properties[name] == true => {
                return Err(bad());
            }
            "transactionId" => {}
            _ => {
                event.properties.insert(name.clone(), value.clone());
            }
        }
    }
    if event.properties["isOnlineMeeting"] == true && event.properties["onlineMeeting"].is_null() {
        let join = "https://teams.example.com/l/meetup-join/FAKE";
        event
            .properties
            .insert("onlineMeeting".to_owned(), json!({ "joinUrl": join }));
        let words = event.properties["body"]["content"].as_str().unwrap();
        let blob =
            format!("<div>________________________________<a href=\"{join}\">Join</a></div>");
        let body = json!({"contentType": "html", "content": format!("{words}{blob}")});
        event.properties.insert("body".to_owned(), body);
    }
    if event.is_all_day() && (event.start.clock != (0, 0, 0) || event.end.clock != (0, 0, 0)) {
        return Err(bad());
    }
    let (start, end) = event.span();
    let rule = &event.properties["recurrence"];
    let begins_elsewhere = !rule.is_null()
        && day(rule["range"]["startDate"].as_str().unwrap()) != Some(event.start.day);
    if end < start || (event.is_all_day() && end == start) || begins_elsewhere {
        return Err(refused(400, "ErrorPropertyValidationFailure"));
    }
    Ok(())
}

impl State {
    /// The mailbox's calendars, which are there from the first call on. Until then every address of a calendar
    /// is answered as before: with what the test serves, or not at all.
    pub(crate) fn calendar(&mut self) -> &mut Book {
        self.book.get_or_insert_with(Book::new)
    }

    /// Puts a file on an event; gives it back when `event` is none.
    pub(super) fn add_event_file(&mut self, event: &str, file: FileOn) -> Option<FileOn> {
        let Some(files) = self.book.as_mut().and_then(|book| book.files_of(event)) else {
            return Some(file);
        };
        files.push(file);
        None
    }

    /// Answers a request about calendars; `None` for everything else, and as long as no test opened them.
    pub(super) fn answer_calendar(
        &mut self,
        request: &Request,
        path: &str,
        query: &HashMap<String, String>,
    ) -> Option<ResponseTemplate> {
        self.book.as_ref()?;
        let short = path.trim_start_matches("/v1.0");
        let decoded: Vec<String> = short
            .split('/')
            .skip(if short.starts_with("/me/") { 2 } else { 1 })
            .map(|part| {
                let part = part.replace('+', "%2B");
                let mut pairs = url::form_urlencoded::parse(part.as_bytes());
                // `reminderView(startDateTime='…')` has a `=` of its own.
                pairs.next().map_or_else(String::new, |(name, value)| {
                    if value.is_empty() && !part.ends_with('=') {
                        name.into_owned()
                    } else {
                        format!("{name}={value}")
                    }
                })
            })
            .collect();
        let parts: Vec<&str> = decoded.iter().map(String::as_str).collect();
        let is_ours = matches!(
            parts.first(),
            Some(
                &("calendar"
                    | "calendars"
                    | "calendarGroups"
                    | "calendarView"
                    | "events"
                    | "users")
            )
        ) || parts
            .first()
            .is_some_and(|first| first.starts_with("reminderView("))
            || matches!(
                parts[..],
                ["mailboxSettings", "timeZone" | "workingHours"] | ["findMeetingTimes"]
            );
        if !is_ours {
            return None;
        }
        if request.method == wiremock::http::Method::GET {
            return Some(self.read_calendar(request, short, &parts, query));
        }
        let method = request.method.to_string();
        let body: Value = serde_json::from_slice(&request.body).unwrap_or_default();
        let said = format!("{method} {short}");
        self.writes.push(said.clone());
        let trouble = self
            .write_faults
            .iter_mut()
            .find(|fault| fault.times > 0 && said.contains(&fault.part))
            .map(|fault| {
                fault.times -= 1;
                fault.trouble
            });
        let (status, answer) = match trouble {
            Some(Trouble::Refused(status, code)) => refused(status, code),
            Some(Trouble::DoneButFailed | Trouble::DoneAndNowhere) => {
                self.change_calendar(&method, &parts, &body);
                refused(500, "ErrorInternalServerError")
            }
            None => self.change_calendar(&method, &parts, &body),
        };
        let template = ResponseTemplate::new(status);
        Some(if answer.is_null() {
            template
        } else {
            template.set_body_json(answer)
        })
    }

    fn read_calendar(
        &mut self,
        request: &Request,
        path: &str,
        parts: &[&str],
        query: &HashMap<String, String>,
    ) -> ResponseTemplate {
        let (page, base) = (self.page, self.base.clone());
        let book = self.book.as_mut().unwrap();
        let json = |(status, body): Answer| ResponseTemplate::new(status).set_body_json(body);
        let gone = || error(404, "ErrorItemNotFound");
        let listed = |book: &Book, group: Option<&str>| {
            let hidden: Vec<&String> = book.colleagues.values().collect();
            let calendars = book.calendars.iter().filter(|(id, calendar)| {
                !hidden.contains(id) && group.is_none_or(|group| calendar.group == group)
            });
            let list: Vec<Value> = calendars.map(|(id, _)| book.calendar_json(id)).collect();
            json((200, json!({ "value": list })))
        };
        match parts {
            ["calendars"] => return listed(book, None),
            ["calendarGroups"] => {
                let groups = book
                    .groups
                    .iter()
                    .map(|(id, name)| json!({"id": id, "name": name}));
                return json((200, json!({"value": groups.collect::<Vec<_>>()})));
            }
            ["calendarGroups", id, "calendars"] if book.groups.contains_key(*id) => {
                return listed(book, Some(id));
            }
            ["mailboxSettings", "timeZone"] => return json((200, json!({"value": book.zone}))),
            ["mailboxSettings", _] => {
                let days = ["monday", "tuesday", "wednesday", "thursday", "friday"];
                return json((
                    200,
                    json!({"daysOfWeek": days, "startTime": "08:00:00.0000000",
                        "endTime": "17:00:00.0000000", "timeZone": {"name": book.zone}}),
                ));
            }
            [call] if call.starts_with("reminderView(") => {
                return json((200, book.reminders(call)));
            }
            _ => {}
        }
        let (calendar, rest) = match book.place(parts) {
            Ok(Some(found)) => found,
            Ok(None) => return gone(),
            Err(refusal) => return json(refusal),
        };
        let span = || {
            (
                moment(&query["startDateTime"]),
                moment(&query["endDateTime"]),
            )
        };
        if !rest.is_empty() && book.closed.contains(&calendar) {
            return json(refused(403, "ErrorAccessDenied"));
        }
        match rest {
            [] => json((200, book.calendar_json(&calendar))),
            ["calendarView"] => {
                let seen = book.between(span(), |_, event| event.calendar == calendar);
                json((200, book.page(&seen, request, page, &base)))
            }
            ["events"] => {
                let query: HashMap<String, String> = query.clone();
                if !query.contains_key("$filter") {
                    let seen = book.all_of(&calendar);
                    return json((200, book.page(&seen, request, page, &base)));
                }
                let filter = query["$filter"].replace("''", "\u{1}");
                let uid = filter
                    .strip_prefix("iCalUId eq '")
                    .and_then(|rest| rest.strip_suffix('\''))
                    .unwrap()
                    .replace('\u{1}', "'");
                let ids: Vec<&String> = book
                    .events
                    .iter()
                    .filter(|(id, event)| event.calendar == calendar && format!("FAKE-{id}") == uid)
                    .map(|(id, _)| id)
                    .collect();
                let seen: Vec<Seen> = ids.into_iter().filter_map(|id| book.find(id)).collect();
                json((200, book.page(&seen, request, page, &base)))
            }
            ["calendarView", "delta"] => json(book.delta(&calendar, path, request, page, &base)),
            ["events", id, rest @ ..] => {
                let Some(seen) = book.find(id) else {
                    return gone();
                };
                match rest {
                    [] => json((200, book.selected(&seen, query))),
                    ["instances"] => {
                        let seen = book.between(span(), |of, _| of == *id);
                        json((200, book.page(&seen, request, page, &base)))
                    }
                    ["attachments"] => json((200, files::list_json(&seen.files()))),
                    ["attachments", file, "$value"] => files::content(&seen.files(), file),
                    _ => gone(),
                }
            }
            _ => gone(),
        }
    }

    fn change_calendar(&mut self, method: &str, parts: &[&str], body: &Value) -> Answer {
        if parts == ["findMeetingTimes"] {
            // It needs a permission my-mail does not ask for.
            return refused(403, "ErrorAccessDenied");
        }
        let book = self.book.as_mut().unwrap();
        if let Some(answer) = book.write_calendar(method, parts, body) {
            return answer;
        }
        let (calendar, rest) = match book.place(parts) {
            Ok(Some(found)) => found,
            Ok(None) => return refused(404, "ErrorItemNotFound"),
            Err(refusal) => return refusal,
        };
        match (method, rest) {
            ("POST", ["getSchedule"]) => book.schedules(body),
            ("POST", ["events"]) => book.create(&calendar, body),
            ("PATCH", ["events", id]) => book.patch(id, body),
            ("DELETE", ["events", id]) => book.remove(id, ""),
            (_, ["events", id, "attachments", rest @ ..]) => {
                if book.find(id).is_none() {
                    return refused(404, "ErrorItemNotFound");
                }
                match (method, rest) {
                    ("POST", []) => self.take_file(id, body),
                    ("POST", ["createUploadSession"]) => self.open_upload(id, body),
                    ("DELETE", [file]) => {
                        let (_, day) = Book::split(id);
                        let files = book.files_of(id).unwrap();
                        let before = files.len();
                        files.retain(|known| file_id(&known.id, day) != *file);
                        if files.len() == before {
                            return refused(404, "ErrorItemNotFound");
                        }
                        (204, Value::Null)
                    }
                    _ => refused(405, "ErrorInvalidRequest"),
                }
            }
            ("POST", ["events", id, verb]) => book.act(id, verb, body),
            _ => refused(405, "ErrorInvalidRequest"),
        }
    }
}
