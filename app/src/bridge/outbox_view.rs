//! What the outbox shows (DESIGN §3.8, ARCHITECTURE §9.7): the messages of all accounts that wait to go
//! out, and what the chosen one waits for. Plain Rust, tested without Qt.

use std::collections::HashMap;

use my_mail_core::Event;
use my_mail_core::writing::{
    DraftId, FailureReason, OutboxMessage, OutboxState, TypedPassphrase, WritingCommand,
    WritingEvent,
};

use super::draft_protection_view::Unlocking;
use super::mail_data::MailData;
use super::protection_text::WRONG_PASSPHRASE;
use super::reading_text::clean;
use super::row_steps::qt_index;
use super::when::Calendar;
use super::writing_text::{self as words, AtServer, Explained};

/// A row of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) draft: DraftId,
    pub(crate) section: &'static str,
    pub(crate) person: String,
    pub(crate) initials: String,
    pub(crate) subject: String,
    pub(crate) time: String,
    pub(crate) kind: &'static str,
    pub(crate) state_text: String,
    pub(crate) spoken_name: String,
}

/// The chosen message, and the count above the list.
#[derive(Debug, Clone, PartialEq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a property of its own"
)]
pub(crate) struct Face {
    pub(crate) count_text: String,
    pub(crate) current_row: i32,
    /// It can become a draft again.
    pub(crate) can_edit: bool,
    pub(crate) kind: &'static str,
    pub(crate) subject: String,
    pub(crate) sender: String,
    pub(crate) address: String,
    pub(crate) initials: String,
    pub(crate) recipients: String,
    pub(crate) body_text: String,
    pub(crate) problem_title: String,
    pub(crate) problem_text: String,
    pub(crate) has_primary: bool,
    /// -1 for none.
    pub(crate) progress: f64,
    pub(crate) actions: Vec<&'static str>,
    pub(crate) action_texts: Vec<String>,
    /// The passphrase of our key is asked for; whether it is being tried, and why the last one didn't open it.
    pub(crate) asks_passphrase: bool,
    pub(crate) unlocking: bool,
    /// Another one for each message and each passphrase that was used.
    pub(crate) passphrase_piece: String,
    pub(crate) passphrase_problem: &'static str,
}

/// What the object does after a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Effect {
    Send(WritingCommand),
    /// It becomes a draft again and opens.
    Edit(DraftId),
    /// The account signs in again.
    SignIn(my_mail_core::AccountId),
    /// It was deleted; the toast can bring it back.
    Deleted(DraftId),
    /// Our key is to be brought in, or looked at in the settings.
    BringIn,
    KeySettings,
    /// How many wait and how many need the user: the folder pane and the status bar show it.
    Counts(usize, usize),
    Announce(String),
}

/// The outbox.
#[derive(Default)]
pub(crate) struct OutboxView {
    data: MailData,
    messages: Vec<OutboxMessage>,
    chosen: Option<DraftId>,
    texts: HashMap<DraftId, String>,
    /// What was said of the chosen message last.
    said: Option<(DraftId, String)>,
    counts: (usize, usize),
    /// The message our key is opened for, and how far that is.
    unlocking: Option<(DraftId, Unlocking)>,
    attempts: u32,
    effects: Vec<Effect>,
}

impl OutboxView {
    pub(crate) fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    pub(crate) fn apply(&mut self, event: &Event) {
        match event {
            Event::Accounts(_) => {
                self.data.apply(event);
            }
            Event::Writing(WritingEvent::Outbox(messages)) => self.show(messages),
            Event::Writing(WritingEvent::OutboxText { draft, text })
                if self.message(*draft).is_some() =>
            {
                self.texts.insert(*draft, text.clone());
            }
            Event::Writing(WritingEvent::UnlockedToSend { draft, is_done }) => {
                let refused = (*draft, Unlocking::Refused);
                self.unlocking = (!is_done).then_some(refused);
            }
            _ => {}
        }
    }

    fn show(&mut self, messages: &[OutboxMessage]) {
        let before = self.current();
        self.messages = messages.to_vec();
        let messages = &self.messages;
        self.texts
            .retain(|draft, _| messages.iter().any(|message| message.draft == *draft));
        let counts = (
            messages.len(),
            messages
                .iter()
                .filter(|message| message.needs_you())
                .count(),
        );
        if std::mem::replace(&mut self.counts, counts) != counts {
            self.effects.push(Effect::Counts(counts.0, counts.1));
        }
        // The chosen one went: the one in its place is next.
        if self.chosen.is_some() && self.current().is_none() {
            let next = before
                .unwrap_or(0)
                .min(self.messages.len().saturating_sub(1));
            self.chosen = None;
            self.select(next);
        }
        self.say();
    }

    /// The state of the chosen message is said when it changes.
    fn say(&mut self) {
        let Some(message) = self.chosen.and_then(|draft| self.message(draft)) else {
            self.said = None;
            return;
        };
        // Percents and seconds are not news.
        let account = self.data.name(message.account);
        let title = card(
            message,
            self.data.at_server(message.account).as_ref(),
            account,
            &Calendar::system(my_mail_core::Timestamp::now()),
        )
        .title;
        let said = (message.draft, title);
        if let Some(before) = &self.said
            && before.0 == said.0
            && before.1 != said.1
        {
            self.effects.push(Effect::Announce(said.1.clone()));
        }
        self.said = Some(said);
    }

    fn message(&self, draft: DraftId) -> Option<&OutboxMessage> {
        self.messages.iter().find(|message| message.draft == draft)
    }

    /// The draft of the chosen message.
    pub(crate) const fn current_draft(&self) -> Option<DraftId> {
        self.chosen
    }

    pub(crate) fn current(&self) -> Option<usize> {
        let chosen = self.chosen?;
        self.messages
            .iter()
            .position(|message| message.draft == chosen)
    }

    pub(crate) fn select(&mut self, row: usize) {
        let Some(draft) = self.messages.get(row).map(|message| message.draft) else {
            return;
        };
        if self.chosen == Some(draft) {
            return;
        }
        self.chosen = Some(draft);
        if !self.texts.contains_key(&draft) {
            self.effects
                .push(Effect::Send(WritingCommand::QueryOutboxText { draft }));
        }
        self.say();
    }

    pub(crate) fn step(&mut self, step: isize) {
        if let Some(row) = self.current().and_then(|row| row.checked_add_signed(step)) {
            self.select(row);
        }
    }

    /// The outbox comes on screen: with this message chosen, or the first.
    pub(crate) fn opened(&mut self, draft: Option<DraftId>) {
        let wanted = draft.and_then(|draft| {
            self.messages
                .iter()
                .position(|message| message.draft == draft)
        });
        if let Some(row) = wanted {
            self.select(row);
        } else if self.current().is_none() {
            self.select(0);
        }
    }

    pub(crate) fn act(&mut self, action: &str) {
        let Some(message) = self.chosen.and_then(|draft| self.message(draft)) else {
            return;
        };
        let (draft, account) = (message.draft, message.account);
        let offered = card(
            message,
            None,
            "",
            &Calendar::system(my_mail_core::Timestamp::now()),
        )
        .actions;
        let is_offered = match action {
            "edit" => can_edit(message),
            "delete" => true,
            action => offered.iter().any(|(name, _)| *name == action),
        };
        if !is_offered {
            // Its state changed while the button was pressed: sending it now could send it twice.
            tracing::debug!("a message of the outbox that has moved on");
            return;
        }
        self.effects.push(match action {
            "edit" => Effect::Edit(draft),
            "sign-in" => Effect::SignIn(account),
            "delete" => Effect::Deleted(draft),
            "look" => Effect::Send(WritingCommand::Look { draft }),
            "again" => Effect::Send(WritingCommand::SendAgain { draft }),
            "sent" => Effect::Send(WritingCommand::WasSent { draft }),
            "copy" => Effect::Send(WritingCommand::CopyAgain { draft }),
            "unlock" => return self.open_key(draft, None),
            "bring-in" => Effect::BringIn,
            "settings" => Effect::KeySettings,
            "without-file" => Effect::Send(WritingCommand::SendWithoutFiles {
                draft,
                files: message.state.named_files().to_vec(),
            }),
            _ => return,
        });
    }

    /// The passphrase of our key, for the chosen message.
    pub(crate) fn unlock(&mut self, words: TypedPassphrase) {
        if let Some(draft) = self.chosen {
            self.open_key(draft, Some(words));
        }
    }

    fn open_key(&mut self, draft: DraftId, words: Option<TypedPassphrase>) {
        if !matches!(self.unlocking, Some((_, Unlocking::Waits))) {
            self.unlocking = Some((draft, Unlocking::Waits));
            self.attempts = self.attempts.wrapping_add(1);
            self.effects
                .push(Effect::Send(WritingCommand::UnlockToSend { draft, words }));
        }
    }

    pub(crate) fn rows(&self, calendar: &Calendar) -> Vec<Row> {
        let row = |message: &OutboxMessage| {
            let (person, initials) = words::people(&message.people);
            let account = self.data.name(message.account);
            let (kind, state_text) = words::outbox_state_at(
                self.data.at_server(message.account).as_ref(),
                &message.state,
                account,
                calendar,
            );
            let subject = subject(&message.subject);
            let time = calendar.time(message.queued_at);
            Row {
                draft: message.draft,
                section: if message.needs_you() {
                    "Needs you"
                } else {
                    "Goes by itself"
                },
                spoken_name: format!("{person}. {subject}. {state_text}. {time}."),
                person,
                initials,
                subject,
                time,
                kind,
                state_text,
            }
        };
        self.messages.iter().map(row).collect()
    }

    pub(crate) fn face(&self, calendar: &Calendar) -> Face {
        let count_text = words::count(self.messages.len());
        let Some(message) = self.chosen.and_then(|draft| self.message(draft)) else {
            return Face {
                count_text,
                ..Face::default()
            };
        };
        let name = self.data.name(message.account);
        let server = self.data.at_server(message.account);
        let card = card(message, server.as_ref(), name, calendar);
        let account = self.data.account(message.account);
        let sender = account.map_or("", |account| &*account.display_name);
        let address = account.map_or("", |account| &*account.address);
        let asks_passphrase = matches!(
            message.state,
            OutboxState::Failed {
                reason: FailureReason::KeyLocked,
                ..
            }
        );
        let unlocking = self
            .unlocking
            .filter(|(draft, _)| *draft == message.draft)
            .map_or(Unlocking::Nothing, |(_, how)| how);
        Face {
            count_text,
            can_edit: can_edit(message),
            current_row: self.current().map_or(-1, qt_index),
            kind: words::outbox_state(&message.state, name, calendar).0,
            subject: subject(&message.subject),
            initials: account.map_or_else(String::new, |account| account.initials.clone()),
            sender: if sender.is_empty() { address } else { sender }.to_owned(),
            address: address.to_owned(),
            recipients: words::sent_to(message, calendar),
            body_text: self.texts.get(&message.draft).cloned().unwrap_or_default(),
            action_texts: card.action_texts(),
            problem_title: card.title,
            problem_text: card.text,
            has_primary: card.has_primary,
            progress: card.progress,
            actions: card.actions.iter().map(|(action, _)| *action).collect(),
            asks_passphrase,
            unlocking: unlocking == Unlocking::Waits,
            passphrase_piece: format!("{}-{}", message.draft, self.attempts),
            passphrase_problem: if asks_passphrase && unlocking == Unlocking::Refused {
                WRONG_PASSPHRASE
            } else {
                ""
            },
        }
    }
}

/// Whether it can become a draft again. my-mail wrote a mail about a meeting by itself: what it says is what was done in the
/// calendar, and an answer that says something else is given at the invitation. One that some people have can't be taken back.
const fn can_edit(message: &OutboxMessage) -> bool {
    !message.is_about_meeting && !matches!(message.state, OutboxState::PartlySent { .. })
}

/// What is said above a message, and what can be done about it.
fn card(
    message: &OutboxMessage,
    server: Option<&AtServer>,
    account: &str,
    calendar: &Calendar,
) -> Explained {
    let mut card = words::explained_at(server, &message.state, account, calendar);
    if let OutboxState::Failed {
        reason: FailureReason::InternationalAddress,
        ..
    } = message.state
    {
        // Which address it is stands in the message alone. Another try ends the same way.
        let place = server.map_or(words::MICROSOFT, |server| &*server.place);
        if let Some(text) = words::not_taken(&message.people, place) {
            card.text = text;
        }
        card.actions.retain(|(action, _)| *action != "again");
    }
    if !can_edit(message) {
        card.actions.retain(|(action, _)| *action != "edit");
        card.has_primary &= !card.actions.is_empty();
    }
    card
}

fn subject(subject: &str) -> String {
    match clean(subject) {
        subject if subject.is_empty() => "(No subject)".to_owned(),
        subject => subject,
    }
}

impl Default for Face {
    fn default() -> Self {
        Self {
            count_text: String::new(),
            current_row: -1,
            can_edit: false,
            kind: "",
            subject: String::new(),
            sender: String::new(),
            address: String::new(),
            initials: String::new(),
            recipients: String::new(),
            body_text: String::new(),
            problem_title: String::new(),
            problem_text: String::new(),
            has_primary: false,
            progress: -1.0,
            actions: Vec::new(),
            action_texts: Vec::new(),
            asks_passphrase: false,
            unlocking: false,
            passphrase_piece: String::new(),
            passphrase_problem: "",
        }
    }
}

#[cfg(test)]
#[path = "outbox_view_tests.rs"]
mod tests;
