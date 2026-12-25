//! The application itself, beside the mail (`docs/ARCHITECTURE.md` §9.11): how a run starts and how the
//! last one ended, one my-mail at a time, links to mail addresses from other applications, the first
//! days, and the text of "Copy details".
//!
//! - **the hub** ([`hub`]), one task that all of it goes through;
//! - **one instance** ([`instance`]): the name on the session bus, and handing over to its owner;
//! - **the memory of runs** ([`note`]): the state file, its lock, and what a signal handler wrote;
//! - **the details** ([`details`]) for a report;
//! - **the package** ([`package`]) this copy came with, and **the newest version** ([`newest`]), asked for only on a press;
//! - **the values** the interface sends and receives ([`view`]).

mod crash_names;
mod details;
mod file_link;
mod hub;
mod instance;
mod newest;
mod note;
mod package;
mod view;

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use my_mail_model::{Day, Timestamp};
use tokio::sync::{mpsc, oneshot, watch};

pub use file_link::file_link;
pub use newest::{NewVersion, months_since, released};
pub(crate) use note::Remembered;
pub use note::{crash_file, default_state_directory};
pub use package::Package;
pub use view::{AppCommand, AppEvent, AppPage, Started, Stopped, Task, TaughtKey};

use self::instance::{Arrived, Claimed, Instance};
use self::note::Note;
use crate::accounts::Bus;
use crate::appearance::AppearanceReader;
use crate::driver::Work;
use crate::event::EventSink;
use crate::status::StatusCell;
use crate::{CoreError, Settings};

/// How the application is started and where it remembers its runs. The default remembers nothing and
/// is alone, as the tests of other parts want it; the application uses [`AppConfig::system`].
#[derive(Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct AppConfig {
    /// The bus on which there is one my-mail; `None` does not look for another.
    pub instance: Option<Bus>,
    /// The directory of what is remembered; `None` remembers nothing.
    pub state_directory: Option<PathBuf>,
    /// The mail link my-mail was started with.
    pub link: Option<String>,
    /// The XDG activation token it was started with (`$XDG_ACTIVATION_TOKEN`), for the running one
    /// when there is one.
    pub activation: Option<String>,
}

impl std::fmt::Debug for AppConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The link holds somebody's address.
        f.debug_struct("AppConfig")
            .field("instance", &self.instance.is_some())
            .field("link", &self.link.is_some())
            .finish_non_exhaustive()
    }
}

impl AppConfig {
    /// The user's own: the session bus and the state directory.
    #[must_use]
    pub fn system() -> Self {
        Self {
            instance: Some(Bus::Session),
            state_directory: default_state_directory(),
            ..Self::default()
        }
    }

    /// The same, started with this link and this activation token.
    #[must_use]
    pub fn started_with(mut self, link: Option<String>, activation: Option<String>) -> Self {
        self.link = link;
        self.activation = activation;
        self
    }

    /// Whether this start will hand over to a my-mail that runs, and may have a link it does not know yet: macOS tells a
    /// link only when the event loop runs. Who starts my-mail fills in [`link`](Self::link) first, or it is lost: a start
    /// that has handed over ends. Never on Linux and Windows, where the link is an argument.
    #[must_use]
    pub fn awaits_link(&self) -> bool {
        self.link.is_none() && self.instance.as_ref().is_some_and(instance::awaits_link)
    }

    /// The same, with what is remembered in `directory`.
    #[must_use]
    pub fn with_state_directory(mut self, directory: impl Into<PathBuf>) -> Self {
        self.state_directory = Some(directory.into());
        self
    }

    /// The same, alone on `bus`.
    #[must_use]
    pub fn with_instance(mut self, bus: Bus) -> Self {
        self.instance = Some(bus);
        self
    }
}

/// Takes the lock a my-mail that runs holds in `directory`, which is there; `None` when one keeps it. One that is just ending
/// is waited for.
#[cfg(windows)]
pub(crate) fn hold_the_lock(directory: &std::path::Path) -> std::io::Result<Option<std::fs::File>> {
    note::lock(directory, note::PATIENCE)
}

/// What the hub is told.
pub(crate) enum Input {
    /// A command from the interface.
    Command(AppCommand),
    /// my-mail was started again.
    Arrived(Arrived),
    /// The run is ending: whoever starts my-mail from now on gets a new one.
    Closing,
    /// The mail has stopped: note that the run ended, then answer.
    Shutdown(oneshot::Sender<()>),
}

/// Where the hub finds the appearance, which starts after it.
pub(crate) type LateAppearance = Arc<OnceLock<AppearanceReader>>;

/// The application's part, claimed before anything else is opened.
pub(crate) struct Application {
    inputs: mpsc::UnboundedSender<Input>,
    receiver: mpsc::UnboundedReceiver<Input>,
    instance: Option<Instance>,
    link: Option<String>,
    state_directory: Option<PathBuf>,
    newest: newest::Ask,
    released: Option<Day>,
}

/// What the hub works with.
struct Parts {
    instance: Option<Instance>,
    link: Option<String>,
    note: Note,
    stopped: Option<Stopped>,
    portal: Bus,
    settings: watch::Receiver<Settings>,
    status: StatusCell,
    appearance: LateAppearance,
    events: EventSink,
    newest: newest::Ask,
    /// The day this version was released.
    released: Option<Day>,
}

impl Application {
    /// Becomes the running my-mail.
    ///
    /// # Errors
    ///
    /// [`CoreError::HandedOver`] when another one runs, which got the link; [`CoreError::NotAnswering`]
    /// when that one does not answer.
    pub(crate) async fn claim(config: AppConfig) -> Result<Self, CoreError> {
        let (inputs, receiver) = mpsc::unbounded_channel();
        let started_with = Arrived {
            link: config.link,
            activation: config
                .activation
                .as_deref()
                .and_then(instance::usable_token),
        };
        let claimed = match &config.instance {
            Some(bus) => instance::claim(bus, &inputs, &started_with).await,
            None => Claimed::NoBus,
        };
        let instance = match claimed {
            Claimed::Ours(instance) => Some(instance),
            Claimed::NoBus => None,
            Claimed::HandedOver => return Err(CoreError::HandedOver),
            Claimed::NotAnswering => return Err(CoreError::NotAnswering),
        };
        Ok(Self {
            inputs,
            receiver,
            instance,
            link: started_with.link,
            state_directory: config.state_directory,
            newest: newest::github(),
            released: released(),
        })
    }

    /// Makes the hub: where its commands go, and its work.
    pub(crate) async fn open(
        self,
        portal: Bus,
        settings: watch::Receiver<Settings>,
        status: StatusCell,
        appearance: LateAppearance,
        events: EventSink,
    ) -> (mpsc::UnboundedSender<Input>, Work) {
        let directory = self.state_directory;
        let read =
            tokio::task::spawn_blocking(move || Note::open(directory.as_deref(), Timestamp::now()));
        let (note, stopped) = read.await.unwrap_or_else(|_| {
            tracing::error!("what my-mail remembers of its runs could not be read");
            Note::open(None, Timestamp::now())
        });
        let hub = hub::Hub::new(Parts {
            instance: self.instance,
            link: self.link,
            note,
            stopped,
            portal,
            settings,
            status,
            appearance,
            events,
            newest: self.newest,
            released: self.released,
        });
        (self.inputs, Box::pin(hub.run(self.receiver)))
    }
}

#[cfg(test)]
mod tests;
