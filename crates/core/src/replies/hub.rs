//! The hub of automatic replies: one task that knows how each account's are, as far as anybody told it.
//!
//! Requests are tasks of their own that report back with a number; an answer to an older one changes
//! nothing. What the user changed and did not save is kept in the store with every change.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use jiff::tz::TimeZone;
use my_mail_graph::{AutomaticReplies, GraphError};
use my_mail_model::{AccountId, AccountKind, Timestamp};
use my_mail_store::{KeptReplies, Store, StoreError};
use my_mail_sync::Connectivity;
use tokio::sync::{mpsc, watch};
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::Instant;

use super::form::{self, Known, Period, Refused};
use super::view::{
    Outside, ReminderOf, RepliesCommand, RepliesEvent, RepliesForm, RepliesMistake, RepliesMode,
    RepliesOn, RepliesPage, RepliesState,
};
use super::{Input, Pace, Parts, zones};
use crate::Event;
use crate::accounts::ParentWindow;
use crate::accounts::portal::BrowserError;
use crate::accounts::tokens::Mailboxes;
use crate::event::EventSink;
use crate::mail::Mailbox;
use crate::mail::clients::Clients;
use crate::reading::{Desktop, Problem, ProblemReason};

/// The longest one timer runs: the clock can be set meanwhile, and the computer sleeps.
const LOOK_AGAIN: Duration = Duration::from_mins(1);

/// Outlook on the web's page for automatic replies, for work and for personal accounts.
const OUTLOOK_WORK: &str = "https://outlook.office.com/mail/options/mail/automaticReplies";
const OUTLOOK_PERSONAL: &str = "https://outlook.live.com/mail/0/options/mail/automaticReplies";

/// Why something is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Save,
    TurnOff,
    Undo,
}

/// An account's automatic replies.
struct Own<M> {
    mailbox: M,
    kind: AccountKind,
    /// As Microsoft had them when they were read, and when that was.
    known: Option<(Known, Timestamp)>,
    /// The form of `known`; made once, for texts can be long.
    shown: Option<RepliesForm>,
    unsaved: Option<RepliesForm>,
    turned_off: Option<Known>,
    /// They were read since the page opened or the connection came back.
    current: bool,
    reading: Option<(u64, AbortHandle)>,
    sending: Option<(u64, Purpose)>,
    /// The form that is being saved: what is changed meanwhile is not saved.
    saving: Option<RepliesForm>,
    /// Why they could not be read.
    unread: Option<Problem>,
    /// Why they could not be saved.
    unsent: Option<Problem>,
    mistake: Option<RepliesMistake>,
    outside_refused: bool,
    revision: u64,
    /// The IANA name of the mailbox's zone, once it is known.
    zone: Option<String>,
}

/// What a request brought.
enum Answer {
    Read(Result<AutomaticReplies, Problem>, Option<String>),
    /// What was sent, and what the server keeps.
    Sent(Box<Known>, Result<AutomaticReplies, Problem>),
}

/// What a task has to say.
enum Report {
    Answer(AccountId, u64, Answer),
    LinkFailed(String),
}

pub(super) struct Hub<M, D> {
    store: Store,
    clients: Clients<M>,
    mailboxes: watch::Receiver<Mailboxes<M>>,
    network: watch::Receiver<Connectivity>,
    desktop: Arc<D>,
    pace: Pace,
    events: EventSink,
    accounts: BTreeMap<AccountId, Own<M>>,
    /// The accounts in the user's order.
    order: Vec<AccountId>,
    /// The account the page shows.
    page: Option<AccountId>,
    told_page: Option<RepliesPage>,
    told_on: Option<Vec<ReminderOf>>,
    tasks: JoinSet<()>,
    report: mpsc::UnboundedSender<Report>,
    reports: mpsc::UnboundedReceiver<Report>,
    last_number: u64,
    read_at: Instant,
    /// The connection was missing.
    was_offline: bool,
}

impl<M: Mailbox, D: Desktop> Hub<M, D> {
    pub(super) fn new(parts: Parts<M, D>) -> Self {
        let (report, reports) = mpsc::unbounded_channel();
        let was_offline = *parts.network.borrow() == Connectivity::Offline;
        Self {
            store: parts.store,
            clients: parts.clients,
            mailboxes: parts.mailboxes,
            network: parts.network,
            desktop: Arc::new(parts.desktop),
            pace: parts.pace,
            events: parts.events,
            accounts: BTreeMap::new(),
            order: Vec::new(),
            page: None,
            told_page: None,
            told_on: None,
            tasks: JoinSet::new(),
            report,
            reports,
            last_number: 0,
            read_at: Instant::now(),
            was_offline,
        }
    }

    /// Runs until it is told to shut down, or nobody can tell it anything any more.
    pub(super) async fn run(mut self, mut inputs: mpsc::UnboundedReceiver<Input>) {
        self.follow_accounts().await;
        loop {
            self.tell();
            let next = self.next_change();
            tokio::select! {
                biased;
                input = inputs.recv() => match input {
                    Some(Input::Command(command)) => self.command(command).await,
                    Some(Input::Shutdown(reply)) => {
                        self.finish().await;
                        let _ = reply.send(());
                        return;
                    }
                    None => return,
                },
                Ok(()) = self.mailboxes.changed() => self.follow_accounts().await,
                Ok(()) = self.network.changed() => self.network_changed(),
                Some(report) = self.reports.recv() => self.reported(report).await,
                Some(done) = self.tasks.join_next(), if !self.tasks.is_empty() => {
                    if let Err(error) = done && error.is_panic() {
                        tracing::error!("a request about automatic replies failed");
                    }
                }
                () = tokio::time::sleep_until(self.read_at) => self.read_all(),
                // What is told follows the clock.
                () = tokio::time::sleep(next.unwrap_or_default()), if next.is_some() => {}
            }
        }
    }

    fn emit(&self, event: RepliesEvent) {
        self.events.emit(Event::Replies(event));
    }

    /// What was sent and not answered is waited for a moment: the user pressed the button.
    async fn finish(&mut self) {
        const LAST: Duration = Duration::from_secs(2);
        for own in self.accounts.values_mut() {
            if let Some((_, reading)) = own.reading.take() {
                reading.abort();
            }
        }
        let sending = async {
            while self.accounts.values().any(|own| own.sending.is_some()) {
                let Some(report) = self.reports.recv().await else {
                    return;
                };
                self.reported(report).await;
            }
        };
        let _ = tokio::time::timeout(LAST, sending).await;
        self.tasks.shutdown().await;
    }

    // ----- Accounts and the network -----

    async fn follow_accounts(&mut self) {
        let now = self.mailboxes.borrow_and_update().clone();
        let mut before = std::mem::take(&mut self.accounts);
        self.order = now.iter().map(|(id, _)| *id).collect();
        let new = now.iter().any(|(id, _)| !before.contains_key(id));
        let (kinds, mut kept) = if new {
            (self.kinds().await, self.kept().await)
        } else {
            (BTreeMap::new(), BTreeMap::new())
        };
        let mut read = Vec::new();
        for (id, mailbox) in now {
            let own = if let Some(mut own) = before.remove(&id) {
                if !own.mailbox.is_same(&mailbox) {
                    own.mailbox = mailbox;
                    read.push(id);
                }
                own
            } else {
                read.push(id);
                let kind = kinds.get(&id).copied();
                let kind = kind.unwrap_or(AccountKind::WorkOrSchool);
                Own::new(mailbox, kind, kept.remove(&id).unwrap_or_default())
            };
            let is_new = own.shown.is_none();
            self.accounts.insert(id, own);
            if is_new {
                self.make_form(id).await;
            }
        }
        for own in before.into_values() {
            if let Some((_, reading)) = own.reading {
                reading.abort();
            }
        }
        if self
            .page
            .is_some_and(|page| !self.accounts.contains_key(&page))
        {
            self.page = None;
        }
        for id in read {
            self.read(id);
        }
    }

    async fn kinds(&self) -> BTreeMap<AccountId, AccountKind> {
        match self.store.accounts().await {
            Ok(accounts) => accounts.iter().map(|own| (own.id, own.kind())).collect(),
            Err(error) => {
                tracing::warn!(%error, "the kinds of the accounts could not be read");
                BTreeMap::new()
            }
        }
    }

    async fn kept(&self) -> BTreeMap<AccountId, KeptReplies> {
        match self.store.kept_replies().await {
            Ok(kept) => kept.into_iter().collect(),
            Err(error) => {
                tracing::warn!(%error, "what is kept of automatic replies could not be read");
                BTreeMap::new()
            }
        }
    }

    fn network_changed(&mut self) {
        let now = *self.network.borrow_and_update();
        match now {
            Connectivity::Offline => {
                self.was_offline = true;
                for own in self.accounts.values_mut() {
                    own.current = false;
                }
            }
            Connectivity::Online if std::mem::take(&mut self.was_offline) => self.read_all(),
            _ => {}
        }
    }

    // ----- Asking -----

    fn read_all(&mut self) {
        self.read_at = Instant::now() + self.pace.every;
        for id in self.order.clone() {
            self.read(id);
        }
    }

    /// Reads an account's, unless that is under way. While something is sent, its answer says it.
    fn read(&mut self, id: AccountId) {
        if *self.network.borrow() == Connectivity::Offline {
            // Once the connection is back, all are read.
            return;
        }
        self.last_number += 1;
        let number = self.last_number;
        let Some(own) = self.accounts.get_mut(&id) else {
            return;
        };
        if own.reading.is_some() || own.sending.is_some() {
            return;
        }
        let client = match self.clients.get(id, &own.mailbox) {
            Ok(client) => client,
            Err(error) => {
                own.unread = Some(Problem::from_graph(&error));
                return;
            }
        };
        let (report, wants_zone) = (self.report.clone(), own.zone.is_none());
        let mailbox = own.mailbox.clone();
        let work = self.tasks.spawn(async move {
            let read = client.automatic_replies().await;
            let zone = if wants_zone && read.is_ok() {
                // Only a help for choosing one: without it, the computer's is offered.
                client.mailbox_time_zone().await.unwrap_or_else(|error| {
                    tracing::debug!(kind = ?error.kind(), "the mailbox's time zone is not known");
                    None
                })
            } else {
                None
            };
            let read = read.map_err(|error| problem(&error, &mailbox));
            let _ = report.send(Report::Answer(id, number, Answer::Read(read, zone)));
        });
        own.reading = Some((number, work));
    }

    /// Sends `wanted`; an answer to a reading that is under way would be older.
    fn send(&mut self, id: AccountId, wanted: Known, purpose: Purpose) {
        self.last_number += 1;
        let number = self.last_number;
        let Some(own) = self.accounts.get_mut(&id) else {
            return;
        };
        if let Some((_, reading)) = own.reading.take() {
            reading.abort();
        }
        own.sending = Some((number, purpose));
        let (clients, mailbox) = (self.clients.clone(), own.mailbox.clone());
        let report = self.report.clone();
        self.tasks.spawn(async move {
            let sent = match clients.get(id, &mailbox) {
                Ok(client) => client.set_automatic_replies(&wanted.to_send()).await,
                Err(error) => Err(error),
            };
            let sent = sent.map_err(|error| problem(&error, &mailbox));
            let answer = Answer::Sent(Box::new(wanted), sent);
            let _ = report.send(Report::Answer(id, number, answer));
        });
    }

    async fn reported(&mut self, report: Report) {
        match report {
            Report::LinkFailed(url) => self.emit(RepliesEvent::LinkFailed { url }),
            Report::Answer(id, number, Answer::Read(read, zone)) => {
                let Some(own) = self.accounts.get_mut(&id) else {
                    return;
                };
                if own.reading.as_ref().is_none_or(|(at, _)| *at != number) {
                    return;
                }
                own.reading = None;
                if let Some((zone, _)) = zone.as_deref().and_then(zones::known) {
                    own.zone = Some(zone);
                }
                match read.map(Known::of) {
                    Ok(Some(known)) => self.learned(id, known).await,
                    Ok(None) => {
                        own.unread = Some(Problem {
                            reason: ProblemReason::Unexpected,
                            details: "The time zone of the automatic replies is not known."
                                .to_owned(),
                        });
                    }
                    Err(problem) => {
                        if problem.passes() {
                            let again = Instant::now() + self.pace.again;
                            self.read_at = self.read_at.min(again);
                        }
                        own.current = false;
                        own.unread = Some(problem);
                    }
                }
            }
            Report::Answer(id, number, Answer::Sent(wanted, sent)) => {
                let Some(own) = self.accounts.get_mut(&id) else {
                    return;
                };
                let Some((_, purpose)) = own.sending.take_if(|(at, _)| *at == number) else {
                    return;
                };
                self.sent(id, purpose, *wanted, sent).await;
            }
        }
    }

    /// They are like this at Microsoft now.
    async fn learned(&mut self, id: AccountId, known: Known) {
        let Some(own) = self.accounts.get_mut(&id) else {
            return;
        };
        let known = match &own.known {
            Some((before, _)) => known.with_memory_of(before),
            None => known,
        };
        let now = Timestamp::now();
        own.unread = None;
        // An answer from before the network went away: they are read again when it is back.
        own.current = *self.network.borrow() != Connectivity::Offline;
        let same = own
            .known
            .as_ref()
            .is_some_and(|(before, _)| *before == known);
        own.known = Some((known, now));
        if !same || own.shown.is_none() {
            self.make_form(id).await;
        }
        self.keep(id).await;
    }

    /// Makes the form of what is known, off the runtime's threads.
    async fn make_form(&mut self, id: AccountId) {
        let Some(own) = self.accounts.get_mut(&id) else {
            return;
        };
        let Some((known, _)) = own.known.clone() else {
            return;
        };
        let (one_text, before) = (own.one_text(), own.shown.clone());
        let unsaved = own.unsaved.clone();
        let made = tokio::task::spawn_blocking(move || {
            let form = known.form(Timestamp::now(), &TimeZone::system(), one_text);
            let another = before.is_none_or(|before| form::differs(&before, &form, one_text));
            // Somebody may have changed them elsewhere to just that.
            let unsaved = unsaved.filter(|unsaved| form::differs(unsaved, &form, one_text));
            (form, another, unsaved)
        });
        match made.await {
            Ok((form, another, unsaved)) => {
                own.unsaved = unsaved;
                if another && own.unsaved.is_none() {
                    own.revision += 1;
                }
                own.shown = Some(form);
            }
            Err(error) => {
                tracing::error!(panicked = error.is_panic(), "a form could not be made");
            }
        }
    }

    async fn sent(
        &mut self,
        id: AccountId,
        purpose: Purpose,
        wanted: Known,
        sent: Result<AutomaticReplies, Problem>,
    ) {
        let sent = sent.and_then(|stored| {
            Known::of(stored).ok_or_else(|| Problem {
                reason: ProblemReason::Unexpected,
                details: "The automatic replies came back in an unknown time zone.".to_owned(),
            })
        });
        let Some(own) = self.accounts.get_mut(&id) else {
            return;
        };
        match sent {
            Ok(stored) => {
                let refused =
                    wanted.outside != Outside::Nobody && stored.outside == Outside::Nobody;
                let before = own.known.take().map(|(before, _)| before);
                let saved = own.saving.take();
                match purpose {
                    Purpose::Save => {
                        // What was typed since is not saved.
                        own.unsaved = own
                            .unsaved
                            .take()
                            .filter(|form| Some(form) != saved.as_ref());
                        own.shown = saved;
                        own.unsent = None;
                        own.turned_off = None;
                        own.outside_refused = refused;
                    }
                    Purpose::TurnOff => own.turned_off = before,
                    Purpose::Undo => own.turned_off = None,
                }
                self.learned(id, stored.with_memory_of(&wanted)).await;
                if purpose == Purpose::TurnOff {
                    self.emit(RepliesEvent::TurnedOff { account: id });
                }
            }
            Err(problem) => {
                own.saving = None;
                match purpose {
                    Purpose::Save => own.unsent = Some(problem.clone()),
                    Purpose::TurnOff => self.emit(RepliesEvent::TurnOffFailed {
                        account: id,
                        problem: problem.clone(),
                    }),
                    Purpose::Undo => self.emit(RepliesEvent::UndoFailed {
                        account: id,
                        problem: problem.clone(),
                    }),
                }
                // It may have arrived all the same: what is told is what is true.
                if problem.reason != ProblemReason::Offline {
                    self.read(id);
                }
            }
        }
    }

    /// Writes down what is known and what is not saved.
    async fn keep(&self, id: AccountId) {
        let Some(own) = self.accounts.get(&id) else {
            return;
        };
        let kept = KeptReplies {
            known: own
                .known
                .as_ref()
                .and_then(|(known, at)| Some((serde_json::to_string(known).ok()?, *at))),
            unsaved: written(own.unsaved.as_ref()),
            turned_off: written(own.turned_off.as_ref()),
        };
        match self.store.keep_replies(id, kept).await {
            // It was removed meanwhile.
            Ok(()) | Err(StoreError::NotFound { .. } | StoreError::Closed) => {}
            Err(error) => tracing::warn!(%error, "automatic replies could not be kept"),
        }
    }

    // ----- Commands -----

    async fn command(&mut self, command: RepliesCommand) {
        match command {
            RepliesCommand::Query => self.told_on = None,
            RepliesCommand::Open { account } => {
                self.told_page = None;
                if let Some(own) = self.accounts.get_mut(&account) {
                    self.page = Some(account);
                    own.unread = None;
                    own.current = false;
                    self.read(account);
                } else {
                    self.page = None;
                    let command = RepliesCommand::Open { account };
                    super::answer_without_mail(&command, &self.events);
                }
            }
            RepliesCommand::Close => self.page = None,
            RepliesCommand::Edit { account, form } => {
                let Some(own) = self.accounts.get_mut(&account) else {
                    return;
                };
                own.mistake = None;
                own.unsaved = Some(form);
                let same = match (&own.unsaved, &own.shown) {
                    (Some(form), Some(shown)) => !form::differs(form, shown, own.one_text()),
                    _ => false,
                };
                if same {
                    own.unsaved = None;
                }
                self.keep(account).await;
            }
            RepliesCommand::Discard { account } => {
                let Some(own) = self.accounts.get_mut(&account) else {
                    return;
                };
                own.unsaved = None;
                own.mistake = None;
                own.unsent = None;
                own.revision += 1;
                self.keep(account).await;
            }
            RepliesCommand::Save { account } => self.save(account),
            RepliesCommand::TryAgain { account } => {
                let unsent = |own: &Own<M>| own.unsent.is_some() && own.unread.is_none();
                if self.accounts.get(&account).is_some_and(unsent) {
                    self.save(account);
                } else {
                    if let Some(own) = self.accounts.get_mut(&account) {
                        own.unread = None;
                    }
                    self.read(account);
                }
            }
            RepliesCommand::TurnOff { account } => {
                let Some(own) = self.accounts.get(&account) else {
                    return;
                };
                let Some((known, _)) = own.known.clone().filter(|_| own.sending.is_none()) else {
                    return;
                };
                let off = Known {
                    period: Period::Off,
                    ..known
                };
                self.send(account, off, Purpose::TurnOff);
            }
            RepliesCommand::UndoTurnOff { account } => {
                let Some(own) = self.accounts.get(&account) else {
                    return;
                };
                let Some(mut again) = own.turned_off.clone().filter(|_| own.sending.is_none())
                else {
                    return;
                };
                if again.on(Timestamp::now()) == RepliesOn::Off {
                    // Its time is over: "on" is what was asked for all the same.
                    again.period = Period::Always(Some(Timestamp::now()));
                }
                self.send(account, again, Purpose::Undo);
            }
            RepliesCommand::FindZone { text } => self.find_zone(text),
            RepliesCommand::OpenOutlook { account, window } => self.open_outlook(account, window),
        }
    }

    fn save(&mut self, account: AccountId) {
        let Some(own) = self.accounts.get_mut(&account) else {
            return;
        };
        if own.sending.is_some() {
            return;
        }
        let saved = own.known.as_ref().map(|(known, _)| known);
        let Some(form) = own.unsaved.as_ref().or(own.shown.as_ref()) else {
            return;
        };
        let saved = saved.zip(own.shown.as_ref());
        own.unsent = None;
        own.outside_refused = false;
        match form::read(form, saved, Timestamp::now(), own.one_text()) {
            Ok(wanted) => {
                own.mistake = None;
                own.saving = Some(form.clone());
                self.send(account, wanted, Purpose::Save);
            }
            Err(Refused::Mistake(mistake)) => own.mistake = Some(mistake),
            Err(Refused::Impossible) => {
                own.unsent = Some(Problem {
                    reason: ProblemReason::Unexpected,
                    details: "The text is too long, or a time does not exist.".to_owned(),
                });
            }
        }
    }

    fn find_zone(&self, text: String) {
        let page = self.page.and_then(|page| self.accounts.get(&page));
        let mailboxes = page.and_then(|own| own.zone.clone());
        let form = page.and_then(|own| own.unsaved.as_ref().or(own.shown.as_ref()));
        let start = form
            .filter(|form| form.mode == RepliesMode::Between)
            .and_then(|form| zones::of_clock(form.from, &zones::known(&form.zone)?.1));
        let events = self.events.clone();
        // The database is on the disk the first time.
        tokio::task::spawn_blocking(move || {
            let home = TimeZone::system();
            let at = start.unwrap_or_else(Timestamp::now);
            let found = zones::find(
                jiff::tz::db(),
                &text,
                at,
                home.iana_name(),
                mailboxes.as_deref(),
            );
            events.emit(Event::Replies(RepliesEvent::Zones(found)));
        });
    }

    fn open_outlook(&mut self, account: AccountId, window: ParentWindow) {
        let kind = self.accounts.get(&account).map(|own| own.kind);
        let url = match kind {
            Some(AccountKind::Personal) => OUTLOOK_PERSONAL,
            _ => OUTLOOK_WORK,
        };
        let (desktop, report) = (Arc::clone(&self.desktop), self.report.clone());
        self.tasks.spawn(async move {
            match desktop.open_link(url.to_owned(), window).await {
                // The user was asked which browser, and thought better of it.
                Ok(()) | Err(BrowserError::Refused(1)) => {}
                Err(error) => {
                    tracing::warn!(
                        kind = error.kind(),
                        "Outlook on the web could not be opened"
                    );
                    let _ = report.send(Report::LinkFailed(url.to_owned()));
                }
            }
        });
    }

    // ----- Telling -----

    /// How long until what is true changes by itself.
    fn next_change(&self) -> Option<Duration> {
        let now = Timestamp::now();
        let known = self.accounts.values().filter_map(|own| own.known.as_ref());
        let next = known
            .filter_map(|(known, _)| known.next_change(now))
            .min()?;
        let millis = next.unix_millis().saturating_sub(now.unix_millis());
        Some(Duration::from_millis(u64::try_from(millis).unwrap_or(0)).min(LOOK_AGAIN))
    }

    fn tell(&mut self) {
        let now = Timestamp::now();
        let going_out = |id: &AccountId| {
            let (known, _) = self.accounts.get(id)?.known.as_ref()?;
            let until = match known.on(now) {
                RepliesOn::On { .. } => None,
                RepliesOn::OnUntil { until } => Some(until),
                RepliesOn::Off | RepliesOn::Scheduled { .. } => return None,
            };
            Some(ReminderOf {
                account: *id,
                until,
            })
        };
        let on: Vec<ReminderOf> = self.order.iter().filter_map(going_out).collect();
        if self.told_on.as_ref() != Some(&on) {
            self.emit(RepliesEvent::On(on.clone()));
            self.told_on = Some(on);
        }
        let offline = *self.network.borrow() == Connectivity::Offline;
        let page = self.page.and_then(|id| {
            let own = self.accounts.get(&id)?;
            Some(own.page(id, now, offline))
        });
        if let Some(page) = page
            && self.told_page.as_ref() != Some(&page)
        {
            self.emit(RepliesEvent::Page(Box::new(page.clone())));
            self.told_page = Some(page);
        }
    }
}

/// The reason the interface has words for; a sign-in that no longer works is told to the account.
fn problem<M: Mailbox>(error: &GraphError, mailbox: &M) -> Problem {
    let problem = Problem::from_graph(error);
    if problem.reason == ProblemReason::SignInAgain {
        mailbox.refused(error.claims().map(str::to_owned));
    }
    problem
}

fn written<T: serde::Serialize>(value: Option<&T>) -> Option<String> {
    // These are plain values: writing them cannot fail.
    value.and_then(|value| serde_json::to_string(value).ok())
}

/// What was written by this or an earlier version; anything else is as if there were nothing.
fn read<T: serde::de::DeserializeOwned>(text: &str) -> Option<T> {
    let value = serde_json::from_str(text);
    if value.is_err() {
        tracing::warn!("what was kept of automatic replies cannot be read");
    }
    value.ok()
}

impl<M> Own<M> {
    fn new(mailbox: M, kind: AccountKind, kept: KeptReplies) -> Self {
        let known = kept.known;
        let known = known.and_then(|(known, at)| Some((read::<Known>(&known)?, at)));
        Self {
            mailbox,
            kind,
            known,
            shown: None,
            unsaved: kept.unsaved.as_deref().and_then(read),
            turned_off: kept.turned_off.as_deref().and_then(read),
            current: false,
            reading: None,
            sending: None,
            saving: None,
            unread: None,
            unsent: None,
            mistake: None,
            outside_refused: false,
            revision: 0,
            zone: None,
        }
    }

    fn one_text(&self) -> bool {
        self.kind == AccountKind::Personal
    }

    fn page(&self, account: AccountId, now: Timestamp, offline: bool) -> RepliesPage {
        let no_connection = |problem: &Problem| problem.reason == ProblemReason::Offline;
        let known = self.known.as_ref().filter(|_| self.shown.is_some());
        let state = match (&self.unread, known) {
            (Some(problem), _) if problem.reason == ProblemReason::NotAllowed => {
                RepliesState::NotAllowed
            }
            (Some(problem), Some((_, read_at))) if no_connection(problem) => {
                RepliesState::AsOf { read_at: *read_at }
            }
            (_, Some((_, read_at))) if offline => RepliesState::AsOf { read_at: *read_at },
            (Some(problem), _) => RepliesState::Unavailable(problem.clone()),
            (None, None) if offline => RepliesState::Unavailable(Problem {
                reason: ProblemReason::Offline,
                details: "There is no connection.".to_owned(),
            }),
            (None, Some(_)) if self.current => RepliesState::Current,
            (None, _) => RepliesState::Loading,
        };
        let shows = matches!(state, RepliesState::Current | RepliesState::AsOf { .. });
        let form = self.unsaved.as_ref().or(self.shown.as_ref());
        RepliesPage {
            account,
            form: form.filter(|_| shows).cloned(),
            state,
            revision: self.revision,
            on: self
                .known
                .as_ref()
                .map_or(RepliesOn::Off, |(known, _)| known.on(now)),
            changed: self.unsaved.is_some(),
            saving: matches!(self.sending, Some((_, Purpose::Save))),
            problem: self.unsent.clone(),
            mistake: self.mistake,
            one_text: self.one_text(),
            outside_refused: self.outside_refused,
        }
    }
}
