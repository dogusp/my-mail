//! The notifications' hub: one task that holds the notifications that are shown.

use std::time::Duration;

use my_mail_model::{AccountId, Day, FolderId, FolderRole, MailAction, MessageId, MessageSummary};
use my_mail_store::StoreError;
use tokio::sync::mpsc;
use tokio::time::Instant;

use super::decide::{Looking, deserves, still_new};
use super::desk::{Button, Desk, Note, Reaction};
use super::text::{self, News, Text, Writes};
use super::view::{Activation, NotifyCommand, NotifyEvent};
use super::{Input, Parts};
use crate::calendar::{CalendarCommand, Key, Note as Reminder, RemindAct, Ringing, SnoozeBy};
use crate::{Event, NotificationContent, ParentWindow, agenda, calendar, contacts};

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
    /// The notifications of reminders, by their events.
    reminders: Vec<(u64, Key, Day)>,
    /// The one notification for all reminders that have none of their own.
    more_shown: Option<u64>,
    writes: Writes,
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
            reminders: Vec::new(),
            more_shown: None,
            writes: Writes::default(),
            keys: 0,
        }
    }

    /// Runs until it is told to shut down, or nobody can tell it anything any more.
    pub(super) async fn run(mut self, mut inputs: mpsc::UnboundedReceiver<Input>) {
        let mut reminders = self.parts.reminders.take();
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
                Some(reminder) = next(&mut reminders) => self.remind(reminder).await,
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
                if active && let Some(contacts) = &self.parts.contacts {
                    let _ = contacts.send(contacts::Input::Looked);
                }
            }
            NotifyCommand::Clock {
                twelve_hours,
                month_first,
            } => {
                self.writes = Writes {
                    twelve_hours,
                    month_first,
                };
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

    // ----- Reminders -----

    async fn remind(&mut self, reminder: Reminder) {
        match reminder {
            Reminder::Rings(event) => self.ring(*event).await,
            Reminder::Over(key) => {
                let shown = std::mem::take(&mut self.reminders);
                for (note, about, day) in shown {
                    if about == key {
                        self.desk.withdraw(note).await;
                    } else {
                        self.reminders.push((note, about, day));
                    }
                }
            }
            Reminder::Fewer(count) => {
                // The user may have put it away, or the desktop never showed it.
                if let Some(key) = self.more_shown {
                    let note = more_reminders(key, count, true);
                    if !self.desk.show(&note).await {
                        self.withdraw_more().await;
                    }
                }
            }
            Reminder::More(count) => {
                self.withdraw_more().await;
                if count > 0 {
                    self.keys += 1;
                    let note = more_reminders(self.keys, count, false);
                    self.more_shown = self.desk.show(&note).await.then_some(note.key);
                }
            }
        }
    }

    async fn withdraw_more(&mut self) {
        if let Some(key) = self.more_shown.take() {
            self.desk.withdraw(key).await;
        }
    }

    /// Shows a reminder, whether the window is in front or not: whoever writes a mail in it looks at no card.
    async fn ring(&mut self, event: Ringing) {
        let content = self.parts.settings.borrow().notification_content;
        let buttons: &'static [Button] = match (content, event.can_join) {
            (NotificationContent::Everything, true) => {
                &[Button::Join, Button::Snooze, Button::OpenEvent]
            }
            (NotificationContent::Everything, false) => &[Button::Snooze, Button::OpenEvent],
            // As with mail: a button would say something of it.
            _ => &[],
        };
        let text = text::reminder(&event, content, self.writes);
        if let Some(note) = self.show(text, buttons, "x-my-mail.reminder").await {
            self.reminders.push((note, event.key, event.day));
        }
    }

    /// The user clicked a reminder or one of its buttons.
    fn answered(
        &self,
        key: Key,
        day: Day,
        button: Button,
        activation: Activation,
    ) -> Option<NotifyEvent> {
        let command = match button {
            Button::Join => CalendarCommand::Join {
                key,
                window: ParentWindow::none(),
            },
            Button::Snooze => CalendarCommand::Remind {
                key,
                act: RemindAct::Snooze(SnoozeBy::FiveMinutes),
            },
            _ => {
                return Some(NotifyEvent::OpenEvent {
                    key,
                    day,
                    activation,
                });
            }
        };
        if let Some(calendar) = &self.parts.calendar {
            let _ = calendar.send(calendar::Input::Command(command));
        }
        None
    }

    /// The user clicked the notification for the reminders that have none of their own.
    fn opened(&self, activation: Activation) -> NotifyEvent {
        if let Some(calendar) = &self.parts.calendar {
            let _ = calendar.send(calendar::Input::Command(CalendarCommand::OpenMore));
        }
        NotifyEvent::OpenReminders { activation }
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
            is_quiet: false,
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
                self.reminders.clear();
                self.more_shown = None;
                self.unsent_shown = None;
            }
            Reaction::Dismissed { key } => {
                self.shown.retain(|shown| shown.key != key);
                self.unsent_shown = self.unsent_shown.filter(|shown| *shown != key);
                // They are still on the card.
                self.reminders.retain(|(shown, ..)| *shown != key);
                self.more_shown = self.more_shown.filter(|shown| *shown != key);
            }
            Reaction::Pressed { key, button, token } => {
                let activation = Activation(token);
                let event = if self.unsent_shown == Some(key) {
                    self.unsent_shown = None;
                    Some(NotifyEvent::ShowOutbox { activation })
                } else if self.more_shown == Some(key) {
                    self.more_shown = None;
                    Some(self.opened(activation))
                } else if let Some(at) = self.shown.iter().position(|shown| shown.key == key) {
                    pressed(&self.shown.remove(at), button, activation)
                } else if let Some(at) = self.reminders.iter().position(|(shown, ..)| *shown == key)
                {
                    let (_, about, day) = self.reminders.remove(at);
                    self.answered(about, day, button, activation)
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
        let reminders = std::mem::take(&mut self.reminders);
        let all = async {
            self.withdraw_unsent().await;
            self.withdraw_more().await;
            for shown in shown {
                self.desk.withdraw(shown.key).await;
            }
            for (note, ..) in reminders {
                self.desk.withdraw(note).await;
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
        (
            Button::ShowOutbox
            | Button::Join
            | Button::Snooze
            | Button::OpenEvent
            | Button::OpenReminders,
            _,
        ) => None,
    }
}

/// The one notification of the reminders that have none of their own. Its button says nothing of any event.
fn more_reminders(key: u64, count: usize, is_quiet: bool) -> Note {
    let text = text::more_reminders(count);
    Note {
        key,
        title: text.title,
        body: text.body,
        buttons: &[Button::OpenReminders],
        category: "x-my-mail.reminder",
        is_quiet,
    }
}

/// The next reminder. Waits for ever where there are none.
async fn next(reminders: &mut Option<mpsc::UnboundedReceiver<Reminder>>) -> Option<Reminder> {
    let Some(told) = reminders else {
        return std::future::pending().await;
    };
    let reminder = told.recv().await;
    if reminder.is_none() {
        *reminders = None;
    }
    reminder
}

/// Waits until `time`; the caller asks only when there is one.
async fn until(time: Option<Instant>) {
    match time {
        Some(time) => tokio::time::sleep_until(time).await,
        None => std::future::pending().await,
    }
}
