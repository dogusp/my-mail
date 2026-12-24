//! How much a helper may use, take and give.

use std::time::Duration;

/// What a helper may use and how much may go through the channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// All memory of the process, its program included, in bytes. What asks for more gets none, which ends most
    /// programs. On macOS my-mail also ends one that uses more all the same, as far as it can see that: code that has
    /// taken a helper over can hide memory there (`sys/macos/mod.rs`). Below about 64 MiB no helper can work.
    pub memory: u64,
    /// The time from starting to being ready.
    pub start: Duration,
    /// The time for one job. Only what [`Job::next`](crate::Job::next) waits counts, not what the caller does
    /// between two calls.
    pub job: Duration,
    /// The processor time of the helper for its whole life, however many jobs it does, in whole seconds (at least
    /// one). The kernel ends it then ([`Error::ComputedTooLong`](crate::Error::ComputedTooLong)). `job` is what ends a job that takes
    /// too long; this holds even when nobody waits any more.
    pub processor: Duration,
    /// The size of one request and of one answer, in bytes. At most 64 MiB, whatever is said here.
    pub message: u32,
    /// All answers of one job together, in bytes, each counted with five more.
    pub answers: u64,
    /// All content given to the helper in one job, in bytes.
    pub content_in: u64,
    /// All content taken from the helper in one job, in bytes.
    pub content_out: u64,
}

impl Limits {
    /// What no request and no answer may exceed.
    pub(crate) const MESSAGE: u32 = 64 * 1024 * 1024;

    /// Raises the processor time for a helper that has to go through so many bytes, a mailbox file for example, by
    /// a second for every megabyte. That is far more than a slow computer takes.
    ///
    /// The time for one job stays as it is: such work is divided into jobs, or `job` is chosen for all of it.
    #[must_use]
    pub fn for_work(mut self, bytes: u64) -> Self {
        let more = Duration::from_secs(bytes.div_ceil(1024 * 1024));
        self.processor = self.processor.saturating_add(more);
        self
    }

    /// The processor time in the seconds the kernel counts in.
    pub(crate) fn processor(&self) -> u32 {
        let more = u64::from(self.processor.subsec_nanos() > 0);
        let seconds = self.processor.as_secs().saturating_add(more).max(1);
        u32::try_from(seconds).unwrap_or(u32::MAX)
    }

    /// The size of a message, within what is possible.
    pub(crate) fn message(&self) -> u32 {
        self.message.min(Self::MESSAGE)
    }
}

impl Default for Limits {
    /// For one mail message: 1 GiB of memory, a minute, five minutes of processor time for all jobs, 1 MiB for a request or an answer, 16 MiB of answers and
    /// 512 MiB of content each way.
    fn default() -> Self {
        Self {
            memory: 1024 * 1024 * 1024,
            start: Duration::from_secs(10),
            job: Duration::from_secs(60),
            processor: Duration::from_mins(5),
            message: 1024 * 1024,
            answers: 16 * 1024 * 1024,
            content_in: 512 * 1024 * 1024,
            content_out: 512 * 1024 * 1024,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn more_work_gets_more_time() {
        let limits = Limits::default();
        let huge = limits.for_work(50 << 30);
        assert_eq!(huge.processor, Duration::from_secs(300 + 50 * 1024));
        assert_eq!(limits.for_work(1).processor, Duration::from_secs(301));
        assert_eq!(limits.for_work(0), limits);
        assert_eq!(huge.job, limits.job);
        // What the kernel counts in is large enough for a mailbox of thousands of terabytes.
        assert_eq!(limits.for_work(u64::MAX).processor(), u32::MAX);
    }

    #[test]
    fn processor_time_is_rounded_up_and_never_nothing() {
        for (time, seconds) in [
            (Duration::ZERO, 1),
            (Duration::from_millis(1), 1),
            (Duration::from_secs(1), 1),
            (Duration::from_millis(1001), 2),
            (Duration::MAX, u32::MAX),
        ] {
            let limits = Limits {
                processor: time,
                ..Limits::default()
            };
            assert_eq!(limits.processor(), seconds, "{time:?}");
        }
    }
}
