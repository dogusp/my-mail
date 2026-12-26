//! The same calendar at each of the three: a fake server with a client before it, what others do there, what goes wrong on
//! the way, and a store that does with the news what the real one does.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use my_mail_dav::Kind;
use my_mail_dav::fake::{FakeDav, Fault as DavFault, Manner};
use my_mail_gmail::sign_in::scope::GrantedScopes;
use my_mail_google::CalendarClient;
use my_mail_google::fake::{ADDRESS, FakeGoogle, FakeTokens as GoogleTokens, Fault as GoogleFault};
use my_mail_graph::{EventDeletion, GraphClient, GraphEndpoint};
use my_mail_model::{
    AccountKind, Clock, CutStart, Day, EventCall, EventDraft, EventKind, EventNews, EventOutcome,
    EventSaved, EventSeen, EventTime, EventWish, EventWork, Kept, LocalTime, NewItemKey,
    OccurrenceKey, OccurrenceTime, RemoteId, Reply, StoredEvent, Telling, Timestamp, WholeStart,
};
use my_mail_provider::calendar::{
    Attempt, CalendarError, CalendarRound, Calendars, Cursor, EventCopies, Span,
};
use serde_json::{Value, json};

use crate::gate::Gate;
use crate::graph::{FakeGraph, FakeTokens as GraphTokens, Trouble};

pub(crate) const BERLIN: &str = "Europe/Berlin";
pub(crate) const BEN: &str = "ben@example.com";
/// Who holds the meetings of others.
pub(crate) const LENA: &str = "lena@example.com";

pub(crate) type Client = Calendars<Arc<GraphTokens>, GoogleTokens>;

pub(crate) enum Fake {
    Microsoft(FakeGraph),
    Google(FakeGoogle),
    Dav(FakeDav),
}

/// What happens to the next call that writes.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Mishap {
    /// It is done, and nobody hears of it.
    LostAnswer,
    /// It fails before anything is done.
    Refused,
    /// The server will not do it, now or later.
    Denied,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Write {
    Create,
    Change,
    Delete,
}

pub(crate) struct World {
    pub(crate) name: &'static str,
    pub(crate) fake: Fake,
    pub(crate) client: Client,
    pub(crate) calendar: RemoteId,
    /// Who the user is.
    pub(crate) me: &'static str,
    pub(crate) shelf: Shelf,
    pub(crate) cursor: Option<Cursor>,
    /// How many calls were stored: each gets a time of its own.
    calls: i64,
    /// What is before the fake, where a failure is to be planted at any call.
    gate: Option<Gate>,
    /// Where the files are that calls name.
    pub(crate) copies: EventCopies,
}

/// What is stored of one calendar.
#[derive(Clone, Default)]
pub(crate) struct Shelf {
    pub(crate) events: BTreeMap<(String, Option<OccurrenceKey>), StoredEvent>,
    left_out: BTreeSet<(String, OccurrenceKey)>,
    /// What the rounds of a full reading named so far, and whether one of them could not say all.
    named: BTreeSet<String>,
    is_doubtful: bool,
}

impl Shelf {
    fn remove(&mut self, id: &RemoteId) {
        let id = id.as_str();
        self.events.retain(|(of, _), stored| {
            of != id
                && !matches!(&stored.event.kind, EventKind::Occurrence { series, .. } if series.as_str() == id)
        });
        self.left_out.retain(|(series, _)| series != id);
    }

    pub(crate) fn apply(&mut self, news: &[EventNews]) {
        for one in news {
            match one {
                EventNews::Replaced(id) => self.remove(id),
                EventNews::Removed(id) => {
                    self.remove(id);
                    continue;
                }
                EventNews::Event(stored) => {
                    let event = &stored.event;
                    if let EventKind::Occurrence { series, key, .. } = &event.kind {
                        self.left_out.remove(&(series.as_str().to_owned(), *key));
                        self.named.insert(series.as_str().to_owned());
                    }
                    let id = event.id.as_str().to_owned();
                    self.events.insert((id, event.key()), (**stored).clone());
                }
                EventNews::LeftOut { series, key } => {
                    let series = series.as_str().to_owned();
                    self.left_out.insert((series, *key));
                }
                EventNews::Unreadable(_) => {}
            }
            let id = match one {
                EventNews::Replaced(id) | EventNews::Unreadable(id) => id,
                EventNews::Event(stored) => &stored.event.id,
                EventNews::LeftOut { series, .. } => series,
                EventNews::Removed(_) => continue,
            };
            self.named.insert(id.as_str().to_owned());
        }
    }

    fn take(&mut self, round: &CalendarRound, is_first: bool) {
        if round.is_full && is_first {
            self.named.clear();
            self.is_doubtful = false;
        }
        self.apply(&round.news);
        self.is_doubtful |= round.unnamed > 0;
        if round.is_full && !round.has_more && !self.is_doubtful {
            let gone: Vec<_> = self
                .events
                .keys()
                .filter(|(id, _)| !self.named.contains(id.split('#').next().unwrap()))
                .cloned()
                .collect();
            for key in gone {
                self.events.remove(&key);
            }
        }
    }

    /// The only event called `title`.
    pub(crate) fn event(&self, title: &str) -> &StoredEvent {
        let mut found = self
            .events
            .values()
            .filter(|stored| stored.event.title.as_str() == title)
            .filter(|stored| stored.event.key().is_none());
        let one = found.next().unwrap_or_else(|| panic!("no {title}"));
        assert!(found.next().is_none(), "{title} is there twice");
        one
    }

    pub(crate) fn has(&self, title: &str) -> bool {
        let mut all = self.events.values();
        all.any(|stored| stored.event.title.as_str() == title)
    }
}

pub(crate) fn at(text: &str) -> Timestamp {
    let at: jiff::Timestamp = text.parse().unwrap();
    Timestamp::from_unix_millis(at.as_millisecond())
}

/// March and April 2027. The clocks go forward on 28 March.
pub(crate) fn spring() -> Span {
    Span {
        from: at("2027-03-01T00:00:00Z"),
        until: at("2027-05-01T00:00:00Z"),
    }
}

pub(crate) fn day(month: u8, day: u8) -> Day {
    Day::new(2027, month, day).unwrap()
}

/// An hour in Berlin.
pub(crate) fn hour(month: u8, of: u8, hour: u8) -> EventTime {
    let clock = |hour| {
        let time = LocalTime::new(day(month, of), hour, 0, 0).unwrap();
        (time, Clock::Zone(BERLIN.to_owned()))
    };
    EventTime::Timed {
        start: clock(hour),
        end: clock(hour + 1),
    }
}

/// The occurrence that was to begin at that hour in Berlin.
pub(crate) fn key(month: u8, of: u8, hour: u8) -> OccurrenceKey {
    let hour = if (month, of) < (3, 28) {
        hour - 1
    } else {
        hour - 2
    };
    OccurrenceKey::Utc(LocalTime::new(day(month, of), hour, 0, 0).unwrap())
}

pub(crate) fn titled(title: &str) -> EventWish {
    EventWish {
        title: Some(title.to_owned()),
        ..EventWish::default()
    }
}

impl World {
    /// All four: the third is a server that tells people by itself, the last one that does not, and that has no way to say
    /// what changed.
    pub(crate) async fn all() -> Vec<Self> {
        vec![
            Self::microsoft().await,
            Self::google().await,
            Self::dav(true).await,
            Self::dav(false).await,
        ]
    }

    fn new(
        name: &'static str,
        fake: Fake,
        client: Client,
        calendar: &str,
        me: &'static str,
    ) -> Self {
        Self {
            name,
            fake,
            client: client.in_zone(BERLIN).unwrap(),
            calendar: calendar.parse().unwrap(),
            me,
            shelf: Shelf::default(),
            cursor: None,
            calls: 0,
            gate: None,
            copies: EventCopies::new(),
        }
    }

    pub(crate) async fn microsoft() -> Self {
        let fake = FakeGraph::start().await;
        fake.mailbox().calendar();
        let client = GraphClient::new(fake.config(), Arc::new(GraphTokens::default())).unwrap();
        let client = Calendars::microsoft(client, AccountKind::WorkOrSchool);
        let fake = Fake::Microsoft(fake);
        Self::new("Microsoft", fake, client, "c-main", "me@example.com")
    }

    pub(crate) async fn google() -> Self {
        let fake = FakeGoogle::start().await;
        let client = CalendarClient::new(google_config(&fake), fake.tokens()).unwrap();
        let granted = GrantedScopes::new("https://www.googleapis.com/auth/calendar");
        let client = Calendars::google(client, &granted).unwrap();
        Self::new("Google", Fake::Google(fake), client, ADDRESS, ADDRESS)
    }

    /// Google's client before another server.
    pub(crate) fn google_at(&self, at: &url::Url) -> Client {
        let Fake::Google(fake) = &self.fake else {
            panic!("{}", self.name)
        };
        let config = google_config(fake).at(at.clone());
        let client = CalendarClient::new(config, fake.tokens()).unwrap();
        let granted = GrantedScopes::new("https://www.googleapis.com/auth/calendar");
        Calendars::google(client, &granted).unwrap()
    }

    /// All four, with a gate before those that need one. `which` is one of the four.
    pub(crate) async fn gated(which: usize) -> Self {
        let mut world = match which {
            0 => Self::microsoft().await,
            1 => Self::google().await,
            _ => return Self::dav(which == 2).await,
        };
        let gate;
        let client = match &world.fake {
            Fake::Microsoft(fake) => {
                let behind = format!("{}/v1.0", fake.server().uri());
                gate = Gate::before(&behind.parse().unwrap()).await;
                let at = GraphEndpoint::at(gate.url()).unwrap();
                let config = fake.config().with_endpoint(at);
                let client = GraphClient::new(config, Arc::new(GraphTokens::default())).unwrap();
                Calendars::microsoft(client, AccountKind::WorkOrSchool)
            }
            Fake::Google(fake) => {
                gate = Gate::before(&google_address(fake)).await;
                let config = google_config(fake).at(gate.url());
                let client = CalendarClient::new(config, fake.tokens()).unwrap();
                let granted = GrantedScopes::new("https://www.googleapis.com/auth/calendar");
                Calendars::google(client, &granted).unwrap()
            }
            Fake::Dav(_) => unreachable!(),
        };
        world.client = client.in_zone(BERLIN).unwrap();
        world.gate = Some(gate);
        world
    }

    /// How many requests were made so far.
    pub(crate) fn requests(&self) -> usize {
        match (&self.gate, &self.fake) {
            (Some(gate), _) => gate.passed(),
            (None, Fake::Dav(fake)) => fake.requests().len(),
            _ => panic!("no gate before {}", self.name),
        }
    }

    /// The request after so many others goes wrong.
    pub(crate) fn fail_after(&self, after: usize, mishap: Mishap) {
        match (&self.gate, &self.fake) {
            (Some(gate), _) => gate.fail(after, mishap),
            (None, Fake::Dav(fake)) => fake.fail_after(after, dav_fault(mishap)),
            _ => panic!("no gate before {}", self.name),
        }
    }

    /// The same, and the connection is gone until it recovers. A single request that is lost can go unnoticed, as a client
    /// repeats what it reads.
    pub(crate) fn cut_after(&self, after: usize, mishap: Mishap) {
        match (&self.gate, &self.fake) {
            (Some(gate), _) => gate.cut(after, mishap),
            (None, Fake::Dav(fake)) => fake.cut_after(after, dav_fault(mishap)),
            _ => panic!("no gate before {}", self.name),
        }
    }

    /// No request arrives while it is held, and all of them do afterwards.
    #[allow(dead_code, reason = "the engine's tests in crates/sync use it")]
    pub(crate) fn hold(&self, is_held: bool) {
        let gate = self.gate.as_ref().unwrap();
        gate.close_from(is_held.then(|| gate.passed()));
    }

    /// Makes a call, and before each of its requests lets somebody else do something.
    pub(crate) async fn send_among(
        &self,
        call: &EventCall,
        from: &Kept,
        between: impl AsyncFnMut(&Self, usize),
    ) -> Result<EventOutcome, CalendarError> {
        let sent = Box::pin(self.send(call, Some(from), Attempt::First));
        self.among(sent, between).await
    }

    /// Lets somebody else do something before each request of `sent` to this server.
    pub(crate) async fn among<T>(
        &self,
        sent: impl Future<Output = T>,
        mut between: impl AsyncFnMut(&Self, usize),
    ) -> T {
        let gate = self.gate.as_ref().unwrap();
        let before = gate.passed();
        gate.close_from(Some(before));
        let mut sent = std::pin::pin!(sent);
        let mut step = 0;
        loop {
            tokio::select! {
                outcome = &mut sent => {
                    gate.close_from(None);
                    return outcome;
                }
                () = gate.reached(before + step + 1) => {
                    between(self, step).await;
                    step += 1;
                    gate.close_from(Some(before + step));
                }
            }
        }
    }

    /// Nothing goes wrong any more.
    pub(crate) fn recover(&self) {
        match (&self.gate, &self.fake) {
            (Some(gate), _) => gate.recover(),
            (None, Fake::Dav(fake)) => fake.recover(),
            _ => {}
        }
    }

    pub(crate) async fn dav(schedules: bool) -> Self {
        let manner = Manner {
            schedules,
            syncs: schedules,
            has_ctag: schedules,
            ..Manner::default()
        };
        let fake = FakeDav::start(manner).await;
        let client = fake.patient_client(Kind::Calendars).await;
        let me = my_mail_dav::fake::USER;
        let client = Calendars::dav(client, me.parse().unwrap());
        let name = if schedules {
            "a scheduling server"
        } else {
            "a plain server"
        };
        let calendar = "https://dav.example.org/calendars/ann@example.org/work/";
        Self::new(name, Fake::Dav(fake), client, calendar, me)
    }

    pub(crate) const fn is_microsoft(&self) -> bool {
        matches!(self.fake, Fake::Microsoft(_))
    }

    // ----- What others do -----

    /// Somebody puts an event there: Graph's words, Google's, or a file's lines. Returns its id.
    pub(crate) fn put(&self, name: &str, graph: &Value, google: &Value, lines: &str) -> RemoteId {
        let id = match &self.fake {
            Fake::Microsoft(fake) => fake.mailbox().calendar().put("c-main", graph),
            Fake::Google(fake) => {
                fake.put_event(ADDRESS, name, google);
                name.to_owned()
            }
            Fake::Dav(fake) => {
                let file = format!("{name}.ics");
                let text = format!(
                    "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Test//EN\r\nBEGIN:VEVENT\r\nUID:{name}\r\n\
                     DTSTAMP:20270101T000000Z\r\n{lines}END:VEVENT\r\nEND:VCALENDAR\r\n"
                );
                fake.put("work", &file, text);
                format!("{}{file}", self.calendar.as_str())
            }
        };
        id.parse().unwrap()
    }

    /// "Design review", 16 March from 13 to 14 in Berlin. With `ben` he is invited.
    pub(crate) fn put_review(&self, with_ben: bool) -> RemoteId {
        let time =
            |hour: u8| json!({"dateTime": format!("2027-03-16T{hour}:00:00"), "timeZone": BERLIN});
        let mut graph = json!({
            "subject": "Design review", "start": time(13), "end": time(14),
            "location": {"displayName": "Room 4"},
            "body": {"contentType": "text", "content": "Bring the drawings"},
        });
        let mut google = json!({
            "summary": "Design review", "description": "Bring the drawings", "location": "Room 4",
            "start": {"dateTime": "2027-03-16T13:00:00+01:00", "timeZone": BERLIN},
            "end": {"dateTime": "2027-03-16T14:00:00+01:00", "timeZone": BERLIN},
        });
        let mut lines = "DTSTART;TZID=Europe/Berlin:20270316T130000\r\nDTEND;TZID=Europe/Berlin:20270316T140000\r\n\
                         SUMMARY:Design review\r\nLOCATION:Room 4\r\nDESCRIPTION:Bring the drawings\r\n"
            .to_owned();
        if with_ben {
            graph["attendees"] = json!([graph_person(BEN)]);
            google["attendees"] = json!([{"email": BEN, "responseStatus": "needsAction"}]);
            lines.push_str("ORGANIZER:mailto:ann@example.org\r\nATTENDEE;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:ben@example.com\r\n");
        }
        self.put("review", &graph, &google, &lines)
    }

    /// "Planning", 17 March from 9 to 10, held by Lena, who asks for an answer.
    pub(crate) fn put_invitation(&self) -> RemoteId {
        let time = |hour: &str| json!({"dateTime": format!("2027-03-17T{hour}:00:00"), "timeZone": BERLIN});
        let mut attendee = graph_person(self.me);
        attendee["status"] = json!({"response": "notResponded", "time": "0001-01-01T00:00:00Z"});
        let graph = json!({
            "subject": "Planning", "start": time("09"), "end": time("10"),
            "isOrganizer": false, "organizer": graph_person(LENA),
            "responseStatus": {"response": "notResponded", "time": "0001-01-01T00:00:00Z"},
            "attendees": [attendee, graph_person(BEN)],
        });
        let google = json!({
            "summary": "Planning",
            "start": {"dateTime": "2027-03-17T09:00:00+01:00", "timeZone": BERLIN},
            "end": {"dateTime": "2027-03-17T10:00:00+01:00", "timeZone": BERLIN},
            "organizer": {"email": LENA, "self": false},
            "attendees": [
                {"email": self.me, "self": true, "responseStatus": "needsAction"},
                {"email": BEN, "responseStatus": "accepted"},
            ],
        });
        let lines = format!(
            "DTSTART;TZID=Europe/Berlin:20270317T090000\r\nDTEND;TZID=Europe/Berlin:20270317T100000\r\nSUMMARY:Planning\r\n\
             ORGANIZER:mailto:{LENA}\r\nATTENDEE;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:{}\r\n\
             ATTENDEE;PARTSTAT=ACCEPTED:mailto:{BEN}\r\n",
            self.me
        );
        self.put("planning", &graph, &google, &lines)
    }

    /// Somebody gives the event another title.
    pub(crate) fn rename_elsewhere(&self, id: &RemoteId, title: &str) {
        match &self.fake {
            Fake::Microsoft(fake) => {
                let changes = json!({"subject": title});
                fake.mailbox()
                    .calendar()
                    .change_elsewhere(id.as_str(), &changes);
            }
            Fake::Google(fake) => fake.put_event(ADDRESS, id.as_str(), &json!({"summary": title})),
            Fake::Dav(fake) => rewrite(fake, id, |text| {
                let start = text.rfind("SUMMARY:").unwrap();
                let end = start + text[start..].find('\r').unwrap();
                format!("{}SUMMARY:{title}{}", &text[..start], &text[end..])
            }),
        }
    }

    /// Somebody says something of it in the server's own words.
    pub(crate) fn set_elsewhere(&self, id: &RemoteId, words: &Value) {
        match &self.fake {
            Fake::Microsoft(fake) => {
                let mut mailbox = fake.mailbox();
                mailbox.calendar().change_elsewhere(id.as_str(), words);
            }
            Fake::Google(fake) => fake.put_event(ADDRESS, id.as_str(), words),
            Fake::Dav(_) => panic!("a file has lines"),
        }
    }

    /// And in one line of a file.
    pub(crate) fn add_line_elsewhere(&self, id: &RemoteId, line: &str) {
        let Fake::Dav(fake) = &self.fake else {
            panic!("no file at {}", self.name)
        };
        rewrite(fake, id, |text| {
            text.replace("SUMMARY:", &format!("{line}\r\nSUMMARY:"))
        });
    }

    /// The id of the one series in another calendar, as anybody would read it.
    pub(crate) async fn series_in(&self, calendar: &RemoteId) -> RemoteId {
        let Fake::Microsoft(fake) = &self.fake else {
            panic!("not needed at {}", self.name)
        };
        let client = GraphClient::new(fake.config(), Arc::new(GraphTokens::default())).unwrap();
        let client: Client = Calendars::microsoft(client, AccountKind::WorkOrSchool);
        let round = client.round(calendar, None, spring()).await.unwrap();
        let series = round.news.into_iter().find_map(|news| match news {
            EventNews::Event(one) if matches!(one.event.kind, EventKind::Series(_)) => {
                Some(one.event.id)
            }
            _ => None,
        });
        series.unwrap()
    }

    /// Ben says yes.
    pub(crate) fn ben_accepts(&self, id: &RemoteId) {
        match &self.fake {
            Fake::Microsoft(fake) => {
                fake.mailbox()
                    .calendar()
                    .answered(id.as_str(), BEN, "accepted");
            }
            Fake::Google(fake) => {
                let people = json!({"attendees": [{"email": BEN, "responseStatus": "accepted"}]});
                fake.put_event(ADDRESS, id.as_str(), &people);
            }
            Fake::Dav(fake) => {
                rewrite(fake, id, |text| {
                    text.replace("PARTSTAT=NEEDS-ACTION", "PARTSTAT=ACCEPTED")
                });
            }
        }
    }

    /// Somebody deletes it with all that is its own, as the server's own app does.
    pub(crate) async fn delete_elsewhere(&self, id: &RemoteId) {
        match &self.fake {
            Fake::Microsoft(fake) => {
                let other = GraphClient::new(fake.config(), Arc::new(GraphTokens::default()));
                let id = my_mail_graph::EventId::from_stored(id.as_str()).unwrap();
                let place = my_mail_graph::CalendarPlace::Main;
                let other = other.unwrap();
                let deleted = other.delete_event(&place, &id).await.unwrap();
                if let EventDeletion::HasPeople(meetings) = deleted {
                    for meeting in &meetings {
                        other.cancel_event(&place, meeting, "").await.unwrap();
                    }
                }
            }
            Fake::Google(fake) => {
                let single = format!("{}_", id.as_str());
                for one in fake.event_ids(ADDRESS) {
                    if one == id.as_str() || one.starts_with(&single) {
                        fake.delete_event(ADDRESS, &one);
                    }
                }
            }
            Fake::Dav(fake) => fake.remove("work", file_of(id)),
        }
    }

    // ----- What is there -----

    /// How often somebody was told of something.
    pub(crate) fn told(&self) -> usize {
        match &self.fake {
            Fake::Microsoft(fake) => fake.mailbox().calendar().mails.len(),
            Fake::Google(fake) => {
                let asked = fake.asked().into_iter();
                asked
                    .filter(|asked| asked.line.contains("sendUpdates=all"))
                    .count()
            }
            Fake::Dav(fake) => fake.told().len(),
        }
    }

    /// The events and series there are.
    pub(crate) fn count(&self) -> usize {
        match &self.fake {
            Fake::Microsoft(fake) => fake.mailbox().calendar().subjects("c-main").len(),
            Fake::Google(fake) => {
                let ids = fake.event_ids(ADDRESS);
                ids.iter().filter(|id| !id.contains('_')).count()
            }
            Fake::Dav(fake) => fake.names("work").len(),
        }
    }

    /// How many requests changed something, or tried to.
    pub(crate) fn writes(&self) -> usize {
        match &self.fake {
            Fake::Microsoft(fake) => fake.mailbox().wrote("/"),
            Fake::Google(fake) => {
                let asked = fake.asked().into_iter();
                asked.filter(|asked| !asked.line.starts_with("GET")).count()
            }
            Fake::Dav(fake) => ["PUT", "DELETE", "MOVE"]
                .iter()
                .map(|method| fake.count(method))
                .sum(),
        }
    }

    // ----- What goes wrong -----

    pub(crate) fn next_write(&self, what: Write, mishap: Mishap) {
        match &self.fake {
            Fake::Microsoft(fake) => {
                let trouble = match mishap {
                    Mishap::LostAnswer => Trouble::DoneButFailed,
                    Mishap::Refused => Trouble::Refused(500, "ErrorInternalServerError"),
                    Mishap::Denied => Trouble::Refused(403, "ErrorAccessDenied"),
                };
                fake.mailbox().write_fails("/events", 1, trouble);
            }
            Fake::Google(fake) => {
                let method = match what {
                    Write::Create => "POST",
                    Write::Change => "PATCH",
                    Write::Delete => "DELETE",
                };
                let fault = match mishap {
                    Mishap::LostAnswer => GoogleFault::LostAnswer,
                    Mishap::Refused => GoogleFault::LostRequest,
                    Mishap::Denied => GoogleFault::status(403, "forbidden"),
                };
                fake.fail(method, 1, fault);
            }
            Fake::Dav(fake) => {
                let method = match what {
                    Write::Create | Write::Change => "PUT",
                    Write::Delete => "DELETE",
                };
                let fault = match mishap {
                    Mishap::LostAnswer => DavFault::LostAnswer,
                    Mishap::Refused => DavFault::status(500),
                    Mishap::Denied => DavFault::status(403),
                };
                fake.fail(method, "work", fault, 1);
            }
        }
    }

    pub(crate) fn expire_cursors(&self) {
        match &self.fake {
            Fake::Microsoft(fake) => fake.mailbox().calendar().expire(),
            Fake::Google(fake) => fake.expire_cursors(),
            Fake::Dav(fake) => fake.forget_marks("work"),
        }
    }

    // ----- What the user does -----

    /// Reads what is new and stores it, the cursor as text.
    pub(crate) async fn read(&mut self) -> Vec<CalendarRound> {
        let mut rounds = Vec::new();
        loop {
            let cursor = self.cursor.take();
            let round = self
                .client
                .round(&self.calendar, cursor.as_ref(), spring())
                .await
                .unwrap_or_else(|error| panic!("{}: {error}", self.name));
            self.shelf.take(&round, rounds.is_empty());
            self.cursor = Some(Cursor::from_stored(round.cursor.as_str().to_owned()));
            let has_more = round.has_more;
            rounds.push(round);
            if !has_more {
                return rounds;
            }
        }
    }

    pub(crate) fn call(&mut self, work: EventWork, telling: Telling) -> EventCall {
        self.calls += 1;
        let now = at("2027-03-01T08:00:00Z").unix_millis() + self.calls * 1_000;
        EventCall {
            calendar: self.calendar.clone(),
            work,
            telling,
            at: Timestamp::from_unix_millis(now),
        }
    }

    /// Makes a call as it comes out of the store.
    pub(crate) async fn send(
        &self,
        call: &EventCall,
        from: Option<&Kept>,
        attempt: Attempt,
    ) -> Result<EventOutcome, CalendarError> {
        let stored = call.to_stored().unwrap();
        let read = EventCall::from_stored(&stored).unwrap();
        assert_eq!(read, *call);
        let kept = from.map(|kept| Kept::new(kept.as_str().to_owned()));
        self.client
            .write_with(&read, kept.as_ref(), attempt, &self.copies)
            .await
    }

    /// Makes a call until it is known what became of it, as the queue does, and stores what it came to.
    pub(crate) async fn act(
        &mut self,
        work: EventWork,
        telling: Telling,
    ) -> Result<EventOutcome, CalendarError> {
        let from = work.seen().map(|seen| self.kept(seen));
        self.act_from(work, telling, from).await
    }

    /// The same with another kept text, as a cut has.
    pub(crate) async fn act_from(
        &mut self,
        work: EventWork,
        telling: Telling,
        from: Option<Kept>,
    ) -> Result<EventOutcome, CalendarError> {
        let call = self.call(work, telling);
        let mut attempt = Attempt::First;
        let mut tries = 0;
        let outcome = loop {
            match self.send(&call, from.as_ref(), attempt).await {
                Err(error)
                    if error.refusal().is_none()
                        && !matches!(error, CalendarError::TakenBack(_))
                        && tries < 3 =>
                {
                    attempt = Attempt::Again;
                    tries += 1;
                }
                outcome => break outcome?,
            }
        };
        let mut came = &outcome;
        while let EventOutcome::TakenBack(inner) = came {
            came = inner;
        }
        match came {
            EventOutcome::Done(saved) | EventOutcome::Cut { saved, .. } => {
                self.shelf.apply(&saved.news);
            }
            EventOutcome::ChangedElsewhere(news) | EventOutcome::WouldLose(news) => {
                self.shelf.apply(news);
            }
            EventOutcome::Gone | EventOutcome::WouldComeBack(_) | EventOutcome::TakenBack(_) => {}
        }
        Ok(outcome)
    }

    pub(crate) fn kept(&self, seen: &EventSeen) -> Kept {
        let of = |id: &RemoteId| self.shelf.events.values().find(|one| one.event.id == *id);
        let mut stored = of(&seen.id).unwrap();
        if let Some(with) = &stored.kept_with {
            stored = of(with).unwrap();
        }
        stored.kept.clone().unwrap()
    }

    /// What it comes to when an occurrence of a series and all later ones are changed, or deleted.
    pub(crate) async fn plan(
        &self,
        title: &str,
        key: OccurrenceKey,
        wish: Option<&EventWish>,
    ) -> Result<CutStart, CalendarError> {
        let kept = self.kept(&self.seen(title, None));
        self.client.plan_cut(&self.calendar, &kept, key, wish).await
    }

    /// What it comes to when a whole series is changed.
    pub(crate) async fn plan_whole(
        &self,
        title: &str,
        wish: &EventWish,
    ) -> Result<WholeStart, CalendarError> {
        let kept = self.kept(&self.seen(title, None));
        self.client.plan_whole(&self.calendar, &kept, wish).await
    }

    /// Asks what it comes to, agrees to it and does it.
    pub(crate) async fn cut(
        &mut self,
        title: &str,
        key: OccurrenceKey,
        wish: EventWish,
        telling: Telling,
    ) -> Result<EventOutcome, CalendarError> {
        let CutStart::Cut(plan) = self.plan(title, key, Some(&wish)).await? else {
            panic!("{}: nothing to cut", self.name);
        };
        let work = EventWork::Cut {
            seen: self.seen(title, Some(key)),
            wish: Box::new(wish),
            key: NewItemKey::random(at("2027-03-01T08:00:00Z")),
        };
        self.act_from(work, telling, Some(plan.kept)).await
    }

    pub(crate) async fn create(
        &mut self,
        time: EventTime,
        says: EventWish,
        telling: Telling,
    ) -> Result<EventOutcome, CalendarError> {
        let key = NewItemKey::random(at("2027-03-01T08:00:00Z"));
        let draft = Box::new(EventDraft { time, says });
        self.act(EventWork::Create { key, draft }, telling).await
    }

    /// What is meant by an event or one occurrence of it.
    pub(crate) fn seen(&self, title: &str, occurrence: Option<OccurrenceKey>) -> EventSeen {
        EventSeen {
            id: self.shelf.event(title).event.id.clone(),
            occurrence,
        }
    }

    /// The same of an occurrence that is stored as an event of its own.
    pub(crate) fn seen_apart(&self, title: &str, occurrence: Option<OccurrenceKey>) -> EventSeen {
        let mut all = self.shelf.events.values();
        let one = all.find(|stored| stored.event.title.as_str() == title);
        let id = one.expect("such an occurrence").event.id.clone();
        EventSeen { id, occurrence }
    }

    pub(crate) async fn change(
        &mut self,
        seen: EventSeen,
        wish: EventWish,
        telling: Telling,
    ) -> Result<EventOutcome, CalendarError> {
        let wish = Box::new(wish);
        self.act(
            EventWork::Change {
                seen,
                wish,
                loses: Box::default(),
            },
            telling,
        )
        .await
    }

    pub(crate) async fn answer(
        &mut self,
        title: &str,
        reply: Reply,
        telling: Telling,
    ) -> Result<EventOutcome, CalendarError> {
        let seen = self.seen(title, None);
        self.act(EventWork::Answer { seen, reply }, telling).await
    }

    pub(crate) async fn delete(
        &mut self,
        seen: EventSeen,
        telling: Telling,
    ) -> Result<EventOutcome, CalendarError> {
        let note = String::new();
        self.act(EventWork::Delete { seen, note }, telling).await
    }

    /// What the calendar shows in spring: day and hour in Berlin, and the title.
    pub(crate) fn agenda(&self) -> Vec<String> {
        let mut lines = Vec::new();
        for stored in self.shelf.events.values() {
            let counted = self.client.occurrences(stored, spring()).unwrap();
            assert!(!counted.is_cut);
            let series = match &stored.event.kind {
                EventKind::Series(_) => Some(stored.event.id.as_str()),
                _ => None,
            };
            for row in counted.rows {
                // As `Calendars::occurrences` says.
                let own = |key: OccurrenceKey| {
                    self.shelf.events.values().find(|other| {
                        matches!(&other.event.kind, EventKind::Occurrence { series: of, key: its, .. }
                            if Some(of.as_str()) == series && *its == key)
                    })
                };
                let mut event = &stored.event;
                if let Some(series) = series {
                    let is_left_out = self.shelf.left_out.contains(&(series.to_owned(), row.key));
                    match row.said_by {
                        Some(key) => event = &own(key).unwrap().event,
                        None if is_left_out || own(row.key).is_some() => continue,
                        None => {}
                    }
                }
                let when = match row.time {
                    OccurrenceTime::Timed(from, _) => {
                        let from = jiff::Timestamp::from_millisecond(from.unix_millis()).unwrap();
                        let from = from.in_tz(BERLIN).unwrap();
                        from.strftime("%m-%d %H:%M").to_string()
                    }
                    OccurrenceTime::AllDay(first, _) => {
                        let (_, month, day) = first.date();
                        format!("{month:02}-{day:02} all day")
                    }
                };
                lines.push(format!("{when} {}", event.title.as_str()));
            }
        }
        lines.sort();
        lines
    }

    /// The same after everything was read again from the start.
    pub(crate) async fn agenda_anew(&mut self) -> Vec<String> {
        self.shelf = Shelf::default();
        self.cursor = None;
        self.read().await;
        self.agenda()
    }
}

pub(crate) fn done(outcome: EventOutcome) -> EventSaved {
    match outcome {
        EventOutcome::Done(saved) => saved,
        other => panic!("not done: {other:?}"),
    }
}

fn google_config(fake: &FakeGoogle) -> my_mail_google::ServiceConfig {
    let retry =
        my_mail_gmail::RetryPolicy::new(3, Duration::from_millis(1), Duration::from_secs(2));
    fake.calendar_config().with_retry(retry)
}

/// Where the fake is. It says so nowhere but in what a developer sees of its settings.
pub(crate) fn google_address(fake: &FakeGoogle) -> url::Url {
    let shown = format!("{:?}", fake.calendar_config());
    let port = shown.split("port: Some(").nth(1).unwrap();
    let port = port.split(')').next().unwrap();
    format!("http://127.0.0.1:{port}/calendar/v3/")
        .parse()
        .unwrap()
}

fn graph_person(address: &str) -> Value {
    json!({"type": "required", "emailAddress": {"name": "", "address": address}})
}

fn file_of(id: &RemoteId) -> &str {
    id.as_str().rsplit('/').next().unwrap()
}

fn rewrite(fake: &FakeDav, id: &RemoteId, change: impl FnOnce(&str) -> String) {
    let name = file_of(id);
    let text = fake.text("work", name).unwrap();
    fake.put("work", name, change(&text));
}

fn dav_fault(mishap: Mishap) -> DavFault {
    match mishap {
        Mishap::LostAnswer => DavFault::LostAnswer,
        Mishap::Refused => DavFault::LostRequest,
        Mishap::Denied => DavFault::status(403),
    }
}
