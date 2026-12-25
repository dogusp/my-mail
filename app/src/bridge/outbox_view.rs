//! What the outbox shows (DESIGN §3.8, ARCHITECTURE §9.7): the messages of all accounts that wait to go
//! out, and what the chosen one waits for. Plain Rust, tested without Qt.

use std::collections::HashMap;

use my_mail_core::Event;
use my_mail_core::writing::{DraftId, OutboxMessage, WritingCommand, WritingEvent};

use super::mail_data::MailData;
use super::reading_text::clean;
use super::row_steps::qt_index;
use super::when::Calendar;
use super::writing_text::{self as words, Explained};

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
pub(crate) struct Face {
    pub(crate) count_text: String,
    pub(crate) current_row: i32,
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
    pub(crate) action_texts: Vec<&'static str>,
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
        let title = words::explained_at(
            self.data.at_server(message.account).as_ref(),
            &message.state,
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
        let offered = words::explained(
            &message.state,
            "",
            &Calendar::system(my_mail_core::Timestamp::now()),
        )
        .actions;
        if !matches!(action, "edit" | "delete") && !offered.iter().any(|(name, _)| *name == action)
        {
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
            "without-file" => Effect::Send(WritingCommand::SendWithoutFiles {
                draft,
                files: message.state.named_files().to_vec(),
            }),
            _ => return,
        });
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
        let card: Explained = words::explained_at(server.as_ref(), &message.state, name, calendar);
        let account = self.data.account(message.account);
        let sender = account.map_or("", |account| &*account.display_name);
        let address = account.map_or("", |account| &*account.address);
        Face {
            count_text,
            current_row: self.current().map_or(-1, qt_index),
            kind: words::outbox_state(&message.state, name, calendar).0,
            subject: subject(&message.subject),
            initials: account.map_or_else(String::new, |account| account.initials.clone()),
            sender: if sender.is_empty() { address } else { sender }.to_owned(),
            address: address.to_owned(),
            recipients: words::sent_to(message, calendar),
            body_text: self.texts.get(&message.draft).cloned().unwrap_or_default(),
            problem_title: card.title,
            problem_text: card.text,
            has_primary: card.has_primary,
            progress: card.progress,
            actions: card.actions.iter().map(|(action, _)| *action).collect(),
            action_texts: card.actions.iter().map(|(_, text)| *text).collect(),
        }
    }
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
        }
    }
}

#[cfg(test)]
#[path = "outbox_view_tests.rs"]
mod tests;
