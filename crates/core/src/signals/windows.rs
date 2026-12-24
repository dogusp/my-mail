//! Windows: what the console tells the programs in it (Ctrl+C, Ctrl+Break, the window closed, the user signing out). The
//! application itself has no console and is told of the end of the session by a message to its window, which Qt answers by
//! closing it; this is for my-mail started from a terminal.
//!
//! Windows gives a program some seconds after a closed console and then ends it, so the grace period may be cut short.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::runtime::Runtime;
use tokio::signal::windows::{
    CtrlBreak, CtrlC, CtrlClose, CtrlLogoff, CtrlShutdown, ctrl_break, ctrl_c, ctrl_close,
    ctrl_logoff, ctrl_shutdown,
};
use tokio::task::JoinHandle;

use crate::event::EventSink;
use crate::{Event, QuitReason};

/// Whether some core of this process listens.
static TAKEN: AtomicBool = AtomicBool::new(false);

/// All of them.
struct Console {
    interrupt: CtrlC,
    stop: CtrlBreak,
    close: CtrlClose,
    sign_out: CtrlLogoff,
    shut_down: CtrlShutdown,
}

impl Console {
    fn new() -> io::Result<Self> {
        Ok(Self {
            interrupt: ctrl_c()?,
            stop: ctrl_break()?,
            close: ctrl_close()?,
            sign_out: ctrl_logoff()?,
            shut_down: ctrl_shutdown()?,
        })
    }

    async fn next(&mut self) -> QuitReason {
        tokio::select! {
            _ = self.interrupt.recv() => QuitReason::Interrupt,
            _ = self.stop.recv() => QuitReason::Interrupt,
            _ = self.close.recv() => QuitReason::Terminate,
            _ = self.sign_out.recv() => QuitReason::Terminate,
            _ = self.shut_down.recv() => QuitReason::Terminate,
        }
    }
}

/// A running core that listens.
#[derive(Debug)]
pub(crate) struct SignalGuard {
    /// Waits for the first of them, then for the grace period.
    listener: JoinHandle<()>,
}

impl SignalGuard {
    /// Starts listening on `runtime`.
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
        let _context = runtime.enter();
        match Console::new() {
            Ok(console) => Ok(Self {
                listener: runtime.spawn(listen(console, events, grace)),
            }),
            Err(error) => {
                TAKEN.store(false, Ordering::SeqCst);
                Err(error)
            }
        }
    }

    /// The application has started shutting the core down: no forced exit any more. With the listener Tokio's
    /// receivers go, and what the console says from now on ends the process as if nobody had listened.
    pub(crate) fn shutting_down(&self) {
        self.listener.abort();
    }

    /// The core has stopped: see [`shutting_down`](Self::shutting_down).
    pub(crate) fn stopped(&self) {
        self.listener.abort();
    }
}

async fn listen(mut console: Console, events: EventSink, grace: Duration) {
    let reason = console.next().await;
    events.emit(Event::QuitRequested(reason));
    tracing::info!(
        signal = reason.signal_name(),
        "quit requested by the console"
    );
    // Nothing is logged before the second one ends the process: a stuck log writer cannot delay it.
    let second = tokio::select! {
        () = tokio::time::sleep(grace) => None,
        second = console.next() => Some(second),
    };
    if let Some(second) = second {
        std::process::exit(second.exit_code());
    }
    tracing::error!(
        ?grace,
        "the application did not close after the quit request; exiting"
    );
    std::process::exit(reason.exit_code());
}
