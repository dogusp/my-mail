//! The application hub: one task that knows how this run started, takes links, and remembers.

use std::collections::VecDeque;
use std::time::Duration;

use jiff::tz::TimeZone;
use my_mail_compose::MailLink;
use my_mail_model::{Day, Timestamp};
use my_mail_sync::Connectivity;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use tokio::time::Instant;

use super::file_link::path_of;
use super::instance::{Arrived, Instance};
use super::newest::{self, Ask, NewVersion};
use super::note::Note;
use super::package::Package;
use super::view::{AppCommand, AppEvent, Started, Stopped, Task};
use super::{Input, LateAppearance, Parts, details};
use crate::accounts::{Bus, ParentWindow, portal};
use crate::appearance::AppearanceReader;
use crate::event::EventSink;
use crate::reading::is_from_file;
use crate::status::AccountKinds;
use crate::{Event, Settings};

/// How long my-mail is used before it asks about mail links.
const FIRST_DAY: Duration = Duration::from_hours(24);

/// The longest one timer runs: the clock can be set meanwhile, and the computer sleeps.
const LOOK_AGAIN: Duration = Duration::from_mins(30);

/// The link of "Try a mail link": the domain is reserved for examples, so it can go to nobody.
const TRIAL: &str = "mailto:someone@example.com?subject=A%20mail%20link";

/// The most links that wait for an account.
const MOST_WAITING: usize = 10;

pub(super) struct Hub {
    instance: Option<Instance>,
    note: Note,
    stopped: Option<Stopped>,
    portal: Bus,
    settings: watch::Receiver<Settings>,
    kinds: watch::Receiver<AccountKinds>,
    appearance: LateAppearance,
    events: EventSink,
    /// The interface takes events.
    ready: bool,
    /// Somebody shows how old this version is.
    tells_age: bool,
    /// The link my-mail was started with, until the interface is ready.
    started_with: Option<String>,
    /// What came before the interface was ready.
    early: VecDeque<Arrived>,
    /// Links that wait for an account.
    waiting: Vec<(MailLink, Option<String>)>,
    asked: bool,
    network: watch::Sender<Connectivity>,
    newest: Ask,
    /// GitHub is being asked for the newest version: one question or none.
    asking: JoinSet<NewVersion>,
    released: Option<Day>,
}

impl Hub {
    pub(super) fn new(parts: Parts) -> Self {
        Self {
            instance: parts.instance,
            note: parts.note,
            stopped: parts.stopped,
            portal: parts.portal,
            settings: parts.settings,
            kinds: parts.status.kinds(),
            network: parts.status.network(),
            appearance: parts.appearance,
            events: parts.events,
            ready: false,
            tells_age: false,
            started_with: parts.link,
            early: VecDeque::new(),
            waiting: Vec::new(),
            asked: false,
            newest: parts.newest,
            asking: JoinSet::new(),
            released: parts.released,
        }
    }

    /// Runs until it is told to shut down, or nobody can tell it anything any more.
    pub(super) async fn run(mut self, mut inputs: mpsc::UnboundedReceiver<Input>) {
        loop {
            let ask_at = self.ask_at();
            tokio::select! {
                biased;
                input = inputs.recv() => match input {
                    Some(Input::Command(command)) => self.command(command),
                    Some(Input::Arrived(arrived)) if self.ready => self.arrived(arrived),
                    Some(Input::Arrived(arrived)) => self.early.push_back(arrived),
                    Some(Input::Closing) => self.release().await,
                    Some(Input::Shutdown(reply)) => {
                        self.end().await;
                        let _ = reply.send(());
                        return;
                    }
                    None => {
                        self.end().await;
                        return;
                    }
                },
                Ok(()) = self.kinds.changed() => self.accounts_changed(),
                Some(answer) = self.asking.join_next() => {
                    self.emit(AppEvent::NewVersion(answer.unwrap_or(NewVersion::NoAnswer)));
                }
                // A month can end while nothing happens.
                () = tokio::time::sleep(LOOK_AGAIN), if self.tells_age && self.released.is_some() => {}
                () = tokio::time::sleep_until(ask_at.unwrap_or_else(Instant::now)),
                    if ask_at.is_some() => self.ask(),
            }
            if self.tells_age {
                self.tell_age();
            }
            self.save().await;
        }
    }

    fn emit(&self, event: AppEvent) {
        self.events.emit(Event::App(event));
    }

    async fn save(&mut self) {
        // The note is a small file; it goes to another thread and comes back.
        let nothing = Note::none();
        let mut note = std::mem::replace(&mut self.note, nothing);
        let saved = tokio::task::spawn_blocking(move || {
            note.save();
            note
        });
        if let Ok(note) = saved.await {
            self.note = note;
        } else {
            tracing::error!("what my-mail remembers of its runs is lost");
        }
    }

    async fn release(&mut self) {
        if let Some(instance) = self.instance.take() {
            instance.release().await;
        }
    }

    async fn end(&mut self) {
        self.release().await;
        self.note.end();
        self.save().await;
    }

    fn command(&mut self, command: AppCommand) {
        match command {
            AppCommand::Ready => self.start(),
            AppCommand::LinkArrived { link } => {
                let arrived = Arrived {
                    link: Some(link),
                    activation: None,
                };
                if self.ready {
                    self.arrived(arrived);
                } else {
                    self.early.push_back(arrived);
                }
            }
            AppCommand::WindowsOpen {
                drafts,
                mut messages,
            } => {
                // One that is a file is known by its number in this run only.
                messages.retain(|message| !is_from_file(*message));
                self.note.windows(&drafts, &messages);
            }
            AppCommand::TryMailLink { window } => {
                self.open(TRIAL.to_owned(), window, AppEvent::TryMailLinkFailed);
            }
            AppCommand::OpenPage { page, window } => {
                self.open(page.url().to_owned(), window, AppEvent::PageFailed(page));
            }
            AppCommand::OpenLink { url, window } => self.open_link(&url, window),
            AppCommand::MailLinksAnswered => self.note.settle_mail_links(),
            AppCommand::ShortcutUsed(key) => {
                if self.note.used(key) {
                    self.emit(AppEvent::KeysLearned);
                }
            }
            AppCommand::GotIt => {
                if self.note.keys_learned() {
                    self.emit(AppEvent::KeysLearned);
                }
            }
            AppCommand::AskForNewVersion => self.ask_for_new_version(),
            // It is told right after this, as after anything else that happens.
            AppCommand::TellAge => self.tells_age = true,
            AppCommand::StopAsking => self.asking = JoinSet::new(),
            AppCommand::QueryDetails { qt, window_system } => {
                let desktop = std::env::var("XDG_CURRENT_DESKTOP").ok();
                let look = self.appearance.get().map(AppearanceReader::current);
                let facts = details::Facts {
                    package: Package::of_this_copy(),
                    qt: &qt,
                    window_system: &window_system,
                    dark: look.is_some_and(|look| look.dark),
                    text_size: self.settings.borrow().text_size,
                    desktop: desktop.as_deref(),
                    accounts: *self.kinds.borrow(),
                    last_problem: self.note.last_problem(),
                };
                let text = details::text(&facts, Timestamp::now(), &TimeZone::system());
                self.emit(AppEvent::Details(text));
            }
        }
    }

    fn start(&mut self) {
        if std::mem::replace(&mut self.ready, true) {
            return;
        }
        let link = self.started_with.take();
        let reads = link.as_deref().is_some_and(|link| path_of(link).is_some());
        let writes = link.as_deref().is_some_and(|link| {
            Task::of(link) == Some(Task::NewMail) || MailLink::parse(link).is_ok()
        });
        let started = Started {
            only_writing: (writes || reads) && self.has_accounts(),
            stopped: self.stopped.take(),
            teach_keys: self.note.teaches_keys(),
        };
        self.emit(AppEvent::Started(started));
        if link.is_some() {
            // Qt has the token of this start.
            self.arrived(Arrived {
                link,
                activation: None,
            });
        }
        for arrived in std::mem::take(&mut self.early) {
            self.arrived(arrived);
        }
    }

    fn ask_for_new_version(&mut self) {
        if !self.asking.is_empty() {
            return;
        }
        if *self.network.borrow() == Connectivity::Offline {
            self.emit(AppEvent::NewVersion(NewVersion::Offline));
            return;
        }
        let answer = (self.newest)();
        self.asking
            .spawn(async move { newest::read(answer.await, crate::VERSION) });
    }

    /// Says how old this version is, when it is old and has not said so this month.
    fn tell_age(&mut self) {
        let Some(released) = self.released else {
            return;
        };
        let months = newest::months_since(released, Timestamp::now(), &TimeZone::system());
        if months >= newest::OLD && self.note.tells_age(crate::VERSION, months) {
            self.emit(AppEvent::Old { months });
        }
    }

    fn has_accounts(&self) -> bool {
        self.kinds.borrow().any()
    }

    fn arrived(&mut self, Arrived { link, activation }: Arrived) {
        let Some(link) = link else {
            self.emit(AppEvent::Raise { activation });
            return;
        };
        if let Some(task) = Task::of(&link) {
            // Without an account the window says what comes first.
            self.emit(if self.has_accounts() {
                AppEvent::Task { task, activation }
            } else {
                AppEvent::Raise { activation }
            });
            return;
        }
        if let Some(path) = path_of(&link) {
            self.emit(AppEvent::OpenFile { path, activation });
            return;
        }
        match MailLink::parse(&link) {
            Ok(link) => {
                self.note.settle_mail_links();
                if self.has_accounts() {
                    self.write(link, activation);
                } else {
                    self.emit(AppEvent::LinkWaits {
                        to: link.to.clone(),
                    });
                    if self.waiting.len() == MOST_WAITING {
                        self.waiting.remove(0);
                    }
                    // Its token is for now, not for when there is an account.
                    self.waiting.push((link, None));
                }
            }
            Err(error) => {
                tracing::warn!(%error, "a link that was to be opened could not be read");
                self.emit(AppEvent::BadLink { activation });
            }
        }
    }

    fn write(&self, link: MailLink, activation: Option<String>) {
        self.emit(AppEvent::Write {
            link: Box::new(link),
            activation,
        });
    }

    fn accounts_changed(&mut self) {
        if self.ready && self.has_accounts() {
            for (link, activation) in std::mem::take(&mut self.waiting) {
                self.write(link, activation);
            }
        }
    }

    /// When to look whether it is time to ask about mail links; `None` when it never is.
    fn ask_at(&self) -> Option<Instant> {
        if !self.ready || self.asked || self.note.mail_links_settled() || !self.has_accounts() {
            return None;
        }
        Some(Instant::now() + self.until_asking()?.min(LOOK_AGAIN))
    }

    fn until_asking(&self) -> Option<Duration> {
        let used = Timestamp::now()
            .unix_millis()
            .saturating_sub(self.note.first_used()?.unix_millis());
        // A clock that was set back starts the day again.
        let used = Duration::from_millis(u64::try_from(used).unwrap_or(0));
        Some(FIRST_DAY.saturating_sub(used))
    }

    fn ask(&mut self) {
        if self.until_asking().is_some_and(|left| left.is_zero()) {
            self.asked = true;
            self.emit(AppEvent::AskAboutMailLinks);
        }
    }

    /// Opens a link of a mail being written. It may have come with a quote, so only what a link in
    /// a mail may be is opened.
    fn open_link(&self, url: &str, window: ParentWindow) {
        match my_mail_compose::link_target(url) {
            Some(address) if address.starts_with("mailto:") => {
                match my_mail_compose::MailLink::parse(&address) {
                    Ok(link) => self.write(link, None),
                    Err(_) => self.emit(AppEvent::LinkFailed),
                }
            }
            Some(address) => self.open(address, window, AppEvent::LinkFailed),
            None => {
                tracing::warn!("a link that is no web page and no mail address was not opened");
                self.emit(AppEvent::LinkFailed);
            }
        }
    }

    /// Has the desktop open `address`; `failed` says that it could not be asked.
    fn open(&self, address: String, window: ParentWindow, failed: AppEvent) {
        let (bus, events) = (self.portal.clone(), self.events.clone());
        tokio::spawn(async move {
            match portal::open_uri(&bus, &address, &window).await {
                // The user was asked which application, and thought better of it.
                Ok(()) | Err(portal::BrowserError::Refused(1)) => {}
                Err(error) => {
                    tracing::warn!(
                        kind = error.kind(),
                        "the desktop could not be asked to open something"
                    );
                    events.emit(Event::App(failed));
                }
            }
        });
    }
}
