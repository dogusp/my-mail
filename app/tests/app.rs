//! The built application, run headless: it starts the core, loads the real `MyMail` module
//! (with the Rust `Session`), creates its window without a single Qt or QML warning, shows the
//! theme the core decided, and closes cleanly when the session asks it to (SIGTERM or SIGINT).
//!
//! Every run gets a D-Bus address that leads nowhere, so the desktop's real settings portal
//! never decides a test's theme (without a portal the core falls back to light) and the real
//! keyring is never reached, and each test a folder of its own with `HOME`, `XDG_DATA_HOME`,
//! `XDG_CONFIG_HOME`, `XDG_CACHE_HOME` and `XDG_STATE_HOME` inside it, so the user's are never touched and no two
//! tests share a database.

// Signals, `/proc` and `prlimit` are Linux' alone.
#![cfg(target_os = "linux")]
// A test that cannot go on fails; helpers outside `#[test]` functions panic for the same reason.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::fs::File;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

const BINARY: &str = env!("CARGO_BIN_EXE_my-mail");

/// Generous: a cold start of a debug build on a busy CI machine.
const START_TIMEOUT: Duration = Duration::from_secs(30);
const EXIT_TIMEOUT: Duration = Duration::from_secs(15);

fn app() -> Command {
    let mut command = Command::new(BINARY);
    command
        .env("QT_QPA_PLATFORM", "offscreen")
        .env("QT_FORCE_STDERR_LOGGING", "1")
        .env_remove("QT_LOGGING_RULES")
        .env_remove("MY_MAIL_THEME")
        .env("DBUS_SESSION_BUS_ADDRESS", NO_BUS)
        .env("MY_MAIL_DEBUG", "1");
    in_test_folder(&mut command);
    command
}

/// Points `command`'s home and XDG folders into a folder of the running test's own, under
/// Cargo's temporary folder (the test harness names each test's thread after the test).
fn in_test_folder(command: &mut Command) {
    let test = thread::current()
        .name()
        .unwrap_or("unnamed")
        .replace("::", "-");
    let folder = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("app")
        .join(test);
    for (variable, sub) in [
        ("HOME", "home"),
        ("XDG_DATA_HOME", "data"),
        ("XDG_CONFIG_HOME", "config"),
        ("XDG_CACHE_HOME", "cache"),
        ("XDG_STATE_HOME", "state"),
    ] {
        let path = folder.join(sub);
        std::fs::create_dir_all(&path).expect("the test's folder can be made");
        command.env(variable, path);
    }
}

/// A session bus address with nothing behind it.
const NO_BUS: &str = "unix:path=/nonexistent/my-mail-test-bus";

/// A running application whose standard error is read line by line on a thread.
struct Running {
    child: Child,
    lines: Receiver<String>,
    seen: Vec<String>,
}

impl Running {
    fn start(args: &[&str]) -> Self {
        Self::spawn(app(), args)
    }

    fn spawn(mut command: Command, args: &[&str]) -> Self {
        let mut child = command
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the application starts");
        let stderr = child.stderr.take().expect("stderr is piped");
        let (tx, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stderr).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Self {
            child,
            lines,
            seen: Vec::new(),
        }
    }

    /// Reads standard error until a line contains `needle`.
    fn wait_for(&mut self, needle: &str, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(line) => {
                    let found = line.contains(needle);
                    self.seen.push(line);
                    if found {
                        return;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    self.kill();
                    panic!("no {needle:?} within {timeout:?}; stderr:\n{}", self.log());
                }
                Err(RecvTimeoutError::Disconnected) => {
                    panic!(
                        "the application ended before {needle:?}; stderr:\n{}",
                        self.log()
                    );
                }
            }
        }
    }

    fn signal(&self, name: &str) {
        let status = Command::new("kill")
            .args(["-s", name, &self.child.id().to_string()])
            .status()
            .expect("kill runs");
        assert!(status.success(), "kill -s {name} failed");
    }

    /// Waits for the process to end and collects the rest of its standard error.
    fn finish(mut self) -> (ExitStatus, Vec<String>) {
        let deadline = Instant::now() + EXIT_TIMEOUT;
        let status = loop {
            if let Some(status) = self.child.try_wait().expect("the child can be polled") {
                break status;
            }
            if Instant::now() >= deadline {
                self.kill();
                panic!(
                    "the application did not exit within {EXIT_TIMEOUT:?}; stderr:\n{}",
                    self.log()
                );
            }
            thread::sleep(Duration::from_millis(20));
        };
        // The reader thread ends with the pipe.
        while let Ok(line) = self.lines.recv_timeout(Duration::from_secs(5)) {
            self.seen.push(line);
        }
        (status, std::mem::take(&mut self.seen))
    }

    fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    fn log(&self) -> String {
        self.seen.join("\n")
    }
}

/// A test that fails between start and finish must not leave the application running.
impl Drop for Running {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Our own log lines (`tracing`'s format: a timestamp, then the level). Anything else on
/// standard error came from Qt or QML.
fn is_our_log_line(line: &str) -> bool {
    let mut words = line.split_whitespace();
    let timestamp = words.next().unwrap_or_default();
    let level = words.next().unwrap_or_default();
    timestamp.len() >= 20
        && timestamp.as_bytes()[4] == b'-'
        && timestamp.ends_with('Z')
        && ["ERROR", "WARN", "INFO", "DEBUG", "TRACE"].contains(&level)
}

fn assert_clean_run(args: &[&str], signal: &str, expected_reason: &str, dark: bool) {
    let mut app = Running::start(args);
    // The core's appearance reached the window's Session, and so Theme, before the window was
    // shown.
    app.wait_for(&format!("theme applied dark={dark} "), START_TIMEOUT);
    app.wait_for("window created", START_TIMEOUT);
    // The core's status went through the bridge into the window's Session object.
    app.wait_for("status shown status=\"Ready\" accounts=0", START_TIMEOUT);
    // Let it render before asking it to quit.
    thread::sleep(Duration::from_millis(500));
    app.signal(signal);
    let (status, lines) = app.finish();
    assert_closed_cleanly(status, &lines, expected_reason);
}

/// The process ended with status 0 after closing its window on the core's request, without a
/// single Qt or QML message and without an error or warning of ours.
fn assert_closed_cleanly(status: ExitStatus, lines: &[String], expected_reason: &str) {
    let log = lines.join("\n");

    assert!(status.success(), "exit status {status}; stderr:\n{log}");
    assert!(
        log.contains(&format!("signal=\"{expected_reason}\"")),
        "{log}"
    );
    assert!(
        log.contains("closing the window on the core's request"),
        "{log}"
    );
    assert!(log.contains("closed cleanly"), "{log}");
    let foreign: Vec<&String> = lines.iter().filter(|line| !is_our_log_line(line)).collect();
    assert!(
        foreign.is_empty(),
        "Qt or QML printed warnings:\n{}",
        foreign
            .iter()
            .map(|line| line.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    );
    // The core reported itself stopping before the window was gone or after; either way the
    // event stream ended and the core stopped.
    assert!(log.contains("event stream ended"), "{log}");
    assert!(log.contains("core stopped"), "{log}");
    let problems: Vec<&String> = lines
        .iter()
        .filter(|line| line.contains(" ERROR ") || line.contains(" WARN "))
        .collect();
    assert!(
        problems.is_empty(),
        "errors or warnings logged:\n{problems:?}"
    );
}

/// Whatever the user's limit is: a core dump would hold mail and tokens.
#[test]
fn a_crash_leaves_no_core_dump() {
    let command = app();
    let mut unlimited = Command::new("sh");
    unlimited.args([
        "-c",
        "ulimit -S -c \"$(ulimit -H -c)\"; exec \"$0\"",
        BINARY,
    ]);
    for (name, value) in command.get_envs() {
        match value {
            Some(value) => unlimited.env(name, value),
            None => unlimited.env_remove(name),
        };
    }
    let mut app = Running::spawn(unlimited, &[]);
    app.wait_for("window created", START_TIMEOUT);
    let limits = std::fs::read_to_string(format!("/proc/{}/limits", app.child.id()))
        .expect("the application runs");
    let core = limits
        .lines()
        .find_map(|line| line.strip_prefix("Max core file size"))
        .expect("the limit is listed");
    let soft = core.split_whitespace().next();
    assert!(matches!(soft, Some("0" | "1")), "{core}");
}

/// A crash ends the process with its own signal, and leaves what the next start needs to say so.
#[test]
fn a_crash_is_noted_and_the_next_start_reads_it() {
    use std::os::unix::process::ExitStatusExt as _;
    const SIGABRT: i32 = 6;
    let command = app();
    let state = command
        .get_envs()
        .find_map(|(name, value)| (name == "XDG_STATE_HOME").then_some(value?))
        .expect("the test's own state folder");
    let crash = std::path::Path::new(state).join("my-mail").join("crash");
    let _ = std::fs::remove_file(&crash);
    // No core dump of a crash that is meant.
    let mut limited = Command::new("prlimit");
    limited.args(["--core=0", BINARY]);
    for (name, value) in command.get_envs() {
        match value {
            Some(value) => limited.env(name, value),
            None => limited.env_remove(name),
        };
    }
    let mut run = Running::spawn(limited, &[]);
    run.wait_for("status shown status=\"Ready\" accounts=0", START_TIMEOUT);
    run.signal("ABRT");
    let (status, _) = run.finish();
    assert_eq!(status.signal(), Some(SIGABRT));
    let noted = std::fs::read_to_string(&crash).expect("the crash is noted");
    let (signal, seconds) = noted.trim_end().split_once(' ').expect("two numbers");
    assert_eq!(signal, "6");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    assert!(now.abs_diff(seconds.parse().expect("seconds")) < 60);
    // The next one reads it, once, and closes cleanly.
    let mut run = Running::start(&[]);
    run.wait_for("status shown status=\"Ready\" accounts=0", START_TIMEOUT);
    assert!(!crash.exists());
    run.signal("TERM");
    assert!(run.finish().0.success());
}

#[test]
fn opens_without_warnings_and_closes_on_sigterm_dark() {
    assert_clean_run(&["--theme=dark"], "TERM", "SIGTERM", true);
}

#[test]
fn opens_without_warnings_and_closes_on_sigterm_light() {
    assert_clean_run(&["--theme", "light"], "TERM", "SIGTERM", false);
}

#[test]
fn opens_without_warnings_and_closes_on_sigint_following_the_system() {
    // No portal: following the system means light, and the start says why.
    let mut app = Running::start(&[]);
    app.wait_for("no D-Bus session bus", START_TIMEOUT);
    app.wait_for("theme applied dark=false ", START_TIMEOUT);
    app.wait_for("status shown status=\"Ready\" accounts=0", START_TIMEOUT);
    thread::sleep(Duration::from_millis(300));
    app.signal("INT");
    let (status, lines) = app.finish();
    assert_closed_cleanly(status, &lines, "SIGINT");
}

#[test]
fn the_environment_cannot_choose_a_desktop_platform_theme() {
    // A platform theme from the environment (KDE's, GTK's, qt6ct) would load that desktop's
    // libraries; the application always uses Qt's own.
    let mut command = app();
    command.env("QT_QPA_PLATFORMTHEME", "kde");
    let mut app = Running::spawn(command, &[]);
    app.wait_for("window created", START_TIMEOUT);
    let maps = std::fs::read_to_string(format!("/proc/{}/maps", app.child.id()))
        .expect("the process's mappings are readable");
    // A platform theme plugin, or what KDE's and GTK's bring with them. (Qt's image loading maps
    // every installed image format plugin, which on a KDE system includes kimageformats and its
    // libKF6Archive; that is not a platform theme and is not checked here.)
    let desktop: Vec<&str> = maps
        .lines()
        .filter(|line| {
            line.contains("/platformthemes/")
                || line.contains("KDEPlasmaPlatformTheme")
                || line.contains("libKF6ConfigCore")
                || line.contains("libKF6IconThemes")
                || line.contains("libKF6GuiAddons")
                || line.contains("libgtk")
        })
        .collect();
    assert!(
        desktop.is_empty(),
        "desktop libraries loaded:\n{}",
        desktop.join("\n")
    );
    app.signal("TERM");
    let (status, lines) = app.finish();
    assert_closed_cleanly(status, &lines, "SIGTERM");
}

#[test]
fn version_prints_the_version() {
    let output = app().arg("--version").output().expect("runs");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        format!("my-mail {}\n", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn help_prints_the_usage() {
    let output = app().arg("--help").output().expect("runs");
    assert!(output.status.success());
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.starts_with("Usage: my-mail [OPTIONS]"), "{text}");
    assert!(text.contains("--theme <system|light|dark>"));
}

#[test]
fn an_unknown_theme_is_a_usage_error() {
    let output = app().arg("--theme=sepia").output().expect("runs");
    assert_eq!(output.status.code(), Some(64));
    let text = String::from_utf8_lossy(&output.stderr);
    assert!(text.contains("--theme: unknown theme \"sepia\""), "{text}");
    assert!(text.contains("my-mail --help"), "{text}");
}

#[test]
fn an_unknown_theme_in_the_environment_is_a_usage_error() {
    let output = app().env("MY_MAIL_THEME", "sepia").output().expect("runs");
    assert_eq!(output.status.code(), Some(64));
    assert!(String::from_utf8_lossy(&output.stderr).contains("MY_MAIL_THEME: unknown theme"));
}

#[test]
fn the_log_line_filter_tells_ours_from_qt() {
    assert!(is_our_log_line(
        "2026-12-15T08:07:34.575995Z  INFO window created version=\"0.1.0\""
    ));
    assert!(!is_our_log_line(
        "qrc:/qt/qml/MyMail/qml/Main.qml:12: TypeError: x is undefined"
    ));
    assert!(!is_our_log_line(
        "QQmlApplicationEngine failed to load component"
    ));
    assert!(!is_our_log_line(""));
}

#[test]
fn short_options_work_like_long_ones() {
    let version = app().arg("-V").output().expect("runs");
    assert!(version.status.success());
    assert_eq!(
        String::from_utf8_lossy(&version.stdout),
        format!("my-mail {}\n", env!("CARGO_PKG_VERSION"))
    );
    let help = app().arg("-h").output().expect("runs");
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).starts_with("Usage: my-mail [OPTIONS]"));
}

#[test]
fn help_wins_over_a_malformed_theme() {
    let output = app().args(["--theme", "--help"]).output().expect("runs");
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).starts_with("Usage: my-mail"));
}

#[test]
fn a_theme_without_a_value_is_a_usage_error() {
    let output = app().arg("--theme").output().expect("runs");
    assert_eq!(output.status.code(), Some(64));
    let text = String::from_utf8_lossy(&output.stderr);
    assert!(text.contains("--theme needs a value"), "{text}");
    assert!(output.stdout.is_empty(), "nothing on standard output");
}

#[test]
fn output_that_cannot_be_written_is_a_failure() {
    // /dev/full refuses every write with ENOSPC.
    for arg in ["--version", "--help"] {
        let full = File::options()
            .write(true)
            .open("/dev/full")
            .expect("/dev/full exists");
        let status = app()
            .arg(arg)
            .stdout(Stdio::from(full))
            .stderr(Stdio::null())
            .status()
            .expect("runs");
        assert_eq!(status.code(), Some(1), "{arg} into a full device");
    }
}

#[test]
fn a_core_that_cannot_start_is_reported_and_the_exit_status_says_so() {
    // No new threads for this process: the core's runtime cannot start.
    let output = Command::new("prlimit")
        .arg("--nproc=1:")
        .arg("--")
        .arg(BINARY)
        .env("QT_QPA_PLATFORM", "offscreen")
        .env_remove("MY_MAIL_THEME")
        .env_remove("MY_MAIL_DEBUG")
        .output()
        .expect("prlimit runs the application");
    let text = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{text}");
    assert!(text.contains("could not start the core"), "{text}");
    assert!(
        text.contains("spawn worker thread"),
        "the reason is logged: {text}"
    );
    assert!(
        !text.contains("window created"),
        "no window without a core: {text}"
    );
}

/// The same for the server the tests get remote pictures from: one that is set but not usable, or
/// is not on this computer, stops the app before anything is fetched from anywhere.
#[test]
fn an_unusable_picture_server_stops_the_app() {
    let here = env!("CARGO_MANIFEST_DIR").to_owned() + "/Cargo.toml";
    for bad in [
        String::new(),
        "example.com".to_owned(),
        "example.com@127.0.0.1:1".to_owned(),
        "example.com@127.0.0.1:1@/nowhere.der".to_owned(),
        format!("example.com@nowhere@{here}"),
        format!("example.com@192.0.2.1:443@{here}"),
        format!("@127.0.0.1:1@{here}"),
        format!("example.com@127.0.0.1:1@{here}"),
    ] {
        let output = app()
            .env(my_mail::TEST_PICTURES_VAR, &bad)
            .output()
            .expect("the application runs");
        let text = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{bad:?}: {text}");
        assert!(
            text.contains("MY_MAIL_TEST_PICTURE_SERVER names no usable server"),
            "{bad:?}: {text}"
        );
        assert!(!text.contains("core started"), "nothing starts: {text}");
    }
}

/// The same for the made-up Google and the made-up servers of calendars and contacts.
#[test]
fn unusable_test_servers_stop_the_app() {
    let here = env!("CARGO_MANIFEST_DIR").to_owned() + "/Cargo.toml";
    let own = "http://127.0.0.1:1/";
    let google = [
        String::new(),
        own.to_owned(),
        format!("{own} {own} {own} nowhere"),
        format!("{own} {own} http://example.com/ {own}"),
    ];
    let dav = [
        String::new(),
        format!("127.0.0.1:1 443:2 {here}x"),
        format!("127.0.0.1:1 443 {here}"),
        format!("nowhere 443:2 {here}"),
        format!("192.0.2.1:53 443:2 {here}"),
    ];
    let google = google.map(|bad| (my_mail::TEST_GOOGLE_VAR, bad));
    let dav = dav.map(|bad| (my_mail::TEST_DAV_VAR, bad));
    for (name, bad) in google.into_iter().chain(dav) {
        let output = app()
            .env(name, &bad)
            .output()
            .expect("the application runs");
        let text = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{bad:?}: {text}");
        assert!(text.contains("MY_MAIL_TEST_GOOGLE"), "{bad:?}: {text}");
        assert!(!text.contains("core started"), "nothing starts: {text}");
    }
}

/// The tests' builds read a fake identity platform from the environment; one that is set but not
/// usable stops the app before any window, rather than signing in against Microsoft.
#[test]
fn an_unusable_test_platform_stops_the_app() {
    for bad in ["", "not an address", "http://example.com/"] {
        let output = app()
            .env(my_mail::TEST_PLATFORM_VAR, bad)
            .output()
            .expect("the application runs");
        let text = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{bad:?}: {text}");
        assert!(
            text.contains("MY_MAIL_TEST_IDENTITY_PLATFORM is not a usable address"),
            "{bad:?}: {text}"
        );
        assert!(!text.contains("window created"), "{bad:?}: {text}");
        assert!(!text.contains("core started"), "nothing starts: {text}");
    }
}

#[test]
fn without_debug_only_information_is_logged() {
    for debug in [None, Some("0"), Some("yes")] {
        let mut command = app();
        match debug {
            Some(value) => command.env("MY_MAIL_DEBUG", value),
            None => command.env_remove("MY_MAIL_DEBUG"),
        };
        let mut app = Running::spawn(command, &[]);
        app.wait_for("window created", START_TIMEOUT);
        thread::sleep(Duration::from_millis(300));
        app.signal("TERM");
        let (status, lines) = app.finish();
        let log = lines.join("\n");
        assert!(status.success(), "MY_MAIL_DEBUG={debug:?}: {status}\n{log}");
        assert!(log.contains("closed cleanly"), "{log}");
        assert!(
            !lines.iter().any(|line| line.contains(" DEBUG ")),
            "MY_MAIL_DEBUG={debug:?} logged debug lines:\n{log}"
        );
    }
}

#[test]
fn nothing_of_the_command_line_or_the_environment_has_qt_load_libraries() {
    // What becomes of `mailto:a" -platform none …` on Windows, where the quote ends the argument. With any of it Qt would not start.
    let folder = tempfile::tempdir().expect("a folder");
    let mut command = app();
    command
        .env("QT_QPA_PLATFORM_PLUGIN_PATH", folder.path())
        .env("QT_PLUGIN_PATH", folder.path())
        .env("QT_QPA_GENERIC_PLUGINS", "none")
        .env("QTWEBENGINEPROCESS_PATH", folder.path().join("none"));
    let foreign = folder.path().to_str().expect("text");
    let line = ["-platform", "none", "-platformpluginpath", foreign];
    let mut app = Running::spawn(command, &[&line[..], &["--theme=dark"]].concat());
    app.wait_for("window created", START_TIMEOUT);
    app.wait_for("status shown status=\"Ready\" accounts=0", START_TIMEOUT);
    app.signal("TERM");
    let (status, lines) = app.finish();
    assert_closed_cleanly(status, &lines, "SIGTERM");
}

#[test]
fn a_signal_during_start_up_still_closes_the_window() {
    // The signal comes before the window exists: the quit request waits for the window's
    // Session and closes it as soon as it is there.
    let mut app = Running::start(&[]);
    app.wait_for("core started", START_TIMEOUT);
    app.signal("TERM");
    let (status, lines) = app.finish();
    assert_closed_cleanly(status, &lines, "SIGTERM");
}

/// A second signal means "now": the process exits at once with 128 + the number of the signal
/// that came second, whatever the window was doing. Both signals must reach the app while it
/// still runs: it closes in a few milliseconds after the first, so two `kill` calls in a row
/// could land the second after the window closed (exit 0) or after the core stopped (the
/// default action), whenever the sending shell is descheduled between them. The app is stopped,
/// given both, and continued: they are pending together, and the second is still second.
/// Which one the app handles first is up to the kernel: 130 or 143.
#[test]
fn a_second_signal_ends_the_process_at_once() {
    let mut app = Running::start(&[]);
    app.wait_for("window created", START_TIMEOUT);
    app.wait_for("status shown status=\"Ready\" accounts=0", START_TIMEOUT);
    let pid = app.child.id().to_string();
    let sent = Command::new("sh")
        .args([
            "-c",
            "kill -s STOP \"$1\" && kill -s TERM \"$1\" && kill -s INT \"$1\" && kill -s CONT \"$1\"",
            "sh",
            &pid,
        ])
        .status()
        .expect("sh runs");
    assert!(sent.success());
    let (status, lines) = app.finish();
    let log = lines.join("\n");
    assert!(
        matches!(status.code(), Some(130 | 143)),
        "exit status {status}; stderr:\n{log}"
    );
    assert!(!log.contains("closed cleanly"), "{log}");
}

/// Standard error can go away while the app runs (a pipe whose reader ended). Logging must not
/// break anything then: SIGTERM still closes the window and the app exits cleanly.
#[test]
fn sigterm_works_after_standard_error_went_away() {
    let mut child = app()
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the application starts");
    // Read standard error until the core has started (its signal handlers are in place), then
    // close it: from then on every write to it fails.
    let stderr = child.stderr.take().expect("standard error is piped");
    let (started_tx, started) = mpsc::channel();
    let reader = thread::spawn(move || {
        let mut reader = BufReader::new(stderr);
        let mut line = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => return None,
                Ok(_) if line.contains("core started") => {
                    let _ = started_tx.send(());
                    return Some(reader);
                }
                Ok(_) => {}
            }
        }
    });
    if started.recv_timeout(START_TIMEOUT).is_err() {
        let _ = child.kill();
        let _ = child.wait();
        panic!("the core did not start");
    }
    drop(reader.join().expect("the reader thread"));
    let status = Command::new("kill")
        .args(["-s", "TERM", &child.id().to_string()])
        .status()
        .expect("kill runs");
    assert!(status.success());
    let deadline = Instant::now() + EXIT_TIMEOUT;
    let status = loop {
        if let Some(status) = child.try_wait().expect("the child can be polled") {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("SIGTERM was ignored once standard error was gone");
        }
        thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success(), "exit status {status}");
}
