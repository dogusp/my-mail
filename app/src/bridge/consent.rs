//! A yes counts only for a question that was read. One that has just come may be under a press that was meant for the one before: the second
//! of a double click, or a key that is held. So a question has to stand on the screen for a moment before it takes an answer.

use std::time::{Duration, Instant};

use super::system_facts::ffi::double_click_interval;

/// The least there is, however short the system's double click is: longer than it takes until a key that is held begins to repeat
/// (0.66 s on X11), and what browsers wait before a question about safety takes an answer.
const LEAST: Duration = Duration::from_secs(1);

/// Since when a question stands on the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Standing(Instant);

impl Standing {
    /// It has come now.
    pub(crate) fn begin() -> Self {
        Self(Instant::now())
    }

    /// Whether this press answers it. One that comes too soon begins the wait again, so that a key that repeats never gets through.
    pub(crate) fn takes(&mut self, press: Press) -> bool {
        let is_read = press.at.saturating_duration_since(self.0) > press.least;
        if !is_read {
            tracing::debug!("a press that came with the question answers nothing");
            self.0 = press.at.max(self.0);
        }
        is_read
    }
}

/// When a button was pressed, and how long what it answers has to have stood there.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Press {
    at: Instant,
    least: Duration,
}

impl Press {
    /// Now, with the system's double click. On Qt's thread.
    pub(crate) fn now() -> Self {
        Self {
            at: Instant::now(),
            least: least(double_click_interval()),
        }
    }
}

fn least(double_click: i32) -> Duration {
    Duration::from_millis(u64::try_from(double_click).unwrap_or(0)).max(LEAST)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    impl Press {
        /// By somebody who has read the question.
        pub(crate) fn after_reading() -> Self {
            Self {
                at: Instant::now() + 2 * LEAST,
                least: LEAST,
            }
        }

        /// Right after the one before.
        pub(crate) fn at_once() -> Self {
            Self {
                at: Instant::now(),
                least: Duration::from_hours(1),
            }
        }
    }

    #[test]
    fn a_question_takes_an_answer_after_a_moment() {
        let start = Instant::now();
        let press = |millis| Press {
            at: start + Duration::from_millis(millis),
            least: LEAST,
        };
        let mut standing = Standing(start);
        assert!(standing.takes(press(1001)));
        assert!(!standing.takes(press(0)));
        // A press just at the end of the double click is still one.
        assert!(!standing.takes(press(1000)));
        assert!(!standing.takes(press(1900)), "the wait began again");
        assert!(standing.takes(press(2901)));
    }

    #[test]
    fn a_key_that_repeats_never_answers() {
        let start = Instant::now();
        let mut standing = Standing(start);
        for repeat in 0..200 {
            let at = start + Duration::from_millis(660 + 33 * repeat);
            assert!(!standing.takes(Press { at, least: LEAST }));
        }
    }

    #[test]
    fn a_press_from_before_the_question_is_too_soon() {
        let before = Press {
            at: Instant::now(),
            least: Duration::ZERO,
        };
        let mut standing = Standing(before.at + LEAST);
        assert!(!standing.takes(before));
        assert_eq!(standing, Standing(before.at + LEAST));
    }

    #[test]
    fn a_slow_double_click_of_the_system_counts() {
        assert_eq!(least(-1), LEAST);
        assert_eq!(least(200), LEAST);
        assert_eq!(least(2900), Duration::from_millis(2900));
    }
}
