//! Notifications (milestone D1): new mail, mail that could not be sent, and reminders, on the user's desktop
//! (`docs/ARCHITECTURE.md` §9.9, `docs/DESIGN.md` §3.6).
//!
//! - **the hub** ([`hub`]), one task that hears of new mail, gathers what one check brought, shows it
//!   and takes it away again when it was read elsewhere;
//! - **what deserves one** ([`decide`]) and **what it says** ([`text`]): pure functions;
//! - **the way to the desktop** ([`desk`]): on Linux the freedesktop server or the portal, over D-Bus (`server`), on
//!   Windows and macOS the system's own centre (`center`);
//! - **the values** the interface sends and receives ([`view`]).

#[cfg(any(windows, target_os = "macos"))]
mod center;
mod decide;
mod desk;
mod hub;
#[cfg(not(any(windows, target_os = "macos")))]
mod server;
mod text;
mod view;

use std::time::Duration;

use my_mail_model::{AccountId, ListScope, MessageId, Timestamp};
use my_mail_store::Store;
use tokio::sync::{mpsc, oneshot, watch};

pub use view::{Activation, NotifyCommand, NotifyEvent};

use crate::accounts::Bus;
use crate::driver::Work;
use crate::event::EventSink;
use crate::{Settings, agenda, calendar, contacts};

/// What the hub is told.
#[derive(Debug)]
pub(crate) enum Input {
    /// A command from the interface.
    Command(NotifyCommand),
    /// Messages that came into a folder by themselves (not with a first load).
    Came {
        /// The account.
        account: AccountId,
        /// The messages.
        messages: Vec<MessageId>,
    },
    /// Something about stored messages changed: one that was told of may have been read.
    Changed,
    /// Which list is open.
    List(Option<ListScope>),
    /// Whether the agenda is on the screen.
    AgendaShown(bool),
    /// Take everything away and stop, then answer. The store may be closed after that.
    Shutdown(oneshot::Sender<()>),
}

/// The hub, before it runs.
pub(crate) struct Opened {
    /// Where commands, news and the shutdown go.
    pub(crate) inputs: mpsc::UnboundedSender<Input>,
    /// The hub, to be run.
    pub(crate) run: Work,
}

/// How long the hub waits.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pace {
    /// After new mail, for more of the same check: other folders, other accounts.
    pub(crate) gather: Duration,
    /// The longest that is, from the first.
    pub(crate) gather_most: Duration,
    /// After a change, before what was told of is looked at.
    pub(crate) look: Duration,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            gather: Duration::from_millis(1_500),
            gather_most: Duration::from_secs(5),
            look: Duration::from_millis(300),
        }
    }
}

/// What the hub works with.
pub(crate) struct Parts {
    pub(crate) store: Store,
    pub(crate) settings: watch::Receiver<Settings>,
    /// Where notifications are shown; `None` shows none.
    pub(crate) bus: Option<Bus>,
    /// The agenda, which hears of mail about meetings.
    pub(crate) agenda: Option<mpsc::UnboundedSender<agenda::Input>>,
    /// The calendar, which hears the same.
    pub(crate) calendar: Option<mpsc::UnboundedSender<calendar::Input>>,
    /// The contacts, which look again when the window comes to the front.
    pub(crate) contacts: Option<mpsc::UnboundedSender<contacts::Input>>,
    /// What the calendar tells of the reminders.
    pub(crate) reminders: Option<mpsc::UnboundedReceiver<calendar::Note>>,
    /// When my-mail started.
    pub(crate) since: Timestamp,
    pub(crate) pace: Pace,
    pub(crate) events: EventSink,
}

/// Makes the hub.
pub(crate) fn open(parts: Parts) -> Opened {
    let (inputs, receiver) = mpsc::unbounded_channel();
    Opened {
        inputs,
        run: Box::pin(hub::Hub::new(parts).run(receiver)),
    }
}

// The desktop of these tests is a server on D-Bus. Nothing in the hub is of one system.
#[cfg(test)]
#[cfg(not(any(windows, target_os = "macos")))]
mod tests;
