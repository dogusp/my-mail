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

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use signal_hook::consts::signal::{SIGINT, SIGTERM};
use signal_hook::flag;
use tokio::runtime::Runtime;
use tokio::signal::unix::{SignalKind, signal};
use tokio::task::JoinHandle;

use crate::event::EventSink;
use crate::{Event, QuitReason};

/// Whether some core of this process has installed the handlers.
static TAKEN: AtomicBool = AtomicBool::new(false);

impl QuitReason {
    /// The signal's number.
    const fn signal_number(self) -> i32 {
        match self {
            Self::Terminate => SIGTERM,
            Self::Interrupt => SIGINT,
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

/// The installed handlers of a running core.
#[derive(Debug)]
pub(crate) struct SignalGuard {
    /// Set once the core has stopped: the default actions apply from then on.
    stopped: Arc<AtomicBool>,
    /// Waits for the first signal, then for the grace period.
    listener: JoinHandle<()>,
}

impl SignalGuard {
    /// Installs the handlers and starts listening on `runtime`.
    pub(crate) fn install(
        runtime: &Runtime,
        events: EventSink,
        grace: Duration,
    ) -> io::Result<Self> {
        if TAKEN.swap(true, Ordering::SeqCst) {
            return Err(io::Error::other(
                "another core of this process already handles the termination signals",
            ));
        }
        // Registered so far; a failure below hands the signals back before reporting it.
        let mut registered = Vec::new();
        let installed = Self::register(runtime, events, grace, &mut registered);
        if installed.is_err() {
            for id in registered {
                signal_hook::low_level::unregister(id);
            }
            TAKEN.store(false, Ordering::SeqCst);
        }
        installed
    }

    fn register(
        runtime: &Runtime,
        events: EventSink,
        grace: Duration,
        registered: &mut Vec<signal_hook::SigId>,
    ) -> io::Result<Self> {
        let stopped = Arc::new(AtomicBool::new(false));
        // Set by the handler itself on the first signal, so that the second one exits even if
        // the first was not processed yet.
        let armed = Arc::new(AtomicBool::new(false));
        for reason in [QuitReason::Terminate, QuitReason::Interrupt] {
            let number = reason.signal_number();
            // Registration order is the order the actions run: the default action (once the core
            // has stopped) first, then the exit on an armed signal, then the arming.
            registered.push(flag::register_conditional_default(
                number,
                Arc::clone(&stopped),
            )?);
            registered.push(flag::register_conditional_shutdown(
                number,
                reason.exit_code(),
                Arc::clone(&armed),
            )?);
            registered.push(flag::register(number, Arc::clone(&armed))?);
        }

        let _context = runtime.enter();
        let terminate = signal(SignalKind::terminate())?;
        let interrupt = signal(SignalKind::interrupt())?;
        let listener = runtime.spawn(listen(terminate, interrupt, events, grace));
        Ok(Self { stopped, listener })
    }

    /// The application has started shutting the core down: no forced exit after the grace
    /// period any more. A second signal still ends the process.
    pub(crate) fn shutting_down(&self) {
        self.listener.abort();
    }

    /// The core has stopped: the signals' default actions apply again.
    pub(crate) fn stopped(&self) {
        self.stopped.store(true, Ordering::SeqCst);
    }
}

async fn listen(
    mut terminate: tokio::signal::unix::Signal,
    mut interrupt: tokio::signal::unix::Signal,
    events: EventSink,
    grace: Duration,
) {
    let reason = tokio::select! {
        _ = terminate.recv() => QuitReason::Terminate,
        _ = interrupt.recv() => QuitReason::Interrupt,
    };
    // The request first, the log line after: nothing a log writer does can stop the quit.
    events.emit(Event::QuitRequested(reason));
    tracing::info!(signal = reason.signal_name(), "quit requested by signal");
    // A second signal that both handlers missed (two at the same moment, on two threads) ends the
    // process here; nothing is logged first, so a stuck log writer cannot delay it.
    let second = tokio::select! {
        () = tokio::time::sleep(grace) => None,
        _ = terminate.recv() => Some(QuitReason::Terminate),
        _ = interrupt.recv() => Some(QuitReason::Interrupt),
    };
    if let Some(second) = second {
        signal_hook::low_level::exit(second.exit_code());
    }
    tracing::error!(
        signal = reason.signal_name(),
        ?grace,
        "the application did not close after the quit request; exiting"
    );
    signal_hook::low_level::exit(reason.exit_code());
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
