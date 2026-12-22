//! Automatic replies ("out of office") of the accounts (`docs/ARCHITECTURE.md` §9.11): the page that sets
//! them, and the reminder while they go out.
//!
//! - **the hub** ([`hub`]), one task that reads them, keeps what is not saved, and sends;
//! - **the form** ([`form`]) and what is true at Microsoft, and the way between them;
//! - **the zones** ([`zones`], [`windows_zones`]): finding one, and Microsoft's names of them;
//! - **the values** the interface sends and receives ([`view`]).

mod form;
mod hub;
mod view;
mod windows_zones;
mod zones;

use std::time::Duration;

use my_mail_store::Store;
use my_mail_sync::Connectivity;
use tokio::sync::{mpsc, oneshot, watch};

pub use view::{
    LocalMinute, Outside, ReminderOf, RepliesCommand, RepliesEvent, RepliesForm, RepliesMistake,
    RepliesMode, RepliesOn, RepliesPage, RepliesState, Zone,
};

use crate::Event;
use crate::accounts::tokens::Mailboxes;
use crate::driver::Work;
use crate::event::EventSink;
use crate::mail::Mailbox;
use crate::mail::clients::Clients;
use crate::reading::{Desktop, Problem};

/// What the hub is told.
#[derive(Debug)]
pub(crate) enum Input {
    /// A command from the interface.
    Command(RepliesCommand),
    /// Stop everything, then answer. The store may be closed after that.
    Shutdown(oneshot::Sender<()>),
}

/// How often the hub asks.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pace {
    /// Between two rounds: Graph does not say when they change.
    pub(crate) every: Duration,
    /// After a failure that passes.
    pub(crate) again: Duration,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            every: Duration::from_mins(30),
            again: Duration::from_mins(2),
        }
    }
}

/// What the hub works with.
pub(crate) struct Parts<M, D> {
    pub(crate) store: Store,
    pub(crate) clients: Clients<M>,
    pub(crate) mailboxes: watch::Receiver<Mailboxes<M>>,
    pub(crate) network: watch::Receiver<Connectivity>,
    pub(crate) desktop: D,
    pub(crate) pace: Pace,
    pub(crate) events: EventSink,
}

/// The hub, before it runs.
pub(crate) struct Opened {
    /// Where the command loop sends commands about automatic replies (and the shutdown).
    pub(crate) inputs: mpsc::UnboundedSender<Input>,
    /// The hub, to be run.
    pub(crate) run: Work,
}

/// Makes the hub.
pub(crate) fn open<M: Mailbox, D: Desktop>(parts: Parts<M, D>) -> Opened {
    let (inputs, receiver) = mpsc::unbounded_channel();
    Opened {
        inputs,
        run: Box::pin(hub::Hub::new(parts).run(receiver)),
    }
}

/// Answers `command` in a core that has no mail.
pub(crate) fn answer_without_mail(command: &RepliesCommand, events: &EventSink) {
    events.emit(Event::Replies(match command {
        RepliesCommand::Query => RepliesEvent::On(Vec::new()),
        RepliesCommand::Open { account } => RepliesEvent::Page(Box::new(RepliesPage {
            account: *account,
            state: RepliesState::Unavailable(Problem::no_account()),
            form: None,
            revision: 0,
            on: RepliesOn::Off,
            changed: false,
            saving: false,
            problem: None,
            mistake: None,
            one_text: false,
            outside_refused: false,
        })),
        RepliesCommand::FindZone { .. } => RepliesEvent::Zones(Vec::new()),
        _ => return,
    }));
}

#[cfg(test)]
mod tests;
