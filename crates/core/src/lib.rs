//! The core of my-mail: the facade the interface talks to.
//!
//! The interface (the `cxx-qt` bridge in `app/`) never calls into the core's parts directly. It
//! starts a [`Core`], sends it [`Command`]s through a [`CommandSender`] and receives [`Event`]s
//! from an [`Events`] stream. The core owns its own Tokio runtime, so all I/O runs on the core's
//! threads and never on the interface's thread (`docs/ARCHITECTURE.md`, §4).
//!
//! ```
//! use my_mail_core::{Command, Core, CoreConfig, Event};
//!
//! let (core, mut events) = Core::start(CoreConfig::default())?;
//! core.commands().send(Command::QueryStatus)?;
//! // The first event is always the status the core started with.
//! assert!(matches!(events.blocking_recv(), Some(Event::Status(_))));
//! core.shutdown()?;
//! # Ok::<(), my_mail_core::CoreError>(())
//! ```
//!
//! The core also tells the interface how to look ([`Appearance`]): the user's theme choice
//! resolved against the desktop's preferences, which it reads from the freedesktop Settings
//! portal. This crate knows nothing about Qt or pixels; it builds and tests without a display.

mod appearance;
mod command;
mod driver;
mod error;
mod event;
mod runtime;
mod settings;
mod signals;
mod status;

pub use appearance::{
    Appearance, AppearanceReader, AppearanceSource, ColorScheme, Contrast, Motion, SystemAppearance,
};
pub use command::{Command, CommandSender};
pub use error::CoreError;
pub use event::{Event, Events, QuitReason};
pub use runtime::{Core, CoreConfig, MAX_WORKER_THREADS};
pub use settings::{ParseThemePreferenceError, ThemePreference};
pub use status::{Phase, Status};

/// The version of my-mail, shared by every crate of the workspace.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Where the project lives: its source, its issues, its releases.
pub const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

/// The product's name as the user sees it.
pub const APP_NAME: &str = "my-mail";
