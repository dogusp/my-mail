//! The notifications' hub: one task that holds the notifications that are shown.

use std::time::Duration;

use my_mail_model::{AccountId, FolderId, FolderRole, MailAction, MessageId, MessageSummary};
use my_mail_store::StoreError;
use tokio::sync::mpsc;
use tokio::time::Instant;

use super::decide::{Looking, deserves, still_new};
use super::desk::{Button, Desk, Note, Reaction};
use super::text::{self, News, Text};
use super::view::{Activation, NotifyCommand, NotifyEvent};
use super::{Input, Parts};
use crate::{Event, NotificationContent, agenda, calendar};

/// The most notifications of new mail kept in mind. Beyond it the oldest stay on the desktop until
/// the user takes them away.
const MAX_SHOWN: usize = 100;
/// The most messages of one check looked at: more is not a check but a flood, and the title's count
/// says enough.
const MAX_GATHERED: usize = 500;
/// How long stopping waits for the notifications to go away.
const CLEAR_TIMEOUT: Duration = Duration::from_millis(500);

/// A notification on the desktop.
struct Shown {
    key: u64,
    /// The messages it tells of that are still news.
    about: Vec<(AccountId, MessageId)>,
    /// It told of one message only.
    single: bool,
}

pub(super) struct Hub {
    parts: Parts,
    desk: Desk,
    looking: Looking,
    /// What came and was not told of yet.
    gathered: Vec<MessageId>,
    /// When it is, and the latest it may be.
    tell_at: Option<(Instant, Instant)>,
    look_at: Option<Instant>,
    shown: Vec<Shown>,
    unsent: u32,
    /// The notification about unsent mail.
    unsent_shown: Option<u64>,
    keys: u64,
}

impl Hub {
    pub(super) fn new(parts: Parts) -> Self {
        let desk = Desk::new(parts.bus.clone(), parts.since.unix_millis());
        Self {
            parts,
            desk,
            looking: Looking::default(),
            gathered: Vec::new(),
            tell_at: None,
            look_at: None,
            shown: Vec::new(),
            unsent: 0,
            unsent_shown: None,
            keys: 0,
        }
    }

    /// Runs until it is told to shut down, or nobody can tell it anything any more.
    pub(super) async fn run(mut self, mut inputs: mpsc::UnboundedReceiver<Input>) {
        loop {
            let (tell_at, look_at) = (self.tell_at.map(|(at, _)| at), self.look_at);
            tokio::select! {
                biased;
                input = inputs.recv() => match input {
                    Some(Input::Command(command)) => self.command(command).await,
                    Some(Input::Came { account, messages }) => self.came(account, messages).await,
                    Some(Input::Changed) => {
                        if !self.shown.is_empty() && self.look_at.is_none() {
                            self.look_at = Some(Instant::now() + self.parts.pace.look);
                        }
                    }
                    Some(Input::List(list)) => self.looking.list = list,
                    Some(Input::AgendaShown(shown)) => self.looking.agenda = shown,
                    Some(Input::Shutdown(reply)) => {
                        self.clear().await;
                        let _ = reply.send(());
                        return;
                    }
                    None => return,
                },
                reaction = self.desk.reaction() => self.react(reaction).await,
                () = until(look_at), if look_at.is_some() => self.look().await,
                () = until(tell_at), if tell_at.is_some() => self.tell().await,
            }
        }
    }

    async fn command(&mut self, command: NotifyCommand) {
        match command {
            NotifyCommand::WindowActive { active } => {
                self.looking.active = active;
                if active && let Some(agenda) = &self.parts.agenda {
                    let _ = agenda.send(agenda::Input::Looked);
                }
                if active && let Some(calendar) = &self.parts.calendar {
                    let _ = calendar.send(calendar::Input::Looked);
                }
            }
            NotifyCommand::Unsent { count } => {
                let grew = count > self.unsent;
                self.unsent = count;
                if count == 0 {
                    self.withdraw_unsent().await;
                } else if grew && !self.looking.active && self.parts.settings.borrow().notifications
                {
                    self.withdraw_unsent().await;
                    let text = text::unsent(count);
                    self.unsent_shown = self
                        .show(text, &[Button::ShowOutbox], "transfer.error")
                        .await;
                }
            }
        }
    }

    async fn withdraw_unsent(&mut self) {
        if let Some(key) = self.unsent_shown.take() {
            self.desk.withdraw(key).await;
        }
    }

    // ----- New mail -----

    /// Gathers what came, and tells the agenda about mail that belongs to a meeting.
    async fn came(&mut self, account: AccountId, messages: Vec<MessageId>) {
        let mut meeting = false;
        let sorted = self.sorted().await;
        for id in messages {
            let Some((message, role)) = self.message(id).await else {
                continue;
            };
            meeting |= message.meeting.is_some();
            if self.gathered.len() < MAX_GATHERED && self.is_news(&message, role, &[], &sorted) {
                self.gathered.push(id);
                let now = Instant::now();
                let latest = self
                    .tell_at
                    .map_or(now + self.parts.pace.gather_most, |(_, latest)| latest);
                self.tell_at = Some(((now + self.parts.pace.gather).min(latest), latest));
            }
        }
        if meeting && let Some(agenda) = &self.parts.agenda {
            let _ = agenda.send(agenda::Input::Changed(account));
        }
        if meeting && let Some(calendar) = &self.parts.calendar {
            let _ = calendar.send(calendar::Input::MeetingMail(account));
        }
    }

    /// Which accounts sort their mail into Focused and Other.
    async fn sorted(&self) -> Vec<(AccountId, bool)> {
        self.parts.store.sorts_focused().await.unwrap_or_else(|error| {
            tracing::warn!(%error, "Focused and Other could not be read; mail counts as sorted");
            Vec::new()
        })
    }

    /// `sorted` says which accounts sort their mail into Focused and Other.
    fn is_news(
        &self,
        message: &MessageSummary,
        role: FolderRole,
        own: &[String],
        sorted: &[(AccountId, bool)],
    ) -> bool {
        let sorted = !sorted.contains(&(message.account, false));
        let since = self.parts.since;
        self.parts.settings.borrow().notifications
            && deserves(message, role, own, since, sorted, &self.looking)
    }

    /// Tells of what was gathered, if it is still news: a rule or another device may have been
    /// quicker.
    async fn tell(&mut self) {
        self.tell_at = None;
        let gathered = std::mem::take(&mut self.gathered);
        let accounts = match self.parts.store.accounts().await {
            Ok(accounts) => accounts,
            Err(error) => {
                tracing::warn!(%error, "the accounts cannot be read; new mail is not told of");
                return;
            }
        };
        let own: Vec<String> = accounts
            .iter()
            .map(|account| account.address.as_str().to_owned())
            .collect();
        let mut news = Vec::new();
        let sorted = self.sorted().await;
        for id in gathered {
            let Some((message, role)) = self.message(id).await else {
                continue;
            };
            // An account that was removed waits for its Undo to pass, with its mail.
            let there = accounts
                .iter()
                .any(|account| account.id == message.account && !account.removal_pending);
            if there && self.is_news(&message, role, &own, &sorted) {
                news.push(News {
                    account: message.account,
                    message: message.id,
                    sender: message
                        .from
                        .as_ref()
                        .map(|from| from.label().to_owned())
                        .unwrap_or_default(),
                    subject: message.subject.as_str().to_owned(),
                    preview: message.preview.as_str().to_owned(),
                });
            }
        }
        if news.is_empty() {
            return;
        }
        let names: Vec<(AccountId, String)> = accounts
            .iter()
            .map(|account| {
                // As everywhere (DESIGN §7): by its kind, and by its address where two are of one.
                let same = accounts
                    .iter()
                    .filter(|other| other.kind().word() == account.kind().word())
                    .count();
                let name = match account.kind().word() {
                    Some(word) if same == 1 => word,
                    _ => account.address.as_str(),
                };
                (account.id, name.to_owned())
            })
            .collect();
        let content = self.parts.settings.borrow().notification_content;
        let single = news.len() == 1;
        let buttons: &'static [Button] = if single && content != NotificationContent::NewMailOnly {
            &[Button::Archive, Button::MarkAsRead]
        } else {
            &[]
        };
        let text = text::new_mail(&news, &names, content);
        let Some(key) = self.show(text, buttons, "email.arrived").await else {
            return;
        };
        if self.shown.len() == MAX_SHOWN {
            let oldest = self.shown.remove(0);
            self.desk.forget(oldest.key);
        }
        self.shown.push(Shown {
            key,
            about: news.iter().map(|new| (new.account, new.message)).collect(),
            single,
        });
    }

    async fn show(
        &mut self,
        text: Text,
        buttons: &'static [Button],
        category: &'static str,
    ) -> Option<u64> {
        self.keys += 1;
        let note = Note {
            key: self.keys,
            title: text.title,
            body: text.body,
            buttons,
            category,
        };
        self.desk.show(&note).await.then_some(note.key)
    }

    // ----- What was told of -----

    /// Takes away the notifications whose mail is no longer news.
    async fn look(&mut self) {
        self.look_at = None;
        for mut shown in std::mem::take(&mut self.shown) {
            let mut left = Vec::new();
            for (account, id) in shown.about {
                match self.read(id).await {
                    Ok(Some((message, role))) if still_new(&message, role) => {
                        left.push((account, id));
                    }
                    Ok(_) => {}
                    // Nobody knows; it stays.
                    Err(_) => left.push((account, id)),
                }
            }
            shown.about = left;
            if shown.about.is_empty() {
                self.desk.withdraw(shown.key).await;
            } else {
                self.shown.push(shown);
            }
        }
    }

    async fn react(&mut self, reaction: Reaction) {
        match reaction {
            Reaction::Restarted => {
                self.shown.clear();
                self.unsent_shown = None;
            }
            Reaction::Dismissed { key } => {
                self.shown.retain(|shown| shown.key != key);
                self.unsent_shown = self.unsent_shown.filter(|shown| *shown != key);
            }
            Reaction::Pressed { key, button, token } => {
                let activation = Activation(token);
                let event = if self.unsent_shown == Some(key) {
                    self.unsent_shown = None;
                    Some(NotifyEvent::ShowOutbox { activation })
                } else if let Some(at) = self.shown.iter().position(|shown| shown.key == key) {
                    pressed(&self.shown.remove(at), button, activation)
                } else {
                    None
                };
                // Some servers keep it on the screen.
                self.desk.withdraw(key).await;
                if let Some(event) = event {
                    self.parts.events.emit(Event::Notify(event));
                }
            }
        }
    }

    /// Nothing answers the buttons once my-mail is gone.
    async fn clear(&mut self) {
        let shown = std::mem::take(&mut self.shown);
        let all = async {
            self.withdraw_unsent().await;
            for shown in shown {
                self.desk.withdraw(shown.key).await;
            }
        };
        if tokio::time::timeout(CLEAR_TIMEOUT, all).await.is_err() {
            tracing::debug!("the notification server is slow; some notifications stay");
        }
    }

    // ----- The store -----

    async fn read(
        &self,
        id: MessageId,
    ) -> Result<Option<(MessageSummary, FolderRole)>, StoreError> {
        let Some(message) = self.parts.store.message(id).await? else {
            return Ok(None);
        };
        let folder: FolderId = message.folder;
        let folder = self.parts.store.folder(folder).await?;
        Ok(folder.map(|folder| (message, folder.role)))
    }

    async fn message(&self, id: MessageId) -> Option<(MessageSummary, FolderRole)> {
        match self.read(id).await {
            Ok(read) => read,
            Err(error) => {
                tracing::debug!(%error, "a new message cannot be read; it is not told of");
                None
            }
        }
    }
}

/// What a click on a notification of new mail, or on one of its buttons, means.
fn pressed(shown: &Shown, button: Button, activation: Activation) -> Option<NotifyEvent> {
    let one = shown.about.first().filter(|_| shown.single);
    let act = |action| {
        one.map(|(account, message)| NotifyEvent::Act {
            action,
            account: *account,
            message: *message,
        })
    };
    match (button, one) {
        (Button::Archive, _) => act(MailAction::Archive),
        (Button::MarkAsRead, _) => act(MailAction::Read(true)),
        (Button::Open, Some((account, message))) => Some(NotifyEvent::OpenMessage {
            account: *account,
            message: *message,
            activation,
        }),
        (Button::Open, None) => {
            let first = shown.about.first().map(|(account, _)| *account);
            Some(NotifyEvent::OpenInbox {
                account: first
                    .filter(|first| shown.about.iter().all(|(account, _)| account == first)),
                activation,
            })
        }
        (Button::ShowOutbox, _) => None,
    }
}

/// Waits until `time`; the caller asks only when there is one.
async fn until(time: Option<Instant>) {
    match time {
        Some(time) => tokio::time::sleep_until(time).await,
        None => std::future::pending().await,
    }
}
