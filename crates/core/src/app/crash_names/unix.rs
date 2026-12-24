//! The signals the handler in `app/shims/crash.cpp` is there for. Their numbers are not the same on every system.

use signal_hook::consts::{SIGABRT, SIGBUS, SIGFPE, SIGILL, SIGSEGV, SIGSYS, SIGTRAP};

/// The number the note has, and the name.
pub(in super::super) const KNOWN: &[(i64, &str)] = &[
    (SIGSEGV as i64, "SIGSEGV"),
    (SIGABRT as i64, "SIGABRT"),
    (SIGBUS as i64, "SIGBUS"),
    (SIGFPE as i64, "SIGFPE"),
    (SIGILL as i64, "SIGILL"),
    (SIGSYS as i64, "SIGSYS"),
    (SIGTRAP as i64, "SIGTRAP"),
];
