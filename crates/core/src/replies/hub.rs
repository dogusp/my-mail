//! The hub of automatic replies: one task that does what each account's [`Course`] says: it reads, sends, keeps
//! and tells. What is true, what the user wants and what is said of it is decided there, not here.
//!
//! Requests are tasks of their own that report back with a number; an answer to an older one changes
//! nothing. What the user changed and did not save is kept in the store with every change.

use std::collections::BTreeMap;
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use jiff::tz::TimeZone;
use my_mail_model::{AccountId, AccountKind, Timestamp};
use my_mail_provider::{AutomaticReplies, AutomaticRepliesChange, Client, ProviderError};
use my_mail_store::{KeptReplies, Store, StoreError};
use my_mail_sync::Connectivity;
use tokio::sync::{mpsc, watch};
use tokio::task::{self, AbortHandle, JoinSet};
use tokio::time::Instant;

use super::course::{Course, Ended, Here, Kept, Said, Step, unexpected};
use super::form::Known;
use super::view::{ReminderOf, RepliesCommand, RepliesEvent, RepliesMode, RepliesOn, RepliesPage};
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

/// How long the mailbox's time zone is waited for once the replies are there: it only helps choosing one.
const ZONE_LAST: Duration = Duration::from_secs(2);

/// Outlook on the web's page for automatic replies, for work and for personal accounts.
const OUTLOOK_WORK: &str = "https://outlook.office.com/mail/options/mail/automaticReplies";
const OUTLOOK_PERSONAL: &str = "https://outlook.live.com/mail/0/options/mail/automaticReplies";
/// The page of Gmail's settings that has the vacation responder.
const GMAIL: &str = "https://mail.google.com/mail/#settings/general";

/// The provider's own page for the automatic replies of such an account.
pub(super) const fn page_on_the_web(kind: AccountKind) -> &'static str {
    match kind {
        AccountKind::Personal => OUTLOOK_PERSONAL,
        AccountKind::Gmail | AccountKind::GoogleWorkspace => GMAIL,
        // A mail server has no automatic replies my-mail could ask for.
        AccountKind::WorkOrSchool | AccountKind::MailServer => OUTLOOK_WORK,
    }
}

/// An account's automatic replies.
struct Own<M> {
    mailbox: M,
    kind: AccountKind,
    course: Course,
    reading: Option<(u64, AbortHandle)>,
    sending: Option<Sending>,
    /// The IANA name of the mailbox's zone, once it is known.
    zone: Option<String>,
}

/// A change on its way.
struct Sending {
    number: u64,
    /// The course's number of it.
    change: u64,
    work: AbortHandle,
}

/// What a request brought.
enum Answer {
    Read(Result<AutomaticReplies, Problem>, Option<String>),
    Sent(Ended),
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
    /// my-mail quits: nothing is asked for any more.
    quits: bool,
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
            quits: false,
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
                        self.broke(error.id()).await;
                    }
                }
                () = tokio::time::sleep_until(self.read_at) => self.read_all(),
                // What is told follows the clock.
                () = tokio::time::sleep(next.unwrap_or_default()), if next.is_some() => {}
            }
        }
    }

    fn is_offline(&self) -> bool {
        *self.network.borrow() == Connectivity::Offline
    }

    fn emit(&self, event: RepliesEvent) {
        self.events.emit(Event::Replies(event));
    }

    /// What was sent and not answered is waited for a moment: the user pressed the button. What still waits for
    /// that is not sent any more.
    async fn finish(&mut self) {
        const LAST: Duration = Duration::from_secs(2);
        self.quits = true;
        for own in self.accounts.values_mut() {
            own.stop_reading();
            own.course.quits();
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

    /// A task ended without a word: what waits for its answer waits no longer.
    async fn broke(&mut self, task: task::Id) {
        let found = self.accounts.iter_mut().find_map(|(id, own)| {
            if own.reading.take_if(|(_, work)| work.id() == task).is_some() {
                return Some((*id, None));
            }
            let sending = own.sending.take_if(|sending| sending.work.id() == task);
            sending.map(|sending| (*id, Some(sending.change)))
        });
        let problem = unexpected("The request broke off.");
        match found {
            Some((id, None)) => self.not_read(id, Some(problem)),
            Some((id, Some(change))) => self.sent(id, change, Ended::Lost(problem)).await,
            None => {}
        }
    }

    // ----- Accounts and the network -----

    pub(super) async fn follow_accounts(&mut self) {
        let mut now = self.mailboxes.borrow_and_update().clone();
        // The others have none that is read here.
        now.retain(|(_, mailbox)| mailbox.at().is_microsoft());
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
                    own.stop_reading();
                    read.push(id);
                }
                own
            } else {
                read.push(id);
                let kind = kinds.get(&id).copied();
                let kind = kind.unwrap_or(AccountKind::WorkOrSchool);
                let client = self.clients.mailbox(id, &mailbox);
                let one_text = kind == AccountKind::Personal
                    || client.is_ok_and(|client| client.has_one_reply_text());
                let kept = kept.remove(&id).unwrap_or_default();
                Own::new(mailbox, kind, one_text, kept).await
            };
            self.accounts.insert(id, own);
        }
        for mut own in before.into_values() {
            own.stop_reading();
            // Nothing is sent for an account that is not here any more.
            if let Some(sending) = own.sending.take() {
                sending.work.abort();
            }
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
                    own.course.went_offline();
                }
            }
            Connectivity::Online if std::mem::take(&mut self.was_offline) => {
                // A question from before may never be answered on the new connection.
                self.accounts.values_mut().for_each(Own::stop_reading);
                self.read_all();
            }
            _ => {}
        }
    }

    // ----- Asking -----

    pub(super) fn read_all(&mut self) {
        self.read_at = Instant::now() + self.pace.every;
        for id in self.order.clone() {
            self.read(id);
        }
    }

    /// Reads an account's, unless that is under way. While something is sent, its answer says it.
    fn read(&mut self, id: AccountId) {
        if self.quits {
            return;
        }
        if self.is_offline() {
            // Once the connection is back, all are read, also when it is back before its loss was told.
            self.was_offline = true;
            self.not_read(id, None);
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
        let client = match self.clients.mailbox(id, &own.mailbox) {
            Ok(client) => client,
            Err(error) => {
                let problem = Problem::from_provider(&error);
                self.not_read(id, Some(problem));
                return;
            }
        };
        let (report, wants_zone) = (self.report.clone(), own.zone.is_none());
        let (mailbox, last) = (own.mailbox.clone(), self.pace.read_last);
        let work = self.tasks.spawn(async move {
            let mut replies = pin!(tokio::time::timeout(last, async {
                let read = client.automatic_replies().await;
                read.map_err(|error| problem(&error, &mailbox))
            }));
            let mut asked_zone = pin!(mailbox_zone(&client));
            let (mut zone, mut waits) = (None, wants_zone);
            let read = loop {
                tokio::select! {
                    read = &mut replies => break read,
                    found = &mut asked_zone, if waits => (zone, waits) = (found, false),
                }
            };
            let read = read.unwrap_or_else(|_| Err(no_answer()));
            if waits && read.is_ok() {
                let found = tokio::time::timeout(ZONE_LAST, asked_zone).await;
                zone = found.unwrap_or_default();
            }
            let _ = report.send(Report::Answer(id, number, Answer::Read(read, zone)));
        });
        own.reading = Some((number, work));
    }

    /// Sends `what`; an answer to a reading that is under way would be older.
    fn send(&mut self, id: AccountId, change: u64, what: AutomaticRepliesChange) {
        self.last_number += 1;
        let number = self.last_number;
        let Some(own) = self.accounts.get_mut(&id) else {
            return;
        };
        own.stop_reading();
        let (clients, mailbox) = (self.clients.clone(), own.mailbox.clone());
        let (report, last) = (self.report.clone(), self.pace.send_last);
        let work = self.tasks.spawn(async move {
            let sending = async {
                let client = clients.mailbox(id, &mailbox)?;
                client.change_automatic_replies(what).await
            };
            let ended = match tokio::time::timeout(last, sending).await {
                Ok(Ok(stored)) => Known::of(stored).map_or_else(
                    || {
                        Ended::Lost(unexpected(
                            "The automatic replies came back in an unknown time zone.",
                        ))
                    },
                    Ended::Made,
                ),
                Ok(Err(error)) if error.may_have_arrived() => {
                    Ended::Lost(problem(&error, &mailbox))
                }
                Ok(Err(error)) => Ended::Refused(problem(&error, &mailbox)),
                Err(_) => Ended::Lost(no_answer()),
            };
            let _ = report.send(Report::Answer(id, number, Answer::Sent(ended)));
        });
        own.sending = Some(Sending {
            number,
            change,
            work,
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
                    Ok(Some(known)) => self.was_read(id, known).await,
                    Ok(None) => {
                        let details = "The time zone of the automatic replies is not known.";
                        self.not_read(id, Some(unexpected(details)));
                    }
                    Err(problem) => self.not_read(id, Some(problem)),
                }
            }
            Report::Answer(id, number, Answer::Sent(ended)) => {
                let Some(own) = self.accounts.get_mut(&id) else {
                    return;
                };
                let Some(sending) = own.sending.take_if(|sending| sending.number == number) else {
                    return;
                };
                self.sent(id, sending.change, ended).await;
            }
        }
    }

    fn look_again_soon(&mut self) {
        let again = Instant::now() + self.pace.again;
        self.read_at = self.read_at.min(again);
    }

    /// They could not be read; `None` without a connection.
    fn not_read(&mut self, id: AccountId, problem: Option<Problem>) {
        if let Some(problem) = &problem {
            tracing::debug!(reason = ?problem.reason, "automatic replies could not be read");
            if problem.passes() {
                self.look_again_soon();
            }
        }
        if let Some(own) = self.accounts.get_mut(&id) {
            let step = own.course.was_not_read(problem);
            self.follow(id, step);
        }
    }

    /// They are like this at the server now.
    async fn was_read(&mut self, id: AccountId, stored: Known) {
        let offline = self.is_offline();
        self.was_offline |= offline;
        self.learn(id, move |course, here| {
            course.was_read(stored, offline, here)
        })
        .await;
    }

    /// The course's change `change` ended.
    async fn sent(&mut self, id: AccountId, change: u64, ended: Ended) {
        let offline = self.is_offline();
        self.was_offline |= offline;
        self.learn(id, move |course, here| {
            course.ended(change, ended, offline, here)
        })
        .await;
    }

    /// Tells the course something about the server, off the runtime's threads: texts can be long.
    async fn learn(
        &mut self,
        id: AccountId,
        what: impl FnOnce(&mut Course, &Here) -> Step + Send + 'static,
    ) {
        let Some(own) = self.accounts.get_mut(&id) else {
            return;
        };
        let mut course = own.course.clone();
        let done = tokio::task::spawn_blocking(move || {
            let step = what(&mut course, &here());
            (course, step)
        });
        match done.await {
            Ok((course, step)) => {
                own.course = course;
                self.keep(id).await;
                self.follow(id, step);
            }
            Err(error) => {
                tracing::error!(
                    panicked = error.is_panic(),
                    "automatic replies could not be worked out"
                );
                let problem = unexpected("The automatic replies could not be worked out.");
                let step = own.course.stumbled(problem);
                self.follow(id, step);
            }
        }
    }

    /// Does what the course says.
    fn follow(&mut self, account: AccountId, step: Step) {
        for said in step.said {
            self.emit(match said {
                Said::TurnedOff => RepliesEvent::TurnedOff { account },
                Said::TurnOffFailed(problem) => RepliesEvent::TurnOffFailed { account, problem },
                Said::UndoFailed(problem) => RepliesEvent::UndoFailed { account, problem },
                Said::Unsure { off } => RepliesEvent::Unsure { account, off },
            });
        }
        if step.look_again {
            self.look_again_soon();
        }
        if let Some((change, what)) = step.send {
            self.send(account, change, what);
        } else if step.read {
            self.read(account);
        }
    }

    /// Writes down what is known and what is not saved.
    async fn keep(&self, id: AccountId) {
        let Some(own) = self.accounts.get(&id) else {
            return;
        };
        let now = own.course.kept();
        let kept = KeptReplies {
            known: now
                .known
                .and_then(|(known, at)| Some((written(Some(&known))?, at))),
            unsaved: written(now.draft.as_ref()),
            turned_off: written(now.before_off.as_ref()),
        };
        match self.store.keep_replies(id, kept).await {
            // It was removed meanwhile.
            Ok(()) | Err(StoreError::NotFound { .. } | StoreError::Closed) => {}
            Err(error) => tracing::warn!(%error, "automatic replies could not be kept"),
        }
    }

    // ----- Commands -----

    pub(super) async fn command(&mut self, command: RepliesCommand) {
        match command {
            RepliesCommand::Query => self.told_on = None,
            RepliesCommand::Open { account } => {
                self.told_page = None;
                // An account that is not here yet is told as soon as it is.
                self.page = Some(account);
                self.asked(account, |course, _| course.opened());
            }
            RepliesCommand::Close => self.page = None,
            RepliesCommand::Edit {
                account,
                before,
                form,
            } => {
                self.asked(account, |course, _| {
                    course.edit(&before, form);
                    Step::default()
                });
                self.keep(account).await;
            }
            RepliesCommand::MissingShown {
                account,
                everyone_else,
            } => self.asked(account, |course, _| {
                course.missing_was_told(everyone_else);
                Step::default()
            }),
            RepliesCommand::Discard { account } => {
                self.asked(account, |course, _| {
                    course.discard();
                    Step::default()
                });
                self.keep(account).await;
            }
            RepliesCommand::Save { account } => {
                self.asked(account, Course::save);
                self.keep(account).await;
            }
            RepliesCommand::TryAgain { account } => self.asked(account, Course::try_again),
            RepliesCommand::TurnOff { account } => self.asked(account, Course::turn_off),
            RepliesCommand::UndoTurnOff { account } => self.asked(account, Course::undo),
            RepliesCommand::FindZone { text } => self.find_zone(text),
            RepliesCommand::OpenOnTheWeb { account, window } => {
                self.open_on_the_web(account, window);
            }
        }
    }

    /// The user asks for something.
    fn asked(&mut self, account: AccountId, what: impl FnOnce(&mut Course, &Here) -> Step) {
        if let Some(own) = self.accounts.get_mut(&account) {
            let step = what(&mut own.course, &here());
            self.follow(account, step);
        }
    }

    fn find_zone(&self, text: String) {
        let page = self.page.and_then(|page| self.accounts.get(&page));
        let mailboxes = page.and_then(|own| own.zone.clone());
        let form = page.and_then(|own| own.course.form());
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

    fn open_on_the_web(&mut self, account: AccountId, window: ParentWindow) {
        let kind = self.accounts.get(&account).map(|own| own.kind);
        let url = page_on_the_web(kind.unwrap_or(AccountKind::WorkOrSchool));
        let (desktop, report) = (Arc::clone(&self.desktop), self.report.clone());
        self.tasks.spawn(async move {
            match desktop.open_link(url.to_owned(), window).await {
                // The user was asked which browser, and thought better of it.
                Ok(()) | Err(BrowserError::Refused(1)) => {}
                Err(error) => {
                    tracing::warn!(
                        kind = error.kind(),
                        "the page of the automatic replies could not be opened"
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
        let known = self.accounts.values().filter_map(|own| own.course.known());
        let next = known.filter_map(|known| known.next_change(now)).min()?;
        let millis = next.unix_millis().saturating_sub(now.unix_millis());
        Some(Duration::from_millis(u64::try_from(millis).unwrap_or(0)).min(LOOK_AGAIN))
    }

    fn tell(&mut self) {
        let now = Timestamp::now();
        let going_out = |id: &AccountId| {
            let known = self.accounts.get(id)?.course.known()?;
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
        let offline = self.is_offline();
        let page = self.page.map(|id| match self.accounts.get(&id) {
            Some(own) => own.course.page(id, now, offline),
            None => RepliesPage::no_account(id),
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
fn problem<M: Mailbox>(error: &ProviderError, mailbox: &M) -> Problem {
    let problem = Problem::from_provider(error);
    if problem.reason == ProblemReason::SignInAgain {
        mailbox.refused(error.claims().map(str::to_owned));
    }
    problem
}

fn here() -> Here {
    Here {
        now: Timestamp::now(),
        zone: TimeZone::system(),
    }
}

/// The page does not wait for ever.
fn no_answer() -> Problem {
    Problem {
        reason: ProblemReason::NoAnswer,
        details: "There was no answer in time.".to_owned(),
    }
}

/// The time zone of the mailbox. It only helps choosing one: without it, the computer's is offered.
async fn mailbox_zone<M: Mailbox>(client: &Client<M>) -> Option<String> {
    client.mailbox_time_zone().await.unwrap_or_else(|error| {
        tracing::debug!(kind = ?error.kind(), "the mailbox's time zone is not known");
        None
    })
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
    async fn new(mailbox: M, kind: AccountKind, one_text: bool, kept: KeptReplies) -> Self {
        let known = kept.known;
        let kept = Kept {
            known: known.and_then(|(known, at)| Some((read(&known)?, at))),
            draft: kept.unsaved.as_deref().and_then(read),
            before_off: kept.turned_off.as_deref().and_then(read),
        };
        // Texts can be long: off the runtime's threads.
        let made = tokio::task::spawn_blocking(move || Course::new(one_text, kept, &here()));
        let course = made.await.unwrap_or_else(|error| {
            tracing::error!(panicked = error.is_panic(), "a form could not be made");
            Course::new(one_text, Kept::default(), &here())
        });
        Self {
            mailbox,
            kind,
            course,
            reading: None,
            sending: None,
            zone: None,
        }
    }

    /// Its answer, if one comes, is of no use any more.
    fn stop_reading(&mut self) {
        if let Some((_, reading)) = self.reading.take() {
            reading.abort();
        }
    }
}
