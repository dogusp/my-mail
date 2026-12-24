//! A helper's process on macOS, whose processor time my-mail counts from outside as well: the system itself gives only one
//! signal when it is used up, and a helper that was taken over can catch that.

use std::fs::File;
use std::future::Future;
use std::io;
use std::path::Path;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use super::{LAST_SECONDS, raw};
use crate::sys::child as plain;
use crate::sys::{Ended, NotStarted, Started};
use crate::wire::Hello;

pub(crate) use plain::{FromHelper, ToHelper, joined};

/// How often my-mail looks at a helper's processor time.
const LOOK: Duration = Duration::from_secs(1);

/// A process. Dropped, it is ended.
pub(crate) struct Child(Arc<Counted>);

struct Counted {
    process: Mutex<plain::Child>,
    /// It was ended for its processor time.
    is_used_up: AtomicBool,
}

pub(crate) fn start(
    program: &Path,
    file: Option<File>,
    hello: &Hello,
) -> Result<Started, NotStarted> {
    let (process, input, output) = plain::make(program, file)?;
    let counted = Arc::new(Counted {
        process: Mutex::new(process),
        is_used_up: AtomicBool::new(false),
    });
    // An honest one ends by the signal, before this.
    let most = Duration::from_secs(u64::from(hello.processor) + LAST_SECONDS);
    tokio::spawn(watch(Arc::downgrade(&counted), most));
    Ok(Started {
        child: Child(counted),
        input,
        output,
    })
}

/// Counts as long as there is a process.
async fn watch(counted: Weak<Counted>, most: Duration) {
    loop {
        tokio::time::sleep(LOOK).await;
        let goes_on = counted.upgrade().is_some_and(|counted| counted.look(most));
        if !goes_on {
            return;
        }
    }
}

impl Counted {
    fn process(&self) -> MutexGuard<'_, plain::Child> {
        self.process.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Looks at the time once, and ends the process if it has used more than this. Says whether to look again.
    fn look(&self, most: Duration) -> bool {
        // Nobody collects it meanwhile, so the number is its own.
        let mut process = self.process();
        let Some(number) = process.number() else {
            return false;
        };
        match raw::processor_time(number) {
            Ok(used) if used < most => return true,
            Ok(_) => self.is_used_up.store(true, Ordering::Relaxed),
            // It has ended just now, or nobody can count, and then it does not go on either.
            Err(_) => {}
        }
        process.kill();
        false
    }
}

impl Child {
    /// Ends it, without waiting.
    pub(crate) fn kill(&mut self) {
        self.0.process().kill();
    }

    /// Waits until it is gone.
    pub(crate) async fn wait(&mut self) -> io::Result<Ended> {
        let ended = std::future::poll_fn(|context| {
            // Held for a moment each time, so that the counting goes on. What was waited for stays in the process.
            let mut process = self.0.process();
            pin!(process.wait()).poll(context)
        })
        .await?;
        Ok(if self.0.is_used_up.load(Ordering::Relaxed) {
            Ended::Exhausted
        } else {
            ended
        })
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        self.kill();
    }
}
