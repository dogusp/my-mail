//! Tells the bridge that time goes by: "Synced 5 min ago", "Today".

use std::io;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MINUTE: u64 = 60_000;

/// Calls `tick` at the start of every minute of the wall clock, on a thread of its own, until it
/// answers false.
pub(crate) fn every_minute(mut tick: impl FnMut() -> bool + Send + 'static) -> io::Result<()> {
    thread::Builder::new()
        .name("my-mail-clock".to_owned())
        .spawn(move || {
            loop {
                thread::sleep(until_next(SystemTime::now()));
                if !tick() {
                    return;
                }
            }
        })
        .map(drop)
}

/// Calls `tick` about every second, on a thread of its own, until it answers false. Four times in one, so that a second is said soon
/// after it began.
pub(crate) fn every_second(mut tick: impl FnMut() -> bool + Send + 'static) -> io::Result<()> {
    thread::Builder::new()
        .name("my-mail-seconds".to_owned())
        .spawn(move || {
            loop {
                thread::sleep(Duration::from_millis(250));
                if !tick() {
                    return;
                }
            }
        })
        .map(drop)
}

/// The time from `now` to the next full minute.
fn until_next(now: SystemTime) -> Duration {
    let millis = now
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() % u128::from(MINUTE));
    Duration::from_millis(MINUTE - u64::try_from(millis).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_waits_for_the_next_full_minute() {
        let at = |millis| UNIX_EPOCH + Duration::from_millis(millis);
        assert_eq!(until_next(at(0)), Duration::from_millis(MINUTE));
        assert_eq!(
            until_next(at(MINUTE + 1)),
            Duration::from_millis(MINUTE - 1)
        );
        assert_eq!(until_next(at(2 * MINUTE - 1)), Duration::from_millis(1));
    }
}
