//! The process of a helper: made with nothing it could use, and never left behind.

use std::fs::File;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::runtime::Handle;
use tokio::sync::oneshot;

use super::listen::Reader;
use crate::sys::{self, Ended};

/// How long a helper that closed the channel may take to end by itself.
const LAST_WORDS: Duration = Duration::from_secs(1);
/// How long to wait for a process that was ended. The system may take a moment to give its memory back; if it
/// takes longer, Tokio collects it later.
const GONE: Duration = Duration::from_secs(5);

/// Something for the thread that starts helpers.
type Order = Box<dyn FnOnce() + Send>;

/// The way to that thread, once it runs.
/// With the number of the process it is in: a copy made by `fork` has this value, and no such thread.
static STARTER: Mutex<Option<(u32, Sender<Order>)>> = Mutex::new(None);

/// Does something on the one thread that starts helpers, and gives back what it gave.
///
/// The kernel ends a helper when the *thread* that started it ends (`sys/linux/mod.rs`, `end_with_my_mail`), and
/// Tokio ends its threads as it likes. This one waits for orders as long as my-mail lives.
async fn on_the_starter<T: Send + 'static>(
    what: impl FnOnce() -> T + Send + 'static,
) -> io::Result<T> {
    let (done, waiting) = oneshot::channel();
    let order: Order = Box::new(move || {
        // A panic belongs to the caller. It must not end this thread, and every helper with it.
        // If the caller has gone meanwhile, what came of it is dropped here, which ends a helper.
        let _ = done.send(catch_unwind(AssertUnwindSafe(what)));
    });
    {
        let mut starter = STARTER.lock().unwrap_or_else(PoisonError::into_inner);
        let own = std::process::id();
        let running = starter.take_if(|(process, _)| *process == own);
        let (_, orders) = if let Some(running) = running {
            starter.insert(running)
        } else {
            let (orders, incoming) = channel::<Order>();
            std::thread::Builder::new()
                .name("helpers".to_owned())
                .spawn(move || incoming.into_iter().for_each(|order| order()))?;
            starter.insert((own, orders))
        };
        orders
            .send(order)
            .map_err(|_| io::Error::other("the thread that starts helpers has ended"))?;
    }
    match waiting.await.map_err(io::Error::other)? {
        Ok(result) => Ok(result),
        Err(panic) => resume_unwind(panic),
    }
}

/// A process and its channel. Dropped, it is ended.
pub(super) struct Process {
    child: Child,
    pub(super) input: ChildStdin,
    pub(super) output: ChildStdout,
    pub(super) reader: Reader,
}

impl Process {
    /// Starts the program, without arguments and with an empty environment. The file takes the place of the
    /// third standard handle, which every system hands over without anything special.
    pub(super) async fn start(
        program: PathBuf,
        file: Option<File>,
        folder: &'static Path,
    ) -> io::Result<Self> {
        if !program.is_absolute() {
            // Otherwise the system would look for it in the folders of `PATH`.
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the place of a helper has to be a full path",
            ));
        }
        let runtime = Handle::current();
        let mut child = on_the_starter(move || {
            let _runtime = runtime.enter();
            Command::new(program)
                .env_clear()
                .current_dir(folder)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(file.map_or_else(Stdio::null, Stdio::from))
                .kill_on_drop(true)
                .spawn()
        })
        .await??;
        // Both were asked for just above.
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(io::ErrorKind::BrokenPipe.into());
        };
        Ok(Self {
            child,
            input,
            output,
            reader: Reader::default(),
        })
    }

    /// Ends it and waits until it is gone.
    pub(super) async fn end(mut self) {
        // It fails only if the process is gone already.
        let _ = self.child.start_kill();
        let _ = tokio::time::timeout(GONE, self.child.wait()).await;
    }

    /// How it ended by itself after it closed the channel, or `None` if it had to be ended.
    pub(super) async fn ended(mut self) -> Option<Ended> {
        if let Ok(Ok(status)) = tokio::time::timeout(LAST_WORDS, self.child.wait()).await {
            return Some(sys::ended(status));
        }
        self.end().await;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Error, Helper, Limits, Program};

    /// The limit for starting is one for all of it, the thread that starts helpers included.
    #[tokio::test]
    async fn the_time_to_start_counts_from_the_call() {
        let (free, held) = channel::<()>();
        let held = on_the_starter(move || held.recv());
        let start = async {
            let limits = Limits {
                start: Duration::from_millis(200),
                ..Limits::default()
            };
            let start = Helper::start(Program::at("/nonexistent/helper"), limits);
            let result = tokio::time::timeout(Duration::from_secs(5), start).await;
            drop(free);
            result.expect("it hangs")
        };
        let (_, result) = tokio::join!(held, start);
        assert!(matches!(result, Err(Error::TimedOut(_))), "{result:?}");
    }
}
