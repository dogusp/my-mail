//! Rules for new mail (`docs/ARCHITECTURE.md` §9.11, `docs/DESIGN.md` §3.42): those that run at Microsoft or Google, and those that run on
//! this computer.
//!
//! - **the hub** ([`hub`]), one task that keeps the rules here and at the servers together, and has new mail sorted;
//! - **the form** ([`form`]): what is wrong with a rule, where it can run, the sentence it reads as;
//! - **what fits** ([`fits`]): pure matching, and what comes of several rules;
//! - **sorting** ([`sort`]) new mail, and the Inbox when the user asks;
//! - **sending** ([`send`]) what the user changed, and reading what the server has;
//! - **the values** the interface sends and receives ([`view`]).
//!
//! What must not happen twice is decided in the store (`my-mail-store`'s `rules`), so nothing here has to remember it.

mod fits;
mod form;
mod hub;
mod send;
mod sort;
mod view;

use std::time::Duration;

use my_mail_store::Store;
use my_mail_sync::Connectivity;
use tokio::sync::{mpsc, oneshot, watch};

pub use view::{
    RuleChecked, RuleFound, RuleHome, RuleLike, RuleMistake, RuleRow, RulesCommand, RulesEvent,
    RulesPage, RulesState,
};

use crate::Event;
use crate::accounts::tokens::Mailboxes;
use crate::driver::Work;
use crate::event::EventSink;
use crate::mail::clients::Clients;
use crate::mail::{self, Mailbox};
use crate::reading::Problem;

/// What the hub is told.
#[derive(Debug)]
pub(crate) enum Input {
    /// A command from the interface.
    Command(RulesCommand),
    /// Stop everything, then answer. The store may be closed after that.
    Shutdown(oneshot::Sender<()>),
}

/// How often the hub looks and asks.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pace {
    /// Between two readings of a server's rules: no server says when they change.
    pub(crate) every: Duration,
    /// After a failure that passes.
    pub(crate) again: Duration,
    /// After something was written, before the hub looks for new mail: a first sync writes all the time.
    pub(crate) look: Duration,
    /// How long a deletion can be taken back.
    pub(crate) undo: Duration,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            every: Duration::from_mins(30),
            again: Duration::from_mins(2),
            look: Duration::from_millis(250),
            undo: crate::reading::ANSWER_DELAY,
        }
    }
}

/// What the hub works with.
pub(crate) struct Parts<M> {
    pub(crate) store: Store,
    pub(crate) clients: Clients<M>,
    pub(crate) mailboxes: watch::Receiver<Mailboxes<M>>,
    pub(crate) network: watch::Receiver<Connectivity>,
    /// Hears what the rules did to messages.
    pub(crate) mail: Option<mpsc::UnboundedSender<mail::Input>>,
    pub(crate) pace: Pace,
    pub(crate) events: EventSink,
}

/// The hub, before it runs.
pub(crate) struct Opened {
    /// Where the command loop sends commands about rules (and the shutdown).
    pub(crate) inputs: mpsc::UnboundedSender<Input>,
    /// The hub, to be run.
    pub(crate) run: Work,
}

/// Makes the hub.
pub(crate) fn open<M: Mailbox>(parts: Parts<M>) -> Opened {
    let (inputs, receiver) = mpsc::unbounded_channel();
    Opened {
        inputs,
        run: Box::pin(hub::Hub::new(parts).run(receiver)),
    }
}

impl RulesPage {
    /// Nothing can be asked for `account` now: it is not signed in, or not here.
    fn no_account(account: my_mail_model::AccountId) -> Self {
        Self {
            account,
            server: None,
            state: RulesState::Unavailable(Problem::no_account()),
            rules: Vec::new(),
            is_offline: false,
            is_forbidden: false,
        }
    }
}

/// Answers `command` in a core that has no mail.
pub(crate) fn answer_without_mail(command: &RulesCommand, events: &EventSink) {
    events.emit(Event::Rules(match command {
        RulesCommand::Open { account } | RulesCommand::Reload { account } => {
            RulesEvent::Page(Box::new(RulesPage::no_account(*account)))
        }
        RulesCommand::Check { request, rule, .. } => RulesEvent::Checked {
            request: *request,
            checked: Box::new(form::check(rule, None, &form::FolderIds::new())),
        },
        RulesCommand::Find { request, .. } => RulesEvent::Found {
            request: *request,
            messages: Vec::new(),
            first: Vec::new(),
            unread: 0,
        },
        RulesCommand::Like { request, .. } => RulesEvent::Like {
            request: *request,
            like: None,
        },
        RulesCommand::Close | RulesCommand::Stop | RulesCommand::ConfirmWarning { .. } => return,
        _ => RulesEvent::Gone,
    }));
}

#[cfg(test)]
mod tests;
