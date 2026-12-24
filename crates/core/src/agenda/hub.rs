//! The agenda's hub: one task that holds what is known of every calendar.
//!
//! **Reading.** Each calendar is read as a whole, from yesterday to two weeks ahead, every
//! [`EVERY`], and sooner when something says that it is different: mail about a meeting, an answer
//! that was sent, "Try again", the connection that is back, the computer that woke, a clock that was
//! set, the agenda that is opened. One reading per account at a time, through the client the rest
//! of the core uses for the mailbox, so its limits hold for all together. After a failure it waits
//! longer each time. Two weeks are kept although eight days are shown, so that a week without a
//! connection still has its agenda.
//!
//! **Telling.** After everything that happens the agenda, the card and the open details are made
//! again, and told when they are not what was told last. Between those the hub sleeps until the next
//! moment at which one of them says something else ([`days::next_change`]); there is no timer that
//! ticks, but for the minute while the agenda is on the screen.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use my_mail_graph::{AgendaItem, ErrorKind, EventId, GraphError, TimeSpan, TokenProblem};
use my_mail_model::{AccountId, EmailAddress, ServerId, Timestamp};
use my_mail_store::{CalendarEntry, KeptAgenda, KeptSeries, Store, StoreError};
use my_mail_sync::Connectivity;
use tokio::sync::{mpsc, watch};
use tokio::task::{AbortHandle, JoinSet};
use url::Url;

use super::card::card;
use super::clock::{Clock, Now};
use super::days::{self, Here, Item, Span};
use super::view::{
    AccountTrouble, Agenda, AgendaCommand, AgendaEvent, AsOf, Card, CardContent, EventDetails,
    EventKey, Known, LinkText, RepeatPattern, Repeats, Trouble,
};
use super::{Input, Parts, join, map};
use crate::accounts::ParentWindow;
use crate::accounts::tokens::Mailboxes;
use crate::event::EventSink;
use crate::mail::Mailbox;
use crate::mail::clients::Clients;
use crate::reading::Desktop;
use crate::{Event, Settings};

const MINUTE: i64 = 60_000;
const DAY: i64 = 24 * 60 * MINUTE;

/// How often a calendar is read: as often as Outlook's own would be seen to change, and one request
/// each time for most people.
const EVERY: i64 = 5 * MINUTE;
/// A calendar that was read this long ago is no longer said to be current.
const STALE: i64 = 15 * MINUTE;
/// How soon after news about a meeting its calendar is read: news often come together, and the
/// calendar's side of it takes a moment at Microsoft's.
const AFTER_NEWS: i64 = 3_000;
/// When somebody looks, a calendar read this long ago is read again.
const FRESH: i64 = MINUTE;
/// The wait after a failure; it doubles with each in a row.
const RETRY: i64 = MINUTE;
const LONGEST_RETRY: i64 = 30 * MINUTE;
/// How long after "this account has no calendar" it is asked again.
const NO_CALENDAR_RETRY: i64 = 60 * MINUTE;
/// How long what is known of a series' repeating is taken as it is.
const SERIES_FRESH: i64 = DAY;
/// Not by itself.
const NEVER: i64 = i64::MAX;

/// What is read: from this much before today to this much after.
const BEFORE: i32 = 1;
const AFTER: i32 = 15;

/// An account's calendar.
struct Calendar<M> {
    mailbox: M,
    address: Option<EmailAddress>,
    kept: Option<KeptAgenda>,
    trouble: Option<Trouble>,
    /// When it is read next, on the steady clock.
    due: i64,
    failures: u32,
    /// The reading that is going on.
    reading: Option<Reading>,
    /// The question how a series repeats, for the details that were opened last.
    asking: Option<Asking>,
    /// Something changed while it was read: read it again.
    again: bool,
}

/// A request that is going on. It ends with this: nothing is asked for an account that left, or with
/// a sign-in that was replaced.
struct Asking(AbortHandle);

impl Drop for Asking {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// A reading of the calendar.
struct Reading {
    number: u64,
    /// The network went away after it was asked, and is not known to be back: how it goes says nothing
    /// about the connection there is now.
    overtaken: bool,
    _asking: Asking,
}

/// Work that ran beside the hub.
enum Done {
    Read {
        account: AccountId,
        number: u64,
        span: (Timestamp, Timestamp),
        result: Result<Vec<AgendaItem>, GraphError>,
    },
    Series {
        account: AccountId,
        series: ServerId,
        result: Result<Option<RepeatPattern>, GraphError>,
    },
    Link {
        event: EventKey,
        link: LinkText,
        opened: bool,
    },
}

/// What is known of how a series repeats.
#[derive(Clone)]
struct Series {
    pattern: Option<RepeatPattern>,
    read_at: Timestamp,
}

pub(super) struct Hub<M, D, C> {
    store: Store,
    clients: Clients<M>,
    mailboxes: watch::Receiver<Mailboxes<M>>,
    network: watch::Receiver<Connectivity>,
    settings: watch::Receiver<Settings>,
    desktop: Arc<D>,
    clock: C,
    events: EventSink,
    calendars: BTreeMap<AccountId, Calendar<M>>,
    /// The accounts in the user's order.
    order: Vec<AccountId>,
    items: Vec<Item>,
    series: HashMap<(AccountId, ServerId), Series>,
    work: JoinSet<Done>,
    readings: u64,
    shown: bool,
    open: Option<EventKey>,
    told_agenda: Option<Agenda>,
    told_card: Option<Card>,
    told_details: Option<EventDetails>,
    told_minute: Option<i64>,
    seen: Now,
}

impl<M: Mailbox, D: Desktop, C: Clock> Hub<M, D, C> {
    pub(super) fn new(parts: Parts<M, D, C>) -> Self {
        let seen = parts.clock.now();
        Self {
            store: parts.store,
            clients: parts.clients,
            mailboxes: parts.mailboxes,
            network: parts.network,
            settings: parts.settings,
            desktop: Arc::new(parts.desktop),
            clock: parts.clock,
            events: parts.events,
            calendars: BTreeMap::new(),
            order: Vec::new(),
            items: Vec::new(),
            series: HashMap::new(),
            work: JoinSet::new(),
            readings: 0,
            shown: false,
            open: None,
            told_agenda: None,
            told_card: None,
            told_details: None,
            told_minute: None,
            seen,
        }
    }

    /// Runs until it is told to shut down, or nobody can tell it anything any more.
    pub(super) async fn run(mut self, mut inputs: mpsc::UnboundedReceiver<Input>) {
        self.follow_accounts().await;
        loop {
            let wake = self.turn().await;
            tokio::select! {
                biased;
                input = inputs.recv() => match input {
                    Some(Input::Command(command)) => self.command(command).await,
                    Some(Input::Changed(account)) => self.changed(account),
                    Some(Input::Looked) => self.looked(),
                    Some(Input::Shutdown(reply)) => {
                        self.work.shutdown().await;
                        let _ = reply.send(());
                        return;
                    }
                    None => return,
                },
                Ok(()) = self.mailboxes.changed() => self.follow_accounts().await,
                Ok(()) = self.network.changed() => self.network_changed(),
                Ok(()) = self.settings.changed() => {}
                Some(done) = self.work.join_next(), if !self.work.is_empty() => {
                    if let Ok(done) = done {
                        self.done(done).await;
                    }
                }
                () = self.clock.until(wake) => {}
            }
        }
    }

    /// Does what is due, tells what changed, and says when to look again at the latest.
    async fn turn(&mut self) -> Timestamp {
        let now = self.clock.now();
        if now.jumped_since(self.seen) {
            tracing::debug!("the clock was set, or the computer slept: reading the calendars");
            self.sooner(now.steady);
        }
        self.seen = now;
        let zone = self.clock.zone().await;
        let here = Here::new(now.wall, &zone);
        self.start_readings(&here, now);
        let change = self.tell(&here);
        let due = self
            .calendars
            .values()
            .filter(|calendar| calendar.reading.is_none() && calendar.due != NEVER)
            .map(|calendar| calendar.due.saturating_sub(now.steady).max(1))
            .min()
            // The time zone is looked at when nothing else is to be done, too.
            .unwrap_or(EVERY);
        change.min(plus(now.wall, due))
    }

    // ----- Accounts -----

    async fn follow_accounts(&mut self) {
        let mut now = self.mailboxes.borrow_and_update().clone();
        // The others have none that is read here.
        now.retain(|(_, mailbox)| mailbox.at().is_microsoft());
        let steady = self.clock.now().steady;
        self.order = now.iter().map(|(id, _)| *id).collect();
        let order = &self.order;
        self.calendars.retain(|id, _| order.contains(id));
        self.series.retain(|(id, _), _| order.contains(id));
        let mut new = false;
        for (id, mailbox) in now {
            if let Some(known) = self.calendars.get_mut(&id) {
                if !known.mailbox.is_same(&mailbox) {
                    // Signed in again.
                    known.mailbox = mailbox;
                    known.reading = None;
                    known.asking = None;
                    known.trouble = None;
                    known.failures = 0;
                    known.due = steady;
                }
                continue;
            }
            new = true;
            self.calendars.insert(
                id,
                Calendar {
                    mailbox,
                    address: None,
                    kept: None,
                    trouble: None,
                    due: steady,
                    failures: 0,
                    reading: None,
                    asking: None,
                    again: false,
                },
            );
        }
        if new {
            self.load().await;
        }
        self.arrange();
    }

    /// What the store has of the accounts that are new here.
    async fn load(&mut self) {
        match self.store.accounts().await {
            Ok(accounts) => {
                for account in accounts {
                    if let Some(calendar) = self.calendars.get_mut(&account.id) {
                        calendar.address = Some(account.address);
                    }
                }
            }
            Err(error) => tracing::warn!(%error, "the accounts' addresses cannot be read"),
        }
        match self.store.agendas().await {
            Ok(agendas) => {
                for agenda in agendas {
                    if let Some(calendar) = self.calendars.get_mut(&agenda.account) {
                        calendar.kept.get_or_insert(agenda);
                    }
                }
            }
            // They are read from Microsoft, and written again.
            Err(error) => tracing::warn!(%error, "the kept agenda cannot be read"),
        }
    }

    fn network_changed(&mut self) {
        let network = *self.network.borrow_and_update();
        let offline = network == Connectivity::Offline;
        let steady = self.clock.now().steady;
        for calendar in self.calendars.values_mut() {
            if let Some(reading) = &mut calendar.reading {
                match network {
                    Connectivity::Offline => reading.overtaken = true,
                    Connectivity::Online => reading.overtaken = false,
                    Connectivity::Unknown => {}
                }
            }
            if offline {
                if matches!(calendar.trouble, None | Some(Trouble::NoAnswer)) {
                    calendar.trouble = Some(Trouble::Offline);
                }
            } else if calendar.trouble == Some(Trouble::Offline) {
                calendar.failures = 0;
                calendar.due = steady;
            }
        }
    }

    // ----- Reading -----

    /// Every calendar that can be read is read again now.
    fn sooner(&mut self, steady: i64) {
        for calendar in self.calendars.values_mut() {
            if calendar.due != NEVER {
                calendar.due = steady;
            }
        }
    }

    fn changed(&mut self, account: AccountId) {
        let steady = self.clock.now().steady;
        if let Some(calendar) = self.calendars.get_mut(&account) {
            if calendar.reading.is_some() {
                calendar.again = true;
            } else if calendar.trouble.is_none() {
                calendar.due = calendar.due.min(steady + AFTER_NEWS);
            }
        }
    }

    /// Somebody looks: what is not quite new is read again.
    fn looked(&mut self) {
        let now = self.clock.now();
        for calendar in self.calendars.values_mut() {
            let fresh = calendar
                .kept
                .as_ref()
                .is_some_and(|kept| age(kept, now.wall) < FRESH);
            if !fresh && calendar.trouble.is_none() {
                calendar.due = calendar.due.min(now.steady);
            }
        }
    }

    fn start_readings(&mut self, here: &Here<'_>, now: Now) {
        if *self.network.borrow() == Connectivity::Offline {
            for calendar in self.calendars.values_mut() {
                if calendar.due <= now.steady {
                    calendar.trouble.get_or_insert(Trouble::Offline);
                    calendar.due = now.steady.saturating_add(LONGEST_RETRY);
                }
            }
            return;
        }
        let from = here.start_of(here.today().plus(-BEFORE));
        let until = here.start_of(here.today().plus(AFTER));
        for (id, calendar) in &mut self.calendars {
            if calendar.reading.is_some() || calendar.due > now.steady {
                continue;
            }
            let (Some(span), Ok(graph)) = (
                TimeSpan::new(from, until),
                self.clients.get(*id, &calendar.mailbox),
            ) else {
                // The engines say why there is no client.
                calendar.trouble = Some(Trouble::NoAnswer);
                calendar.due = now.steady.saturating_add(LONGEST_RETRY);
                continue;
            };
            self.readings += 1;
            calendar.again = false;
            let (account, number) = (*id, self.readings);
            let work = self.work.spawn(async move {
                Done::Read {
                    account,
                    number,
                    span: (from, until),
                    result: graph.agenda(span).await,
                }
            });
            calendar.reading = Some(Reading {
                number,
                overtaken: false,
                _asking: Asking(work),
            });
        }
    }

    async fn done(&mut self, done: Done) {
        match done {
            Done::Read {
                account,
                number,
                span,
                result,
            } => {
                let now = self.clock.now();
                let Some(calendar) = self.calendars.get_mut(&account).filter(|calendar| {
                    let reading = calendar.reading.as_ref();
                    reading.is_some_and(|reading| reading.number == number)
                }) else {
                    // Of an account that left, or was signed in again since.
                    return;
                };
                let overtaken = calendar.reading.take().is_some_and(|it| it.overtaken);
                match result {
                    Ok(items) => {
                        let kept = KeptAgenda {
                            account,
                            from: span.0,
                            until: span.1,
                            read_at: now.wall,
                            entries: items.iter().filter_map(map::entry).collect(),
                        };
                        calendar.trouble = None;
                        calendar.failures = 0;
                        let wait = if calendar.again { AFTER_NEWS } else { EVERY };
                        calendar.due = now.steady + wait;
                        calendar.kept = Some(kept.clone());
                        note(self.store.keep_agenda(kept).await);
                    }
                    Err(error) => {
                        let trouble = failed(calendar, &error, now.steady);
                        tracing::debug!(%account, %error, ?trouble, "a calendar was not read");
                        if trouble == Trouble::NoCalendar {
                            calendar.kept = None;
                            note(self.store.forget_agenda(account).await);
                        }
                    }
                }
                if overtaken
                    && let Some(calendar) = self.calendars.get_mut(&account)
                    && matches!(calendar.trouble, None | Some(Trouble::NoAnswer))
                {
                    // Still offline, and asked again as soon as that may have changed.
                    calendar.trouble = Some(Trouble::Offline);
                    calendar.failures = 0;
                    calendar.due = now.steady;
                }
                self.arrange();
            }
            Done::Series {
                account,
                series,
                result,
            } => {
                let pattern = match result {
                    Ok(pattern) => pattern,
                    Err(error) => {
                        // The details say that it repeats, and not how.
                        tracing::debug!(%account, %error, "a series was not read");
                        return;
                    }
                };
                let read_at = self.clock.now().wall;
                let kept = KeptSeries {
                    pattern: pattern
                        .as_ref()
                        .and_then(|pattern| serde_json::to_string(pattern).ok()),
                    read_at,
                };
                self.series
                    .insert((account, series.clone()), Series { pattern, read_at });
                note(self.store.keep_series(account, series, kept).await);
            }
            Done::Link {
                event,
                link,
                opened,
            } => {
                if !opened {
                    self.emit(AgendaEvent::LinkFailed { event, link });
                }
            }
        }
    }

    /// Makes the events that are shown out of what is kept.
    fn arrange(&mut self) {
        let kept = self
            .order
            .iter()
            .filter_map(|id| self.calendars.get(id)?.kept.as_ref());
        self.items = days::items(kept);
    }

    // ----- Commands -----

    async fn command(&mut self, command: AgendaCommand) {
        match command {
            AgendaCommand::Query => {
                self.told_agenda = None;
                self.told_card = None;
                self.told_details = None;
            }
            AgendaCommand::Show { shown } => {
                self.shown = shown;
                self.told_minute = None;
                if shown {
                    self.looked();
                }
            }
            AgendaCommand::Refresh => {
                let steady = self.clock.now().steady;
                for calendar in self.calendars.values_mut() {
                    // A sign-in that is refused stays so until there is another.
                    if calendar.trouble != Some(Trouble::SignInAgain) {
                        calendar.failures = 0;
                        calendar.due = steady;
                    }
                    calendar.again = calendar.reading.is_some();
                }
            }
            AgendaCommand::OpenDetails { event } => {
                self.told_details = None;
                let series = self.entry(&event).and_then(|entry| entry.series.clone());
                if let Some(series) = series {
                    self.read_series(event.account, series).await;
                }
                self.open = Some(event);
            }
            AgendaCommand::CloseDetails => self.open = None,
            AgendaCommand::Join { event, window } => {
                self.open_link(event, window, |entry| {
                    let (url, _) = join::stored(entry.join_link.as_deref()?)?;
                    Some(url)
                });
            }
            AgendaCommand::OpenInBrowser { event, window } => {
                self.open_link(event, window, |entry| {
                    let url = Url::parse(entry.web_link.as_deref()?).ok()?;
                    (url.scheme() == "https").then_some(url)
                });
            }
        }
    }

    /// Opens the link that `find` takes from an event.
    fn open_link(
        &mut self,
        event: EventKey,
        window: ParentWindow,
        find: impl Fn(&CalendarEntry) -> Option<Url>,
    ) {
        let Some(entry) = self.entry(&event) else {
            self.emit(AgendaEvent::DetailsGone { event });
            return;
        };
        let Some(link) = find(entry).map(String::from) else {
            tracing::debug!("an event without this link was to be opened");
            return;
        };
        let desktop = Arc::clone(&self.desktop);
        self.work.spawn(async move {
            let result = desktop.open_link(link.clone(), window).await;
            if let Err(error) = &result {
                tracing::info!(reason = error.kind(), "a meeting's link was not opened");
            }
            Done::Link {
                event,
                link: LinkText(link),
                opened: result.is_ok(),
            }
        });
    }

    /// An event that is shown, whichever account's.
    fn entry(&self, key: &EventKey) -> Option<&CalendarEntry> {
        let kept = self.calendars.get(&key.account)?.kept.as_ref()?;
        kept.entries
            .iter()
            .find(|entry| entry.server_id == key.event && days::is_shown(entry))
    }

    /// Finds out how a series repeats: from what is known, the store, then Microsoft.
    async fn read_series(&mut self, account: AccountId, series: ServerId) {
        let key = (account, series);
        if !self.series.contains_key(&key) {
            match self.store.series(account, key.1.clone()).await {
                Ok(Some(kept)) => {
                    let pattern = kept
                        .pattern
                        .and_then(|pattern| serde_json::from_str(&pattern).ok());
                    let read_at = kept.read_at;
                    self.series.insert(key.clone(), Series { pattern, read_at });
                }
                Ok(None) => {}
                Err(error) => tracing::warn!(%error, "a kept series cannot be read"),
            }
        }
        let now = self.clock.now().wall.unix_millis();
        let fresh = self.series.get(&key).is_some_and(|known| {
            now.saturating_sub(known.read_at.unix_millis()).abs() < SERIES_FRESH
        });
        let Some(calendar) = self.calendars.get_mut(&account).filter(|_| !fresh) else {
            return;
        };
        let (Ok(graph), Some(id)) = (
            self.clients.get(account, &calendar.mailbox),
            EventId::from_stored(key.1.as_str()),
        ) else {
            return;
        };
        let work = self.work.spawn(async move {
            let event = graph.event(&id).await;
            Done::Series {
                account,
                series: key.1,
                result: event.map(|event| {
                    let recurrence = event?.recurrence?;
                    Some(map::repeats(&recurrence.pattern, recurrence.interval))
                }),
            }
        });
        calendar.asking = Some(Asking(work));
    }

    // ----- Telling -----

    fn emit(&self, event: AgendaEvent) {
        self.events.emit(Event::Agenda(event));
    }

    /// Tells what is not as it was told last; when that will be different again.
    fn tell(&mut self, here: &Here<'_>) -> Timestamp {
        let known = self.known(here);
        let shows = matches!(known, Known::Current | Known::AsOf { .. });
        let items: &[Item] = if shows { &self.items } else { &[] };
        let found = days::days(items, here);
        let agenda = Agenda {
            known,
            troubles: self
                .order
                .iter()
                .filter_map(|id| {
                    let trouble = self.calendars.get(id)?.trouble?;
                    Some(AccountTrouble {
                        account: *id,
                        trouble,
                    })
                })
                .collect(),
            days: if shows { found.shown } else { Vec::new() },
            begun: found.begun,
            meetings_today: found.meetings_today,
            upcoming: found.upcoming,
        };
        let (content, mut counted) = if shows && self.settings.borrow().next_meeting {
            card(items, here)
        } else {
            (CardContent::Hidden, None)
        };
        let card = Card {
            as_of: match known {
                Known::AsOf { read_at, offline } if content != CardContent::Hidden => {
                    Some(AsOf { read_at, offline })
                }
                _ => None,
            },
            content,
        };
        let mut change = days::next_change(items, counted.take(), here);
        if self.told_agenda.as_ref() != Some(&agenda) {
            self.emit(AgendaEvent::Agenda(agenda.clone()));
            self.told_agenda = Some(agenda);
        }
        if self.told_card.as_ref() != Some(&card) {
            self.emit(AgendaEvent::Card(card.clone()));
            self.told_card = Some(card);
        }
        if let Some(span) = self.tell_details(here) {
            change = change.min(days::next_change(&[], [span], here));
        }
        if self.shown {
            let minute = here.now().unix_millis().div_euclid(MINUTE);
            if self.told_minute != Some(minute) {
                self.told_minute = Some(minute);
                let at = Timestamp::from_unix_millis(minute * MINUTE);
                self.emit(AgendaEvent::Now(at));
            }
            change = change.min(Timestamp::from_unix_millis((minute + 1) * MINUTE));
        }
        // When what is current no longer is.
        self.calendars
            .values()
            .filter_map(|calendar| Some(plus(calendar.kept.as_ref()?.read_at, STALE)))
            .filter(|time| *time > here.now())
            .fold(change, Timestamp::min)
    }

    /// The span of the event whose details are open, for its countdown.
    fn tell_details(&mut self, here: &Here<'_>) -> Option<Span> {
        let key = self.open.clone()?;
        let Some(entry) = self.entry(&key) else {
            // Before the first reading nobody knows.
            let reading = self
                .calendars
                .get(&key.account)
                .is_some_and(|calendar| calendar.kept.is_none() && calendar.trouble.is_none());
            if !reading {
                self.open = None;
                self.told_details = None;
                self.emit(AgendaEvent::DetailsGone { event: key });
            }
            return None;
        };
        let repeats = if entry.facts.repeats {
            entry
                .series
                .as_ref()
                .and_then(|series| self.series.get(&(key.account, series.clone())))
                .and_then(|known| known.pattern.clone())
                .map_or(Repeats::Yes, Repeats::Pattern)
        } else {
            Repeats::No
        };
        let own = self
            .calendars
            .get(&key.account)
            .and_then(|calendar| calendar.address.as_ref());
        let details = days::details(key, entry, own, repeats, here.now());
        let span = match entry.time {
            my_mail_store::CalendarTime::Timed { start, end } => Some(Span { start, end }),
            my_mail_store::CalendarTime::AllDay { .. } => None,
        };
        if self.told_details.as_ref() != Some(&details) {
            self.emit(AgendaEvent::Details(Box::new(details.clone())));
            self.told_details = Some(details);
        }
        span
    }

    /// What is known, all accounts together.
    fn known(&mut self, here: &Here<'_>) -> Known {
        let (from, until) = (
            here.start_of(here.today()),
            here.start_of(here.today().plus(1)),
        );
        // What does not reach today says nothing about it.
        let mut dropped = false;
        for calendar in self.calendars.values_mut() {
            let reaches = |kept: &KeptAgenda| kept.from <= from && kept.until >= until;
            if calendar.kept.as_ref().is_some_and(|kept| !reaches(kept)) {
                calendar.kept = None;
                dropped = true;
            }
        }
        if dropped {
            self.arrange();
        }
        let troubles = || self.calendars.values().map(|calendar| calendar.trouble);
        let offline = || troubles().any(|trouble| trouble == Some(Trouble::Offline));
        if self
            .calendars
            .values()
            .all(|calendar| calendar.kept.is_none())
        {
            return if troubles().all(|trouble| trouble == Some(Trouble::NoCalendar)) {
                Known::NoCalendar
            } else if troubles().any(|trouble| trouble.is_none()) {
                Known::Loading
            } else {
                Known::Unavailable { offline: offline() }
            };
        }
        let oldest = self
            .calendars
            .values()
            .filter_map(|calendar| {
                let kept = calendar.kept.as_ref()?;
                let old =
                    calendar.trouble == Some(Trouble::Offline) || age(kept, here.now()) >= STALE;
                old.then_some(kept.read_at)
            })
            .min();
        match oldest {
            Some(read_at) => Known::AsOf {
                read_at,
                offline: offline(),
            },
            None => Known::Current,
        }
    }
}

/// Notes the failure of a reading in `calendar`, and when the next one is.
fn failed<M: Mailbox>(calendar: &mut Calendar<M>, error: &GraphError, steady: i64) -> Trouble {
    let doubled = 2_i64.saturating_pow(calendar.failures.min(16));
    let backoff = RETRY.saturating_mul(doubled).min(LONGEST_RETRY);
    calendar.failures = calendar.failures.saturating_add(1);
    let (trouble, wait) = match error.kind() {
        ErrorKind::SignInAgain => {
            // A source that knows by itself has said so; one whose token Microsoft refuses has not.
            if !matches!(error, GraphError::Token(_)) {
                calendar.mailbox.refused(error.claims().map(str::to_owned));
            }
            (Trouble::SignInAgain, NEVER)
        }
        ErrorKind::Offline => (Trouble::Offline, backoff),
        ErrorKind::AccessDenied | ErrorKind::MailboxUnavailable | ErrorKind::NotFound => {
            (Trouble::NoCalendar, NO_CALENDAR_RETRY)
        }
        _ => match error {
            GraphError::Token(token) if token.problem() == TokenProblem::KeyringLocked => {
                (Trouble::KeyringLocked, NEVER)
            }
            _ => {
                let asked = error.retry_after().unwrap_or(Duration::ZERO);
                let asked = i64::try_from(asked.as_millis()).unwrap_or(LONGEST_RETRY);
                (Trouble::NoAnswer, backoff.max(asked))
            }
        },
    };
    calendar.trouble = Some(trouble);
    calendar.due = steady.saturating_add(wait);
    trouble
}

/// How long ago it was read; a clock that was set back makes it as old as one set forward.
fn age(kept: &KeptAgenda, now: Timestamp) -> i64 {
    now.unix_millis()
        .saturating_sub(kept.read_at.unix_millis())
        .abs()
}

fn plus(time: Timestamp, millis: i64) -> Timestamp {
    Timestamp::from_unix_millis(time.unix_millis().saturating_add(millis))
}

/// What could not be kept is read again from Microsoft some other time.
fn note(kept: Result<(), StoreError>) {
    match kept {
        // The account went a moment ago.
        Ok(()) | Err(StoreError::NotFound { .. }) => {}
        Err(error) => tracing::warn!(%error, "the agenda could not be kept"),
    }
}
