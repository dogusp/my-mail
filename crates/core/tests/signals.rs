//! Termination signals: the first asks the application to quit, a second one or a quit that
//! takes too long ends the process with 128 + the signal's number, and once the core has stopped
//! the signals' default actions apply again.
//!
//! The handlers are process-wide and some cases end the process, so every case runs in a child
//! process: the test re-runs its own binary with only itself selected and `MY_MAIL_TEST_CHILD`
//! set. The child sends signals to itself with the system's `kill` command and reports on
//! standard output what it saw; the parent checks the child's exit status and report.

// Windows has no signals.
#![cfg(unix)]
// A test that cannot go on fails; helpers outside `#[test]` functions panic for the same reason.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
// The child reports to its parent on standard output.
#![allow(clippy::print_stdout)]

use std::io::Write as _;
use std::os::unix::process::ExitStatusExt as _;
use std::process::{Command as Process, ExitStatus};
use std::time::{Duration, Instant};

use my_mail_core::{Command, Core, CoreConfig, CoreError, Event, Events, Phase, QuitReason};

/// Set in the child to the name of the test it runs.
const CHILD: &str = "MY_MAIL_TEST_CHILD";

fn is_child(test: &str) -> bool {
    std::env::var(CHILD).is_ok_and(|name| name == test)
}

/// Runs `test` again in a child process; returns its exit status, its output and how long it
/// ran.
fn run_in_child(test: &str) -> (ExitStatus, String, Duration) {
    let began = Instant::now();
    let output = Process::new(std::env::current_exe().expect("the test binary has a path"))
        .args(["--exact", test, "--nocapture", "--test-threads=1"])
        .env(CHILD, test)
        .output()
        .expect("the test binary runs again");
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status, log, began.elapsed())
}

/// Prints `line` at once: the process may end in the next moment.
fn report(line: &str) {
    let mut stdout = std::io::stdout();
    writeln!(stdout, "{line}").unwrap();
    stdout.flush().unwrap();
}

fn send_signal(name: &str) {
    let status = Process::new("kill")
        .args(["-s", name, &std::process::id().to_string()])
        .status()
        .expect("the kill command runs");
    assert!(status.success(), "kill -s {name} failed: {status}");
}

fn with_signals(quit_grace: Duration) -> (Core, Events) {
    let config = CoreConfig {
        handle_signals: true,
        quit_grace,
        ..CoreConfig::default()
    };
    Core::start(config).expect("the core starts with signal handlers")
}

/// The next event that is not a status, within a generous deadline.
fn next_quit_request(events: &mut Events) -> QuitReason {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        match events.try_recv() {
            Some(Event::QuitRequested(reason)) => return reason,
            Some(Event::Status(_)) | None => std::thread::sleep(Duration::from_millis(5)),
            Some(other) => panic!("unexpected event {}", other.kind()),
        }
    }
    panic!("no quit request within 10 seconds");
}

/// Long enough that a child still alive after it was not ended by a signal.
const OUTLIVE: Duration = Duration::from_secs(10);

#[test]
fn the_first_signal_asks_to_quit_and_the_core_closes_cleanly() {
    const TEST: &str = "the_first_signal_asks_to_quit_and_the_core_closes_cleanly";
    if is_child(TEST) {
        let (core, mut events) = with_signals(Duration::from_secs(30));
        send_signal("TERM");
        assert_eq!(next_quit_request(&mut events), QuitReason::Terminate);
        // A quit request does not stop the core by itself; the application does that.
        core.commands()
            .send(Command::QueryStatus)
            .expect("still running after the signal");
        core.shutdown().expect("clean shutdown");
        let last = std::iter::from_fn(|| events.blocking_recv()).last();
        assert!(matches!(last, Some(Event::Status(status)) if status.phase == Phase::Stopping));
        report("child checks passed");
        return;
    }
    let (status, log, _) = run_in_child(TEST);
    assert!(status.success(), "{status}\n{log}");
    assert!(log.contains("child checks passed"), "{log}");
}

#[test]
fn sigint_asks_to_quit_too() {
    const TEST: &str = "sigint_asks_to_quit_too";
    if is_child(TEST) {
        let (core, mut events) = with_signals(Duration::from_secs(30));
        send_signal("INT");
        assert_eq!(next_quit_request(&mut events), QuitReason::Interrupt);
        core.shutdown().expect("clean shutdown");
        report("child checks passed");
        return;
    }
    let (status, log, _) = run_in_child(TEST);
    assert!(status.success(), "{status}\n{log}");
    assert!(log.contains("child checks passed"), "{log}");
}

#[test]
fn a_second_signal_ends_the_process_with_128_plus_its_number() {
    const TEST: &str = "a_second_signal_ends_the_process_with_128_plus_its_number";
    if is_child(TEST) {
        let (_core, mut events) = with_signals(Duration::from_secs(30));
        send_signal("TERM");
        assert_eq!(next_quit_request(&mut events), QuitReason::Terminate);
        report("first signal handled");
        // The application is "stuck": it does not close. The second signal must end it.
        send_signal("INT");
        std::thread::sleep(OUTLIVE);
        report("still alive after the second signal");
        return;
    }
    let (status, log, took) = run_in_child(TEST);
    assert!(log.contains("first signal handled"), "{log}");
    assert!(!log.contains("still alive"), "{log}");
    assert_eq!(
        status.code(),
        Some(130),
        "the second signal's code: {status}\n{log}"
    );
    assert!(took < OUTLIVE, "ended at once: {took:?}");
}

/// Two signals pending together (the process was stopped while both came) are handled at the
/// same moment, possibly on two threads: whichever is second still ends the process. Repeated,
/// because which thread handles which signal is up to the kernel.
#[test]
fn two_signals_at_the_same_moment_still_end_the_process() {
    const TEST: &str = "two_signals_at_the_same_moment_still_end_the_process";
    if is_child(TEST) {
        let (_core, _events) = with_signals(Duration::from_secs(30));
        report("ready");
        std::thread::sleep(OUTLIVE);
        report("still alive after two signals");
        return;
    }
    for round in 0..20 {
        let mut child = Process::new(std::env::current_exe().expect("the test binary has a path"))
            .args(["--exact", TEST, "--nocapture", "--test-threads=1"])
            .env(CHILD, TEST)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("the test binary runs again");
        let mut stdout = std::io::BufReader::new(child.stdout.take().expect("piped"));
        let mut line = String::new();
        while !line.contains("ready") {
            line.clear();
            let read =
                std::io::BufRead::read_line(&mut stdout, &mut line).expect("the child's output");
            assert_ne!(
                read, 0,
                "round {round}: the child ended before it was ready"
            );
        }
        let pid = child.id().to_string();
        let sent = Process::new("sh")
            .args([
                "-c",
                "kill -s STOP \"$1\" && kill -s TERM \"$1\" && kill -s INT \"$1\" && kill -s CONT \"$1\"",
                "sh",
                &pid,
            ])
            .status()
            .expect("sh runs");
        assert!(sent.success(), "round {round}: the signals were not sent");
        let status = child.wait().expect("the child ends");
        assert!(
            matches!(status.code(), Some(130 | 143)),
            "round {round}: two signals must end the process with 128 + the second's number, \
             not {status}"
        );
    }
}

#[test]
fn a_quit_that_takes_longer_than_the_grace_period_ends_the_process() {
    const TEST: &str = "a_quit_that_takes_longer_than_the_grace_period_ends_the_process";
    if is_child(TEST) {
        let (_core, mut events) = with_signals(Duration::from_millis(300));
        send_signal("TERM");
        assert_eq!(next_quit_request(&mut events), QuitReason::Terminate);
        report("quit requested");
        std::thread::sleep(OUTLIVE);
        report("still alive after the grace period");
        return;
    }
    let (status, log, took) = run_in_child(TEST);
    assert!(log.contains("quit requested"), "{log}");
    assert!(!log.contains("still alive"), "{log}");
    assert_eq!(status.code(), Some(143), "{status}\n{log}");
    assert!(took < OUTLIVE, "ended after the grace period: {took:?}");
}

#[test]
fn shutting_down_within_the_grace_period_keeps_the_process_alive() {
    const TEST: &str = "shutting_down_within_the_grace_period_keeps_the_process_alive";
    if is_child(TEST) {
        // Long enough that a loaded machine shuts the core down well within it.
        let grace = Duration::from_millis(2500);
        let (core, mut events) = with_signals(grace);
        send_signal("TERM");
        assert_eq!(next_quit_request(&mut events), QuitReason::Terminate);
        core.shutdown().expect("clean shutdown");
        // Past the grace period: the forced exit was called off.
        std::thread::sleep(grace + Duration::from_secs(1));
        report("child checks passed");
        return;
    }
    let (status, log, _) = run_in_child(TEST);
    assert!(status.success(), "{status}\n{log}");
    assert!(log.contains("child checks passed"), "{log}");
}

#[test]
fn after_the_core_stopped_a_signal_has_its_default_action() {
    const TEST: &str = "after_the_core_stopped_a_signal_has_its_default_action";
    if is_child(TEST) {
        let (core, _events) = with_signals(Duration::from_secs(30));
        core.shutdown().expect("clean shutdown");
        report("core stopped");
        send_signal("TERM");
        std::thread::sleep(OUTLIVE);
        report("the signal was swallowed");
        return;
    }
    let (status, log, took) = run_in_child(TEST);
    assert!(log.contains("core stopped"), "{log}");
    assert!(!log.contains("swallowed"), "{log}");
    assert_eq!(
        status.signal(),
        Some(15),
        "killed by SIGTERM itself: {status}\n{log}"
    );
    assert!(took < OUTLIVE);
}

#[test]
fn only_one_core_per_process_handles_the_signals() {
    const TEST: &str = "only_one_core_per_process_handles_the_signals";
    if is_child(TEST) {
        let (first, _events) = with_signals(Duration::from_secs(30));
        let second = Core::start(CoreConfig {
            handle_signals: true,
            ..CoreConfig::default()
        });
        let Err(CoreError::Signals(source)) = second else {
            panic!("a second core took the signals");
        };
        assert!(source.to_string().contains("already handles"), "{source}");
        // A core without signal handling starts as usual next to it.
        let (third, _third_events) = Core::start(CoreConfig::default()).unwrap();
        third.shutdown().unwrap();
        first.shutdown().unwrap();
        report("child checks passed");
        return;
    }
    let (status, log, _) = run_in_child(TEST);
    assert!(status.success(), "{status}\n{log}");
    assert!(log.contains("child checks passed"), "{log}");
}
