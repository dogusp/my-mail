//! A fake of Google's calendar and contacts on this computer, for the tests of this crate and of every crate
//! above it.
//!
//! Built only with the `test-endpoints` feature. It keeps calendars, events, people and groups and answers the
//! calls my-mail makes as Google's documentation describes them, so that a test goes through the real clients and
//! real connections. A call it does not know is refused with `501`, and [`FakeGoogle::fail`] makes any call go
//! wrong. It enforces what Google enforces: tokens, permissions, versions, ids used once, parameters that must
//! not stand together, fields that must be asked for.
//!
//! What only Google can say it does as the documentation suggests; a live run has to compare.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::missing_panics_doc,
    clippy::must_use_candidate,
    reason = "a tool of the tests: a wrong use of it has to end the test"
)]

use std::collections::BTreeMap;
use std::future::Future;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use bytes::Bytes;
use http_body_util::{BodyExt as _, Full};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{HeaderMap, Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use my_mail_auth::AccessToken;
pub use my_mail_gmail::fake::Fault;
use my_mail_gmail::{AccessTokens, TokenUnavailable};
use my_mail_ical::Window;
use serde_json::{Map, Value, json};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use url::Url;

use crate::calendar::Repeats;
use crate::client::ServiceConfig;

/// The account's address, which is the id of its own calendar.
pub const ADDRESS: &str = "ada@example.com";
const CALENDAR: &str = "calendar/v3";
const PEOPLE: &str = "v1";
const AUTH: &str = "https://www.googleapis.com/auth/";

/// A request the fake got.
#[derive(Debug, Clone, PartialEq)]
pub struct Asked {
    /// `METHOD path?query`, below the service's address.
    pub line: String,
    /// The body; `null` without one.
    pub body: Value,
    /// `If-Match`.
    pub version: String,
}

struct Kept {
    /// In the user's list; `None` when it is only shared with them.
    entry: Option<Value>,
    about: Value,
    events: BTreeMap<String, Value>,
    changed: BTreeMap<String, u64>,
}

struct State {
    base: String,
    now: u64,
    /// Sync tokens from before are too old.
    oldest: u64,
    token: String,
    /// The access tokens of the made-up Gmail's sign-in count, too.
    knows_gmail: bool,
    scopes: Vec<String>,
    calendars: BTreeMap<String, Kept>,
    settings: Vec<Value>,
    people: BTreeMap<String, Value>,
    people_changed: BTreeMap<String, u64>,
    /// People who are written but not in the lists yet.
    delayed: Vec<String>,
    delays: bool,
    groups: Vec<Value>,
    directory: Vec<Value>,
    page: usize,
    empty_pages: bool,
    faults: Vec<(String, usize, Fault)>,
    /// What is asked, and what happens to which event of which calendar then.
    meanwhile: Vec<(String, String, String, Value)>,
    asked: Vec<Asked>,
}

/// The fake. It ends when it is dropped.
pub struct FakeGoogle {
    state: Arc<Mutex<State>>,
    server: JoinHandle<()>,
}

impl Drop for FakeGoogle {
    fn drop(&mut self) {
        self.server.abort();
    }
}

/// The access tokens of the fake's account.
pub struct FakeTokens(Arc<Mutex<State>>);

impl AccessTokens for FakeTokens {
    fn access_token(&self) -> impl Future<Output = Result<AccessToken, TokenUnavailable>> + Send {
        let token = lock(&self.0).token.clone();
        std::future::ready(Ok(AccessToken::new(
            token,
            SystemTime::now() + Duration::from_hours(1),
        )))
    }

    fn reject(&self, _: &AccessToken) -> impl Future<Output = ()> + Send {
        std::future::ready(())
    }
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

fn owned(id: &str, name: &str, is_primary: bool) -> Kept {
    let mut entry = json!({
        "kind": "calendar#calendarListEntry", "id": id, "summary": name, "timeZone": "Europe/Berlin",
        "accessRole": "owner", "selected": true, "backgroundColor": "#9fe1e7", "foregroundColor": "#000000",
        "defaultReminders": [{"method": "popup", "minutes": 10}],
        "conferenceProperties": {"allowedConferenceSolutionTypes": ["hangoutsMeet"]},
    });
    if is_primary {
        entry["primary"] = json!(true);
    } else {
        entry["dataOwner"] = json!(ADDRESS);
    }
    Kept {
        entry: Some(entry),
        about: json!({"kind": "calendar#calendar", "id": id, "summary": name, "timeZone": "Europe/Berlin"}),
        events: BTreeMap::new(),
        changed: BTreeMap::new(),
    }
}

impl FakeGoogle {
    /// Starts one at a port of its own: the account's calendar without events, no people.
    pub async fn start() -> Self {
        let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
            .await
            .unwrap();
        let state = Arc::new(Mutex::new(State {
            base: format!("http://{}/", listener.local_addr().unwrap()),
            now: 100,
            oldest: 0,
            token: "made-up-access-1".to_owned(),
            knows_gmail: false,
            scopes: ["calendar", "contacts", "directory.readonly"]
                .map(str::to_owned)
                .to_vec(),
            calendars: BTreeMap::from([(ADDRESS.to_owned(), owned(ADDRESS, "Ada Example", true))]),
            settings: vec![
                json!({"id": "timezone", "value": "Europe/Berlin"}),
                json!({"id": "weekStart", "value": "1"}),
                json!({"id": "defaultEventLength", "value": "30"}),
            ],
            people: BTreeMap::new(),
            people_changed: BTreeMap::new(),
            delayed: Vec::new(),
            delays: false,
            groups: vec![
                json!({"resourceName": "contactGroups/myContacts", "name": "myContacts", "groupType": "SYSTEM_CONTACT_GROUP"}),
                json!({"resourceName": "contactGroups/starred", "name": "starred", "groupType": "SYSTEM_CONTACT_GROUP"}),
                json!({"resourceName": "contactGroups/friends", "name": "friends", "groupType": "SYSTEM_CONTACT_GROUP"}),
            ],
            directory: Vec::new(),
            page: 250,
            empty_pages: false,
            faults: Vec::new(),
            meanwhile: Vec::new(),
            asked: Vec::new(),
        }));
        let server = tokio::spawn(serve(listener, Arc::clone(&state)));
        Self { state, server }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    fn at(&self, path: &str) -> Url {
        format!("{}{path}/", self.state().base).parse().unwrap()
    }

    /// How its calendar is reached.
    pub fn calendar_config(&self) -> ServiceConfig {
        ServiceConfig::calendar().at(self.at(CALENDAR))
    }

    /// How its contacts are reached.
    pub fn contacts_config(&self) -> ServiceConfig {
        ServiceConfig::contacts().at(self.at(PEOPLE))
    }

    /// Where its calendar and its contacts are.
    pub fn addresses(&self) -> [Url; 2] {
        [self.at(CALENDAR), self.at(PEOPLE)]
    }

    /// Access tokens without a sign-in.
    pub fn tokens(&self) -> FakeTokens {
        FakeTokens(Arc::clone(&self.state))
    }

    /// Lets in whoever signed in at the made-up Gmail, which has the sign-in of both.
    pub fn know_gmail(&self) {
        self.state().knows_gmail = true;
    }

    /// The user granted only these permissions (whole addresses).
    pub fn grant(&self, scopes: &[&str]) {
        self.state().scopes = scopes
            .iter()
            .map(|scope| scope.trim_start_matches(AUTH).to_owned())
            .collect();
    }

    /// The next `times` requests whose `METHOD path?query` contains `what` go wrong.
    pub fn fail(&self, what: &str, times: usize, fault: Fault) {
        self.state().faults.push((what.to_owned(), times, fault));
    }

    /// Nothing goes wrong any more.
    pub fn mend(&self) {
        self.state().faults.clear();
    }

    /// Somebody else changes an event while the next request that contains `what` is on its way: before it is
    /// done, or not done when it is to go wrong.
    pub fn meanwhile(&self, what: &str, calendar: &str, id: &str, event: &Value) {
        let (what, calendar, id) = (what.to_owned(), calendar.to_owned(), id.to_owned());
        let event = event.clone();
        self.state().meanwhile.push((what, calendar, id, event));
    }

    /// Everything asked so far.
    pub fn asked(&self) -> Vec<Asked> {
        self.state().asked.clone()
    }

    /// The same, and forgets it.
    pub fn take_asked(&self) -> Vec<Asked> {
        std::mem::take(&mut self.state().asked)
    }

    /// At most so many entries on a page.
    pub fn pages_of(&self, entries: usize) {
        self.state().page = entries;
    }

    /// Every list begins with a page without entries: "the result … may be empty" with a next page.
    pub fn begin_with_empty_pages(&self) {
        self.state().empty_pages = true;
    }

    /// What was given as the place to go on from is too old from now on.
    pub fn expire_cursors(&self) {
        let mut state = self.state();
        state.now += 1;
        state.oldest = state.now;
    }

    /// Another calendar in the list, the user's own but for what `entry` says.
    pub fn add_calendar(&self, id: &str, name: &str, entry: &Value) {
        let mut kept = owned(id, name, false);
        merge(kept.entry.as_mut().unwrap(), entry);
        self.state().calendars.insert(id.to_owned(), kept);
    }

    /// Somebody shares a calendar; it is not in the list.
    pub fn share_calendar(&self, id: &str, name: &str) {
        let mut kept = owned(id, name, false);
        kept.entry = None;
        self.state().calendars.insert(id.to_owned(), kept);
    }

    /// The ids of all calendars.
    pub fn calendar_ids(&self) -> Vec<String> {
        self.state().calendars.keys().cloned().collect()
    }

    /// Somebody else puts an event into a calendar or changes it: `event` is merged into what is there.
    pub fn put_event(&self, calendar: &str, id: &str, event: &Value) {
        self.state()
            .write(calendar, id, |there| merge(there, event));
    }

    /// Somebody else takes a field of an event away.
    pub fn take_field(&self, calendar: &str, id: &str, field: &str) {
        self.state().write(calendar, id, |there| {
            there.as_object_mut().unwrap().remove(field);
        });
    }

    /// Somebody else deletes an event.
    pub fn delete_event(&self, calendar: &str, id: &str) {
        self.state().cancel(calendar, id);
    }

    /// An event as it is kept, cancelled ones too.
    pub fn event(&self, calendar: &str, id: &str) -> Option<Value> {
        self.state().calendars[calendar].events.get(id).cloned()
    }

    /// The ids of the events of a calendar that are not cancelled.
    pub fn event_ids(&self, calendar: &str) -> Vec<String> {
        let state = self.state();
        let events = state.calendars[calendar].events.iter();
        events
            .filter(|(_, event)| event["status"] != "cancelled")
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// Changes what the calendar itself says (`workingHours`).
    pub fn describe_calendar(&self, calendar: &str, about: &Value) {
        merge(
            &mut self.state().calendars.get_mut(calendar).unwrap().about,
            about,
        );
    }

    /// Somebody else puts a contact there or changes it: whole fields.
    pub fn put_person(&self, id: &str, person: &Value) {
        self.state().write_person(id, |there| {
            for (name, value) in person.as_object().unwrap() {
                there[name] = value.clone();
            }
        });
    }

    /// Somebody else deletes a contact.
    pub fn delete_person(&self, id: &str) {
        self.state().drop_person(id);
    }

    /// A contact as it is kept.
    pub fn person(&self, id: &str) -> Option<Value> {
        self.state().people.get(id).cloned()
    }

    /// How many contacts there are.
    pub fn count_people(&self) -> usize {
        self.state().people.len()
    }

    /// Contacts made from now on are not in the lists until [`FakeGoogle::show_delayed`].
    pub fn delay_new_people(&self) {
        self.state().delays = true;
    }

    /// The end of the "propagation delay".
    pub fn show_delayed(&self) {
        let mut state = self.state();
        state.delays = false;
        state.delayed.clear();
    }

    /// Somebody in the organisation's directory.
    pub fn add_to_directory(&self, person: &Value) {
        self.state().directory.push(person.clone());
    }
}

/// Objects are merged, anything else replaced, and `null` takes away: how Google patches.
fn merge(there: &mut Value, change: &Value) {
    let (Value::Object(object), Value::Object(change)) = (&mut *there, change) else {
        *there = change.clone();
        return;
    };
    for (name, value) in change {
        if value.is_null() {
            object.remove(name);
        } else {
            merge(object.entry(name.clone()).or_insert(Value::Null), value);
        }
    }
}

struct Reply {
    status: u16,
    retry_after: Option<u64>,
    body: String,
}

impl Reply {
    fn json(value: &Value) -> Self {
        Self {
            status: 200,
            retry_after: None,
            body: value.to_string(),
        }
    }

    fn refused(status: u16, reason: &str) -> Self {
        Self::said(status, reason, &format!("made-up message: {reason}"))
    }

    fn said(status: u16, reason: &str, message: &str) -> Self {
        let error = json!({"error": {
            "code": status, "message": message,
            "errors": [{"domain": "global", "reason": reason, "message": message}],
        }});
        Self {
            status,
            ..Self::json(&error)
        }
    }

    /// As the newer services say it.
    fn status(status: u16, name: &str, reason: Option<&str>) -> Self {
        let mut error = json!({"code": status, "message": "made-up message", "status": name});
        if let Some(reason) = reason {
            error["details"] = json!([{
                "@type": "type.googleapis.com/google.rpc.ErrorInfo", "reason": reason, "domain": "googleapis.com",
            }]);
        }
        Self {
            status,
            ..Self::json(&json!({"error": error}))
        }
    }

    fn not_found() -> Self {
        Self::refused(404, "notFound")
    }

    fn done() -> Self {
        Self {
            status: 204,
            retry_after: None,
            body: String::new(),
        }
    }
}

struct Ask {
    method: Method,
    path: Vec<String>,
    query: Vec<(String, String)>,
    headers: HeaderMap,
    body: Value,
}

impl Ask {
    fn first(&self, name: &str) -> Option<&str> {
        self.all(name).next()
    }

    fn all(&self, name: &str) -> impl Iterator<Item = &str> {
        self.query
            .iter()
            .filter(move |(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn header(&self, name: &str) -> &str {
        self.headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
    }

    fn line(&self) -> String {
        let query: Vec<String> = self
            .query
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect();
        let skipped = if self.path[0] == PEOPLE { 1 } else { 2 };
        let path = self.path[skipped..].join("/");
        let mark = if query.is_empty() { "" } else { "?" };
        format!("{} {path}{mark}{}", self.method, query.join("&"))
    }
}

async fn serve(listener: TcpListener, state: Arc<Mutex<State>>) {
    while let Ok((stream, _)) = listener.accept().await {
        let state = Arc::clone(&state);
        tokio::spawn(async move {
            let service = service_fn(move |request: Request<hyper::body::Incoming>| {
                let state = Arc::clone(&state);
                async move { answer(&state, request).await }
            });
            // A lost answer ends the connection with an error: that is what it is for.
            let _ = http1::Builder::new()
                .serve_connection(TokioIo::new(stream), service)
                .await;
        });
    }
}

fn percent_decoded(segment: &str) -> String {
    let pair = format!("x={}", segment.replace('+', "%2B"));
    let decoded = url::form_urlencoded::parse(pair.as_bytes()).next();
    decoded
        .map(|(_, value)| value.into_owned())
        .unwrap_or_default()
}

async fn answer(
    state: &Arc<Mutex<State>>,
    request: Request<hyper::body::Incoming>,
) -> Result<Response<Full<Bytes>>, io::Error> {
    let lost = || io::Error::other("the fake loses the connection");
    let (head, body) = request.into_parts();
    let url = Url::parse("http://fake/")
        .and_then(|base| base.join(&head.uri.to_string()))
        .map_err(io::Error::other)?;
    let body = body.collect().await.map_err(|_| lost())?.to_bytes();
    let ask = Ask {
        method: head.method,
        path: url.path_segments().unwrap().map(percent_decoded).collect(),
        query: url.query_pairs().into_owned().collect(),
        headers: head.headers,
        body: serde_json::from_slice(&body).unwrap_or_default(),
    };
    let fault = lock(state).noted(&ask);
    let reply = match fault {
        None => lock(state).handle(&ask),
        Some(Fault::LostRequest) => return Err(lost()),
        Some(Fault::LostAnswer | Fault::LeftOut) => {
            let _ = lock(state).handle(&ask);
            return Err(lost());
        }
        Some(Fault::Late(wait)) => {
            let state = Arc::clone(state);
            tokio::spawn(async move {
                tokio::time::sleep(wait).await;
                let _ = lock(&state).handle(&ask);
            });
            return Err(lost());
        }
        Some(Fault::Slow(wait)) => {
            let reply = lock(state).handle(&ask);
            tokio::time::sleep(wait).await;
            reply
        }
        // It is done, and what comes back is this.
        Some(Fault::Body(body)) => {
            let _ = lock(state).handle(&ask);
            Reply {
                status: 200,
                retry_after: None,
                body,
            }
        }
        Some(Fault::Answer {
            status,
            reason,
            message,
            retry_after,
        }) => Reply {
            retry_after,
            ..Reply::said(status, reason, &message)
        },
    };
    let mut response = Response::builder()
        .status(StatusCode::from_u16(reply.status).unwrap())
        .header("content-type", "application/json; charset=UTF-8");
    if let Some(seconds) = reply.retry_after {
        response = response.header("retry-after", seconds);
    }
    Ok(response.body(Full::new(Bytes::from(reply.body))).unwrap())
}

/// The permissions of which one is enough, by the reference of each method.
fn needed(ask: &Ask, path: &[&str]) -> &'static [&'static str] {
    let reads = ask.method == Method::GET;
    match path {
        ["users", "me", "calendarList", ..] if reads => &[
            "calendar.calendarlist.readonly",
            "calendar.calendarlist",
            "calendar",
        ],
        ["users", "me", "calendarList", ..] => &["calendar.calendarlist", "calendar"],
        ["users", "me", "settings"] => &["calendar.settings.readonly", "calendar"],
        ["freeBusy"] => &["calendar.freebusy", "calendar"],
        ["calendars", _, "events", ..] => &["calendar.events", "calendar"],
        ["calendars", _] if reads => &[
            "calendar.calendars.readonly",
            "calendar.calendars",
            "calendar",
        ],
        ["calendars", ..] => &["calendar.calendars", "calendar"],
        ["people:searchDirectoryPeople"] => &["directory.readonly"],
        _ => &["contacts"],
    }
}

fn number(text: Option<&str>, prefix: &str) -> Option<u64> {
    text?.strip_prefix(prefix)?.parse().ok()
}

fn strings(value: &Value) -> Vec<String> {
    let list = value.as_array().into_iter().flatten();
    list.filter_map(|text| text.as_str().map(str::to_owned))
        .collect()
}

fn moment(value: &Value) -> Option<jiff::Timestamp> {
    crate::text::moment(value["dateTime"].as_str()?)
}

/// When an event begins and ends: whole days as in Berlin.
fn span(event: &Value) -> Option<(jiff::Timestamp, jiff::Timestamp)> {
    let zone = jiff::tz::TimeZone::get("Europe/Berlin").unwrap();
    let at = |value: &Value| {
        let day = |day: &str| {
            let clock = day
                .parse::<jiff::civil::Date>()
                .ok()?
                .to_datetime(jiff::civil::Time::midnight());
            zone.to_timestamp(clock).ok()
        };
        moment(value).or_else(|| day(value["date"].as_str()?))
    };
    Some((at(&event["start"])?, at(&event["end"])?))
}

impl State {
    fn noted(&mut self, ask: &Ask) -> Option<Fault> {
        let line = ask.line();
        self.asked.push(Asked {
            line: line.clone(),
            body: ask.body.clone(),
            version: ask.header("if-match").to_owned(),
        });
        let all = std::mem::take(&mut self.meanwhile);
        let (now, later) = all.into_iter().partition(|(what, ..)| line.contains(what));
        self.meanwhile = later;
        let now: Vec<(String, String, String, Value)> = now;
        for (_, calendar, id, event) in now {
            self.write(&calendar, &id, |there| merge(there, &event));
        }
        let mut faults = self.faults.iter_mut();
        let (_, times, fault) =
            faults.find(|(what, times, _)| *times > 0 && line.contains(what.as_str()))?;
        *times -= 1;
        Some(fault.clone())
    }

    fn handle(&mut self, ask: &Ask) -> Reply {
        let token = ask.header("authorization").strip_prefix("Bearer ");
        let is_known = |token: &str| {
            token == self.token || self.knows_gmail && token.starts_with("made-up-access-")
        };
        if !token.is_some_and(is_known) {
            return Reply::refused(401, "authError");
        }
        let path: Vec<&str> = ask.path.iter().map(String::as_str).collect();
        let (is_calendar, path) = match path.as_slice() {
            ["calendar", "v3", rest @ ..] => (true, rest),
            ["v1", rest @ ..] => (false, rest),
            _ => return Reply::refused(501, "unknown"),
        };
        if !needed(ask, path)
            .iter()
            .any(|scope| self.scopes.iter().any(|granted| granted == scope))
        {
            return Reply::refused(403, "insufficientPermissions");
        }
        if is_calendar {
            self.calendar(ask, path)
        } else {
            self.contacts(ask, path)
        }
    }

    /// One page of a list, with what only the last page says.
    fn paged(&self, ask: &Ask, name: &str, items: &[Value], first: &Value, last: &Value) -> Reply {
        let most = ["maxResults", "pageSize"]
            .iter()
            .find_map(|size| ask.first(size)?.parse().ok());
        let size = self.page.min(most.unwrap_or(100));
        let token = ask.first("pageToken");
        let mut answer = first.clone();
        if token.is_none() && self.empty_pages {
            answer["nextPageToken"] = json!("page-0");
            return Reply::json(&answer);
        }
        let at = match (token, number(token, "page-")) {
            (None, _) => 0,
            (Some(_), Some(at)) => usize::try_from(at).unwrap(),
            (Some(_), None) => return Reply::refused(400, "invalid"),
        };
        let end = items.len().min(at + size);
        if at < end {
            answer[name] = json!(items[at..end]);
        }
        if end < items.len() {
            answer["nextPageToken"] = json!(format!("page-{end}"));
        } else {
            merge(&mut answer, last);
        }
        Reply::json(&answer)
    }

    // The calendar.

    fn write(&mut self, calendar: &str, id: &str, change: impl FnOnce(&mut Value)) -> Value {
        self.now += 1;
        let now = self.now;
        let kept = self.calendars.get_mut(calendar).unwrap();
        let event = kept.events.entry(id.to_owned()).or_insert_with(|| {
            json!({
                "kind": "calendar#event", "id": id, "status": "confirmed", "iCalUID": format!("{id}@google.com"),
                "organizer": {"email": calendar, "self": true}, "created": "2026-12-01T09:00:00.000Z",
                "reminders": {"useDefault": true}, "eventType": "default",
                "htmlLink": "https://www.google.com/calendar/event?eid=made-up",
            })
        });
        change(event);
        event["etag"] = json!(format!("\"{now}\""));
        event["updated"] = json!("2026-12-01T09:00:00.000Z");
        event["sequence"] = json!(now);
        kept.changed.insert(id.to_owned(), now);
        event.clone()
    }

    /// With a series go its meetings that have something of their own.
    fn cancel(&mut self, calendar: &str, id: &str) {
        let all = self.calendars[calendar].events.iter();
        let own = all
            .filter(|(_, event)| event["recurringEventId"] == id && event["status"] != "cancelled");
        let own: Vec<String> = own.map(|(own, _)| own.clone()).collect();
        for own in own {
            self.cancel(calendar, &own);
        }
        self.write(calendar, id, |event| {
            let kept = ["id", "recurringEventId", "originalStartTime", "iCalUID"];
            event
                .as_object_mut()
                .unwrap()
                .retain(|name, _| kept.contains(&name.as_str()));
            event["status"] = json!("cancelled");
        });
    }

    /// The meetings of a series between two moments, those with something of their own as they are.
    fn instances(
        &self,
        calendar: &str,
        series: &Value,
        from: jiff::Timestamp,
        until: jiff::Timestamp,
    ) -> Vec<Value> {
        let kept = &self.calendars[calendar];
        let id = series["id"].as_str().unwrap();
        let read = |name: &str| crate::calendar::read_time(&series[name], "Europe/Berlin").unwrap();
        let (start, end) = (read("start"), read("end"));
        let repeats = Repeats::read(series.get("recurrence")).unwrap();
        let counted = repeats.series(&start, &end).unwrap();
        let (from_at, to_at) = span(series).unwrap();
        let zone = jiff::tz::TimeZone::get("Europe/Berlin").unwrap();
        let window = Window {
            from,
            until,
            zone,
            most: 1_000,
        };
        let instances = counted.expand(&window).instances;
        instances
            .into_iter()
            .map(|instance| {
                let clock = crate::calendar::write_time(&instance.start);
                let begins = span(&json!({"start": clock, "end": clock})).map_or_else(
                    || {
                        let zone =
                            jiff::tz::TimeZone::get(clock["timeZone"].as_str().unwrap()).unwrap();
                        let at = clock["dateTime"].as_str().unwrap();
                        zone.to_timestamp(at.parse().unwrap()).unwrap()
                    },
                    |(start, _)| start,
                );
                let name = format!("{id}_{}", begins.strftime("%Y%m%dT%H%M%SZ"));
                if let Some(own) = kept.events.get(&name) {
                    return own.clone();
                }
                let mut event = series.clone();
                event.as_object_mut().unwrap().remove("recurrence");
                event["id"] = json!(name);
                event["recurringEventId"] = json!(id);
                if clock["date"].is_string() {
                    event["start"] = clock.clone();
                    let days =
                        jiff::civil::Date::strptime("%Y-%m-%d", clock["date"].as_str().unwrap())
                            .unwrap();
                    let length = to_at.duration_since(from_at).as_hours() / 24;
                    let length = jiff::Span::new().days(length);
                    event["end"] = json!({"date": days.checked_add(length).unwrap().to_string()});
                } else {
                    let ends = begins + to_at.duration_since(from_at);
                    event["start"] =
                        json!({"dateTime": begins.to_string(), "timeZone": clock["timeZone"]});
                    event["end"] =
                        json!({"dateTime": ends.to_string(), "timeZone": clock["timeZone"]});
                }
                event["originalStartTime"] = event["start"].clone();
                event
            })
            .collect()
    }

    fn found(&self, calendar: &str, id: &str) -> Option<Value> {
        let kept = self.calendars.get(calendar)?;
        if let Some(event) = kept.events.get(id) {
            return Some(event.clone());
        }
        let (series, _) = id.rsplit_once('_')?;
        let series = kept.events.get(series)?;
        series.get("recurrence")?;
        let all = self.instances(
            calendar,
            series,
            jiff::Timestamp::UNIX_EPOCH,
            "2035-01-01T00:00:00Z".parse().unwrap(),
        );
        all.into_iter().find(|event| event["id"] == id)
    }

    fn calendar(&mut self, ask: &Ask, path: &[&str]) -> Reply {
        // "primary" is the account's own.
        let own = |id: &str| {
            if id == "primary" {
                ADDRESS.to_owned()
            } else {
                id.to_owned()
            }
        };
        match (ask.method.as_str(), path) {
            ("GET", ["users", "me", "calendarList"]) => {
                let entries: Vec<Value> = self
                    .calendars
                    .values()
                    .filter_map(|kept| kept.entry.clone())
                    .collect();
                self.paged(
                    ask,
                    "items",
                    &entries,
                    &json!({}),
                    &json!({"nextSyncToken": "list"}),
                )
            }
            ("GET", ["users", "me", "settings"]) => self.paged(
                ask,
                "items",
                &self.settings,
                &json!({}),
                &json!({"nextSyncToken": "settings"}),
            ),
            ("POST", ["users", "me", "calendarList"]) => {
                let id = own(ask.body["id"].as_str().unwrap_or_default());
                let Some(kept) = self.calendars.get_mut(&id) else {
                    return Reply::not_found();
                };
                if kept.entry.is_none() {
                    let mut entry = kept.about.clone();
                    entry["accessRole"] = json!("reader");
                    kept.entry = Some(entry);
                }
                Reply::json(kept.entry.as_ref().unwrap())
            }
            (method, ["users", "me", "calendarList", id]) => {
                let Some(kept) = self
                    .calendars
                    .get_mut(&own(id))
                    .filter(|kept| kept.entry.is_some())
                else {
                    return Reply::not_found();
                };
                match method {
                    "DELETE" => {
                        kept.entry = None;
                        return Reply::done();
                    }
                    "PATCH" => {
                        let has_colour = ask.body.get("backgroundColor").is_some();
                        if has_colour && ask.first("colorRgbFormat") != Some("true") {
                            return Reply::refused(400, "invalid");
                        }
                        merge(kept.entry.as_mut().unwrap(), &ask.body);
                    }
                    _ => {}
                }
                Reply::json(kept.entry.as_ref().unwrap())
            }
            ("POST", ["calendars"]) => {
                self.now += 1;
                let id = format!("made{}@group.calendar.example.com", self.now);
                let name = ask.body["summary"].as_str().unwrap_or_default();
                let mut kept = owned(&id, name, false);
                merge(&mut kept.about, &ask.body);
                let about = kept.about.clone();
                self.calendars.insert(id, kept);
                Reply::json(&about)
            }
            (method, ["calendars", id]) => {
                let id = own(id);
                let Some(kept) = self.calendars.get_mut(&id) else {
                    return Reply::not_found();
                };
                if method == "DELETE" {
                    self.calendars.remove(&id);
                    return Reply::done();
                }
                if method == "PATCH" {
                    merge(&mut kept.about, &ask.body);
                    merge(kept.entry.as_mut().unwrap(), &ask.body);
                }
                Reply::json(&kept.about)
            }
            ("POST", ["freeBusy"]) => self.free_busy(ask),
            (_, ["calendars", id, "events", rest @ ..]) => {
                let id = own(id);
                if !self.calendars.contains_key(&id) {
                    return Reply::not_found();
                }
                self.events(ask, &id, rest)
            }
            _ => Reply::refused(501, "unknown"),
        }
    }

    fn free_busy(&self, ask: &Ask) -> Reply {
        let time = |name: &str| crate::text::moment(ask.body[name].as_str().unwrap()).unwrap();
        let (from, until) = (time("timeMin"), time("timeMax"));
        let mut answer = json!({"calendars": {}});
        let items = ask.body["items"].as_array().unwrap();
        if items.len() > 50 {
            return Reply::refused(400, "tooManyCalendarsRequested");
        }
        for item in items {
            let id = item["id"].as_str().unwrap();
            answer["calendars"][id] = if self.calendars.contains_key(id) {
                let events = self.in_span(id, from, until);
                let busy = events
                    .iter()
                    .filter(|event| event["transparency"] != "transparent");
                let busy: Vec<Value> = busy
                    .filter_map(span)
                    .map(|(start, end)| json!({"start": start.to_string(), "end": end.to_string()}))
                    .collect();
                json!({"busy": busy})
            } else {
                json!({"errors": [{"domain": "global", "reason": "notFound"}], "busy": []})
            };
        }
        Reply::json(&answer)
    }

    fn in_span(&self, calendar: &str, from: jiff::Timestamp, until: jiff::Timestamp) -> Vec<Value> {
        let mut found = Vec::new();
        for event in self.calendars[calendar].events.values() {
            if event["status"] == "cancelled" || event.get("recurringEventId").is_some() {
                continue;
            }
            if event.get("recurrence").is_some() {
                found.extend(self.instances(calendar, event, from, until));
            } else {
                found.push(event.clone());
            }
        }
        // One that was moved into the span, or out of it.
        let all = self.calendars[calendar].events.values();
        for own in all.filter(|event| event.get("recurringEventId").is_some()) {
            if !found.iter().any(|event| event["id"] == own["id"]) {
                found.push(own.clone());
            }
        }
        found.retain(|event| {
            // What has no time that can be read is there all the same.
            event["status"] != "cancelled"
                && span(event).is_none_or(|(start, end)| end > from && start < until)
        });
        found.sort_by_key(|event| span(event).map(|(start, _)| start));
        found
    }

    fn list_events(&self, ask: &Ask, calendar: &str) -> Reply {
        let sync = ask.first("syncToken");
        let barred = [
            "iCalUID",
            "orderBy",
            "q",
            "timeMin",
            "timeMax",
            "updatedMin",
        ];
        if sync.is_some() && barred.iter().any(|name| ask.first(name).is_some()) {
            return Reply::refused(400, "invalid");
        }
        let time = |name: &str| ask.first(name).map(|at| crate::text::moment(at).unwrap());
        let from = time("timeMin").unwrap_or(jiff::Timestamp::MIN);
        let until = time("timeMax").unwrap_or(jiff::Timestamp::MAX);
        let kept = &self.calendars[calendar];
        let first = json!({
            "kind": "calendar#events", "timeZone": kept.about["timeZone"], "summary": kept.about["summary"],
            "defaultReminders": [{"method": "popup", "minutes": 10}],
        });
        if ask.first("singleEvents") == Some("true") {
            let words = ask.first("q").unwrap_or_default().to_lowercase();
            let mut found = self.in_span(calendar, from, until);
            found.retain(|event| event.to_string().to_lowercase().contains(&words));
            return self.paged(ask, "items", &found, &first, &json!({}));
        }
        let since = match (sync, number(sync, "sync-")) {
            (None, _) => None,
            (Some(_), Some(since)) if since >= self.oldest => Some(since),
            (Some(_), Some(_)) => return Reply::refused(410, "fullSyncRequired"),
            (Some(_), None) => return Reply::refused(400, "invalid"),
        };
        let uid = ask.first("iCalUID");
        let items: Vec<Value> = kept
            .events
            .iter()
            .filter(|(id, event)| {
                let is_called_off = event["status"] == "cancelled" && event.get("recurringEventId").is_none();
                let is_over = event.get("recurrence").is_none()
                    && span(event).is_some_and(|(_, end)| end <= from);
                since.map_or(!is_called_off && !is_over, |since| kept.changed[*id] > since)
                    && uid.is_none_or(|uid| event["iCalUID"] == uid)
            })
            .map(|(_, event)| {
                let mut event = event.clone();
                if event["status"] == "cancelled" && event.get("recurringEventId").is_none() {
                    event = json!({"id": event["id"], "status": "cancelled", "etag": event["etag"], "kind": "calendar#event"});
                }
                event
            })
            .collect();
        let last = if uid.is_some() {
            json!({})
        } else {
            json!({"nextSyncToken": format!("sync-{}", self.now)})
        };
        self.paged(ask, "items", &items, &first, &last)
    }

    fn events(&mut self, ask: &Ask, calendar: &str, path: &[&str]) -> Reply {
        match (ask.method.as_str(), path) {
            ("GET", []) => self.list_events(ask, calendar),
            ("POST", []) => self.insert(ask, calendar),
            ("POST", [id, "move"]) => {
                let to = ask.first("destination").unwrap_or_default().to_owned();
                let Some(event) = self
                    .found(calendar, id)
                    .filter(|event| event["status"] != "cancelled")
                else {
                    return Reply::not_found();
                };
                if !self.calendars.contains_key(&to) {
                    return Reply::not_found();
                }
                if event["eventType"] != "default" || event.get("recurringEventId").is_some() {
                    return Reply::refused(400, "cannotChangeOrganizer");
                }
                let mut moved = event;
                moved["organizer"] = json!({"email": to, "self": true});
                self.cancel(calendar, id);
                Reply::json(&self.write(&to, id, |there| *there = moved))
            }
            (method, [id]) => {
                let Some(event) = self.found(calendar, id) else {
                    return Reply::not_found();
                };
                if method == "GET" {
                    return Reply::json(&event);
                }
                if event["status"] == "cancelled" {
                    return Reply::refused(410, "deleted");
                }
                let version = ask.header("if-match");
                if !version.is_empty() && event["etag"] != version {
                    return Reply::refused(412, "conditionNotMet");
                }
                if method == "DELETE" {
                    if event.get("recurringEventId").is_some() {
                        self.write(calendar, id, |there| *there = event);
                    }
                    self.cancel(calendar, id);
                    return Reply::done();
                }
                self.patch(ask, calendar, id, &event)
            }
            _ => Reply::refused(501, "unknown"),
        }
    }

    fn insert(&mut self, ask: &Ask, calendar: &str) -> Reply {
        let id = ask.body["id"].as_str().unwrap_or_default().to_owned();
        let is_usable = (5..=1_024).contains(&id.len())
            && id
                .bytes()
                .all(|sign| matches!(sign, b'0'..=b'9' | b'a'..=b'v'));
        if !is_usable || span_of_new(&ask.body).is_none() {
            return Reply::refused(400, "invalid");
        }
        if self.calendars[calendar].events.contains_key(&id) {
            return Reply::refused(409, "duplicate");
        }
        let mut event = ask.body.clone();
        if let Some(people) = event.get_mut("attendees").and_then(Value::as_array_mut) {
            for person in people {
                answered(person, calendar);
            }
        }
        conference(&mut event);
        Reply::json(&self.write(calendar, &id, |there| {
            merge(there, &event);
            with_offsets(there);
        }))
    }

    fn patch(&mut self, ask: &Ask, calendar: &str, id: &str, event: &Value) -> Reply {
        let mut change = ask.body.clone();
        let object = change.as_object_mut().unwrap();
        let is_answer = object.remove("attendeesOmitted") == Some(json!(true));
        if is_answer {
            let sent = object.remove("attendees").unwrap_or_default();
            let mut people = event["attendees"].as_array().cloned().unwrap_or_default();
            for sent in sent.as_array().unwrap() {
                for person in people
                    .iter_mut()
                    .filter(|person| person["email"] == sent["email"])
                {
                    *person = sent.clone();
                }
            }
            object.insert("attendees".to_owned(), json!(people));
        } else if let Some(people) = object.get_mut("attendees").and_then(Value::as_array_mut) {
            for person in people {
                answered(person, calendar);
            }
        }
        let is_own = event["organizer"]["self"] == true;
        let is_private = |name: &String| {
            matches!(
                name.as_str(),
                "reminders" | "transparency" | "visibility" | "colorId"
            )
        };
        let may = is_own || is_answer || event["guestsCanModify"] == true;
        if !may && !ask.body.as_object().unwrap().keys().all(is_private) {
            return Reply::refused(403, "forbiddenForNonOrganizer");
        }
        conference(&mut change);
        let mut now = self.write(calendar, id, |there| {
            *there = event.clone();
            merge(there, &change);
            with_offsets(there);
        });
        if is_answer {
            // iCalendar's own number is the organiser's: whoever answers makes no other version of the meeting.
            now["sequence"] = event["sequence"].clone();
            let events = &mut self.calendars.get_mut(calendar).unwrap().events;
            events.insert(id.to_owned(), now.clone());
        }
        Reply::json(&now)
    }

    // Contacts.

    fn write_person(&mut self, id: &str, change: impl FnOnce(&mut Value)) -> Value {
        self.now += 1;
        let now = self.now;
        let person = self.people.entry(id.to_owned()).or_insert_with(|| {
            json!({
                "resourceName": id,
                "memberships": [{"contactGroupMembership": {"contactGroupResourceName": "contactGroups/myContacts"}}],
            })
        });
        change(person);
        person["etag"] = json!(format!("%whole-{now}"));
        person["metadata"]["objectType"] = json!("PERSON");
        person["metadata"]["sources"] = json!([
            {"type": "CONTACT", "id": id.trim_start_matches("people/c"), "etag": format!("#{now}"), "updateTime": "2026-12-01T09:00:00.123456Z"},
        ]);
        self.people_changed.insert(id.to_owned(), now);
        person.clone()
    }

    fn drop_person(&mut self, id: &str) {
        self.now += 1;
        self.people.remove(id).unwrap();
        self.people_changed.insert(id.to_owned(), self.now);
    }

    fn contacts(&mut self, ask: &Ask, path: &[&str]) -> Reply {
        let unknown = || Reply::status(404, "NOT_FOUND", None);
        match (ask.method.as_str(), path) {
            ("GET", ["people", "me", "connections"]) => self.connections(ask),
            ("GET", ["people", id]) => match (
                self.people.get(&format!("people/{id}")),
                ask.first("personFields"),
            ) {
                (_, None) => Reply::status(400, "INVALID_ARGUMENT", None),
                (Some(person), Some(fields)) => Reply::json(&only(person, fields)),
                (None, _) => unknown(),
            },
            ("GET", ["people:searchDirectoryPeople"]) => {
                if ask.first("readMask").is_none() || ask.first("sources").is_none() {
                    return Reply::status(400, "INVALID_ARGUMENT", None);
                }
                let words = ask.first("query").unwrap_or_default().to_lowercase();
                let people: Vec<Value> = self
                    .directory
                    .iter()
                    .filter(|person| person.to_string().to_lowercase().contains(&words))
                    .cloned()
                    .collect();
                self.paged(ask, "people", &people, &json!({}), &json!({}))
            }
            ("POST", ["people:createContact"]) => {
                self.now += 1;
                let id = format!("people/c{}", self.now);
                if self.delays {
                    self.delayed.push(id.clone());
                }
                let person = self.write_person(&id, |there| merge(there, &ask.body));
                Reply::json(&only(
                    &person,
                    ask.first("personFields").unwrap_or_default(),
                ))
            }
            ("PATCH", ["people", last]) => {
                let id = format!("people/{}", last.trim_end_matches(":updateContact"));
                self.update_person(ask, &id)
            }
            ("DELETE", ["people", last]) => {
                let id = format!("people/{}", last.trim_end_matches(":deleteContact"));
                if !self.people.contains_key(&id) {
                    return unknown();
                }
                self.drop_person(&id);
                Reply::json(&json!({}))
            }
            (_, ["contactGroups", rest @ ..]) => self.groups(ask, rest),
            _ => Reply::refused(501, "unknown"),
        }
    }

    fn connections(&self, ask: &Ask) -> Reply {
        let Some(fields) = ask.first("personFields") else {
            return Reply::status(400, "INVALID_ARGUMENT", None);
        };
        let sync = ask.first("syncToken");
        let since = match (sync, number(sync, "sync-")) {
            (None, _) => None,
            (Some(_), Some(since)) if since >= self.oldest => Some(since),
            _ => return Reply::status(400, "FAILED_PRECONDITION", Some("EXPIRED_SYNC_TOKEN")),
        };
        let items: Vec<Value> = self
            .people_changed
            .iter()
            .filter(|(id, at)| {
                !self.delayed.contains(id)
                    && since.map_or(self.people.contains_key(*id), |since| **at > since)
            })
            .map(|(id, _)| {
                self.people.get(id).map_or_else(
                    || json!({"resourceName": id, "etag": "%gone", "metadata": {"deleted": true, "objectType": "PERSON"}}),
                    |person| only(person, fields),
                )
            })
            .collect();
        let last = if ask.first("requestSyncToken") == Some("true") {
            json!({"nextSyncToken": format!("sync-{}", self.now)})
        } else {
            json!({})
        };
        self.paged(ask, "connections", &items, &json!({}), &last)
    }

    fn update_person(&mut self, ask: &Ask, id: &str) -> Reply {
        let Some(person) = self.people.get(id) else {
            return Reply::status(404, "NOT_FOUND", None);
        };
        let sent = &ask.body["metadata"]["sources"][0]["etag"];
        if sent.is_null() {
            return Reply::status(400, "INVALID_ARGUMENT", None);
        }
        if *sent != person["metadata"]["sources"][0]["etag"] {
            return Reply::refused(400, "failedPrecondition");
        }
        let mask = ask
            .first("updatePersonFields")
            .unwrap_or_default()
            .to_owned();
        let singletons = ["names", "biographies", "birthdays", "genders"];
        let too_many = |field: &str| {
            singletons.contains(&field)
                && ask.body[field].as_array().is_some_and(|all| all.len() > 1)
        };
        if mask.is_empty() || mask.split(',').any(too_many) {
            return Reply::status(400, "INVALID_ARGUMENT", None);
        }
        let person = self.write_person(id, |there| {
            for field in mask.split(',') {
                match ask.body.get(field) {
                    Some(value) => there[field] = value.clone(),
                    None => {
                        there.as_object_mut().unwrap().remove(field);
                    }
                }
            }
        });
        Reply::json(&only(
            &person,
            ask.first("personFields").unwrap_or_default(),
        ))
    }

    fn is_in(person: &Value, group: &str) -> bool {
        let groups = person["memberships"].as_array().into_iter().flatten();
        groups
            .into_iter()
            .any(|one| one["contactGroupMembership"]["contactGroupResourceName"] == group)
    }

    fn groups(&mut self, ask: &Ask, path: &[&str]) -> Reply {
        let counted = |state: &Self, group: &Value| {
            let id = group["resourceName"].as_str().unwrap();
            let count = state
                .people
                .values()
                .filter(|person| Self::is_in(person, id))
                .count();
            let mut group = group.clone();
            if count > 0 {
                group["memberCount"] = json!(count);
            }
            group
        };
        let at = |state: &Self, id: &str| {
            let id = format!("contactGroups/{id}");
            state
                .groups
                .iter()
                .position(|group| group["resourceName"] == id)
        };
        let name = ask.body["contactGroup"]["name"].clone();
        let is_taken = |state: &Self, but: Option<usize>| {
            let mut groups = state.groups.iter().enumerate();
            groups.any(|(at, group)| Some(at) != but && group["name"] == name)
        };
        let unknown = || Reply::status(404, "NOT_FOUND", None);
        match (ask.method.as_str(), path) {
            ("GET", []) => {
                let groups: Vec<Value> = self
                    .groups
                    .iter()
                    .map(|group| counted(self, group))
                    .collect();
                self.paged(ask, "contactGroups", &groups, &json!({}), &json!({}))
            }
            ("POST", []) => {
                if is_taken(self, None) {
                    return Reply::status(409, "ALREADY_EXISTS", None);
                }
                self.now += 1;
                let group = json!({
                    "resourceName": format!("contactGroups/{:x}", self.now), "etag": self.now.to_string(),
                    "groupType": "USER_CONTACT_GROUP", "name": name, "formattedName": name,
                });
                self.groups.push(group.clone());
                Reply::json(&group)
            }
            ("GET", [id]) => {
                let Some(at) = at(self, id) else {
                    return unknown();
                };
                let mut group = counted(self, &self.groups[at]);
                self.name_members(ask, &format!("contactGroups/{id}"), &mut group);
                Reply::json(&group)
            }
            ("PUT", [id]) => {
                let Some(at) = at(self, id) else {
                    return unknown();
                };
                if is_taken(self, Some(at)) {
                    return Reply::status(409, "ALREADY_EXISTS", None);
                }
                if ask.body["contactGroup"]["etag"] != self.groups[at]["etag"] {
                    return Reply::refused(400, "failedPrecondition");
                }
                self.now += 1;
                self.groups[at]["name"] = name;
                self.groups[at]["etag"] = json!(self.now.to_string());
                Reply::json(&counted(self, &self.groups[at]))
            }
            ("DELETE", [id]) => {
                let Some(at) = at(self, id) else {
                    return unknown();
                };
                assert_ne!(
                    ask.first("deleteContacts"),
                    Some("true"),
                    "nobody asks for that"
                );
                self.groups.remove(at);
                let id = format!("contactGroups/{id}");
                self.set_member(&id, None);
                Reply::json(&json!({}))
            }
            ("POST", [id, "members:modify"]) => {
                if at(self, id).is_none() || *id == "friends" {
                    return unknown();
                }
                self.modify(ask, &format!("contactGroups/{id}"))
            }
            _ => Reply::refused(501, "unknown"),
        }
    }

    fn name_members(&self, ask: &Ask, id: &str, group: &mut Value) {
        let most: usize = ask.first("maxMembers").unwrap_or("0").parse().unwrap();
        let members = self
            .people
            .iter()
            .filter(|(_, person)| Self::is_in(person, id));
        let members: Vec<&String> = members.map(|(id, _)| id).take(most).collect();
        if !members.is_empty() {
            group["memberResourceNames"] = json!(members);
        }
    }

    /// Takes one, or everybody, out of a group.
    fn set_member(&mut self, group: &str, only: Option<&str>) {
        for (id, person) in &mut self.people {
            if only.is_none_or(|only| only == id)
                && let Some(groups) = person["memberships"].as_array_mut()
            {
                groups.retain(|one| {
                    one["contactGroupMembership"]["contactGroupResourceName"] != group
                });
            }
        }
    }

    fn modify(&mut self, ask: &Ask, group: &str) -> Reply {
        let (add, remove) = (
            strings(&ask.body["resourceNamesToAdd"]),
            strings(&ask.body["resourceNamesToRemove"]),
        );
        if add.len() + remove.len() > 1_000 {
            return Reply::status(400, "INVALID_ARGUMENT", None);
        }
        let (mut gone, mut kept) = (Vec::new(), Vec::new());
        for id in add {
            match self.people.get(&id) {
                None => gone.push(id),
                Some(person) if Self::is_in(person, group) => {}
                Some(_) => {
                    let membership =
                        json!({"contactGroupMembership": {"contactGroupResourceName": group}});
                    self.write_person(&id, |person| {
                        person["memberships"]
                            .as_array_mut()
                            .unwrap()
                            .push(membership);
                    });
                }
            }
        }
        for id in remove {
            match self.people.get(&id) {
                None => gone.push(id),
                Some(person)
                    if person["memberships"]
                        .as_array()
                        .is_some_and(|all| all.len() < 2) =>
                {
                    kept.push(id);
                }
                Some(_) => self.set_member(group, Some(&id)),
            }
        }
        let mut answer = Map::new();
        for (name, people) in [
            ("notFoundResourceNames", gone),
            ("canNotRemoveLastContactGroupResourceNames", kept),
        ] {
            if !people.is_empty() {
                answer.insert(name.to_owned(), json!(people));
            }
        }
        Reply::json(&Value::Object(answer))
    }
}

/// What was asked for of a person.
fn only(person: &Value, fields: &str) -> Value {
    let mut person = person.clone();
    person.as_object_mut().unwrap().retain(|name, _| {
        matches!(name.as_str(), "resourceName" | "etag")
            || fields.split(',').any(|field| field == name)
    });
    person
}

/// Somebody who was just invited.
fn answered(person: &mut Value, calendar: &str) {
    if person.get("responseStatus").is_none() {
        person["responseStatus"] = json!("needsAction");
    }
    if person["email"] == calendar {
        person["self"] = json!(true);
    }
}

fn span_of_new(event: &Value) -> Option<()> {
    let is_time = |value: &Value| {
        value["date"].is_string()
            || (value["dateTime"].is_string() && value["timeZone"].is_string())
    };
    (is_time(&event["start"]) && is_time(&event["end"])).then_some(())
}

/// A Meet that was asked for is there at once.
fn conference(event: &mut Value) {
    let Some(request) = event
        .get("conferenceData")
        .and_then(|data| data.get("createRequest"))
        .cloned()
    else {
        if event.get("conferenceData").is_some_and(Value::is_null) {
            event["hangoutLink"] = Value::Null;
        }
        return;
    };
    // `abc-defg-hij`, made of the request, so that the same one gives the same.
    let asked = request["requestId"].as_str().unwrap_or_default().bytes();
    let mut number = asked.fold(7_u64, |sum, byte| {
        sum.wrapping_mul(1_099_511_628_211) ^ u64::from(byte)
    });
    let mut link = String::from("https://meet.google.com/");
    for at in 0..10 {
        if at == 3 || at == 7 {
            link.push('-');
        }
        link.push(char::from(b'a' + u8::try_from(number % 26).unwrap()));
        number /= 26;
    }
    event["conferenceData"] = json!({
        "createRequest": {"requestId": request["requestId"], "status": {"statusCode": "success"}},
        "conferenceSolution": {"name": "Google Meet", "key": {"type": "hangoutsMeet"}}, "entryPoints": [{"entryPointType": "video", "uri": link}],
    });
    event["hangoutLink"] = json!(link);
}

/// Times are answered with an offset, however they were sent.
fn with_offsets(event: &mut Value) {
    for name in ["start", "end"] {
        let Some(at) = event[name]["dateTime"]
            .as_str()
            .filter(|at| crate::text::moment(at).is_none())
        else {
            continue;
        };
        let zone = event[name]["timeZone"].as_str().unwrap_or("UTC");
        let zone = jiff::tz::TimeZone::get(zone).unwrap();
        let clock: jiff::civil::DateTime = at.parse().unwrap();
        let at = zone.to_timestamp(clock).unwrap().to_zoned_datetime(zone);
        event[name]["dateTime"] = json!(at.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string());
    }
}
