//! What the bridge objects need from `main`: the way to the core, the event dispatcher, the core's
//! current appearance and the user's settings.
//!
//! QML creates the bridge objects itself (they are QML types), so they cannot receive these as
//! constructor arguments. `main` installs them here once, before the QML engine loads anything,
//! and each object picks them up in its `initialize`.

use std::sync::{Arc, OnceLock};

use my_mail_core::{AppearanceReader, CommandSender, Settings};

use crate::dispatch::Dispatcher;

/// The process-wide context of the interface.
pub(crate) struct AppContext {
    /// Sends commands to the core.
    pub(crate) commands: CommandSender,
    /// Carries the core's events to the bridge objects.
    pub(crate) dispatcher: Arc<Dispatcher>,
    /// How the interface should look now; changes arrive as events.
    pub(crate) appearance: AppearanceReader,
    /// The user's settings when the core started.
    pub(crate) settings: Settings,
    /// A mail link started my-mail.
    pub(crate) by_link: bool,
}

static CONTEXT: OnceLock<AppContext> = OnceLock::new();

/// Installs the context. Only the first call takes effect; a second one returns its context.
pub(crate) fn install(context: AppContext) -> Result<(), Box<AppContext>> {
    CONTEXT.set(context).map_err(Box::new)
}

/// The installed context, if `main` installed one.
pub(crate) fn get() -> Option<&'static AppContext> {
    CONTEXT.get()
}

#[cfg(test)]
mod tests {
    use my_mail_core::{Core, CoreConfig, ThemePreference};

    use super::*;

    // The context is one per process. This is the only test in this binary that installs it, so
    // the order of its steps is the order the process sees.
    #[test]
    fn the_context_is_installed_once_and_read_from_anywhere() {
        assert!(get().is_none(), "nothing is installed before main does it");

        let dark = CoreConfig {
            theme: Some(ThemePreference::Dark),
            ..CoreConfig::default()
        };
        let (core, _events) = Core::start(dark).unwrap();
        let first = AppContext {
            commands: core.commands(),
            dispatcher: Arc::new(Dispatcher::default()),
            appearance: core.appearance(),
            settings: core.settings(),
            by_link: false,
        };
        assert!(install(first).is_ok());

        let (light_core, _light_events) = Core::start(CoreConfig::default()).unwrap();
        let second = AppContext {
            commands: light_core.commands(),
            dispatcher: Arc::new(Dispatcher::default()),
            appearance: light_core.appearance(),
            settings: light_core.settings(),
            by_link: false,
        };
        let refused = install(second).expect_err("a second install is refused");
        assert!(
            !refused.appearance.current().dark,
            "the refused context is handed back"
        );
        light_core.shutdown().unwrap();

        let reader = std::thread::spawn(|| get().map(|context| context.appearance.current().dark));
        assert_eq!(reader.join().unwrap(), Some(true));
        let installed = get().expect("installed");
        assert!(installed.commands.is_open());
        core.shutdown().unwrap();
        assert!(!installed.commands.is_open());
    }
}
