//! The time as the agenda needs it: the wall clock, the time zone, and waiting for a moment of the
//! wall clock.
//!
//! "10:00" is a time of the wall clock, and the usual timers do not follow it: they stand still
//! while the computer sleeps and know nothing of a clock that is set. [`SystemClock`] waits with a
//! `timerfd` on `CLOCK_REALTIME` that is cancelled when the clock is set
//! (`TFD_TIMER_CANCEL_ON_SET`; `timerfd_create(2)`), which the kernel also does when the computer
//! wakes. Nothing runs in between.
//!
//! The time zone has no such notice that works on every desktop and inside Flatpak. It is read again
//! each time the agenda wakes, which is every few minutes for the calendar anyway, and whenever the
//! window becomes active.

use std::future::Future;
use std::io;
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::time::{Duration, Instant};

use jiff::tz::TimeZone;
use my_mail_model::Timestamp;
use rustix::event::{EventfdFlags, PollFd, PollFlags, eventfd, poll};
use rustix::io::Errno;
use rustix::time::{
    Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, timerfd_create,
    timerfd_settime,
};
use tokio::sync::Notify;

/// How much the wall clock may drift from the steady one between two looks before it was set, or
/// the computer slept.
const DRIFT_MILLIS: i64 = 20_000;

/// How often the clock is looked at where a timer that follows it cannot be had.
const FALLBACK: Duration = Duration::from_secs(20);

/// The time on two clocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Now {
    /// What the wall clock says.
    pub(crate) wall: Timestamp,
    /// Milliseconds on a clock that is never set and stands still during sleep.
    pub(crate) steady: i64,
}

impl Now {
    /// Whether the wall clock was set, or the computer slept, between `earlier` and this.
    pub(crate) fn jumped_since(self, earlier: Self) -> bool {
        let wall = self
            .wall
            .unix_millis()
            .saturating_sub(earlier.wall.unix_millis());
        wall.saturating_sub(self.steady - earlier.steady).abs() > DRIFT_MILLIS
    }
}

/// Where the agenda has the time from.
pub(crate) trait Clock: Send + Sync + 'static {
    /// Now.
    fn now(&self) -> Now;

    /// The user's time zone, as the system has it at this moment.
    fn zone(&self) -> impl Future<Output = TimeZone> + Send;

    /// Waits until the wall clock shows `time`, or it is set, or the computer wakes. It may also
    /// return for no reason: whoever waits looks at the clock again.
    fn until(&self, time: Timestamp) -> impl Future<Output = ()> + Send;
}

/// The computer's clock.
#[derive(Debug)]
pub(crate) struct SystemClock {
    started: Instant,
    alarm: Option<Alarm>,
}

impl SystemClock {
    pub(crate) fn new() -> Self {
        let alarm = Alarm::new()
            .inspect_err(|error| {
                tracing::warn!(%error, "no timer follows the wall clock; looking at it now and then");
            })
            .ok();
        Self {
            started: Instant::now(),
            alarm,
        }
    }
}

impl Clock for SystemClock {
    fn now(&self) -> Now {
        Now {
            wall: Timestamp::now(),
            steady: i64::try_from(self.started.elapsed().as_millis()).unwrap_or(i64::MAX),
        }
    }

    async fn zone(&self) -> TimeZone {
        let read = || {
            // Otherwise a zone found earlier is good for five more minutes.
            jiff::tz::reset_system_time_zone_cache();
            TimeZone::try_system()
        };
        match tokio::task::spawn_blocking(read).await {
            Ok(Ok(zone)) => zone,
            Ok(Err(error)) => {
                tracing::warn!(%error, "the time zone is not known; times are in UTC");
                TimeZone::UTC
            }
            // The runtime is going.
            Err(_) => TimeZone::UTC,
        }
    }

    async fn until(&self, time: Timestamp) {
        if let Some(alarm) = &self.alarm
            && alarm.until(time).await.is_ok()
        {
            return;
        }
        let left = time
            .unix_millis()
            .saturating_sub(Timestamp::now().unix_millis());
        let left = Duration::from_millis(u64::try_from(left).unwrap_or(0));
        tokio::time::sleep(left.min(FALLBACK)).await;
    }
}

/// A timer on the wall clock, and a thread that waits for it: Tokio takes a timer's descriptor only
/// through unsafe code, which my-mail has none of. The thread sleeps in the kernel all the time.
#[derive(Debug)]
struct Alarm {
    timer: Arc<OwnedFd>,
    /// Written to when the alarm goes, to end the thread.
    stop: Arc<OwnedFd>,
    rang: Arc<Notify>,
}

impl Alarm {
    fn new() -> io::Result<Self> {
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
    async fn until(&self, time: Timestamp) -> io::Result<()> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn it_waits_for_a_moment_of_the_wall_clock() {
        let clock = SystemClock::new();
        let start = clock.now();
        for wait in [-5_000, 0, 150] {
            let until = Timestamp::from_unix_millis(clock.now().wall.unix_millis() + wait);
            tokio::time::timeout(Duration::from_secs(10), clock.until(until))
                .await
                .unwrap();
        }
        let end = clock.now();
        assert!(end.steady - start.steady >= 140);
        assert!(!end.jumped_since(start));
        // A wait that is given up leaves nothing behind.
        let later = Timestamp::from_unix_millis(end.wall.unix_millis() + 3_600_000);
        let given_up = tokio::time::timeout(Duration::from_millis(20), clock.until(later)).await;
        assert!(given_up.is_err());
        // The system has some time zone, or UTC.
        let _ = clock.zone().await;
    }

    #[test]
    fn sleep_and_a_clock_that_is_set_are_jumps() {
        let now = |wall, steady| Now {
            wall: Timestamp::from_unix_millis(wall),
            steady,
        };
        let before = now(1_000_000, 500_000);
        assert!(!now(1_060_000, 560_000).jumped_since(before));
        assert!(!now(1_061_000, 560_000).jumped_since(before));
        assert!(
            now(4_600_000, 501_000).jumped_since(before),
            "slept an hour"
        );
        assert!(now(0, 501_000).jumped_since(before), "set back");
    }
}
