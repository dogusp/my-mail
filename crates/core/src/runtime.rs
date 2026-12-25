//! Starting and stopping the core.

use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::runtime::{Builder, Handle, Runtime};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;

use crate::accounts::{self, AccountsConfig};
use crate::app::{self, AppConfig, Application};
use crate::appearance::{self, Appearance, AppearanceReader, AppearanceSource, Look, Publisher};
use crate::command::CommandSender;
use crate::driver::{self, AccountsLink, Handler, MailCore};
use crate::event::{EventSink, Events};
use crate::settings::{Keeper, Settings};
use crate::signals::SignalGuard;
use crate::status::StatusCell;
use crate::{CoreError, ThemePreference};

/// The most worker threads a core may have. Mail needs a few; more than this is a mistake in the
/// configuration, not a reason to exhaust the system's threads.
pub const MAX_WORKER_THREADS: usize = 64;

/// How the core runs.
#[derive(Debug, Clone)]
pub struct CoreConfig {
    /// Threads of the core's Tokio runtime: 1 to [`MAX_WORKER_THREADS`].
    pub worker_threads: usize,
    /// How long [`Core::shutdown`] waits for pending work before abandoning it. Longer than zero.
    pub shutdown_timeout: Duration,
    /// Turn `SIGTERM` and `SIGINT` into [`Event::QuitRequested`](crate::Event::QuitRequested)
    /// instead of letting them kill the process, so the application can close cleanly; a second
    /// signal, or `quit_grace` without a shutdown, ends the process with 128 + the signal's
    /// number. Only the application should enable this, and only one core per process can.
    pub handle_signals: bool,
    /// How long after the first termination signal the application may take to start shutting
    /// the core down before the process is ended. Longer than zero.
    pub quit_grace: Duration,
    /// The theme of this run (`--theme`); it overrides the setting. `None` follows the setting.
    pub theme: Option<ThemePreference>,
    /// Where the desktop's appearance preferences are read.
    pub appearance: AppearanceSource,
    /// How long [`Core::start`] waits for the desktop's appearance before going on with the
    /// defaults; the reading continues, and a later answer arrives as an
    /// [`Event::Appearance`](crate::Event::Appearance). Zero does not wait.
    pub appearance_wait: Duration,
    /// Where accounts are kept and how they sign in; `None` runs the core without accounts (the
    /// list is empty and account commands are ignored), as the tests of other parts do. The
    /// application uses [`AccountsConfig::system`].
    pub accounts: Option<AccountsConfig>,
    /// How the application was started and where it remembers its runs; the application passes
    /// [`AppConfig::system`](crate::AppConfig::system).
    pub application: AppConfig,
    /// The directory the settings are kept in; the application passes
    /// [`default_settings_directory`](crate::default_settings_directory). `None` keeps them only
    /// until the core stops.
    pub settings: Option<PathBuf>,
}

impl Default for CoreConfig {
    fn default() -> Self {
        Self {
            worker_threads: 2,
            shutdown_timeout: Duration::from_secs(5),
            handle_signals: false,
            // Closing the window takes milliseconds and the core's own shutdown at most
            // `shutdown_timeout`; ten seconds is far more than a working application needs and
            // far less than the 90 seconds a session waits before it kills.
            quit_grace: Duration::from_secs(10),
            theme: None,
            appearance: AppearanceSource::None,
            // A running portal answers in a few milliseconds; this only bounds a hung one, and
            // keeps the window's first frame from waiting for it noticeably.
            appearance_wait: Duration::from_millis(300),
            accounts: None,
            application: AppConfig::default(),
            settings: None,
        }
    }
}

impl CoreConfig {
    fn validate(&self) -> Result<(), CoreError> {
        if self.worker_threads == 0 {
            return Err(CoreError::InvalidConfig(
                "worker_threads must be at least 1",
            ));
        }
        if self.worker_threads > MAX_WORKER_THREADS {
            return Err(CoreError::InvalidConfig(
                "worker_threads must be at most 64",
            ));
        }
        if self.shutdown_timeout.is_zero() {
            return Err(CoreError::InvalidConfig(
                "shutdown_timeout must be longer than zero",
            ));
        }
        if self.quit_grace.is_zero() {
            return Err(CoreError::InvalidConfig(
                "quit_grace must be longer than zero",
            ));
        }
        Ok(())
    }
}

/// A running core: its runtime, its command loop and the sending end of its command channel.
///
/// Start it with [`Core::start`], talk to it through [`Core::commands`] and the [`Events`] that
/// `start` returned, and stop it with [`Core::shutdown`]. Dropping a `Core` shuts it down too,
/// but without reporting errors.
#[derive(Debug)]
pub struct Core {
    runtime: Option<Runtime>,
    driver: Option<JoinHandle<()>>,
    commands: CommandSender,
    appearance: AppearanceReader,
    settings: Settings,
    signals: Option<SignalGuard>,
    shutdown_timeout: Duration,
    /// The first reading of an appearance that the application tells, and how long to wait for it.
    first_look: Option<(oneshot::Receiver<()>, Duration)>,
}

impl Core {
    /// Starts the core and returns it with the stream of its events.
    ///
    /// The first event is always an [`Event::Status`](crate::Event::Status) with phase
    /// [`Phase::Ready`](crate::Phase::Ready), sent before anything else can send one (a signal
    /// handler, the appearance reader). With an appearance source, `start` waits up to
    /// `appearance_wait` for the desktop's preferences, so that [`Core::appearance`] is right
    /// from the first frame.
    ///
    /// # Errors
    ///
    /// - [`CoreError::InvalidConfig`] when `config` cannot work;
    /// - [`CoreError::Runtime`] when the runtime cannot be built (no threads or no file descriptors
    ///   left);
    /// - [`CoreError::Signals`] when `handle_signals` is set and the handlers cannot be installed
    ///   (or another core of the process has them);
    /// - [`CoreError::HandedOver`] when my-mail runs already and took over what this start was asked to
    ///   open, and [`CoreError::NotAnswering`] when that one does not answer;
    /// - [`CoreError::Accounts`] when `accounts` is set and the mail database cannot be opened.
    ///
    /// With `accounts`, the second event is the [`Event::Accounts`](crate::Event::Accounts) list,
    /// and removals left pending by an earlier run (its Undo window, or a crash) are finished in
    /// the background.
    pub fn start(mut config: CoreConfig) -> Result<(Self, Events), CoreError> {
        let (settings, keep) = Keeper::open(config.settings.take().as_deref());
        let current = settings.current();
        let followed = settings.follow();
        let application = std::mem::take(&mut config.application);
        let appearance = app::LateAppearance::default();
        let late = Arc::clone(&appearance);
        let (mut core, events) =
            Self::start_inner(config, followed, |runtime, accounts, events| {
                // Before anything of the user's is opened: another my-mail may have it.
                let application = on_runtime(runtime, Application::claim(application))?;
                let status = StatusCell::default();
                let portal = accounts.as_ref().map(|accounts| accounts.portal.clone());
                // This waits for a run that is just ending, and so for its database.
                let (app, hub) = on_runtime(
                    runtime,
                    application.open(
                        portal.unwrap_or_default(),
                        settings.follow(),
                        status.clone(),
                        late,
                        events.clone(),
                    ),
                );
                let handler = match accounts {
                    None => MailCore::with_status(status),
                    Some(accounts) => {
                        let portal = accounts.portal.clone();
                        let opened = on_runtime(
                            runtime,
                            accounts::open(
                                accounts,
                                settings.follow(),
                                events.clone(),
                                status.clone(),
                            ),
                        )
                        .map_err(CoreError::Accounts)?;
                        MailCore::with_accounts(
                            status,
                            AccountsLink {
                                inputs: opened.inputs,
                                initial: opened.initial,
                                run: Some(opened.run),
                                mail: opened.mail,
                                reading: opened.reading,
                                writing: opened.writing,
                                daily: opened.daily,
                                search: opened.search,
                                keys: opened.keys,
                            },
                        )
                        .with_portal(portal)
                    }
                };
                if let Some(keep) = keep {
                    runtime.spawn(keep);
                }
                Ok(handler.with_settings(settings).with_app(app, hub))
            })?;
        // The only one that sets it.
        let _ = appearance.set(core.appearance());
        core.settings = current;
        Ok((core, events))
    }

    /// The settings the core started with, so the first frame is right. Changes come as
    /// [`Event::Settings`](crate::Event::Settings).
    #[must_use]
    pub fn settings(&self) -> Settings {
        self.settings
    }

    /// Starts a core around a handler made in advance (the tests' handlers).
    #[cfg(test)]
    pub(crate) fn start_with<H: Handler>(
        config: CoreConfig,
        handler: H,
    ) -> Result<(Self, Events), CoreError> {
        Self::start_inner(config, Keeper::default().follow(), |_, _, _| Ok(handler))
    }

    /// Starts a core whose handler `make` builds on the core's runtime, with its event sink.
    pub(crate) fn start_inner<H: Handler>(
        mut config: CoreConfig,
        settings: watch::Receiver<Settings>,
        make: impl FnOnce(&Runtime, Option<AccountsConfig>, &EventSink) -> Result<H, CoreError>,
    ) -> Result<(Self, Events), CoreError> {
        config.validate()?;
        let runtime = build_runtime(config.worker_threads)?;

        let (command_tx, command_rx) = mpsc::unbounded_channel();
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let events = EventSink::new(event_tx);
        let mut handler = match make(&runtime, config.accounts.take(), &events) {
            Ok(handler) => handler,
            Err(error) => {
                discard(runtime);
                return Err(error);
            }
        };
        // The handler starts first, before the signal handlers and the appearance reader exist,
        // so its first events come before anything they send.
        handler.started(&events);
        if let Some(background) = handler.background() {
            runtime.spawn(background);
        }

        let signals = if config.handle_signals {
            match SignalGuard::install(&runtime, events.clone(), config.quit_grace) {
                Ok(signals) => Some(signals),
                Err(error) => {
                    discard(runtime);
                    return Err(CoreError::Signals(error));
                }
            }
        } else {
            None
        };

        let (reader, first_look) = start_appearance(
            &runtime,
            (config.theme, settings),
            config.appearance,
            config.appearance_wait,
            &events,
        );

        let driver = runtime.spawn(driver::run_started(handler, command_rx, events));
        tracing::debug!(
            worker_threads = config.worker_threads,
            handle_signals = config.handle_signals,
            "core started"
        );

        Ok((
            Self {
                runtime: Some(runtime),
                driver: Some(driver),
                commands: CommandSender::new(command_tx),
                appearance: reader,
                settings: Settings::default(),
                signals,
                shutdown_timeout: config.shutdown_timeout,
                first_look,
            },
            Events::new(event_rx),
        ))
    }

    /// A sender for commands to this core. Cheap; take as many as needed.
    #[must_use]
    pub fn commands(&self) -> CommandSender {
        self.commands.clone()
    }

    /// How the interface should look now. Changes arrive as
    /// [`Event::Appearance`](crate::Event::Appearance).
    #[must_use]
    pub fn appearance(&self) -> AppearanceReader {
        self.appearance.clone()
    }

    /// Waits until the look the application has just told is in [`Core::appearance`], so that the first frame is right:
    /// at most the configured `appearance_wait`, and only the first time. It has nothing to wait for with any other
    /// source than [`AppearanceSource::Application`], as [`Core::start`] waited for those.
    pub fn wait_for_look(&mut self) {
        if let (Some((first, wait)), Some(runtime)) = (self.first_look.take(), &self.runtime) {
            wait_for_first(runtime, first, wait);
        }
    }

    /// Stops the core: every command accepted so far is handled and its work finished, a last
    /// [`Event::Status`](crate::Event::Status) with phase [`Phase::Stopping`](crate::Phase::Stopping)
    /// is sent, the event stream ends and the runtime's threads are joined.
    ///
    /// Waits at most the configured `shutdown_timeout`.
    ///
    /// # Errors
    ///
    /// - [`CoreError::InAsyncContext`] when called from inside an async runtime, where it cannot
    ///   block; the core is then stopped in the background without waiting;
    /// - [`CoreError::ShutdownTimedOut`] when pending work took longer than the timeout and was
    ///   abandoned;
    /// - [`CoreError::DriverFailed`] when the command loop had failed.
    pub fn shutdown(mut self) -> Result<(), CoreError> {
        self.stop()
    }

    fn stop(&mut self) -> Result<(), CoreError> {
        let Some(runtime) = self.runtime.take() else {
            return Ok(());
        };
        if let Some(signals) = &self.signals {
            signals.shutting_down();
        }
        self.commands.request_shutdown();

        if Handle::try_current().is_ok() {
            runtime.shutdown_background();
            self.signals_stopped();
            return Err(CoreError::InAsyncContext);
        }

        let started = Instant::now();
        let timeout = self.shutdown_timeout;
        let outcome = self.driver.take().map_or(Ok(Ok(())), |driver| {
            runtime.block_on(async { tokio::time::timeout(timeout, driver).await })
        });
        runtime.shutdown_timeout(timeout.saturating_sub(started.elapsed()));
        self.signals_stopped();

        match outcome {
            Ok(Ok(())) => {
                tracing::debug!(elapsed = ?started.elapsed(), "core stopped");
                Ok(())
            }
            Ok(Err(_)) => Err(CoreError::DriverFailed),
            Err(_) => Err(CoreError::ShutdownTimedOut(timeout)),
        }
    }

    fn signals_stopped(&self) {
        if let Some(signals) = &self.signals {
            signals.stopped();
        }
    }
}

/// Runs `future` on the core's runtime and waits for it, also when the caller is itself inside
/// an async runtime (where blocking its own thread on another runtime is not allowed): then a
/// short-lived thread waits instead.
fn on_runtime<F>(runtime: &Runtime, future: F) -> F::Output
where
    F: std::future::Future + Send,
    F::Output: Send,
{
    if Handle::try_current().is_err() {
        return runtime.block_on(future);
    }
    std::thread::scope(|scope| {
        let waiter = scope.spawn(|| runtime.block_on(future));
        match waiter.join() {
            Ok(output) => output,
            // The future panicked: carry the panic on, as `block_on` would have.
            Err(payload) => panic::resume_unwind(payload),
        }
    })
}

/// Drops a runtime that will not be used, without blocking an async caller (dropping a runtime
/// waits for its threads, which an async context does not allow).
fn discard(runtime: Runtime) {
    if Handle::try_current().is_ok() {
        runtime.shutdown_background();
    } else {
        drop(runtime);
    }
}

/// Starts reading the desktop's appearance and waits briefly for the first reading.
fn start_appearance(
    runtime: &Runtime,
    (theme, settings): (Option<ThemePreference>, watch::Receiver<Settings>),
    source: AppearanceSource,
    wait: Duration,
    events: &EventSink,
) -> (AppearanceReader, Option<(oneshot::Receiver<()>, Duration)>) {
    let initial = Appearance::resolve(
        Look::of(theme, &settings.borrow()),
        appearance::SystemAppearance::default(),
    );
    let (current, reader) = watch::channel(initial);
    let (first_tx, first_rx) = oneshot::channel();
    let waits = source != AppearanceSource::None;
    let told_later = matches!(source, AppearanceSource::Application(_));
    let publisher = Publisher::new(theme, settings, Arc::new(current), events.clone(), first_tx);
    runtime.spawn(appearance::watch(source, publisher));
    let reader = AppearanceReader::new(reader);
    if told_later {
        return (reader, Some((first_rx, wait)));
    }
    if waits {
        wait_for_first(runtime, first_rx, wait);
    }
    (reader, None)
}

/// Waits for the first reading of the appearance. One that is late arrives as an event.
fn wait_for_first(runtime: &Runtime, first: oneshot::Receiver<()>, wait: Duration) {
    // Blocking is impossible inside another runtime; the first reading then arrives as an event.
    if !wait.is_zero() && Handle::try_current().is_err() {
        let waited = runtime.block_on(async { tokio::time::timeout(wait, first).await });
        if waited.is_err() {
            tracing::debug!("the desktop's appearance is late; starting with the defaults");
        }
    }
}

/// Builds the core's multi-threaded runtime.
///
/// Tokio reports a failing I/O driver as an error but panics when the operating system refuses a
/// worker thread (`OS can't spawn worker thread`). Starting the core must not panic, so that
/// panic is turned into [`CoreError::Runtime`] as well.
fn build_runtime(worker_threads: usize) -> Result<Runtime, CoreError> {
    let mut builder = Builder::new_multi_thread();
    builder
        .worker_threads(worker_threads)
        .thread_name("my-mail-core")
        .enable_all();
    match panic::catch_unwind(AssertUnwindSafe(|| builder.build())) {
        Ok(built) => built.map_err(CoreError::Runtime),
        Err(payload) => {
            let reason = payload
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| payload.downcast_ref::<&str>().copied())
                .unwrap_or("the runtime panicked while starting");
            Err(CoreError::Runtime(io::Error::other(reason.to_owned())))
        }
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        if let Err(error) = self.stop() {
            tracing::warn!(%error, "core dropped without a clean shutdown");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::driver::Work;
    use crate::{Command, Event};

    /// Takes far longer than any shutdown timeout used in the tests.
    struct SlowHandler {
        started_work: Arc<AtomicUsize>,
    }

    impl Handler for SlowHandler {
        fn started(&mut self, _events: &EventSink) {}

        fn handle(&mut self, _command: Command, _events: &EventSink) -> Option<Work> {
            let started_work = Arc::clone(&self.started_work);
            Some(Box::pin(async move {
                started_work.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_secs(3600)).await;
            }))
        }

        fn stopping(&mut self, _events: &EventSink) {}
    }

    /// The command loop itself fails on the first command.
    struct PanickingHandler;

    impl Handler for PanickingHandler {
        fn started(&mut self, _events: &EventSink) {}

        #[allow(clippy::panic)]
        fn handle(&mut self, _command: Command, _events: &EventSink) -> Option<Work> {
            panic!("handler failure on purpose");
        }

        fn stopping(&mut self, _events: &EventSink) {}
    }

    fn short_timeout() -> CoreConfig {
        CoreConfig {
            shutdown_timeout: Duration::from_millis(200),
            ..CoreConfig::default()
        }
    }

    #[test]
    fn shutdown_gives_up_on_work_that_outlasts_the_timeout() {
        let started_work = Arc::new(AtomicUsize::new(0));
        let handler = SlowHandler {
            started_work: Arc::clone(&started_work),
        };
        let (core, mut events) = Core::start_with(short_timeout(), handler).unwrap();
        core.commands().send(Command::QueryStatus).unwrap();
        while started_work.load(Ordering::SeqCst) == 0 {
            std::thread::yield_now();
        }

        let began = Instant::now();
        let result = core.shutdown();
        let took = began.elapsed();

        assert!(
            matches!(result, Err(CoreError::ShutdownTimedOut(t)) if t == Duration::from_millis(200)),
            "{result:?}"
        );
        assert!(took < Duration::from_secs(5), "shutdown took {took:?}");
        // The abandoned loop no longer holds the event stream open.
        assert_eq!(events.blocking_recv(), None);
        assert!(events.is_finished());
    }

    #[test]
    fn shutdown_reports_a_failed_command_loop() {
        let (core, mut events) = Core::start_with(short_timeout(), PanickingHandler).unwrap();
        core.commands().send(Command::QueryStatus).unwrap();
        // The loop's end is visible as the end of the event stream.
        assert_eq!(events.blocking_recv(), None);
        assert!(!core.commands().is_open());
        assert!(matches!(core.shutdown(), Err(CoreError::DriverFailed)));
    }

    #[test]
    fn commands_after_a_failed_loop_are_refused() {
        let (core, mut events) = Core::start_with(short_timeout(), PanickingHandler).unwrap();
        let commands = core.commands();
        commands.send(Command::QueryStatus).unwrap();
        assert_eq!(events.blocking_recv(), None);
        assert!(matches!(
            commands.send(Command::QueryStatus),
            Err(CoreError::Stopped)
        ));
        drop(core);
    }

    #[test]
    fn the_real_handler_reports_ready_first() {
        let (core, mut events) = Core::start(CoreConfig::default()).unwrap();
        assert!(matches!(
            events.blocking_recv(),
            Some(Event::Status(status)) if status.phase == crate::Phase::Ready
        ));
        core.shutdown().unwrap();
    }
}
