//! Termination signals (`SIGTERM`, `SIGINT`), when the application lets the core handle them.
//!
//! - The **first** signal asks the application to quit ([`Event::QuitRequested`]): the window
//!   closes, the core shuts down cleanly and the process exits with status 0.
//! - A **second** signal ends the process at once with status 128 + the signal's number (143 for
//!   `SIGTERM`, 130 for `SIGINT`), the shell's convention: the user pressed Ctrl+C twice, or the
//!   session is done waiting. The signal handler itself exits, so this works even when every
//!   other thread is stuck. The handler checks, then arms, in two steps (safe code has no atomic
//!   swap in a signal handler): two signals handled at the same moment on two threads can both
//!   find it unarmed. The listener catches that case: after the first signal it waits for the
//!   next one and exits with its code.
//! - If the application has not started shutting the core down within the **grace period** after
//!   the first signal (a window that does not close), the process exits the same way.
//! - Once the core has shut down, the signals' **default** actions apply again, so a signal that
//!   arrives during the last steps of the process still ends it instead of being swallowed.
//!
//! The handlers are installed once per process; a second core cannot take them over.
//!
//! All this is so on Linux and macOS (`signals/unix.rs`). Windows has no signals; what comes nearest there is what a
//! console says (`signals/windows.rs`), with the same outcome.

#[cfg(unix)]
#[path = "signals/unix.rs"]
mod here;
#[cfg(windows)]
#[path = "signals/windows.rs"]
mod here;

pub(crate) use here::SignalGuard;

use crate::QuitReason;

impl QuitReason {
    /// The signal's number, the same on every system that has signals.
    const fn signal_number(self) -> i32 {
        match self {
            Self::Terminate => 15,
            Self::Interrupt => 2,
        }
    }

    /// The exit status for a process ended by this signal: 128 + its number.
    #[must_use]
    pub const fn exit_code(self) -> i32 {
        128 + self.signal_number()
    }

    /// The signal's usual name.
    #[must_use]
    pub const fn signal_name(self) -> &'static str {
        match self {
            Self::Terminate => "SIGTERM",
            Self::Interrupt => "SIGINT",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes_follow_the_shell_convention() {
        assert_eq!(QuitReason::Terminate.exit_code(), 143);
        assert_eq!(QuitReason::Interrupt.exit_code(), 130);
        assert_eq!(QuitReason::Terminate.signal_name(), "SIGTERM");
        assert_eq!(QuitReason::Interrupt.signal_name(), "SIGINT");
    }
}
