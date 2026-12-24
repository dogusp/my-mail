//! Reading mail in the core: everything the reading pane shows and does
//! (`docs/ARCHITECTURE.md` §9.8, for the interface's contract in §9.5).
//!
//! - **the hub** ([`hub`]), one task that holds what is open, starts the reading of messages, the
//!   downloads and the answers, and drops what comes too late;
//! - **a message's reading** ([`load`]): from the store or the server, sanitised, with its pictures;
//! - **what is kept ahead** ([`ahead`]), for `crate::storage`;
//! - **plain text** ([`plain`]): quotes and links;
//! - **attachments** ([`files`]): saved, or opened from a private copy;
//! - **a message's source** ([`source`]), as it is on the wire;
//! - **invitations** ([`meeting`], [`answers`]): the card, the calendar, and an answer's way;
//! - **who a message is from** ([`sender`]), and whose pictures may always load;
//! - **a long conversation** ([`thread`]): what of it is in view;
//! - **the values** the interface sends and receives ([`view`]).

pub(crate) mod ahead;
mod answers;
mod files;
mod hub;
mod load;
mod meeting;
mod plain;
mod problem;
mod sender;
mod source;
mod thread;
mod view;

use std::fs::File;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::Duration;

use my_mail_model::MessageId;
use my_mail_store::Store;
use my_mail_sync::Connectivity;
use tokio::sync::{mpsc, oneshot, watch};

/// Somebody whose pictures always load.
pub use my_mail_store::PictureSender as AllowedSender;
pub use plain::MAX_LINKS;
pub use source::MAX_SOURCE_BYTES;
pub use view::{
    AnswerProgress, AttachedFile, Attachments, Availability, BodyState, BusyTime, FileId, FileKind,
    FileProblem, FileState, Folded, HtmlBody, Invitation, InvitationNote, InvitationState,
    InvitationTime, MessageSource, PaneId, Problem, ProblemReason, Quote, ReadMessage,
    ReadingCommand, ReadingEvent, ReadingTarget, RemotePictures, Shown, TextBody, TextLink,
};

pub(crate) use load::Locks;

use crate::accounts::portal::{self, BrowserError};
use crate::accounts::tokens::Mailboxes;
use crate::accounts::{Bus, ParentWindow};
use crate::driver::Work;
use crate::event::EventSink;
use crate::mail::Mailbox;
use crate::mail::clients::Clients;
use crate::{Event, Settings, StoreError};

/// How many messages are fetched ahead.
pub const MAX_AHEAD: usize = 5;

/// How long an answer to an invitation waits, so that Undo is certain (DESIGN §3.8).
pub const ANSWER_DELAY: Duration = Duration::from_secs(10);

/// Where and how fast the reading hub works.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ReadingConfig {
    /// The directory for copies of attachments that were opened; `None` is my-mail's cache directory
    /// ([`cache`](my_mail_system::folders::cache)).
    pub cache_directory: Option<PathBuf>,
    /// How long an answer to an invitation waits before it is sent.
    pub answer_delay: Duration,
    /// How long a message is in sight before it counts as read, with
    /// [`MarkRead::AfterThreeSeconds`](crate::MarkRead::AfterThreeSeconds).
    pub seen_after: Duration,
    /// How long after a failure for want of a connection it is tried again, when the system does not say
    /// that the connection is back.
    pub retry_after: Duration,
    /// How long a message waits for the pictures inside it that are not on this computer before it is
    /// shown without them: long enough that a small logo does not make the page jump, short enough
    /// that nobody waits for a photo.
    pub pictures_patience: Duration,
    /// How long quitting waits for the last answers to invitations. What is not sent by then goes
    /// out at the next start.
    pub quit_patience: Duration,
}

impl Default for ReadingConfig {
    fn default() -> Self {
        Self {
            cache_directory: None,
            answer_delay: ANSWER_DELAY,
            seen_after: Duration::from_secs(3),
            retry_after: Duration::from_secs(15),
            pictures_patience: Duration::from_millis(700),
            quit_patience: Duration::from_millis(1500),
        }
    }
}

/// What opens links and files on the user's desktop.
pub(crate) trait Desktop: Send + Sync + 'static {
    /// Opens a link in the browser.
    fn open_link(
        &self,
        url: String,
        window: ParentWindow,
    ) -> impl Future<Output = Result<(), BrowserError>> + Send;

    /// Opens a file with the user's application for it: `file`, which is at `path`.
    fn open_file(
        &self,
        path: &Path,
        file: File,
        window: ParentWindow,
    ) -> impl Future<Output = Result<(), BrowserError>> + Send;
}

/// The user's desktop; on Linux by the portals on a bus.
pub(crate) struct DesktopPortal(pub(crate) Bus);

impl Desktop for DesktopPortal {
    async fn open_link(&self, url: String, window: ParentWindow) -> Result<(), BrowserError> {
        portal::open_uri(&self.0, &url, &window).await
    }

    async fn open_file(
        &self,
        path: &Path,
        file: File,
        window: ParentWindow,
    ) -> Result<(), BrowserError> {
        portal::open_file(&self.0, path, &file, &window).await
    }
}

/// What the hub is told.
#[derive(Debug)]
pub(crate) enum Input {
    /// A command from the interface.
    Command(ReadingCommand),
    /// Something about stored messages changed: a sync told so, or the user did it here.
    Changed,
    /// Send what waits, stop everything, then answer. The store may be closed after that.
    Shutdown(oneshot::Sender<()>),
}

/// The hub, before it runs.
pub(crate) struct Opened {
    /// Where the command loop sends reading commands (and the shutdown), and the mail hub its news.
    pub(crate) inputs: mpsc::UnboundedSender<Input>,
    /// The hub, to be run.
    pub(crate) run: Work,
}

/// What the hub works with.
pub(crate) struct Parts<M, D> {
    pub(crate) config: ReadingConfig,
    pub(crate) store: Store,
    pub(crate) clients: Clients<M>,
    pub(crate) mailboxes: watch::Receiver<Mailboxes<M>>,
    pub(crate) network: watch::Receiver<Connectivity>,
    pub(crate) settings: watch::Receiver<Settings>,
    pub(crate) desktop: D,
    /// Told whether the user waits for a message.
    pub(crate) waited_for: watch::Sender<bool>,
    /// Shared with what keeps mail on this computer.
    pub(crate) locks: Locks,
    pub(crate) events: EventSink,
}

/// Makes the hub.
pub(crate) fn open<M: Mailbox, D: Desktop>(parts: Parts<M, D>) -> Opened {
    let (inputs, receiver) = mpsc::unbounded_channel();
    Opened {
        inputs,
        run: Box::pin(hub::Hub::new(parts).run(receiver)),
    }
}

/// Answers `command` in a core that has no mail: nothing is there to be read.
pub(crate) fn answer_without_mail(command: &ReadingCommand, events: &EventSink) {
    let failed = |file: &FileId| ReadingEvent::File {
        file: file.clone(),
        state: FileState::Failed(FileProblem::Fetch(Problem::not_found())),
    };
    let answer = match command {
        ReadingCommand::Open { pane, .. } | ReadingCommand::OpenWindow { pane, .. } => {
            ReadingEvent::Gone { pane: *pane }
        }
        ReadingCommand::QueryAllowedSenders => ReadingEvent::AllowedSenders(Vec::new()),
        ReadingCommand::OpenAttachment { file, .. }
        | ReadingCommand::SaveAttachment { file, .. } => failed(file),
        ReadingCommand::SaveAllAttachments { message, .. } => save_all_failed(*message),
        ReadingCommand::SaveMessage { message, .. } => ReadingEvent::MessageSaved {
            message: *message,
            result: Err(FileProblem::Fetch(Problem::not_found())),
        },
        ReadingCommand::QuerySource { request, .. } => ReadingEvent::Source {
            request: *request,
            result: Err(Problem::not_found()),
        },
        ReadingCommand::QueryCalendar { request, .. } => ReadingEvent::Calendar {
            request: *request,
            busy: Err(Problem::not_found()),
        },
        _ => return,
    };
    events.emit(Event::Reading(answer));
}

fn save_all_failed(message: MessageId) -> ReadingEvent {
    ReadingEvent::SaveAllFailed {
        message,
        problem: FileProblem::Fetch(Problem::not_found()),
    }
}

/// Says in the log why the store refused something the interface is told of otherwise, or not at
/// all.
fn log(error: &StoreError, what: &str) {
    tracing::warn!(%error, "{what}");
}

#[cfg(test)]
pub(crate) mod tests;
