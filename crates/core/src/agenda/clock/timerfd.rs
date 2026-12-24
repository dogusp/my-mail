//! Linux: a `timerfd` on `CLOCK_REALTIME` that is cancelled when the clock is set (`TFD_TIMER_CANCEL_ON_SET`;
//! `timerfd_create(2)`), which the kernel also does when the computer wakes. Nothing runs in between.

use std::io;
use std::os::fd::OwnedFd;
use std::sync::Arc;

use my_mail_model::Timestamp;
use rustix::event::{EventfdFlags, PollFd, PollFlags, eventfd, poll};
use rustix::io::Errno;
use rustix::time::{
    Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, timerfd_create,
    timerfd_settime,
};
use tokio::sync::Notify;

/// A timer on the wall clock, and a thread that waits for it: Tokio takes a timer's descriptor only
/// through unsafe code, which my-mail has none of. The thread sleeps in the kernel all the time.
#[derive(Debug)]
pub(super) struct Alarm {
    timer: Arc<OwnedFd>,
    /// Written to when the alarm goes, to end the thread.
    stop: Arc<OwnedFd>,
    rang: Arc<Notify>,
}

impl Alarm {
    pub(super) fn new() -> io::Result<Self> {
        let timer = Arc::new(timerfd_create(
            TimerfdClockId::Realtime,
            TimerfdFlags::NONBLOCK | TimerfdFlags::CLOEXEC,
        )?);
        let stop = Arc::new(eventfd(0, EventfdFlags::NONBLOCK | EventfdFlags::CLOEXEC)?);
        let rang = Arc::new(Notify::new());
        let alarm = Self {
            timer: Arc::clone(&timer),
            stop: Arc::clone(&stop),
            rang: Arc::clone(&rang),
        };
        std::thread::Builder::new()
            .name("my-mail-alarm".to_owned())
            .spawn(move || wait_for(&timer, &stop, &rang))?;
        Ok(alarm)
    }

    /// Waits until the wall clock shows `time` or is set. One waits at a time; what is left of a
    /// wait that was given up can end the next one early, which is no harm.
    pub(super) async fn until(&self, time: Timestamp) -> io::Result<()> {
        // A timer at 0 would never fire; everything before 1970 has passed as well.
        let millis = time.unix_millis().max(1);
        let set = timerfd_settime(
            &self.timer,
            TimerfdTimerFlags::ABSTIME | TimerfdTimerFlags::CANCEL_ON_SET,
            &Itimerspec {
                it_interval: Timespec {
                    tv_sec: 0,
                    tv_nsec: 0,
                },
                it_value: Timespec {
                    tv_sec: millis.div_euclid(1000),
                    tv_nsec: millis.rem_euclid(1000) * 1_000_000,
                },
            },
        );
        match set {
            Ok(_) => {
                self.rang.notified().await;
                Ok(())
            }
            // The clock was set a moment ago.
            Err(Errno::CANCELED) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
}

impl Drop for Alarm {
    fn drop(&mut self) {
        // An eventfd takes a number of eight bytes; the first always fits.
        let _ = rustix::io::write(&self.stop, &1_u64.to_ne_bytes());
    }
}

/// The alarm's thread: rings whenever the timer fires, or is cancelled because the clock was set.
fn wait_for(timer: &OwnedFd, stop: &OwnedFd, rang: &Notify) {
    loop {
        let mut both = [
            PollFd::new(timer, PollFlags::IN),
            PollFd::new(stop, PollFlags::IN),
        ];
        match poll(&mut both, None) {
            Ok(_) => {}
            Err(Errno::INTR) => continue,
            Err(error) => {
                tracing::error!(%error, "the alarm has stopped; the agenda is late from now on");
                return;
            }
        }
        if !both[1].revents().is_empty() {
            return;
        }
        // Reading makes it quiet again. It was set anew in between when there is nothing to read.
        let mut fired = [0_u8; 8];
        match rustix::io::read(timer, &mut fired) {
            Err(Errno::AGAIN | Errno::INTR) => {}
            // `CANCELED` says that the clock was set.
            Ok(_) | Err(_) => rang.notify_one(),
        }
    }
}
