//! A made-up server, and what the core does between it and the store. It counts by days alone, on the clock of UTC: how
//! real rules and zones are counted is the provider's and tested there.

use std::collections::BTreeMap;

use my_mail_model::{
    AccountId, CalendarOutcome, CalendarRecord, CalendarRights, CalendarWork, Changeable, Clock,
    Counting, CutSince, Day, Description, EventCall, EventDraft, EventId, EventKind, EventNews,
    EventOutcome, EventRecord, EventSaved, EventSeen, EventTime, EventWish, EventWork, Kept,
    LocalTime, MoveCall, MoveOutcome, Moved, NewItemKey, OccurrenceKey, OccurrenceRow,
    OccurrenceTime, RemoteCalendar, RemoteId, RepeatEnd, RepeatOn, RepeatRule, Repeats,
    StoredEvent, Telling, Timestamp, Told,
};

use super::super::*;
use crate::Store;
use crate::testing::add_account;

pub(super) const DAY: i64 = 86_400_000;
const HOUR: i64 = 3_600_000;
/// Every event lies within so many days from day 0.
pub(super) const DAYS: i64 = 40;
/// Where the first window ends and the second begins, at a server that counts.
const SPLIT: i64 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// The server counts: every occurrence is an event with an id of its own, and lists have no description.
    There,
    /// We count; an occurrence that differs is an event with an id of its own.
    Apart,
    /// We count; everything of a series is one file, and has one id.
    Files,
}

/// One event or series at the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Item {
    pub(super) calendar: usize,
    pub(super) title: String,
    /// The hour from day 0 the first one begins.
    pub(super) start: i64,
    /// Every how many days, and how often.
    pub(super) repeats: Option<(i64, i64)>,
    /// By the hour an occurrence was planned for: another title and hour, or none for one that was left out.
    pub(super) own: BTreeMap<i64, Option<(String, i64)>>,
    version: u32,
    /// Who changed it last was not us.
    is_foreign: bool,
    /// The versions somebody else wrote last: of all of it, and by the hour an occurrence was planned for.
    foreign: BTreeMap<Option<i64>, u32>,
    /// The words about it.
    pub(super) about: String,
}

pub(super) struct Server {
    kind: Kind,
    pub(super) calendars: Vec<String>,
    pub(super) items: BTreeMap<String, Item>,
    /// What changed, by calendar and number, in order.
    log: Vec<(usize, String)>,
    /// What every call came to that arrived, by its text: the second time it is the same one.
    arrived: BTreeMap<String, Result<String, ()>>,
    next: u32,
}

pub(super) fn hour_of(at: Timestamp) -> i64 {
    at.unix_millis().div_euclid(HOUR)
}

pub(super) fn moment(hour: i64) -> Timestamp {
    Timestamp::from_unix_millis(hour * HOUR)
}

pub(super) fn time(hour: i64) -> EventTime {
    let at = |hour| (LocalTime::in_utc(moment(hour)).unwrap(), Clock::Utc);
    EventTime::Timed {
        start: at(hour),
        end: at(hour + 1),
    }
}

fn hour(time: &EventTime) -> i64 {
    match time {
        EventTime::Timed { start, .. } => hour_of(start.0.as_utc()),
        EventTime::AllDay { first, .. } => i64::from(first.epoch_days()) * 24,
    }
}

pub(super) fn key(hour: i64) -> OccurrenceKey {
    OccurrenceKey::at(moment(hour)).unwrap()
}

fn key_hour(key: OccurrenceKey) -> i64 {
    match key {
        OccurrenceKey::Utc(at) => hour_of(at.as_utc()),
        other => panic!("{other:?}"),
    }
}

pub(super) fn id(text: &str) -> RemoteId {
    text.parse().unwrap()
}

impl Item {
    pub(super) fn new(
        calendar: usize,
        title: &str,
        start: i64,
        repeats: Option<(i64, i64)>,
    ) -> Self {
        Self {
            calendar,
            title: title.to_owned(),
            start,
            repeats,
            own: BTreeMap::new(),
            version: 1,
            is_foreign: true,
            foreign: BTreeMap::new(),
            about: format!("about {title}"),
        }
    }

    /// The hours its occurrences were planned for.
    pub(super) fn planned(&self) -> Vec<i64> {
        match self.repeats {
            None => vec![self.start],
            Some((every, times)) => (0..times)
                .map(|one| self.start + one * every * 24)
                .collect(),
        }
    }

    /// What is on the screen of it: title and hour.
    fn shown(&self) -> Vec<(String, i64)> {
        self.planned()
            .into_iter()
            .filter_map(|planned| match self.own.get(&planned) {
                None => Some((self.title.clone(), planned)),
                Some(own) => own.clone(),
            })
            .collect()
    }

    fn kind(&self) -> EventKind {
        self.repeats.map_or(EventKind::Single, |(every, times)| {
            EventKind::Series(Repeats::By(rule(every, times)))
        })
    }
}

pub(super) fn rule(every: i64, times: i64) -> RepeatRule {
    RepeatRule {
        every: u32::try_from(every).unwrap(),
        on: RepeatOn::Days,
        ends: RepeatEnd::After(u32::try_from(times).unwrap()),
    }
}

pub(super) fn record(id: &RemoteId, title: &str, start: i64, kind: EventKind) -> EventRecord {
    let draft = EventDraft {
        time: time(start),
        says: EventWish {
            title: Some(title.to_owned()),
            ..EventWish::default()
        },
    };
    EventRecord {
        kind,
        changeable: Changeable::All,
        ..EventRecord::of_draft(id.clone(), &draft, &[])
    }
}

impl Server {
    fn part_id(&self, series: &str, planned: i64) -> String {
        match self.kind {
            Kind::Files => series.to_owned(),
            Kind::There | Kind::Apart => format!("{series}@{planned}"),
        }
    }

    /// Everything of an item as news. A list of a server that counts says no description, and names a part only.
    pub(super) fn news(&self, name: &str, is_whole: bool) -> Vec<EventNews> {
        let Some(item) = self.items.get(name) else {
            return vec![EventNews::Removed(id(name))];
        };
        let stored = |event: EventRecord, of: &str| {
            let version = item.version.to_string();
            let mut event = EventRecord {
                version: Some(version.parse().unwrap()),
                ..event
            };
            let has_text = self.kind != Kind::There || is_whole;
            event.description = has_text.then(|| Description::Plain(item.about.clone()));
            let is_with = self.kind == Kind::Files && event.key().is_some();
            EventNews::Event(Box::new(StoredEvent {
                event,
                kept: (!is_with).then(|| Kept::new(format!("{of}|{version}"))),
                kept_with: is_with.then(|| id(of)),
            }))
        };
        let mut news = Vec::new();
        if self.kind == Kind::Files {
            news.push(EventNews::Replaced(id(name)));
        }
        let root = record(&id(name), &item.title, item.start, item.kind());
        // Where the server counts, a list names occurrences, and their series only when it is asked for.
        if self.kind != Kind::There || item.repeats.is_none() || is_whole {
            news.push(stored(root, name));
        }
        if item.repeats.is_none() {
            return news;
        }
        for planned in item.planned() {
            let own = item.own.get(&planned);
            let differs = own.is_some();
            let (title, at) = match own {
                Some(None) => {
                    news.push(EventNews::LeftOut {
                        series: id(name),
                        key: key(planned),
                    });
                    continue;
                }
                Some(Some(own)) => own.clone(),
                None if self.kind == Kind::There && !is_whole => (item.title.clone(), planned),
                None => continue,
            };
            let part = self.part_id(name, planned);
            let kind = EventKind::Occurrence {
                series: id(name),
                key: key(planned),
                differs,
            };
            news.push(stored(record(&id(&part), &title, at, kind), name));
        }
        news
    }

    /// What the list of one window says of an item that is there. Where the server counts, each names what lies in it, and says of
    /// what does not that it is gone, whoever else has it.
    fn listed(&self, name: &str, window: &CalendarWindow) -> Vec<EventNews> {
        let news = self.news(name, false);
        if self.kind != Kind::There {
            return news;
        }
        let is_in = |event: &EventRecord| {
            event
                .moments
                .is_some_and(|(from, until)| from < window.until && until > window.from)
        };
        news.into_iter()
            .map(|one| match one {
                EventNews::Event(stored) if !is_in(&stored.event) => {
                    EventNews::Removed(stored.event.id)
                }
                other => other,
            })
            .collect()
    }

    /// Whether a call was done.
    fn has_arrived(&self, asked: &AskedItem) -> bool {
        self.arrived.contains_key(&format!("{:?}", asked.call))
    }

    fn touch(&mut self, name: &str, is_foreign: bool) {
        self.next += 1;
        if let Some(item) = self.items.get_mut(name) {
            item.version = self.next;
            item.is_foreign = is_foreign;
        }
    }

    /// A change of ours was done, nobody heard so, and then it was refused: what stands there now can't be told from somebody else's.
    pub(super) fn cannot_be_told(&mut self, name: &str) {
        if let Some(item) = self.items.get_mut(name) {
            item.is_foreign = true;
        }
    }

    /// Something was changed by somebody else.
    pub(super) fn change(&mut self, name: &str, change: impl FnOnce(&mut Item)) {
        let before = self.items.get(name).unwrap().calendar;
        let was = self.items.get(name).unwrap().clone();
        let old = was.planned();
        change(self.items.get_mut(name).unwrap());
        self.touch(name, true);
        let item = self.items.get_mut(name).unwrap();
        if (&item.title, item.start, item.repeats, &item.about)
            != (&was.title, was.start, was.repeats, &was.about)
        {
            item.foreign.insert(None, item.version);
        }
        for (planned, own) in &item.own {
            if was.own.get(planned) != Some(own) {
                item.foreign.insert(Some(*planned), item.version);
            }
        }
        self.gone_parts(before, name, &old);
        self.log.push((before, name.to_owned()));
    }

    /// The occurrences a list does not name any more are said to be gone.
    fn gone_parts(&mut self, calendar: usize, name: &str, old: &[i64]) {
        let now = self.items.get(name).map(Item::planned).unwrap_or_default();
        if self.kind != Kind::Files {
            for planned in old.iter().filter(|planned| !now.contains(planned)) {
                self.log.push((calendar, format!("{name}@{planned}")));
            }
        }
    }

    pub(super) fn create(&mut self, item: Item) -> String {
        self.next += 1;
        let name = format!("e{}", self.next);
        self.log.push((item.calendar, name.clone()));
        self.items.insert(name.clone(), item);
        self.touch(&name, true);
        name
    }

    pub(super) fn delete(&mut self, name: &str) {
        let item = self.items.remove(name).unwrap();
        self.gone_parts(item.calendar, name, &item.planned());
        self.log.push((item.calendar, name.to_owned()));
    }

    /// What a server that puts back what was changed by itself does to a series that moved.
    fn restart(item: &mut Item) {
        item.own.clear();
    }
}

/// Everything around the store.
pub(super) struct World {
    pub(super) kind: Kind,
    pub(super) server: Server,
    pub(super) root: tempfile::TempDir,
    pub(super) store: Store,
    pub(super) account: AccountId,
    /// Another account, with one calendar: the third.
    pub(super) far: AccountId,
    pub(super) calendars: Vec<my_mail_model::CalendarId>,
    pub(super) now: i64,
    /// Every call as it was made first.
    made: BTreeMap<i64, ItemCall>,
    /// By change: the version the user saw when they made it.
    seen: BTreeMap<i64, u32>,
    keys: u128,
}

pub(super) fn calendar_record(name: &str, is_main: bool) -> CalendarRecord {
    CalendarRecord {
        calendar: RemoteCalendar {
            id: id(name),
            version: None,
            name: name.to_owned(),
            colour: None,
            is_main,
            is_own: true,
            rights: CalendarRights {
                change: true,
                ..CalendarRights::default()
            },
        },
        keeps_colour: false,
        usual_reminders: Vec::new(),
        makes_links: None,
    }
}

pub(super) fn window(from: i64, until: i64, is_main: bool) -> WindowWish {
    WindowWish {
        from: Timestamp::from_unix_millis(from * DAY),
        until: Timestamp::from_unix_millis(until * DAY),
        zone: "Etc/UTC".to_owned(),
        rules: "1".to_owned(),
        is_main,
        begins_anew: false,
    }
}

pub(super) fn span(from: i64, until: i64) -> ViewSpan {
    ViewSpan {
        from: Timestamp::from_unix_millis(from * DAY),
        until: Timestamp::from_unix_millis(until * DAY),
        first: Day::from_epoch_days(from).unwrap(),
        end: Day::from_epoch_days(until).unwrap(),
    }
}

impl World {
    pub(super) async fn new(kind: Kind) -> Self {
        Self::with_windows(kind, false).await
    }

    /// `is_split`: where the server counts, each calendar is read in two windows, each with its own cursor.
    pub(super) async fn with_windows(kind: Kind, is_split: bool) -> Self {
        let is_split = is_split && kind == Kind::There;
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path().to_owned()).await.unwrap();
        let [account, far] = store
            .call(move |connection, _| {
                let accounts = [1, 2].map(|number| add_account(connection, number).id);
                // As an account of another provider would be: my-mail counts.
                let is_at = match kind {
                    Kind::There => None,
                    Kind::Apart => Some("provider = 'google', access = 'gmail', identity = id"),
                    Kind::Files => {
                        Some("provider = 'mail_server', access = 'imap', identity = 'imap.example.com/' || id")
                    },
                };
                if let Some(is_at) = is_at {
                    connection
                        .execute_batch(&format!(
                            "UPDATE accounts SET {is_at}, kind = NULL, tenant_id = NULL, object_id = NULL"
                        ))
                        .unwrap();
                }
                Ok(accounts)
            })
            .await
            .unwrap();
        let names = ["main", "other"];
        let records = names.map(|name| calendar_record(name, name == "main"));
        store
            .put_calendars(account, records.to_vec(), 0, moment(0))
            .await
            .unwrap();
        store
            .put_calendars(far, vec![calendar_record("far", true)], 0, moment(0))
            .await
            .unwrap();
        let calendars: Vec<_> = store
            .calendars()
            .await
            .unwrap()
            .iter()
            .map(|one| one.id)
            .collect();
        for calendar in &calendars {
            let until = if is_split { SPLIT } else { DAYS + 40 };
            for (from, until, is_main) in [(-10, until, true), (until, DAYS + 40, false)] {
                if from < until {
                    store
                        .put_calendar_window(*calendar, window(from, until, is_main), moment(0))
                        .await
                        .unwrap();
                }
            }
            let windows = store.calendar_windows(*calendar).await.unwrap();
            assert_eq!(windows.len(), if is_split { 2 } else { 1 });
        }
        Self {
            kind,
            server: Server {
                kind,
                calendars: ["main", "other", "far"].map(str::to_owned).to_vec(),
                items: BTreeMap::new(),
                log: Vec::new(),
                arrived: BTreeMap::new(),
                next: 0,
            },
            root,
            store,
            account,
            far,
            calendars,
            now: 1,
            made: BTreeMap::new(),
            seen: BTreeMap::new(),
            keys: 0,
        }
    }

    pub(super) fn tick(&mut self) -> Timestamp {
        self.now += 1;
        Timestamp::from_unix_millis(self.now)
    }

    pub(super) fn key(&mut self) -> NewItemKey {
        self.keys += 1;
        NewItemKey::from_stored(
            &format!("{:032x}", self.keys),
            Timestamp::from_unix_millis(1),
        )
        .unwrap()
    }

    /// my-mail is ended and started again.
    pub(super) async fn restart(&mut self) {
        let old = self.store.clone();
        old.close().await.unwrap();
        self.store = Store::open(self.root.path().to_owned()).await.unwrap();
        self.after_start().await;
    }

    /// The work of every account begins.
    async fn after_start(&self) {
        for account in [self.account, self.far] {
            self.store.item_changes_after_start(account).await.unwrap();
        }
    }

    /// One page of a calendar's changes, of so many entries. A cursor is `f<place>` in a reading from the start and `d<place>`
    /// in the log.
    pub(super) async fn page(&mut self, calendar: usize, which: usize, size: usize) -> bool {
        let windows = self
            .store
            .calendar_windows(self.calendars[calendar])
            .await
            .unwrap();
        let window = windows[which % windows.len()].clone();
        let cursor = window.cursor.clone();
        let is_first = cursor.is_none();
        let cursor = cursor.unwrap_or_else(|| format!("f-{}", self.server.log.len()));
        let (full, rest) = cursor.split_at(1);
        let page = if full == "f" {
            // After this entry of this event: a page stands where it stood, whatever became of the others meanwhile.
            let (place, log) = rest.rsplit_once('-').unwrap();
            let after = place
                .split_once('/')
                .map(|(name, part)| (name.to_owned(), part.parse::<usize>().unwrap()));
            let mut all = Vec::new();
            for (name, item) in &self.server.items {
                if item.calendar == calendar {
                    let news = self.server.listed(name, &window).into_iter();
                    let news = news
                        .filter(|news| !matches!(news, EventNews::Removed(_)))
                        .enumerate();
                    all.extend(news.map(|(part, news)| ((name.clone(), part), news)));
                }
            }
            all.retain(|(place, _)| after.as_ref().is_none_or(|after| place > after));
            // A file is never torn.
            let size = if self.kind == Kind::Files {
                all.len()
            } else {
                size
            };
            let has_more = size < all.len();
            all.truncate(size);
            let last = all.last().map(|((name, part), _)| format!("{name}/{part}"));
            let news = all.into_iter().map(|(_, news)| news).collect();
            CalendarPage {
                news,
                cursor: if has_more {
                    format!("f{}-{log}", last.unwrap_or_default())
                } else {
                    format!("d{log}")
                },
                is_full: true,
                begins: is_first,
                unnamed: 0,
                has_more,
                stuck: Vec::new(),
            }
        } else {
            let place: usize = rest.parse().unwrap();
            let end = (place + size).min(self.server.log.len());
            let mut names: Vec<String> = Vec::new();
            for (of, name) in &self.server.log[place..end] {
                if *of == calendar && !names.contains(name) {
                    names.push(name.clone());
                }
            }
            let news = names
                .iter()
                .flat_map(|name| match self.server.items.get(name) {
                    Some(item) if item.calendar == calendar => self.server.listed(name, &window),
                    // Another calendar has it now, or nobody; one occurrence can be there again.
                    _ if name.contains('@') && self.is_planned(name, calendar) => Vec::new(),
                    _ => vec![EventNews::Removed(id(name))],
                })
                .collect();
            CalendarPage {
                news,
                cursor: format!("d{end}"),
                is_full: false,
                begins: false,
                unnamed: 0,
                has_more: end < self.server.log.len(),
                stuck: Vec::new(),
            }
        };
        let has_more = page.has_more;
        let now = self.tick();
        assert!(
            self.store
                .apply_calendar_page(window.id, page, now)
                .await
                .unwrap()
        );
        has_more
    }

    fn is_planned(&self, part: &str, calendar: usize) -> bool {
        let (series, planned) = part.split_once('@').unwrap();
        let planned: i64 = planned.parse().unwrap();
        self.server
            .items
            .get(series)
            .is_some_and(|item| item.calendar == calendar && item.planned().contains(&planned))
    }

    /// A whole round: as long as there is more, and after a reading from the start what changed since it began.
    pub(super) async fn sync(&mut self) {
        for calendar in 0..self.calendars.len() {
            let windows = self.store.calendar_windows(self.calendars[calendar]);
            for which in 0..windows.await.unwrap().len() {
                for _ in 0..2 {
                    while self.page(calendar, which, 7).await {}
                }
            }
        }
    }

    /// The other account is removed.
    pub(super) async fn remove_far(&mut self) {
        let far = self.far;
        self.store
            .step(move |db| {
                db.run(
                    "UPDATE accounts SET removal_pending = 1 WHERE id = ?1",
                    [far.to_string()],
                )
            })
            .await
            .unwrap();
        self.store.remove_account(far).await.unwrap();
        self.calendars.truncate(2);
    }

    /// Reads a calendar from the start.
    pub(super) async fn anew(&mut self, calendar: usize, which: usize) {
        let windows = self
            .store
            .calendar_windows(self.calendars[calendar])
            .await
            .unwrap();
        let window = windows[which % windows.len()].id;
        self.store.read_calendar_anew(window).await.unwrap();
    }

    /// Counts what has to be, as the core does with the provider.
    pub(super) async fn count(&mut self) {
        for one in self.store.events_to_count(1000).await.unwrap() {
            let rows = counted(&one.what);
            let counted = Counted {
                rows,
                is_cut_off: false,
                is_unknown: false,
            };
            assert!(
                self.store
                    .put_occurrences(one.event, one.revision, counted)
                    .await
                    .unwrap()
            );
        }
        assert_eq!(self.store.events_to_count(1).await.unwrap(), []);
    }

    /// What is to be read whole. Each says where it is.
    pub(super) async fn to_read(&self) -> Vec<EventId> {
        let all = self.store.events_to_read(100).await.unwrap();
        for one in &all {
            let which = self.calendars.iter().position(|id| *id == one.calendar);
            let which = which.unwrap();
            let expected = if which == 2 { self.far } else { self.account };
            assert_eq!(one.account, expected);
            assert_ne!(one.id.as_str(), "");
        }
        all.into_iter().map(|one| one.event).collect()
    }

    /// Reads whole what came by our own calls.
    pub(super) async fn read_whole(&mut self) {
        for event in self.to_read().await {
            let Some(open) = self.store.open_event(event, None).await.unwrap() else {
                continue;
            };
            let calendar = self
                .calendars
                .iter()
                .position(|one| *one == open.calendar)
                .unwrap();
            let name = open.event.id.as_str().split('@').next().unwrap().to_owned();
            let is_here = |item: &Item| item.calendar == calendar;
            let is_elsewhere = self
                .server
                .items
                .get(&name)
                .is_some_and(|item| !is_here(item));
            let news = self.server.news(&name, true);
            let news: Vec<_> = news
                .into_iter()
                .filter(|news| !is_elsewhere || matches!(news, EventNews::Removed(_)))
                .collect();
            self.store
                .put_read_event(open.calendar, news)
                .await
                .unwrap();
        }
    }

    /// Asks for one change whose turn it is. What becomes of it is told by `fate`.
    pub(super) async fn ask(&mut self, which: usize, fate: Fate) -> bool {
        let now = self.tick();
        let due = self.store.items_to_ask(now).await.unwrap();
        if due.is_empty() {
            return false;
        }
        let one = due[which % due.len()].clone();
        if one.has_to_be_planned {
            // As the engine does: what the plan is made from is stored first.
            let name = Self::meant(&one.call);
            let is_there = |item: &Item| Some(self.calendars[item.calendar]) == one.calendar;
            if self.server.items.get(&name).is_some_and(is_there) {
                let news = self.server.news(&name, true);
                let calendar = one.calendar.unwrap();
                self.store.put_read_event(calendar, news).await.unwrap();
            }
            let kept = self.plan(&one.call);
            let end = self.store.plan_item_change(one.id, kept).await.unwrap();
            if end != ItemEnd::GoesOn {
                return true;
            }
        }
        let Some(asked) = self.store.ask_item_change(one.id, now).await.unwrap() else {
            // It was made without knowing what somebody else wrote: the user is asked, and nothing goes out.
            let waiting = self.store.waiting_items().await.unwrap();
            let change = waiting.iter().find(|change| change.id == one.id);
            assert_eq!(change.unwrap().state, ItemState::Question);
            return true;
        };
        // The same value every time, whatever happened in between.
        if let Some(before) = self.made.get(&one.id.raw()) {
            assert_eq!(before, &asked.call);
        }
        self.made.insert(one.id.raw(), asked.call.clone());
        if fate == Fate::LostRequest {
            self.again(one.id).await;
            return true;
        }
        if fate == Fate::Refused && !self.server.has_arrived(&asked) {
            self.store
                .item_change_failed(one.id, "refused".to_owned())
                .await
                .unwrap();
            return true;
        }
        let theirs = self.server.newer_than(&asked, self.seen.get(&one.id.raw()));
        let outcome = self.server.call(&asked);
        let is_written = matches!(
            outcome,
            ItemOutcome::Event(EventOutcome::Done(_) | EventOutcome::Cut { .. })
        );
        assert!(
            !(theirs && is_written),
            "what somebody else wrote is gone, and nobody was asked: {:?}",
            asked.call
        );
        if fate == Fate::LostAnswer {
            self.again(one.id).await;
            return true;
        }
        let end = self
            .store
            .item_change_done(one.id, outcome, None, now)
            .await
            .unwrap();
        assert_ne!(end, ItemEnd::Unknown);
        true
    }

    async fn again(&mut self, id: my_mail_model::ItemChangeId) {
        // Sometimes nobody lives to write down that it failed.
        if self.now % 3 == 0 {
            self.restart().await;
        } else {
            let now = Timestamp::from_unix_millis(self.now);
            self.store
                .item_change_again(id, now, None, false)
                .await
                .unwrap();
        }
    }

    /// The user was asked, and wants what they wished: from what is there now.
    pub(super) async fn keep_mine(&mut self, one: &crate::WaitingItem) {
        // An occurrence with an id of its own is read with its series.
        let meant = Self::meant(&one.call);
        let name = meant.split('@').next().unwrap();
        let news = self.server.news(name, true);
        let calendar = self.calendars[0];
        self.store.put_read_event(calendar, news).await.unwrap();
        let kept = self.kept_for(&one.call, one.event.unwrap()).await;
        // They know of everything that is there by now.
        let version = kept.as_ref().and_then(|kept| kept.as_str().split_once('|'));
        let version = version.map_or(0, |(_, version)| version.parse().unwrap());
        for waiting in self.store.waiting_items().await.unwrap() {
            // And see it with all their changes that still wait.
            if waiting.id >= one.id {
                self.seen.insert(waiting.id.raw(), version);
            }
        }
        let anew = self
            .store
            .replace_item_change(one.id, one.call.clone(), kept);
        assert!(anew.await.unwrap());
    }

    fn meant(call: &ItemCall) -> String {
        match call {
            ItemCall::Event(call) => call.work.seen().unwrap().id.as_str().to_owned(),
            ItemCall::Move(call) => call.event.as_str().to_owned(),
            ItemCall::Calendar(_) | ItemCall::Contact(_) => panic!("it has no plan"),
        }
    }

    fn plan(&self, call: &ItemCall) -> Kept {
        let name = Self::meant(call);
        let version = self.server.items.get(&name).map_or(0, |item| item.version);
        Kept::new(format!("{name}|{version}"))
    }

    pub(super) async fn view(&self) -> Vec<ViewRow> {
        self.store
            .calendar_view(span(-10, DAYS + 40))
            .await
            .unwrap()
            .rows
    }

    /// What is on the screen: calendar, title and hour.
    pub(super) async fn screen(&self) -> Vec<(usize, String, i64)> {
        let mut screen: Vec<_> = self
            .view()
            .await
            .into_iter()
            .map(|row| {
                let calendar = self
                    .calendars
                    .iter()
                    .position(|one| *one == row.calendar)
                    .unwrap();
                let OccurrenceTime::Timed(from, _) = row.time else {
                    panic!("on whole days");
                };
                (calendar, row.title.as_str().to_owned(), hour_of(from))
            })
            .collect();
        screen.sort();
        screen
    }

    pub(super) fn server_screen(&self) -> Vec<(usize, String, i64)> {
        let mut screen: Vec<_> = self
            .server
            .items
            .values()
            // What an account that was removed has is on no screen.
            .filter(|item| item.calendar < self.calendars.len())
            .flat_map(|item| {
                item.shown()
                    .into_iter()
                    .map(|(title, hour)| (item.calendar, title, hour))
            })
            .collect();
        screen.sort();
        screen
    }

    /// What goes with a call about an event that is open: with one about the whole series, that of the series.
    async fn kept_for(&self, call: &ItemCall, event: EventId) -> Option<Kept> {
        let open = self.store.open_event(event, None).await.unwrap()?;
        let is_of_all = match call {
            ItemCall::Event(call) => call
                .work
                .seen()
                .is_some_and(|seen| seen.occurrence.is_none()),
            ItemCall::Move(_) => true,
            ItemCall::Calendar(_) | ItemCall::Contact(_) => false,
        };
        match open.series.filter(|_| is_of_all) {
            Some(series) => self
                .store
                .open_event(series, None)
                .await
                .unwrap()
                .and_then(|series| series.kept),
            None => open.kept,
        }
    }

    pub(super) async fn add(
        &mut self,
        call: ItemCall,
        event: Option<EventId>,
        due_at: Option<Timestamp>,
    ) -> ItemsAdded {
        let kept = match event {
            Some(event) => self.kept_for(&call, event).await,
            None => None,
        };
        let calendar = match &call {
            ItemCall::Event(call) => Some(&call.calendar),
            ItemCall::Move(call) => Some(&call.from),
            ItemCall::Calendar(_) | ItemCall::Contact(_) => None,
        };
        let is_far = calendar.is_some_and(|calendar| calendar.as_str() == "far");
        let seen = kept.as_ref().and_then(|kept| {
            let (_, version) = kept.as_str().split_once('|')?;
            version.parse().ok()
        });
        let change = NewItemChange {
            account: if is_far { self.far } else { self.account },
            call,
            kept,
        };
        let added = self.store.add_item_changes(vec![change], due_at).await;
        let added = added.unwrap();
        if let ItemsAdded::Step(step) = added {
            // What is made here has nothing of anybody else in it.
            self.seen.insert(step, seen.unwrap_or(0));
        }
        added
    }

    pub(super) fn event_call(&mut self, calendar: usize, work: EventWork) -> ItemCall {
        ItemCall::Event(EventCall {
            calendar: id(&self.server.calendars[calendar]),
            work,
            telling: Telling::Nobody,
            at: self.tick(),
        })
    }

    pub(super) async fn create(
        &mut self,
        calendar: usize,
        title: &str,
        start: i64,
        repeats: Option<(i64, i64)>,
    ) -> ItemsAdded {
        let key = self.key();
        let draft = EventDraft {
            time: time(start),
            says: EventWish {
                title: Some(title.to_owned()),
                repeats: repeats.map(|(every, times)| Some(rule(every, times))),
                ..EventWish::default()
            },
        };
        let work = EventWork::Create {
            key,
            draft: Box::new(draft),
        };
        let call = self.event_call(calendar, work);
        self.add(call, None, None).await
    }

    /// As [`Self::create`], and it can be undone until then.
    pub(super) async fn create_held(
        &mut self,
        calendar: usize,
        title: &str,
        start: i64,
        until: Timestamp,
    ) -> ItemsAdded {
        let key = self.key();
        let says = EventWish {
            title: Some(title.to_owned()),
            ..EventWish::default()
        };
        let draft = Box::new(EventDraft {
            time: time(start),
            says,
        });
        let call = self.event_call(calendar, EventWork::Create { key, draft });
        self.add(call, None, Some(until)).await
    }

    /// What is worked out is what comes out when it is worked out again.
    pub(super) async fn check(&self) {
        let (was, is) = self
            .store
            .step(|db| {
                let was = dump(db);
                let mut touched = shown::Touched::default();
                let families: Vec<(i64, String)> = db.all(
                    "SELECT DISTINCT calendar_id, coalesce(series, remote_id) FROM events",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?;
                for (calendar, family) in families {
                    touched.family(calendar, &family);
                }
                shown::work_out(db, touched)?;
                Ok((was, dump(db)))
            })
            .await
            .unwrap();
        for (was, is) in was.iter().zip(&is) {
            assert_eq!(was, is);
        }
        assert_eq!(was.len(), is.len());
        let other = self.store.step(|db| {
            db.count(
                "SELECT count(*) FROM occurrences AS o JOIN events AS e ON e.id = o.event_id WHERE \
                 (o.calendar_id, o.title, o.place, o.show_as, o.privacy, o.answer, o.reminder, o.signs, o.waits) IS NOT \
                 (coalesce(e.shown_in, e.calendar_id), e.title, e.place, e.show_as, e.privacy, e.answer, e.reminder, e.signs, \
                  e.waits)",
                [],
            )
        });
        assert_eq!(other.await.unwrap(), 0, "what is drawn is of the event");
        self.check_month(-2, 14, 2).await;
    }

    /// A month says of each day what a view of that day alone says.
    pub(super) async fn check_month(&self, first: i64, count: i64, most: usize) {
        let month = MonthSpan {
            first: Day::from_epoch_days(first).unwrap(),
            begins: (first..first + count).map(|day| moment(day * 24)).collect(),
            until: moment((first + count) * 24),
            most,
        };
        let month = self.store.calendar_month(month).await.unwrap();
        let mut used = vec![false; month.rows.len()];
        assert_eq!(i64::try_from(month.days.len()).unwrap(), count);
        for (day, one) in (first..).zip(&month.days) {
            let view = self.store.calendar_view(span(day, day + 1)).await.unwrap();
            assert_eq!(one.all, view.rows.len(), "day {day}");
            let shown: Vec<_> = one.shown.iter().map(|at| month.rows[*at].clone()).collect();
            assert_eq!(shown, view.rows[..view.rows.len().min(most)], "day {day}");
            for at in &one.shown {
                used[*at] = true;
            }
        }
        assert!(used.iter().all(|used| *used), "a row no day shows");
        let whole = self
            .store
            .calendar_view(span(first, first + count))
            .await
            .unwrap();
        assert_eq!(
            (month.not_here, month.is_cut_off, month.from_agenda),
            (whole.not_here, whole.is_cut_off, whole.from_agenda)
        );
    }
}

fn dump(db: crate::db::Db<'_>) -> Vec<String> {
    let mut rows: Vec<String> = db
        .all(
            "SELECT json_array(id, calendar_id, remote_id, key, series, shown_in, kind, title, place, all_day, starts, ends, \
             show_as, privacy, answer, reminder, signs, waits, is_hidden, is_ours, counts, to_count, revision) FROM events ORDER BY id",
            [],
            |row| row.get(0),
        )
        .unwrap();
    rows.extend(
        db.all(
            "SELECT json_array(event_id, key, all_day, starts, ends, is_long, is_shown) FROM occurrences ORDER BY event_id, key",
            [],
            |row| row.get::<_, String>(0),
        )
        .unwrap(),
    );
    rows
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fate {
    Fine,
    LostRequest,
    LostAnswer,
    Refused,
}

/// Counts as the provider does: what the server has, with each waiting change laid over it.
fn counted(what: &Counting) -> Vec<OccurrenceRow> {
    let hours = |start: i64, kind: &EventKind| match kind {
        EventKind::Series(Repeats::By(rule)) => {
            let RepeatEnd::After(times) = rule.ends else {
                panic!("{rule:?}");
            };
            (0..i64::from(times))
                .map(|one| start + one * i64::from(rule.every) * 24)
                .collect()
        }
        _ => vec![start],
    };
    let (start, planned, waiting) = match what {
        Counting::Once(time) => (hour(time), vec![hour(time)], &Vec::new()),
        Counting::New {
            time,
            rule,
            waiting,
        } => {
            let kind = rule.map_or(EventKind::Single, |rule| {
                EventKind::Series(Repeats::By(rule))
            });
            (hour(time), hours(hour(time), &kind), waiting)
        }
        Counting::Series { event, waiting } => {
            let start = hour(&event.event.time);
            (start, hours(start, &event.event.kind), waiting)
        }
    };
    let mut rows: Vec<(i64, i64)> = planned.iter().map(|hour| (*hour, *hour)).collect();
    // The hour the first one that is meant is at by now, and by what name.
    let (mut first, mut at) = (start, start);
    for one in waiting {
        let cut = one.work.ends_before().map(key_hour);
        if let Some(cut) = cut {
            rows.retain(|(name, _)| (*name >= cut) == one.is_followed);
            if one.is_followed {
                at += cut - first;
                first = cut;
            }
        }
        let wish = match &one.work {
            EventWork::Change { wish, .. } => wish,
            EventWork::Cut { wish, .. } if one.is_followed => wish,
            _ => continue,
        };
        if let Some(time) = &wish.time {
            let by = hour(time) - at;
            for row in &mut rows {
                row.1 += by;
            }
            at += by;
        }
    }
    rows.into_iter()
        .map(|(name, hour)| OccurrenceRow {
            key: key(name),
            time: OccurrenceTime::Timed(moment(hour), moment(hour + 1)),
            said_by: None,
        })
        .collect()
}

impl Server {
    /// What a call comes to. One that arrived before comes to the same, and changes nothing.
    pub(super) fn call(&mut self, asked: &AskedItem) -> ItemOutcome {
        let text = format!("{:?}", asked.call);
        match &asked.call {
            ItemCall::Event(call) => {
                ItemOutcome::Event(self.event_call(call, asked.kept.as_ref(), text))
            }
            ItemCall::Move(call) => {
                ItemOutcome::Move(self.move_call(call, asked.kept.as_ref(), text))
            }
            ItemCall::Contact(_) => panic!("no calendar server has contacts"),
            ItemCall::Calendar(call) => ItemOutcome::Calendar(match &call.work {
                CalendarWork::Create { name, key, .. } => {
                    let remote = format!("c{}", key.id());
                    if !self.calendars.contains(&remote) {
                        self.calendars.push(remote.clone());
                    }
                    let mut record = calendar_record(&remote, false);
                    record.calendar.name.clone_from(name);
                    CalendarOutcome::Saved {
                        calendar: Box::new(record),
                        is_as_wished: true,
                    }
                }
                CalendarWork::Change { calendar, name, .. } => {
                    let mut record =
                        calendar_record(calendar.as_str(), calendar.as_str() == "main");
                    if let Some(name) = name {
                        record.calendar.name.clone_from(name);
                    }
                    CalendarOutcome::Saved {
                        calendar: Box::new(record),
                        is_as_wished: true,
                    }
                }
                CalendarWork::Delete { calendar } => {
                    let place = self
                        .calendars
                        .iter()
                        .position(|one| one == calendar.as_str());
                    self.items.retain(|_, item| Some(item.calendar) != place);
                    CalendarOutcome::Gone
                }
            }),
        }
    }

    /// Whether the event is still as it was when the change was agreed to. **Only somebody else** can have changed it: that a
    /// later change of ours met an earlier one would be a mistake of the store.
    fn is_as_kept(&self, name: &str, kept: Option<&Kept>) -> bool {
        let kept = kept
            .expect("a change of an event goes with its kept text")
            .as_str();
        let (of, version) = kept.split_once('|').unwrap();
        assert_eq!(of, name, "the kept text of another event");
        let item = &self.items[name];
        let is_same = item.version.to_string() == version;
        assert!(
            is_same || item.is_foreign,
            "a change of ours was not carried over"
        );
        is_same
    }

    /// Whether a call that is still to be done meets something somebody else wrote after the user saw it.
    fn newer_than(&self, asked: &AskedItem, seen: Option<&u32>) -> bool {
        let ItemCall::Event(call) = &asked.call else {
            return false;
        };
        let Some(about) = call.work.seen() else {
            return false;
        };
        let planned = match call.work {
            EventWork::Cut { .. } | EventWork::End { .. } => None,
            _ => Self::planned_of(about),
        };
        match (self.items.get(&Self::series_of(about)), seen) {
            (Some(item), Some(seen)) if !self.has_arrived(asked) => {
                // Whoever acts on all of it acts on each occurrence too.
                // An occurrence with words of its own does not say what its series says now.
                let follows = planned.is_some_and(|one| !item.own.contains_key(&one));
                let mut theirs = item.foreign.iter();
                theirs.any(|(of, version)| {
                    version > seen
                        && (planned.is_none() || *of == planned || (of.is_none() && follows))
                })
            }
            _ => false,
        }
    }

    fn done(news: Vec<EventNews>) -> EventOutcome {
        EventOutcome::Done(saved(news))
    }

    fn ours(&mut self, calendar: usize, name: &str, old: &[i64]) {
        self.touch(name, false);
        self.gone_parts(calendar, name, old);
        self.log.push((calendar, name.to_owned()));
    }

    fn series_of(seen: &EventSeen) -> String {
        seen.id.as_str().split('@').next().unwrap().to_owned()
    }

    fn event_call(&mut self, call: &EventCall, kept: Option<&Kept>, text: String) -> EventOutcome {
        let calendar = self
            .calendars
            .iter()
            .position(|one| one == call.calendar.as_str())
            .unwrap();
        if let EventWork::Create { draft, key } = &call.work {
            assert!(kept.is_none());
            let name = format!("n{}", key.id());
            if !self.arrived.contains_key(&text) {
                let repeats = match draft.says.repeats.flatten() {
                    Some(rule) => {
                        let RepeatEnd::After(times) = rule.ends else {
                            panic!("{rule:?}")
                        };
                        Some((i64::from(rule.every), i64::from(times)))
                    }
                    None => None,
                };
                let title = draft.says.title.clone().unwrap_or_default();
                let made = Item {
                    about: String::new(),
                    ..Item::new(calendar, &title, hour(&draft.time), repeats)
                };
                self.items.insert(name.clone(), made);
                self.ours(calendar, &name, &[]);
                self.arrived.insert(text, Ok(name.clone()));
            } else if !self.items.contains_key(&name) {
                // Made, and deleted by somebody before we heard of it.
                return Self::done(vec![EventNews::Removed(id(&name))]);
            }
            let item = &self.items[&name];
            let title = draft.says.title.as_deref().unwrap_or_default();
            let is_as_wished = item.title == title && item.start == hour(&draft.time);
            return EventOutcome::Done(EventSaved {
                is_as_wished,
                ..saved(self.news(&name, true))
            });
        }
        let seen = call.work.seen().unwrap();
        let name = Self::series_of(seen);
        let has_arrived = self.arrived.contains_key(&text);
        if self
            .items
            .get(&name)
            .is_none_or(|item| item.calendar != calendar)
        {
            return if has_arrived && matches!(call.work, EventWork::Delete { .. }) {
                Self::done(vec![EventNews::Removed(id(&name))])
            } else {
                EventOutcome::Gone
            };
        }
        if !has_arrived {
            // One our own change took away stands on the screen until the next round, and can be acted on until then.
            if !self.has_planned(seen, &name) {
                return EventOutcome::Gone;
            }
            if !self.is_as_kept(&name, kept) {
                return EventOutcome::ChangedElsewhere(self.news(&name, true));
            }
            if !self.apply(call, &name, calendar) {
                return EventOutcome::Gone;
            }
            self.arrived.insert(text, Ok(name.clone()));
        }
        let mut news = self.news(&name, true);
        let is_as_wished = self.is_as_wished(call, &name);
        if let EventWork::Cut { key, .. } = &call.work {
            let new = format!("n{}", key.id());
            if self.items.contains_key(&new) {
                news.extend(self.news(&new, true));
            } else {
                news.push(EventNews::Removed(id(&new)));
            }
            return EventOutcome::Cut {
                saved: EventSaved {
                    is_as_wished,
                    ..saved(news)
                },
                since: CutSince::Nothing,
            };
        }
        EventOutcome::Done(EventSaved {
            is_as_wished,
            ..saved(news)
        })
    }

    /// Whether an event is as it was wished, as the provider says it: of what was wished alone.
    fn is_as_wished(&self, call: &EventCall, name: &str) -> bool {
        let (title, at, wish) = match &call.work {
            EventWork::Change { seen, wish, .. } => {
                let item = &self.items[name];
                let own = Self::planned_of(seen).map(|planned| {
                    let own = item.own.get(&planned).cloned().flatten();
                    own.unwrap_or((item.title.clone(), planned))
                });
                let (title, at) = own.unwrap_or((item.title.clone(), item.start));
                (title, at, wish)
            }
            EventWork::Cut { wish, key, .. } => {
                let Some(item) = self.items.get(&format!("n{}", key.id())) else {
                    return true;
                };
                (item.title.clone(), item.start, wish)
            }
            _ => return true,
        };
        wish.title.as_ref().is_none_or(|wished| *wished == title)
            && wish.time.as_ref().is_none_or(|wished| hour(wished) == at)
    }

    /// The hour the occurrence was planned for that is meant; `None` when it is all of the series.
    fn planned_of(seen: &EventSeen) -> Option<i64> {
        seen.occurrence.map(key_hour).or_else(|| {
            let (_, planned) = seen.id.as_str().split_once('@')?;
            planned.parse().ok()
        })
    }

    fn has_planned(&self, seen: &EventSeen, name: &str) -> bool {
        Self::planned_of(seen).is_none_or(|planned| self.items[name].planned().contains(&planned))
    }

    /// Does what a call says. `false` when the occurrence it means is not there.
    fn apply(&mut self, call: &EventCall, name: &str, calendar: usize) -> bool {
        let seen = call.work.seen().unwrap();
        let planned = Self::planned_of(seen);
        let mut item = self.items[name].clone();
        let old = item.planned();
        if planned
            .is_some_and(|planned| !old.contains(&planned) || item.own.get(&planned) == Some(&None))
        {
            return false;
        }
        match (&call.work, planned) {
            (EventWork::Change { wish, .. }, None) => {
                if let Some(title) = &wish.title {
                    if self.kind == Kind::Files {
                        // In a file one that differs says everything itself, and is written with the series.
                        for (own, _) in item.own.values_mut().flatten() {
                            if *own == item.title {
                                own.clone_from(title);
                            }
                        }
                    }
                    item.title.clone_from(title);
                }
                if let Some(time) = &wish.time {
                    let by = hour(time) - item.start;
                    item.start += by;
                    if by != 0 {
                        Self::restart(&mut item);
                    }
                }
            }
            (EventWork::Change { wish, .. }, Some(planned)) => {
                let (title, at) = item
                    .own
                    .get(&planned)
                    .cloned()
                    .flatten()
                    .unwrap_or((item.title.clone(), planned));
                let title = wish.title.clone().unwrap_or(title);
                let at = wish.time.as_ref().map_or(at, hour);
                item.own.insert(planned, Some((title, at)));
            }
            (EventWork::Delete { .. }, None) => {
                self.items.remove(name);
                self.gone_parts(calendar, name, &old);
                self.log.push((calendar, name.to_owned()));
                return true;
            }
            (EventWork::Delete { .. }, Some(planned)) => {
                item.own.insert(planned, None);
            }
            (EventWork::Cut { wish, key, .. }, Some(planned)) => {
                let (every, times) = item.repeats.unwrap();
                let before = (planned - item.start) / (every * 24);
                let start = wish.time.as_ref().map_or(planned, hour);
                let title = wish.title.clone().unwrap_or_else(|| item.title.clone());
                let mut later = Item::new(calendar, &title, start, Some((every, times - before)));
                later.about.clone_from(&item.about);
                for (planned_then, own) in &item.own {
                    if *planned_then < planned {
                        continue;
                    }
                    // What differs comes along in a file alone.
                    let own = match own {
                        None => None,
                        Some(_) if self.kind != Kind::Files => continue,
                        Some((own, at)) if *own == item.title => Some((title.clone(), *at)),
                        Some(own) => Some(own.clone()),
                    };
                    later.own.insert(planned_then + start - planned, own);
                }
                Self::end(&mut item, planned);
                let new = format!("n{}", key.id());
                self.items.insert(new.clone(), later);
                self.ours(calendar, &new, &[]);
            }
            (EventWork::End { .. }, Some(planned)) => Self::end(&mut item, planned),
            (work, _) => panic!("{work:?}"),
        }
        self.items.insert(name.to_owned(), item);
        self.ours(calendar, name, &old);
        true
    }

    fn end(item: &mut Item, before: i64) {
        let (every, _) = item.repeats.unwrap();
        item.repeats = Some((every, (before - item.start) / (every * 24)));
        item.own.retain(|planned, _| *planned < before);
    }

    /// A move in two stages, as one to another account is.
    fn move_call(&mut self, call: &MoveCall, kept: Option<&Kept>, text: String) -> MoveOutcome {
        let old = call.event.as_str();
        let new = format!("n{}", call.key.id());
        let to = self
            .calendars
            .iter()
            .position(|one| one == call.to.as_str())
            .unwrap();
        let kept_text = kept.unwrap().as_str().to_owned();
        if kept_text == "second" {
            if let Some(item) = self.items.remove(old) {
                self.gone_parts(item.calendar, old, &item.planned());
                self.log.push((item.calendar, old.to_owned()));
            }
            let there = if self.items.contains_key(&new) {
                self.news(&new, true)
            } else {
                vec![EventNews::Removed(id(&new))]
            };
            return MoveOutcome::Done(Box::new(Moved {
                here: vec![EventNews::Removed(id(old))],
                there,
                told_here: Told::Nobody,
                told_there: Told::Nobody,
                is_as_wished: true,
            }));
        }
        if !self.arrived.contains_key(&text) {
            if !self.items.contains_key(old) {
                return MoveOutcome::Gone;
            }
            if !self.is_as_kept(old, kept) {
                return MoveOutcome::ChangedElsewhere(self.news(old, true));
            }
            let item = Item {
                calendar: to,
                ..self.items[old].clone()
            };
            self.items.insert(new.clone(), item);
            self.ours(to, &new, &[]);
            self.arrived.insert(text, Ok(new));
        }
        MoveOutcome::GoesOn(Kept::new("second".to_owned()))
    }
}

pub(super) fn saved(news: Vec<EventNews>) -> EventSaved {
    EventSaved {
        news,
        told: Told::Nobody,
        is_as_wished: true,
    }
}
