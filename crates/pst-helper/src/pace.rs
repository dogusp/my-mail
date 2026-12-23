//! How long the program may take for a question.
//!
//! A minute is long for one message, but not for one of 4 GB, and a damaged file is searched from its beginning to its
//! end once, whenever the first damaged place is met: 50 GB take most of an hour on a slow disk. So there is a
//! minute for each question, more for every byte that comes out, and once for each process the time to go through
//! the file.

use std::time::Duration;

/// What any disk reads in a second.
const SLOWEST: u64 = 10 * 1024 * 1024;
/// How often a process may go through the file in the time that is set aside: once for the folders and once for the
/// first damaged message.
const TIMES: u32 = 2;

fn reading(bytes: u64) -> Duration {
    Duration::from_millis(bytes / (SLOWEST / 1000))
}

/// The time one process still has.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pace {
    question: Duration,
    /// What is set aside for going through the file.
    aside: Duration,
}

impl Pace {
    /// `question` for each question about a file of this size.
    pub(crate) fn new(question: Duration, file: u64) -> Self {
        Self {
            question,
            aside: reading(file).saturating_mul(TIMES),
        }
    }

    /// What no question can take, whatever comes out, if that is `most` bytes at most.
    pub(crate) fn longest(&self, most: u64) -> Duration {
        self.question
            .saturating_add(self.aside)
            .saturating_add(reading(most))
    }

    /// What a question may take altogether that has given so many bytes.
    pub(crate) fn allowed(&self, bytes: u64) -> Duration {
        self.longest(bytes)
    }

    /// Takes the time of a question that is over from what is set aside, as far as it was longer than usual.
    pub(crate) fn spend(&mut self, took: Duration, bytes: u64) {
        let usual = self.question.saturating_add(reading(bytes));
        self.aside = self.aside.saturating_sub(took.saturating_sub(usual));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: Duration = Duration::from_mins(1);
    const GB: u64 = 1 << 30;

    #[test]
    fn a_large_file_can_be_gone_through_twice_and_then_a_minute_is_all() {
        let mut pace = Pace::new(MINUTE, 50 * GB);
        assert_eq!(pace.allowed(0).as_secs(), 60 + 2 * 5120);
        assert_eq!(pace.longest(4 * GB), pace.allowed(4 * GB));
        // Within the usual time nothing is taken.
        pace.spend(MINUTE, 0);
        pace.spend(Duration::from_secs(400), 4 * GB);
        assert_eq!(pace.allowed(0).as_secs(), 60 + 2 * 5120);
        pace.spend(Duration::from_secs(5060), 0);
        assert_eq!(pace.allowed(0).as_secs(), 60 + 5240);
        pace.spend(Duration::from_mins(150), 0);
        assert_eq!(pace.allowed(0), MINUTE);
    }

    #[test]
    fn a_small_file_gets_little_more_than_a_minute() {
        let pace = Pace::new(MINUTE, 300 * 1024);
        assert!(pace.allowed(0) < MINUTE + Duration::from_millis(100));
        // No number is too large.
        assert!(Pace::new(MINUTE, u64::MAX).longest(u64::MAX) > MINUTE);
    }
}
