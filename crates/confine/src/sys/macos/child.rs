//! A helper's process on macOS, whose processor time and memory my-mail counts from outside as well: the system itself gives
//! only one signal when the time is used up, and a helper that was taken over can catch that; and its limit on memory
//! leaves out some ways to have more (`mod.rs`).

use std::fs::File;
use std::future::Future;
use std::io;
use std::path::Path;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use super::raw::Used;
use super::{LAST_SECONDS, raw};
use crate::sys::child as plain;
use crate::sys::{Ended, NotStarted, Started};
use crate::wire::Hello;

pub(crate) use plain::{FromHelper, ToHelper, joined};

/// How often my-mail looks at what a helper has used: while it works, for memory is filled with gigabytes in a second, and
/// while it waits.
const LOOK: Duration = Duration::from_millis(10);
const LOOK_AT_REST: Duration = Duration::from_millis(50);
/// The stack of the thread that looks.
const SMALL_STACK: usize = 64 * 1024;
/// What a helper may use beyond its limit, which counts only what it asks for after it was locked in: the program's own and
/// what the allocator had in reserve by then. An honest one ends by the system's limit, before this.
const ITS_OWN: u64 = 64 << 20;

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
    let most = Used {
        processor: Duration::from_secs(u64::from(hello.processor) + LAST_SECONDS),
        memory: hello.memory.saturating_add(ITS_OWN),
    };
    // A thread of its own, for the tasks of a runtime wait when all its threads are busy. Without it there is no helper.
    let watched = Arc::downgrade(&counted);
    std::thread::Builder::new()
        .name("helper's use".to_owned())
        .stack_size(SMALL_STACK)
        .spawn(move || watch(&watched, &most))?;
    Ok(Started {
        child: Child(counted),
        input,
        output,
    })
}

/// Counts as long as there is a process.
fn watch(counted: &Weak<Counted>, most: &Used) {
    let mut before = None;
    let mut pause = LOOK;
    loop {
        std::thread::sleep(pause);
        let Some(used) = counted.upgrade().and_then(|counted| counted.look(most)) else {
            return;
        };
        pause = if before == Some(used) {
            LOOK_AT_REST
        } else {
            LOOK
        };
        before = Some(used);
    }
}

impl Counted {
    fn process(&self) -> MutexGuard<'_, plain::Child> {
        self.process.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Looks once, and ends the process if it has used more than this. Says what it has used if it goes on.
    fn look(&self, most: &Used) -> Option<Used> {
        // Nobody collects it meanwhile, so the number is its own.
        let mut process = self.process();
        let number = process.number()?;
        match raw::used(number) {
            Ok(used) if used.processor >= most.processor => {
                self.is_used_up.store(true, Ordering::Relaxed);
            }
            Ok(used) if used.memory <= most.memory => return Some(used),
            // It has more memory than it may, has ended just now, or nobody can count, and then it doesn't go on either.
            _ => {}
        }
        process.kill();
        None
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
