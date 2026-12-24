//! Starting the core when the operating system refuses what the runtime needs: no file
//! descriptors left, or no threads. Both must end in [`CoreError::Runtime`], never in a panic.
//!
//! The limits are process-wide, so each case runs in a child process: the test re-runs its own
//! binary with only itself selected and `MY_MAIL_TEST_CHILD` set, and the child lowers its own
//! limit with the system's `prlimit` command before starting the core. The child prints a marker
//! once its checks passed, so a child that ran nothing (a filter that matched no test) fails
//! the parent.

// Only Linux can lower a running process's limits from outside.
#![cfg(target_os = "linux")]
// A test that cannot go on fails; helpers outside `#[test]` functions panic for the same reason.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
// The child tells its parent on standard output that its checks ran.
#![allow(clippy::print_stdout)]

use std::error::Error as _;
use std::fs::File;
use std::io;
use std::process::Command;

use my_mail_core::{Core, CoreConfig, CoreError};

/// Set in the child to the name of the test it runs.
const CHILD: &str = "MY_MAIL_TEST_CHILD";
/// Printed by the child when every check passed.
const PASSED: &str = "child checks passed";

/// `EMFILE`: the process has no file descriptor left.
const EMFILE: i32 = 24;

fn is_child(test: &str) -> bool {
    std::env::var(CHILD).is_ok_and(|name| name == test)
}

/// Runs `test` again in a child process and fails unless the child's checks passed.
fn run_in_child(test: &str) {
    let output = Command::new(std::env::current_exe().expect("the test binary has a path"))
        .args(["--exact", test, "--nocapture", "--test-threads=1"])
        .env(CHILD, test)
        .output()
        .expect("the test binary runs again");
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "the child failed:\n{log}");
    assert!(log.contains(PASSED), "the child ran no checks:\n{log}");
}

/// Lowers this process's soft limit of `resource` (`nofile`, `nproc`) to `value`.
fn limit_self(resource: &str, value: u32) {
    let status = Command::new("prlimit")
        .arg("--pid")
        .arg(std::process::id().to_string())
        .arg(format!("--{resource}={value}:"))
        .status()
        .expect("the prlimit command runs");
    assert!(status.success(), "prlimit --{resource}={value} failed");
}

fn assert_runtime_error(result: Result<(Core, my_mail_core::Events), CoreError>) -> io::Error {
    let Err(error) = result else {
        panic!("the core started although the runtime could not be built");
    };
    assert_eq!(error.to_string(), "could not start the core's runtime");
    let CoreError::Runtime(source) = error else {
        panic!("expected CoreError::Runtime, got {error:?}");
    };
    source
}

#[test]
fn no_file_descriptors_left_is_a_runtime_error() {
    const TEST: &str = "no_file_descriptors_left_is_a_runtime_error";
    if !is_child(TEST) {
        run_in_child(TEST);
        return;
    }

    // A low ceiling, then every descriptor under it taken.
    limit_self("nofile", 64);
    let mut held = Vec::new();
    let exhausted = loop {
        match File::open("/dev/null") {
            Ok(file) => held.push(file),
            Err(error) => break error,
        }
    };
    assert_eq!(exhausted.raw_os_error(), Some(EMFILE), "{exhausted}");

    let result = Core::start(CoreConfig::default());
    let source = assert_runtime_error(result);
    assert_eq!(source.raw_os_error(), Some(EMFILE), "{source}");

    // The source is reachable through the standard error chain, for logs that print it.
    let error = CoreError::Runtime(source);
    let chained = error.source().expect("the I/O error is the source");
    assert!(
        chained.to_string().contains("Too many open files"),
        "{chained}"
    );

    // Once descriptors are free again, the core starts.
    drop(held);
    let (core, _events) = Core::start(CoreConfig::default()).expect("the core starts again");
    core.shutdown().expect("clean shutdown");
    println!("{PASSED}");
}

#[test]
fn no_threads_left_is_a_runtime_error_not_a_panic() {
    const TEST: &str = "no_threads_left_is_a_runtime_error_not_a_panic";
    if !is_child(TEST) {
        run_in_child(TEST);
        return;
    }

    // This user already runs more than one thread, so every new thread is refused.
    limit_self("nproc", 1);
    assert!(
        std::thread::Builder::new().spawn(|| ()).is_err(),
        "the limit took effect"
    );

    let result = std::panic::catch_unwind(|| Core::start(CoreConfig::default()));
    let result = result.unwrap_or_else(|_| panic!("Core::start panicked instead of failing"));
    let source = assert_runtime_error(result);
    assert!(
        source.to_string().contains("spawn worker thread"),
        "the reason names the threads: {source}"
    );
    println!("{PASSED}");
}

#[test]
fn signal_handlers_are_not_needed_to_report_a_runtime_error() {
    const TEST: &str = "signal_handlers_are_not_needed_to_report_a_runtime_error";
    if !is_child(TEST) {
        run_in_child(TEST);
        return;
    }

    // The runtime fails before any handler is installed, so the error is about the runtime.
    limit_self("nproc", 1);
    let config = CoreConfig {
        handle_signals: true,
        ..CoreConfig::default()
    };
    let result = std::panic::catch_unwind(|| Core::start(config))
        .unwrap_or_else(|_| panic!("Core::start panicked instead of failing"));
    assert_runtime_error(result);
    println!("{PASSED}");
}
