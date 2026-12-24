//! Linux and macOS: `SIGTERM` and `SIGINT`, by signal-hook and Tokio.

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

const _: () = assert!(
    QuitReason::Terminate.signal_number() == SIGTERM
        && QuitReason::Interrupt.signal_number() == SIGINT
);

/// Whether some core of this process has installed the handlers.
static TAKEN: AtomicBool = AtomicBool::new(false);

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
