//! Saving mail as files (ARCHITECTURE §9.16, DESIGN §3.43): messages of an account's folders as one mailbox file for each folder, or as one
//! file for each message.
//!
//! [`hub`] leads through the dialog and keeps the rows of the page. [`run`] is an export that runs, [`disk`] the files it writes, [`names`]
//! what these are called, and [`source`] where the messages come from. [`shelves`] saves calendars and contacts as one file each, and
//! [`things`] is where these come from.

mod disk;
mod hub;
pub(crate) mod names;
mod run;
mod shelves;
mod source;
#[cfg(test)]
mod tests;
mod things;
mod view;

use std::path::PathBuf;
use std::sync::Arc;

use jiff::tz::TimeZone;
use my_mail_store::Store;
use my_mail_sync::Connectivity;
use tokio::sync::{mpsc, oneshot, watch};

use crate::Event;
use crate::accounts::Bus;
use crate::accounts::tokens::Mailboxes;
use crate::driver::Work;
use crate::event::EventSink;
use crate::import::Clock;
use crate::mail::Mailbox;
use crate::storage::FreeSpace;
pub(crate) use source::{RealSources, Sources};
#[cfg(test)]
pub(crate) use things::{Portion, Thing, Unread};
pub(crate) use things::{RealThings, Things};
pub use view::{
    ExportAs, ExportCommand, ExportDialog, ExportEvent, ExportFolderRow, ExportLoss, ExportLossRow,
    ExportReason, ExportRow, ExportShelfRow, ExportShelfTick, ExportSum, ExportThingLoss,
    ExportThingLossRow, ExportTrouble, ExportWhat,
};

/// What the hub is told.
#[derive(Debug)]
pub(crate) enum Input {
    /// A command from the interface.
    Command(ExportCommand),
    /// Stop everything, then answer. The store may be closed after that.
    Shutdown(oneshot::Sender<()>),
}

/// What the hub works with.
pub(crate) struct Parts<M, S> {
    pub(crate) store: Store,
    pub(crate) mailboxes: watch::Receiver<Mailboxes<M>>,
    pub(crate) network: watch::Receiver<Connectivity>,
    pub(crate) sources: S,
    pub(crate) things: Arc<dyn Things>,
    /// What shows a folder.
    pub(crate) bus: Bus,
    /// Where the user keeps documents, proposed at first.
    pub(crate) documents: Option<PathBuf>,
    /// Where the user is, asked anew each time: a computer travels.
    pub(crate) zone: fn() -> TimeZone,
    pub(crate) free_space: FreeSpace,
    pub(crate) clock: Clock,
    pub(crate) events: EventSink,
}

/// The hub, before it runs.
pub(crate) struct Opened {
    /// Where the command loop sends commands about saving (and the shutdown).
    pub(crate) inputs: mpsc::UnboundedSender<Input>,
    /// The hub, to be run.
    pub(crate) run: Work,
}

/// Makes the hub.
pub(crate) fn open<M: Mailbox, S: Sources>(parts: Parts<M, S>) -> Opened {
    let (inputs, receiver) = mpsc::unbounded_channel();
    Opened {
        inputs,
        run: Box::pin(hub::Hub::new(parts).run(receiver)),
    }
}

/// Answers `command` in a core that has no mail.
pub(crate) fn answer_without_mail(command: &ExportCommand, events: &EventSink) {
    events.emit(Event::Export(match command {
        ExportCommand::Query => ExportEvent::Rows(Vec::new()),
        ExportCommand::OpenPlace { .. } => ExportEvent::NotOpened { is_gone: true },
        ExportCommand::Losses { export, after } => ExportEvent::Losses {
            export: *export,
            after: *after,
            rows: Vec::new(),
            is_all: true,
        },
        ExportCommand::ThingLosses { export, after } => ExportEvent::ThingLosses {
            export: *export,
            after: *after,
            rows: Vec::new(),
            is_all: true,
        },
        _ => return,
    }));
}
