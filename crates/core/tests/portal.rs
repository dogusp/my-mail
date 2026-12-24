//! The desktop's appearance comes from the freedesktop Settings portal: a fake portal on a
//! private bus (its own `dbus-daemon`) answers `ReadAll` (at once, late or never) and sends
//! `SettingChanged`, and the core reports the resolved appearance at start and every change as an
//! event.

// D-Bus is Linux' alone; what the other systems have instead is tested in the crate.
#![cfg(not(any(windows, target_os = "macos")))]
// A test that cannot go on fails; helpers outside `#[test]` functions panic for the same reason.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command as Process, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use my_mail_core::{
    AccentColour, AccentTokens, Appearance, AppearanceSource, Core, CoreConfig, Event, Events,
    Phase, QuitReason, ThemePreference,
};
use zbus::object_server::SignalEmitter;
use zbus::{OwnedVariant, Variant};

const NAMESPACE: &str = "org.freedesktop.appearance";
const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";

/// A private session bus: its own `dbus-daemon`, stopped when dropped. Nothing is activated on
/// it, so no real portal can answer instead of the fake one.
struct PrivateBus {
    daemon: Child,
    address: String,
}

impl PrivateBus {
    fn start(name: &str) -> Self {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("bus-{name}"));
        std::fs::create_dir_all(&dir).unwrap();
        let config = dir.join("bus.conf");
        std::fs::write(
            &config,
            format!(
                r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:dir={}</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#,
                dir.display()
            ),
        )
        .unwrap();
        let mut daemon = Process::new("dbus-daemon")
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--nopidfile", "--print-address=1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("dbus-daemon runs (package dbus-daemon)");
        let mut line = String::new();
        BufReader::new(daemon.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let address = line.trim().to_owned();
        assert!(address.starts_with("unix:"), "the bus printed {address:?}");
        Self { daemon, address }
    }
}

impl Drop for PrivateBus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

/// The fake portal's settings.
struct FakeSettings {
    values: Arc<Mutex<HashMap<String, u32>>>,
    /// How long `ReadAll` takes to answer.
    delay: Duration,
    /// Told each time `ReadAll` is called, before it answers.
    called: Mutex<Option<mpsc::Sender<()>>>,
}

#[zbus::interface(name = "org.freedesktop.portal.Settings")]
impl FakeSettings {
    // zbus hands D-Bus arguments over by value.
    #[allow(clippy::needless_pass_by_value)]
    async fn read_all(
        &self,
        namespaces: Vec<String>,
    ) -> HashMap<String, HashMap<String, OwnedVariant>> {
        if let Some(called) = self.called.lock().unwrap().as_ref() {
            let _ = called.send(());
        }
        tokio::time::sleep(self.delay).await;
        let mut all = HashMap::new();
        if namespaces.iter().any(|namespace| namespace == NAMESPACE) {
            let values = self.values.lock().unwrap();
            let settings = values
                .iter()
                .map(|(key, value)| (key.clone(), OwnedVariant::from(*value)))
                .collect();
            all.insert(NAMESPACE.to_owned(), settings);
        }
        all
    }

    #[zbus(signal)]
    async fn setting_changed(
        emitter: &SignalEmitter<'_>,
        namespace: &str,
        key: &str,
        value: Variant<'_>,
    ) -> zbus::Result<()>;
}

/// A fake portal on `bus`, on its own runtime.
struct FakePortal {
    runtime: tokio::runtime::Runtime,
    connection: zbus::Connection,
    values: Arc<Mutex<HashMap<String, u32>>>,
}

impl FakePortal {
    fn serve(bus: &PrivateBus, initial: &[(&str, u32)]) -> Self {
        Self::serve_with(bus, initial, Duration::ZERO, None)
    }

    /// A portal whose `ReadAll` answers after `delay`, telling `called` when it is asked.
    fn serve_with(
        bus: &PrivateBus,
        initial: &[(&str, u32)],
        delay: Duration,
        called: Option<mpsc::Sender<()>>,
    ) -> Self {
        let values = Arc::new(Mutex::new(
            initial
                .iter()
                .map(|(key, value)| ((*key).to_owned(), *value))
                .collect(),
        ));
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let settings = FakeSettings {
            values: Arc::clone(&values),
            delay,
            called: Mutex::new(called),
        };
        let connection = runtime
            .block_on(
                zbus::connection::Builder::address(bus.address.as_str())
                    .name(PORTAL)
                    .serve_at(PATH, settings)
                    .build(),
            )
            .expect("the fake portal is on the bus");
        Self {
            runtime,
            connection,
            values,
        }
    }

    /// Changes a setting and announces it, as the real portal does.
    fn change(&self, key: &str, value: u32) {
        self.values.lock().unwrap().insert(key.to_owned(), value);
        self.runtime.block_on(async {
            let settings = self
                .connection
                .object_server()
                .interface::<_, FakeSettings>(PATH)
                .await
                .unwrap();
            FakeSettings::setting_changed(
                settings.signal_emitter(),
                NAMESPACE,
                key,
                Variant::U32(value),
            )
            .await
            .unwrap();
        });
    }

    /// Announces a change in another namespace, which the core must ignore.
    fn change_elsewhere(&self) {
        self.runtime.block_on(async {
            let settings = self
                .connection
                .object_server()
                .interface::<_, FakeSettings>(PATH)
                .await
                .unwrap();
            FakeSettings::setting_changed(
                settings.signal_emitter(),
                "org.example.other",
                "color-scheme",
                Variant::U32(1),
            )
            .await
            .unwrap();
        });
    }
}

/// Generous, so that a loaded machine never makes a prompt portal look late.
const GENEROUS_WAIT: Duration = Duration::from_secs(10);

fn start(bus: &PrivateBus, theme: ThemePreference) -> (Core, Events) {
    start_waiting(bus, theme, GENEROUS_WAIT)
}

fn start_waiting(bus: &PrivateBus, theme: ThemePreference, wait: Duration) -> (Core, Events) {
    Core::start(CoreConfig {
        theme: Some(theme),
        appearance: AppearanceSource::Address(bus.address.clone()),
        appearance_wait: wait,
        ..CoreConfig::default()
    })
    .expect("the core starts")
}

/// The next appearance event, within a generous deadline.
fn next_appearance(events: &mut Events) -> Appearance {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        match events.try_recv() {
            Some(Event::Appearance(appearance)) => return appearance,
            Some(_) | None => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    panic!("no appearance event within 10 seconds");
}

/// No appearance event arrives within a short while.
fn no_appearance_event(events: &mut Events) {
    let deadline = Instant::now() + Duration::from_millis(300);
    while Instant::now() < deadline {
        if let Some(Event::Appearance(appearance)) = events.try_recv() {
            panic!("unexpected appearance event {appearance:?}");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn appearance(dark: bool, high_contrast: bool, reduce_motion: bool) -> Appearance {
    Appearance {
        dark,
        high_contrast,
        reduce_motion,
        accent: AccentTokens::of(AccentColour::Blue.base(), dark),
        contrast_theme: None,
    }
}

#[test]
fn the_desktop_preferences_are_read_at_start_and_followed() {
    let bus = PrivateBus::start("followed");
    let portal = FakePortal::serve(&bus, &[("color-scheme", 1), ("contrast", 0)]);
    let (core, mut events) = start(&bus, ThemePreference::System);
    let reader = core.appearance();
    assert_eq!(
        reader.current(),
        appearance(true, false, false),
        "dark from the start"
    );

    portal.change("color-scheme", 2);
    assert_eq!(
        next_appearance(&mut events),
        appearance(false, false, false)
    );
    portal.change("contrast", 1);
    assert_eq!(next_appearance(&mut events), appearance(false, true, false));
    portal.change("reduced-motion", 1);
    assert_eq!(next_appearance(&mut events), appearance(false, true, true));
    assert_eq!(reader.current(), appearance(false, true, true));

    // The same value again, or another namespace: no event.
    portal.change("contrast", 1);
    portal.change_elsewhere();
    no_appearance_event(&mut events);

    core.shutdown().unwrap();
}

#[test]
fn the_theme_choice_overrides_the_desktop_colour_scheme_only() {
    let bus = PrivateBus::start("override");
    let portal = FakePortal::serve(&bus, &[("color-scheme", 1)]);
    let (core, mut events) = start(&bus, ThemePreference::Light);
    assert_eq!(core.appearance().current(), appearance(false, false, false));

    portal.change("color-scheme", 0);
    portal.change("color-scheme", 1);
    no_appearance_event(&mut events);
    portal.change("contrast", 1);
    assert_eq!(next_appearance(&mut events), appearance(false, true, false));

    core.shutdown().unwrap();
}

#[test]
fn a_bus_without_a_portal_means_the_defaults_and_no_error() {
    let bus = PrivateBus::start("no-portal");
    let began = Instant::now();
    let (core, mut events) = start(&bus, ThemePreference::System);
    assert!(
        began.elapsed() < Duration::from_secs(5),
        "start does not hang on a missing portal"
    );
    assert_eq!(core.appearance().current(), Appearance::default());
    no_appearance_event(&mut events);
    core.shutdown().unwrap();
}

#[test]
fn a_portal_that_went_away_leaves_the_last_appearance() {
    let bus = PrivateBus::start("gone");
    let portal = FakePortal::serve(&bus, &[("color-scheme", 1)]);
    let (core, mut events) = start(&bus, ThemePreference::System);
    assert!(core.appearance().current().dark);
    drop(portal);
    no_appearance_event(&mut events);
    assert!(core.appearance().current().dark);
    core.commands()
        .send(my_mail_core::Command::QueryStatus)
        .expect("the core goes on");
    core.shutdown().unwrap();
}

// --- A portal that is late or silent ------------------------------------------------------------

/// `start` waits only `appearance_wait` for a slow portal: it goes on with the defaults, and the
/// portal's late answer arrives as an event.
#[test]
fn a_late_portal_answer_arrives_as_an_event_after_start() {
    let bus = PrivateBus::start("late");
    let _portal =
        FakePortal::serve_with(&bus, &[("color-scheme", 1)], Duration::from_secs(2), None);
    let wait = Duration::from_millis(300);
    let began = Instant::now();
    let (core, mut events) = start_waiting(&bus, ThemePreference::System, wait);
    let took = began.elapsed();
    assert!(took >= wait, "start waited {took:?}");
    assert!(
        took < Duration::from_secs(2),
        "start did not wait for the portal: {took:?}"
    );
    assert_eq!(
        core.appearance().current(),
        Appearance::default(),
        "the defaults"
    );

    assert_eq!(next_appearance(&mut events), appearance(true, false, false));
    assert!(core.appearance().current().dark);
    core.shutdown().unwrap();
}

/// A portal that never answers costs `start` its wait and nothing more: the defaults stay, no
/// event comes, and the core still shuts down at once.
#[test]
fn a_portal_that_never_answers_leaves_the_defaults() {
    let bus = PrivateBus::start("silent");
    let (called_tx, called) = mpsc::channel();
    let _portal = FakePortal::serve_with(
        &bus,
        &[("color-scheme", 1)],
        Duration::from_secs(3600),
        Some(called_tx),
    );
    let wait = Duration::from_millis(300);
    let began = Instant::now();
    let (core, mut events) = start_waiting(&bus, ThemePreference::Dark, wait);
    assert!(began.elapsed() >= wait);
    called
        .recv_timeout(Duration::from_secs(10))
        .expect("the core asked the portal");
    assert_eq!(
        core.appearance().current(),
        appearance(true, false, false),
        "--theme decides"
    );
    no_appearance_event(&mut events);
    let stopping = Instant::now();
    core.shutdown().unwrap();
    assert!(
        stopping.elapsed() < Duration::from_secs(5),
        "{:?}",
        stopping.elapsed()
    );
}

/// A termination signal that arrives while `start` waits for the portal is announced after the
/// core's first event, `Ready`: nothing can come before it.
///
/// This is the only test of this binary that installs signal handlers (one core per process may).
#[test]
fn a_signal_during_start_comes_after_ready() {
    let bus = PrivateBus::start("signal");
    let (called_tx, called) = mpsc::channel();
    let _portal = FakePortal::serve_with(
        &bus,
        &[("color-scheme", 1)],
        Duration::from_secs(2),
        Some(called_tx),
    );
    // The portal is asked after the handlers are installed, so the signal is sent then: while
    // `start` is still waiting for the answer.
    let signaller = std::thread::spawn(move || {
        called
            .recv_timeout(Duration::from_secs(10))
            .expect("the core asked the portal");
        let status = Process::new("kill")
            .args(["-s", "TERM", &std::process::id().to_string()])
            .status()
            .expect("kill runs");
        assert!(status.success());
    });
    let (core, mut events) = Core::start(CoreConfig {
        handle_signals: true,
        quit_grace: Duration::from_secs(60),
        appearance: AppearanceSource::Address(bus.address.clone()),
        appearance_wait: Duration::from_secs(1),
        ..CoreConfig::default()
    })
    .expect("the core starts");
    signaller.join().unwrap();

    let first = events.blocking_recv().expect("a first event");
    assert!(
        matches!(first, Event::Status(status) if status.phase == Phase::Ready),
        "first event: {}",
        first.kind()
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    let second = loop {
        match events.try_recv() {
            Some(event) => break event,
            None if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            None => panic!("no event after Ready"),
        }
    };
    assert!(
        matches!(second, Event::QuitRequested(QuitReason::Terminate)),
        "second event: {}",
        second.kind()
    );
    core.shutdown().unwrap();
}
