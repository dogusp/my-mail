//! Bringing old mail in from files (ARCHITECTURE §6.2).
//!
//! What has to be decided is here without a file, a server or a clock: what a message does after each answer ([`step`]),
//! when an import waits and for how long ([`wait`]), and what comes in under which names ([`choice`]).
//!
//! [`hub`] is one task that leads through the dialog and keeps the rows of the page; [`look`] goes through the files in a task of
//! its own. What an account can take, and the programs that read the files, are behind [`Takers`] and [`look::Files`].
//!
//! [`run`] is an import that runs: one task, which reads the messages through [`prepare`] and sends them, and has the events and contacts
//! sent by the engines of calendars and contacts ([`things`]; what an account takes of them is behind [`Homes`]). [`check`] looks back at what
//! came in, and takes it out again.

mod check;
mod choice;
mod homes;
mod hub;
mod look;
mod losses;
#[cfg(test)]
mod model;
mod prepare;
mod run;
mod step;
#[cfg(test)]
mod tests;
mod things;
mod view;
pub(crate) mod wait;
mod way;

use std::sync::Arc;
use std::time::Duration;

use my_mail_model::Timestamp;
use my_mail_store::Store;
use my_mail_sync::Connectivity;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;

use crate::Event;
use crate::accounts::tokens::Mailboxes;
use crate::driver::Work;
use crate::event::EventSink;
use crate::mail::{self, Mailbox};
use crate::storage::FreeSpace;
pub(crate) use homes::{Answer, Homes, RealHomes};
pub use losses::{ImportLossKind, ImportLossRow};
pub use view::{
    ImportCommand, ImportDialog, ImportEvent, ImportFolderRow, ImportLabelRow, ImportLeftOut,
    ImportNotNow, ImportPlace, ImportReason, ImportRefusal, ImportRow, ImportShelfRow, ImportStays,
    ImportTarget, ImportThings, ImportTick, ImportTrouble, ImportUnsure, ImportWhere, TakesImports,
    TakesThings,
};
#[cfg(test)]
pub(crate) use way::Way;
pub(crate) use way::{RealTakers, Takers};

/// What the hub is told.
#[derive(Debug)]
pub(crate) enum Input {
    /// A command from the interface.
    Command(ImportCommand),
    /// Stop everything, then answer. The store may be closed after that.
    Shutdown(oneshot::Sender<()>),
}

/// What a server lets my-mail put into an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Facts {
    /// The most bytes of one message.
    pub(crate) message: u64,
    /// The bytes it takes in a day, if there is a limit that is known.
    pub(crate) a_day: Option<u64>,
    /// The free room of the mailbox, if the server says it.
    pub(crate) room: Option<u64>,
    /// What was put in can be taken out again: the server names what it takes.
    pub(crate) can_take_out: bool,
    /// What a folder can be called there.
    pub(crate) rules: choice::Rules,
}

/// Whether an account can take old mail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Can {
    /// It can.
    Yes(Facts),
    /// The user has to agree to one thing more first ([`Takers::allow`]).
    Permission(Facts),
    /// The organisation or the provider does not allow it; technical words for "Details".
    Blocked(String),
    /// It could not be asked now, for this reason.
    NotNow(ImportNotNow),
}

/// What time it is, and how long something is waited for. The tests have one that runs faster.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Clock {
    /// When it was made faster than the real one, and how much.
    faster: Option<(Timestamp, Instant, u32)>,
}

impl Clock {
    /// The clock of this computer.
    pub(crate) const REAL: Self = Self { faster: None };

    /// One that runs so many times as fast.
    #[cfg(test)]
    pub(crate) fn faster(times: u32) -> Self {
        Self {
            faster: Some((Timestamp::now(), Instant::now(), times)),
        }
    }

    pub(crate) fn now(&self) -> Timestamp {
        let Some((began, at, times)) = self.faster else {
            return Timestamp::now();
        };
        let millis = i64::try_from(at.elapsed().saturating_mul(times).as_millis());
        Timestamp::from_unix_millis(began.unix_millis() + millis.unwrap_or(0))
    }

    /// How long it is until `at`.
    pub(crate) fn until(&self, at: Timestamp) -> Duration {
        let millis = at.unix_millis().saturating_sub(self.now().unix_millis());
        Duration::from_millis(u64::try_from(millis).unwrap_or(0))
    }

    /// How many times as fast as the real one it is.
    pub(crate) fn times(&self) -> u32 {
        self.faster.map_or(1, |(_, _, times)| times)
    }

    pub(crate) fn sleep(&self, how_long: Duration) -> tokio::time::Sleep {
        tokio::time::sleep(how_long / self.times())
    }
}

/// How often things happen; the tests are quicker.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pace {
    /// How often the progress of a look is told at most.
    pub(crate) tell: Duration,
    /// How often old imports are looked for that are not kept any longer.
    pub(crate) tidy: Duration,
    /// How often the sync hears that messages came in.
    pub(crate) mail: Duration,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            tell: Duration::from_millis(500),
            tidy: Duration::from_hours(24),
            mail: Duration::from_mins(1),
        }
    }
}

/// What the hub works with.
pub(crate) struct Parts<M, T, F> {
    pub(crate) store: Store,
    pub(crate) mailboxes: watch::Receiver<Mailboxes<M>>,
    pub(crate) network: watch::Receiver<Connectivity>,
    /// Hears when messages came in.
    pub(crate) mail: Option<mpsc::UnboundedSender<mail::Input>>,
    pub(crate) takers: T,
    /// Where events and contacts go.
    pub(crate) homes: Arc<dyn Homes>,
    pub(crate) files: F,
    pub(crate) free_space: FreeSpace,
    pub(crate) pace: Pace,
    pub(crate) clock: Clock,
    pub(crate) events: EventSink,
}

/// The hub, before it runs.
pub(crate) struct Opened {
    /// Where the command loop sends commands about imports (and the shutdown).
    pub(crate) inputs: mpsc::UnboundedSender<Input>,
    /// The hub, to be run.
    pub(crate) run: Work,
}

/// Makes the hub.
pub(crate) fn open<M: Mailbox, T: Takers, F: look::Files>(parts: Parts<M, T, F>) -> Opened {
    let (inputs, receiver) = mpsc::unbounded_channel();
    Opened {
        inputs,
        run: Box::pin(hub::Hub::new(parts).run(receiver)),
    }
}

/// The real files.
pub(crate) const fn files() -> impl look::Files {
    look::OnDisk
}

/// Answers `command` in a core that has no mail.
pub(crate) fn answer_without_mail(command: &ImportCommand, events: &EventSink) {
    events.emit(Event::Import(match command {
        ImportCommand::Query => ImportEvent::Rows(Vec::new()),
        ImportCommand::Losses { import, after } => ImportEvent::Losses {
            import: *import,
            after: *after,
            rows: Vec::new(),
            is_all: true,
        },
        _ => return,
    }));
}
