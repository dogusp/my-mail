//! The my-mail application: the `cxx-qt` bridge, the command line and the start-up sequence.
//!
//! [`run`] starts the core, hands the bridge what it needs, runs Qt's event loop with the
//! `MyMail` QML module and, when the window has closed, shuts the core down cleanly. The binary
//! (`src/main.rs`) only calls it. This is a library so that the integration tests link the same
//! bridge objects the application does.

mod bridge;
mod chrome;
mod cli;
mod compositing;
mod context;
mod core_dumps;
mod decorations;
mod dispatch;
mod made;
mod raise;
mod system;
mod system_facts;
#[cfg(test)]
mod test_names;
#[cfg(any(windows, test))]
mod uninstall;
mod web_engine;

use std::ffi::OsString;
use std::io::{IsTerminal as _, Write as _};
use std::process::Command;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use cxx_qt_lib::{QByteArray, QGuiApplication, QQmlApplicationEngine, QQuickStyle, QString, QUrl};
use my_mail_core::{AccountsConfig, AppConfig, Core, CoreConfig, CoreError};

use crate::bridge::crash::ffi as crash;
use crate::bridge::engine_policy::ffi as engine_policy;
use crate::bridge::links::ffi as links;
use crate::bridge::mail_engine::ffi as mail_engine;
use crate::cli::{Invocation, Options};
use crate::context::AppContext;
use crate::dispatch::Dispatcher;
pub use crate::web_engine::{WEB_ENGINE_VARIABLES, web_engine_environment};

/// The window the application opens.
const MAIN_QML: &str = "qrc:/qt/qml/MyMail/qml/Main.qml";

/// The application id: the desktop file's name and the Wayland `app_id`.
const APP_ID: &str = "io.github.dogusp.my-mail";

/// Exit code for a command line that could not be understood (as `sysexits.h`' `EX_USAGE`).
const EXIT_USAGE: u8 = 64;

/// Qt's platform theme. `generic` is Qt's own and loads no desktop's plugin (KDE's
/// `KDEPlasmaPlatformTheme`, GTK's, qt6ct): no desktop framework enters the process, and fonts,
/// palette and dialogs cannot change with the desktop. The light/dark, contrast and motion
/// preferences that platform themes would read come from the freedesktop Settings portal
/// instead, read by the core. `main` sets it before anything else runs.
pub const PLATFORM_THEME: &str = "generic";

/// The environment variable Qt reads its platform theme from.
pub const PLATFORM_THEME_VAR: &str = "QT_QPA_PLATFORMTHEME";

/// The time a step of QML's garbage collector may take, in milliseconds: 0 has it collect in one go, as it did before Qt 6.8. Collecting
/// step by step, Qt 6.12.1 now and then took the functions and properties from objects that were still there ("Cannot find member data",
/// "… is not a function"), and a part of the window did nothing any more until it was closed. `main` sets it before anything else runs.
pub const GC_STEP: &str = "0";

/// The environment variable Qt reads [`GC_STEP`] from.
pub const GC_STEP_VAR: &str = "QV4_GC_TIMELIMIT";

/// The variables that have Qt load libraries, or start its engine's program, from another place than its own. Whoever starts my-mail could
/// have code of theirs run in it, or show messages outside the sandbox; a desktop that sets them for its own Qt would only break ours.
/// `main` takes them away before anything else runs.
pub const LIBRARY_VARIABLES: [&str; 6] = [
    "QT_PLUGIN_PATH",
    "QT_QPA_PLATFORM_PLUGIN_PATH",
    "QT_QPA_GENERIC_PLUGINS",
    "QTWEBENGINEPROCESS_PATH",
    "QTWEBENGINE_RESOURCES_PATH",
    "QTWEBENGINE_LOCALES_PATH",
];

/// What the application changed in its own environment at launch, with the user's values, so
/// that a process it starts can be given the user's environment back (ARCHITECTURE.md §7).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaunchEnvironment {
    /// The user's `QT_QPA_PLATFORMTHEME`, or `None` when it was not set.
    pub platform_theme: Option<OsString>,
    /// The user's `QV4_GC_TIMELIMIT`.
    pub gc_step: Option<OsString>,
    /// The user's values of [`WEB_ENGINE_VARIABLES`], in its order.
    pub web_engine: [Option<OsString>; WEB_ENGINE_VARIABLES.len()],
    /// The user's values of [`LIBRARY_VARIABLES`], in its order.
    pub libraries: [Option<OsString>; LIBRARY_VARIABLES.len()],
}

impl LaunchEnvironment {
    /// Reads the user's values. Call it before `main` changes the environment.
    #[must_use]
    pub fn capture() -> Self {
        Self {
            platform_theme: std::env::var_os(PLATFORM_THEME_VAR),
            gc_step: std::env::var_os(GC_STEP_VAR),
            web_engine: WEB_ENGINE_VARIABLES.map(std::env::var_os),
            libraries: LIBRARY_VARIABLES.map(std::env::var_os),
        }
    }

    /// Gives `command` the user's values back in place of the application's own.
    pub fn restore_for(&self, command: &mut Command) {
        let theirs = WEB_ENGINE_VARIABLES
            .into_iter()
            .zip(&self.web_engine)
            .chain(LIBRARY_VARIABLES.into_iter().zip(&self.libraries))
            .chain([
                (PLATFORM_THEME_VAR, &self.platform_theme),
                (GC_STEP_VAR, &self.gc_step),
            ]);
        for (name, value) in theirs {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
    }
}

/// What stopped the application.
#[derive(Debug, thiserror::Error)]
enum RunError {
    #[error("could not start the core")]
    CoreStart(#[source] CoreError),
    #[error("could not start the event thread")]
    EventThread(#[source] std::io::Error),
    #[error("the application context was installed twice")]
    ContextInstalled,
    #[error("Qt could not create the application")]
    QtApplication,
    #[error("the window could not be created")]
    WindowNotCreated,
    #[error("Qt's event loop ended with exit code {0}")]
    QtExit(i32),
    #[error("the core did not shut down cleanly")]
    CoreShutdown(#[source] CoreError),
    #[error("the event thread panicked")]
    EventThreadPanicked,
    /// Only in builds with `test-endpoints`: the fake identity platform's address is unusable.
    /// The app stops rather than sign in against Microsoft in a test.
    #[cfg(feature = "test-endpoints")]
    #[error("{TEST_PLATFORM_VAR} is not a usable address")]
    TestPlatform,
    /// The same for the tests' Google and their server of contacts.
    #[cfg(feature = "test-endpoints")]
    #[error("{TEST_GOOGLE_VAR} or {TEST_DAV_VAR} names no usable server")]
    TestServers,
    /// The same for the tests' server for remote pictures.
    #[cfg(feature = "test-endpoints")]
    #[error("{TEST_PICTURES_VAR} names no usable server")]
    TestPictures,
}

/// Runs the application with the process's arguments and environment, and returns its exit code.
/// `launch` is what `main` changed in the environment before (see [`LaunchEnvironment`]).
///
/// Call it from `main`, before any other thread is started.
pub fn run(launch: &LaunchEnvironment) -> ExitCode {
    init_logging();
    tracing::debug!(
        user = ?launch.platform_theme,
        used = PLATFORM_THEME,
        "platform theme"
    );
    if let Err(error) = core_dumps::turn_off() {
        tracing::warn!(%error, "a crash could leave a core dump");
    }
    #[cfg(windows)]
    if let Some(asked) = uninstall::asked(std::env::args_os()) {
        return uninstall::answer(asked);
    }
    let invocation = cli::parse(
        std::env::args_os().skip(1),
        std::env::var_os(cli::THEME_ENV),
    );
    match invocation {
        Ok(Invocation::Run(options)) => match run_app(&options) {
            Ok(()) => {
                tracing::info!("closed cleanly");
                ExitCode::SUCCESS
            }
            // The other one shows its window, and what my-mail was started for.
            Err(RunError::CoreStart(CoreError::HandedOver)) => {
                tracing::info!("my-mail is running already");
                ExitCode::SUCCESS
            }
            Err(error) => {
                log_error(&error);
                ExitCode::FAILURE
            }
        },
        Ok(Invocation::Help) => print(&cli::usage()),
        Ok(Invocation::Version) => print(&format!(
            "{} {}\n",
            my_mail_core::APP_NAME,
            my_mail_core::VERSION
        )),
        Err(error) => {
            eprintln!("my-mail: {error}\nTry 'my-mail --help' for more information.");
            ExitCode::from(EXIT_USAGE)
        }
    }
}

/// Logs `error` with its causes.
fn log_error(error: &dyn std::error::Error) {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    tracing::error!("{text}");
}

/// Logs go to standard error; `MY_MAIL_DEBUG=1` shows my-mail's own debug messages (the
/// `my_mail*` targets) and only warnings from every other library, whose debug output could carry
/// what my-mail never logs (request bodies, headers). A subscriber that is already installed (a
/// test that runs `run` twice) is kept.
///
/// A log line that cannot be written is dropped silently: with `log_internal_errors` on,
/// `tracing-subscriber` reports the failure with `eprintln!`, which panics when standard error is
/// a pipe nobody reads any more, and the panic would take down whatever task was logging (the
/// core's signal listener, so the app ignored SIGTERM).
fn init_logging() {
    use tracing_subscriber::layer::SubscriberExt as _;
    use tracing_subscriber::util::SubscriberInitExt as _;

    let debug = std::env::var_os("MY_MAIL_DEBUG").is_some_and(|value| value == "1");
    let layer = tracing_subscriber::fmt::layer()
        .with_writer(std::io::stderr)
        .with_ansi(std::io::stderr().is_terminal())
        .with_target(false)
        .log_internal_errors(false);
    let installed = tracing_subscriber::registry()
        .with(layer)
        .with(log_filter(debug))
        .try_init();
    if installed.is_err() {
        tracing::debug!("logging was already set up");
    }
}

/// What is logged: everything from INFO up, or with `debug` my-mail's own DEBUG (every
/// `my_mail*` crate: `my_mail`, `my_mail_core`, `my_mail_auth`, …) and WARN from anything else.
fn log_filter(debug: bool) -> tracing_subscriber::filter::Targets {
    use tracing::level_filters::LevelFilter;

    if debug {
        tracing_subscriber::filter::Targets::new()
            .with_target("my_mail", LevelFilter::DEBUG)
            .with_default(LevelFilter::WARN)
    } else {
        tracing_subscriber::filter::Targets::new().with_default(LevelFilter::INFO)
    }
}

fn print(text: &str) -> ExitCode {
    match std::io::stdout().write_all(text.as_bytes()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

fn run_app(options: &Options) -> Result<(), RunError> {
    let mut application = AppConfig::system().started_with(options.link.clone(), activation());
    if application.awaits_link() {
        application.link = bridge::links::link_of_this_start(|| {});
    }
    let by_link = application.link.is_some();
    let crash_file = application
        .state_directory
        .as_deref()
        .map(my_mail_core::crash_file);
    let (accounts, appearance, teller) = system_facts::sources(accounts_config()?);
    let config = CoreConfig {
        application,
        handle_signals: true,
        theme: options.theme,
        appearance,
        accounts: Some(accounts),
        settings: my_mail_core::default_settings_directory(),
        ..CoreConfig::default()
    };
    #[cfg(feature = "test-endpoints")]
    {
        test_pictures(std::env::var_os(TEST_PICTURES_VAR))?;
    }
    let (mut core, events) = Core::start(config).map_err(RunError::CoreStart)?;
    // Only now: another my-mail that runs already has its own file.
    if let Some(file) = crash_file
        && !crash::note_crashes_in(file.as_os_str().as_encoded_bytes())
    {
        tracing::warn!("a crash of this run could not be noted");
    }

    let dispatcher = Arc::new(Dispatcher::default());
    let pump =
        dispatch::spawn_pump(events, Arc::clone(&dispatcher)).map_err(RunError::EventThread)?;
    context::install(AppContext {
        commands: core.commands(),
        dispatcher,
        appearance: core.appearance(),
        settings: core.settings(),
        by_link,
    })
    .map_err(|_| RunError::ContextInstalled)?;

    let qt_result = run_qt(|| {
        links::hear_links();
        if let Some(teller) = teller {
            system_facts::follow(teller);
            core.wait_for_look();
        }
    });

    let shutdown = core.shutdown();
    let pumped = pump.join();
    // The window's failure is the cause; the shutdown's is logged on its own.
    if let (Err(_), Err(error)) = (&qt_result, &shutdown) {
        log_error(error);
    }
    qt_result?;
    shutdown.map_err(RunError::CoreShutdown)?;
    pumped.map_err(|_| RunError::EventThreadPanicked)
}

/// The token whoever started my-mail gave it, to put a window in front: Wayland's, or X11's.
fn activation() -> Option<String> {
    ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|token| !token.is_empty())
}

/// Where the accounts live: the user's data directory, keyring and browser, and Microsoft's
/// identity platform. Builds with `test-endpoints` (the tests' only) take a fake platform from
/// `MY_MAIL_TEST_IDENTITY_PLATFORM`, and stop when it is set but unusable.
#[allow(clippy::unnecessary_wraps)] // fails only in builds with `test-endpoints`
fn accounts_config() -> Result<AccountsConfig, RunError> {
    let config = AccountsConfig::system();
    #[cfg(feature = "test-endpoints")]
    let config = test_platform(config, std::env::var_os(TEST_PLATFORM_VAR))?;
    #[cfg(feature = "test-endpoints")]
    let config = test_servers(config)?;
    Ok(config)
}

/// The environment variable the tests name their fake identity platform in.
#[cfg(feature = "test-endpoints")]
pub const TEST_PLATFORM_VAR: &str = "MY_MAIL_TEST_IDENTITY_PLATFORM";

/// The environment variable the tests name their server for remote pictures in: the name it answers
/// to, its address on this computer and the file with its certificate (DER), as
/// `pictures.example.com@127.0.0.1:4433@/tmp/pictures.der`.
#[cfg(feature = "test-endpoints")]
pub const TEST_PICTURES_VAR: &str = "MY_MAIL_TEST_PICTURE_SERVER";

/// Gets every remote picture from that server and from nowhere else, by the rules for all of them:
/// they are only relaxed for its address. Without `server` nothing changes: a test build refuses to
/// ask any other computer.
#[cfg(feature = "test-endpoints")]
fn test_pictures(server: Option<OsString>) -> Result<(), RunError> {
    let Some(server) = server else {
        return Ok(());
    };
    let fetcher = server.to_str().and_then(|server| {
        let mut parts = server.splitn(3, '@');
        let (name, address, file) = (parts.next()?, parts.next()?, parts.next()?);
        let address: std::net::SocketAddr = address.parse().ok()?;
        let certificate = std::fs::read(file).ok()?;
        let names = [(name.to_owned(), vec![address])].into();
        (!name.is_empty() && address.ip().is_loopback())
            .then(|| my_mail_pictures::Fetcher::for_tests(names, address, &certificate).ok())?
    });
    let taken = fetcher.is_some_and(bridge::mail_engine::fetch_with);
    taken.then_some(()).ok_or(RunError::TestPictures)
}

/// The environment variable the tests name their made-up Google in: the addresses of its sign-in, mail, calendar and contacts,
/// with a space between them.
#[cfg(feature = "test-endpoints")]
pub const TEST_GOOGLE_VAR: &str = "MY_MAIL_TEST_GOOGLE";

/// The environment variable the tests name the network of their server of calendars and contacts in: the address of its name
/// server, the ports that stand for others, and the file with the certificate authority (DER), as
/// `127.0.0.1:5300 443:4433,80:8080 /tmp/root.der`.
#[cfg(feature = "test-endpoints")]
pub const TEST_DAV_VAR: &str = "MY_MAIL_TEST_DAV";

/// `config` with the tests' servers, where they name some; what is named but unusable is an error.
#[cfg(feature = "test-endpoints")]
fn test_servers(config: AccountsConfig) -> Result<AccountsConfig, RunError> {
    let named = |name| match std::env::var(name) {
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => Err(RunError::TestServers),
        Ok(text) => Ok(Some(text)),
    };
    let mut servers = my_mail_core::TestServers::default();
    if let Some(text) = named(TEST_GOOGLE_VAR)? {
        servers.google = Some(test_google(&text).ok_or(RunError::TestServers)?);
    }
    if let Some(text) = named(TEST_DAV_VAR)? {
        servers.dav = Some(test_network(&text).ok_or(RunError::TestServers)?);
    }
    Ok(config.with_test_servers(servers))
}

#[cfg(feature = "test-endpoints")]
fn test_google(text: &str) -> Option<my_mail_core::TestGoogle> {
    let mut addresses = text.split(' ').map(url::Url::parse);
    let mut next = || addresses.next()?.ok();
    my_mail_core::TestGoogle::at(next()?, next()?, next()?, next()?)
}

#[cfg(feature = "test-endpoints")]
fn test_network(text: &str) -> Option<my_mail_dav::TestNetwork> {
    let mut words = text.splitn(3, ' ');
    let dns: std::net::SocketAddr = words.next()?.parse().ok()?;
    let port = |pair: &str| {
        let (of, stands) = pair.split_once(':')?;
        Some((of.parse().ok()?, stands.parse().ok()?))
    };
    let ports = words.next()?.split(',').map(port).collect::<Option<_>>()?;
    let root = std::fs::read(words.next()?).ok()?;
    dns.ip()
        .is_loopback()
        .then_some(my_mail_dav::TestNetwork { dns, ports, root })
}

/// `config` with the fake platform at `base`, which is Microsoft Graph too (under `/v1.0`);
/// unchanged without `base`. An address that is set but unusable is an error: a test never falls
/// back to Microsoft.
#[cfg(feature = "test-endpoints")]
fn test_platform(
    config: AccountsConfig,
    base: Option<OsString>,
) -> Result<AccountsConfig, RunError> {
    let Some(base) = base else {
        return Ok(config);
    };
    let base = base
        .to_str()
        .and_then(|base| url::Url::parse(base).ok())
        .ok_or(RunError::TestPlatform)?;
    let graph = base
        .join("/v1.0")
        .ok()
        .and_then(|graph| my_mail_core::GraphEndpoint::at(graph).ok())
        .ok_or(RunError::TestPlatform)?;
    let platform = my_mail_core::IdentityPlatform::at(base).map_err(|_| RunError::TestPlatform)?;
    tracing::warn!("signing in against a test identity platform");
    let graph = my_mail_core::GraphConfig::default().with_endpoint(graph);
    Ok(config
        .with_auth(my_mail_core::AuthConfig::default().with_platform(platform))
        .with_mail(my_mail_core::MailConfig::default().with_graph(graph)))
}

/// Creates the Qt application, loads the window and runs the event loop until the window closes.
/// Everything Qt is dropped before this returns, so the bridge objects are gone before the core
/// shuts down. `ready` is called when Qt knows the system, before anything is drawn.
fn run_qt(ready: impl FnOnce()) -> Result<(), RunError> {
    // Our controls draw everything; Basic is only the base under the few Qt Quick Controls
    // internals we use (popups' overlay), never a desktop's style.
    QQuickStyle::set_style(&QString::from("Basic"));

    // Before the application object, which Qt wants told.
    mail_engine::prepare_mail_engine();
    let program = std::env::args_os().next().unwrap_or_default();
    let program = QByteArray::from(program.to_string_lossy().as_bytes());
    let mut app = engine_policy::new_application(&program);
    let mut engine = QQmlApplicationEngine::new();
    let (Some(mut app_ref), Some(mut engine_ref)) = (app.as_mut(), engine.as_mut()) else {
        return Err(RunError::QtApplication);
    };

    app_ref
        .as_mut()
        .set_application_name(&QString::from(my_mail_core::APP_NAME));
    app_ref
        .as_mut()
        .set_application_version(&QString::from(my_mail_core::VERSION));
    QGuiApplication::set_desktop_file_name(&QString::from(APP_ID));
    chrome::name_program();
    bridge::desktop::use_no_icon_theme();
    bridge::desktop::set_window_icon();
    tracing::debug!(
        platform = %engine_policy::platform_name(),
        "window system"
    );

    ready();
    engine_policy::secure_engine(engine_ref.as_mut());

    let failed = Arc::new(AtomicBool::new(false));
    let failed_flag = Arc::clone(&failed);
    let _guard = engine_ref.as_mut().on_object_creation_failed(move |_, _| {
        failed_flag.store(true, Ordering::SeqCst);
    });

    engine_ref.as_mut().load(&QUrl::from(MAIN_QML));
    if failed.load(Ordering::SeqCst) {
        return Err(RunError::WindowNotCreated);
    }
    tracing::info!(version = my_mail_core::VERSION, "window created");

    chrome::started();

    let code = app_ref.exec();
    drop(engine);
    mail_engine::close_mail_engine();
    drop(app);
    if code == 0 {
        Ok(())
    } else {
        Err(RunError::QtExit(code))
    }
}

/// Entry points for the integration tests that need a real Qt application. Not part of the
/// application's interface.
#[doc(hidden)]
pub mod test_support {
    use std::time::{Duration, Instant};

    use cxx_qt_lib::{QByteArray, QGuiApplication, QQmlApplicationEngine, QString, QUrl};
    use my_mail_core::{
        AppCommand, AppEvent, Appearance, AppearanceSource, Command, Core, CoreConfig, Event,
    };

    use crate::bridge::engine_policy::ffi as engine_policy;
    use crate::bridge::links::ffi as links;
    use crate::bridge::mail_engine::ffi as mail_engine;
    use crate::context::{self, AppContext};

    /// What a QML file run by [`run_secured_qml`] left behind.
    #[derive(Debug)]
    pub struct SecuredRun {
        /// The event loop's exit code: what the QML passed to `Qt.exit`.
        pub exit_code: i32,
        /// The engine's import paths while it ran.
        pub import_paths: Vec<String>,
        /// The import paths the policy allows.
        pub allowed_import_paths: Vec<String>,
    }

    /// A message for [`run_mail_views`].
    #[cfg(feature = "test-endpoints")]
    #[derive(Debug, Clone, Default)]
    pub struct TestMessage {
        /// Its HTML as it came.
        pub html: String,
        /// Shown as it came, without the sanitiser.
        pub raw: bool,
        /// Whether its remote pictures are allowed.
        pub remote_pictures: bool,
        /// Its inline pictures by Content-ID.
        pub parts: Vec<(String, Vec<u8>)>,
    }

    /// Lets the engine draw with the graphics card whatever its driver is, to see what that does. Call it
    /// first thing.
    #[cfg(feature = "test-endpoints")]
    pub fn use_any_graphics_card() {
        crate::web_engine::use_any_card();
    }

    /// [`run_secured_qml`] with messages for its `MailBodyView`s. In `qml`, `@PAGES@` becomes the
    /// list of their names; remote pictures are fetched with `fetcher`, and `dark` is the theme.
    #[cfg(feature = "test-endpoints")]
    #[must_use]
    pub fn run_mail_views(
        qml: &str,
        url: &str,
        messages: Vec<TestMessage>,
        fetcher: my_mail_pictures::Fetcher,
        dark: bool,
    ) -> Option<SecuredRun> {
        use my_mail_core::ThemePreference;
        use my_mail_pictures::Picture;
        use my_mail_sanitize::{Policy, RemoteContent, sanitize};

        use crate::bridge::mail_page::{Page, PublishedPage, SharedRoom, publish};

        crate::core_dumps::turn_off().ok()?;
        let theme = if dark {
            ThemePreference::Dark
        } else {
            ThemePreference::Light
        };
        let config = CoreConfig {
            theme: Some(theme),
            ..CoreConfig::default()
        };
        let (core, _events) = Core::start(config).ok()?;
        let installed = context::install(AppContext {
            commands: core.commands(),
            dispatcher: std::sync::Arc::default(),
            appearance: core.appearance(),
            settings: core.settings(),
            by_link: false,
        });
        if installed.is_err() || !crate::bridge::mail_engine::fetch_with(fetcher) {
            return None;
        }
        let published: Vec<_> = messages
            .into_iter()
            .map(|message| {
                let remote = if message.remote_pictures {
                    RemoteContent::Allow
                } else {
                    RemoteContent::Block
                };
                let parts = message
                    .parts
                    .into_iter()
                    .filter_map(|(id, bytes)| Some((id, Picture::read(bytes).ok()?)))
                    .collect();
                publish(if message.raw {
                    Page::raw(message.html, remote, parts)
                } else {
                    let policy = Policy {
                        remote_content: remote,
                        ..Policy::default()
                    };
                    Page::new(
                        sanitize(&message.html, &policy),
                        remote,
                        parts,
                        &SharedRoom::default(),
                    )
                })
            })
            .collect();
        let names: Vec<_> = published.iter().map(PublishedPage::name).collect();
        let run = run_secured_qml(&qml.replace("@PAGES@", &format!("{names:?}")), url);
        drop(published);
        core.shutdown().ok()?;
        run
    }

    /// What the core learned from Qt in [`follow_qt`].
    #[derive(Debug)]
    pub struct FromQt {
        /// The look of the first frame.
        pub first: Appearance,
        /// The look after the accent colour changed.
        pub second: Appearance,
        /// Whom the link writes to.
        pub to: Vec<String>,
    }

    /// What a start that is about to hand over learns of its link when the system tells `link`, or nothing.
    #[must_use]
    pub fn link_of_this_start(link: Option<&str>) -> Option<String> {
        crate::bridge::links::link_of_this_start(|| {
            if let Some(link) = link {
                links::post_link(&QString::from(link));
            }
        })
    }

    /// Runs a core that learns from Qt what other systems say over D-Bus: how the system looks, before and after its
    /// accent colour became `accent` (`0xAARRGGBB`), and that `link` was opened.
    #[must_use]
    pub fn follow_qt(accent: u32, link: &str) -> Option<FromQt> {
        const PATIENCE: Duration = Duration::from_secs(20);
        let (teller, facts) = my_mail_core::system_facts();
        let config = CoreConfig {
            appearance: AppearanceSource::Application(facts),
            appearance_wait: PATIENCE,
            ..CoreConfig::default()
        };
        let (mut core, mut events) = Core::start(config).ok()?;
        let look = core.appearance();
        context::install(AppContext {
            commands: core.commands(),
            dispatcher: std::sync::Arc::default(),
            appearance: core.appearance(),
            settings: core.settings(),
            by_link: false,
        })
        .ok()?;
        let app = QGuiApplication::new();
        crate::system_facts::follow(teller);
        core.wait_for_look();
        let first = look.current();
        crate::bridge::system_facts::ffi::change_accent(accent);
        let began = Instant::now();
        while look.current() == first && began.elapsed() < PATIENCE {
            std::thread::sleep(Duration::from_millis(5));
        }
        let second = look.current();
        links::hear_links();
        links::send_link(&QString::from(link));
        // There is no account to write with, so the link waits.
        core.commands().send(Command::App(AppCommand::Ready)).ok()?;
        let to = loop {
            if let Event::App(AppEvent::LinkWaits { to }) = events.blocking_recv()? {
                break to;
            }
        };
        drop(app);
        core.shutdown().ok()?;
        Some(FromQt {
            first,
            second,
            to: to
                .iter()
                .map(|one| one.address().as_str().to_owned())
                .collect(),
        })
    }

    /// Runs `qml` (the text of a QML file, given the address `url`) in an engine secured exactly
    /// as the application's, until the QML calls `Qt.exit`. Call it on the main thread, once per
    /// process.
    #[must_use]
    pub fn run_secured_qml(qml: &str, url: &str) -> Option<SecuredRun> {
        mail_engine::prepare_mail_engine();
        let mut app = QGuiApplication::new();
        let mut engine = QQmlApplicationEngine::new();
        let mut app_ref = app.as_mut()?;
        let mut engine_ref = engine.as_mut()?;
        app_ref
            .as_mut()
            .set_application_name(&QString::from("my-mail-tests"));
        engine_policy::secure_engine(engine_ref.as_mut());
        let import_paths = engine_ref
            .import_path_list()
            .iter()
            .map(ToString::to_string)
            .collect();
        let allowed_import_paths = engine_policy::allowed_import_paths()
            .iter()
            .map(ToString::to_string)
            .collect();
        engine_ref
            .as_mut()
            .load_data(&QByteArray::from(qml), &QUrl::from(url));
        let exit_code = app_ref.exec();
        drop(engine);
        mail_engine::close_mail_engine();
        drop(app);
        Some(SecuredRun {
            exit_code,
            import_paths,
            allowed_import_paths,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::{OsStr, OsString};
    use std::process::Command;

    use super::{LaunchEnvironment, PLATFORM_THEME_VAR};

    /// What a command does with the platform theme variable.
    #[derive(Debug, PartialEq, Eq)]
    enum Variable<'a> {
        Inherited,
        Removed,
        Set(&'a OsStr),
    }

    fn platform_theme(command: &Command) -> Variable<'_> {
        match command
            .get_envs()
            .find(|(name, _)| *name == OsStr::new(PLATFORM_THEME_VAR))
        {
            None => Variable::Inherited,
            Some((_, None)) => Variable::Removed,
            Some((_, Some(value))) => Variable::Set(value),
        }
    }

    #[test]
    fn a_command_left_alone_inherits() {
        assert_eq!(platform_theme(&Command::new("true")), Variable::Inherited);
    }

    #[test]
    fn a_child_gets_the_users_platform_theme_back() {
        let launch = LaunchEnvironment {
            platform_theme: Some(OsString::from("kde")),
            ..LaunchEnvironment::default()
        };
        let mut command = Command::new("true");
        launch.restore_for(&mut command);
        assert_eq!(platform_theme(&command), Variable::Set(OsStr::new("kde")));
    }

    #[test]
    fn a_child_of_a_user_without_one_gets_none() {
        let launch = LaunchEnvironment::default();
        let mut command = Command::new("true");
        launch.restore_for(&mut command);
        assert_eq!(platform_theme(&command), Variable::Removed, "not inherited");
    }

    #[test]
    fn a_child_collects_its_garbage_as_the_user_says() {
        for theirs in [None, Some(OsString::from("5"))] {
            let launch = LaunchEnvironment {
                gc_step: theirs.clone(),
                ..LaunchEnvironment::default()
            };
            let mut command = Command::new("true");
            launch.restore_for(&mut command);
            let value = command
                .get_envs()
                .find(|(set, _)| *set == super::GC_STEP_VAR);
            let expected = (OsStr::new(super::GC_STEP_VAR), theirs.as_deref());
            assert_eq!(value, Some(expected));
        }
    }

    #[test]
    fn a_child_gets_the_users_own_switches_for_the_web_engine() {
        let mut launch = LaunchEnvironment::default();
        launch.web_engine[0] = Some(OsString::from("--theirs"));
        let mut command = Command::new("true");
        launch.restore_for(&mut command);
        for (index, name) in super::WEB_ENGINE_VARIABLES.into_iter().enumerate() {
            let value = command.get_envs().find(|(set, _)| *set == name);
            let theirs = (index == 0).then(|| OsStr::new("--theirs"));
            assert_eq!(value, Some((OsStr::new(name), theirs)));
        }
    }

    #[test]
    fn a_child_loads_its_libraries_from_where_the_user_says() {
        let mut launch = LaunchEnvironment::default();
        launch.libraries[0] = Some(OsString::from("/their/plugins"));
        let mut command = Command::new("true");
        launch.restore_for(&mut command);
        for (index, name) in super::LIBRARY_VARIABLES.into_iter().enumerate() {
            let value = command.get_envs().find(|(set, _)| *set == name);
            let theirs = (index == 0).then(|| OsStr::new("/their/plugins"));
            assert_eq!(value, Some((OsStr::new(name), theirs)));
        }
    }

    #[test]
    fn debug_shows_only_my_mails_own_debug_lines() {
        use tracing::Level;
        use tracing::level_filters::LevelFilter;

        let debug = super::log_filter(true);
        for ours in [
            "my_mail",
            "my_mail::bridge::sign_in",
            "my_mail_core::accounts",
            "my_mail_auth",
        ] {
            assert!(debug.would_enable(ours, &Level::DEBUG), "{ours}");
        }
        for theirs in ["reqwest::connect", "zbus::connection", "hyper_util", "oo7"] {
            assert!(!debug.would_enable(theirs, &Level::INFO), "{theirs}");
            assert!(debug.would_enable(theirs, &Level::WARN), "{theirs}");
        }
        assert_eq!(debug.default_level(), Some(LevelFilter::WARN));

        let usual = super::log_filter(false);
        assert!(!usual.would_enable("my_mail_core", &Level::DEBUG));
        assert!(usual.would_enable("my_mail_core", &Level::INFO));
        assert!(usual.would_enable("zbus", &Level::INFO));
    }

    #[test]
    fn without_a_test_platform_the_config_is_kept() {
        let config = super::test_platform(my_mail_core::AccountsConfig::system(), None);
        assert!(config.is_ok());
    }

    #[test]
    fn a_test_platform_on_loopback_is_taken() {
        let config = super::test_platform(
            my_mail_core::AccountsConfig::system(),
            Some(OsString::from("http://127.0.0.1:9/")),
        )
        .unwrap();
        // Everything goes there, the mail too.
        let graph = config.mail.unwrap().graph;
        assert_eq!(graph.endpoint.base().host_str(), Some("127.0.0.1"));
    }

    #[test]
    fn an_unusable_test_platform_stops_the_app() {
        for bad in [
            "",
            "not an address",
            "http://example.com/",
            "ftp://127.0.0.1/",
        ] {
            let config = super::test_platform(
                my_mail_core::AccountsConfig::system(),
                Some(OsString::from(bad)),
            );
            assert!(
                matches!(config, Err(super::RunError::TestPlatform)),
                "{bad:?} must not fall back to Microsoft"
            );
        }
        // Not UTF-8.
        let config = super::test_platform(
            my_mail_core::AccountsConfig::system(),
            Some(crate::test_names::not_text_from(vec![0xff, 0xfe])),
        );
        assert!(matches!(config, Err(super::RunError::TestPlatform)));
    }

    #[test]
    fn the_restored_value_reaches_the_child() {
        let launch = LaunchEnvironment {
            platform_theme: Some(OsString::from("gtk3")),
            ..LaunchEnvironment::default()
        };
        let mut command = Command::new("sh");
        command
            .args(["-c", "printf %s \"$QT_QPA_PLATFORMTHEME\""])
            .env(PLATFORM_THEME_VAR, "generic");
        launch.restore_for(&mut command);
        let output = command.output().expect("sh runs");
        assert_eq!(String::from_utf8_lossy(&output.stdout), "gtk3");
    }
}
