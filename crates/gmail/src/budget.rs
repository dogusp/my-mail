//! One mailbox's share of the Gmail API: a budget of quota units, a few requests at a time, and a
//! pause for all of them while Google says to wait.
//!
//! Google counts "6,000 quota units" a minute for each user of a project, and every method has its
//! price (<https://developers.google.com/workspace/gmail/api/reference/quota>). [`Budget`] never
//! spends more than that in any sixty seconds, so an account with one my-mail never sees the limit.
//! Other computers of the user share the budget without knowing of each other: what Google then
//! answers is obeyed as a pause.
//!
//! What the user does comes before what is fetched in the background ([`Priority`]): a part of the
//! budget is kept free for it.

use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};

use tokio::sync::{Mutex as Queue, Semaphore, SemaphorePermit};
use tokio::time::{Duration, Instant};

/// The time Google counts in.
const WINDOW: Duration = Duration::from_mins(1);
/// Spending is summed up in steps of this length, so that the record stays short.
const STEP: Duration = Duration::from_millis(500);

/// Whom a request is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Priority {
    /// The user waits for it: it may use the whole budget.
    User,
    /// Older mail fetched ahead: it leaves the reserve ([`QuotaBudget::reserve`]) alone.
    Background,
}

/// How many quota units the client may use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct QuotaBudget {
    /// The most units in any sixty seconds.
    pub per_minute: u32,
    /// How many of them only [`Priority::User`] may use.
    pub reserve: u32,
}

impl QuotaBudget {
    /// A budget of `per_minute` units with `reserve` of them for the user.
    #[must_use]
    pub const fn new(per_minute: u32, reserve: u32) -> Self {
        Self {
            per_minute,
            reserve,
        }
    }
}

impl Default for QuotaBudget {
    /// Google's 6,000 units a minute, 1,000 of them for the user: fifty messages in the list, or
    /// sixteen opened, while old mail is being fetched.
    fn default() -> Self {
        Self::new(6_000, 1_000)
    }
}

/// What was spent and when, the oldest first.
#[derive(Debug, Default)]
struct Spent {
    steps: VecDeque<(Instant, u32)>,
    total: u32,
}

/// The budget of one mailbox.
#[derive(Debug)]
pub(crate) struct Budget {
    limits: QuotaBudget,
    spent: Mutex<Spent>,
    /// Those who wait, in the order they came: a large request is not overtaken for ever by small
    /// ones.
    user: Queue<()>,
    background: Queue<()>,
}

impl Budget {
    pub(crate) fn new(limits: QuotaBudget) -> Self {
        let per_minute = limits.per_minute.max(1);
        Self {
            limits: QuotaBudget {
                per_minute,
                reserve: limits.reserve.min(per_minute - 1),
            },
            spent: Mutex::default(),
            user: Queue::new(()),
            background: Queue::new(()),
        }
    }

    /// Takes `units`, waiting until they are free. More than the whole budget counts as the whole.
    ///
    /// # Errors
    ///
    /// How long it would take, when that is beyond `latest`; nothing was taken then.
    pub(crate) async fn spend(
        &self,
        units: u32,
        priority: Priority,
        latest: Option<Instant>,
    ) -> Result<(), Duration> {
        if units == 0 {
            return Ok(());
        }
        let (queue, limit) = match priority {
            Priority::User => (&self.user, self.limits.per_minute),
            Priority::Background => (
                &self.background,
                self.limits.per_minute - self.limits.reserve,
            ),
        };
        let units = units.min(limit);
        let _turn = match latest {
            None => queue.lock().await,
            Some(latest) => tokio::time::timeout_at(latest, queue.lock())
                .await
                .map_err(|_| WINDOW)?,
        };
        loop {
            let wait = match self.take(units, limit) {
                Ok(()) => return Ok(()),
                Err(wait) => wait,
            };
            if latest.is_some_and(|latest| Instant::now() + wait > latest) {
                return Err(wait);
            }
            tokio::time::sleep(wait).await;
        }
    }

    /// Takes `units` now, or says when they will be free if nobody else takes them.
    fn take(&self, units: u32, limit: u32) -> Result<(), Duration> {
        let now = Instant::now();
        let mut spent = self.spent.lock().unwrap_or_else(PoisonError::into_inner);
        while let Some((at, old)) = spent.steps.front().copied()
            && now >= at + STEP + WINDOW
        {
            spent.steps.pop_front();
            spent.total -= old;
        }
        if spent.total + units <= limit {
            spent.total += units;
            match spent.steps.back_mut() {
                Some((at, sum)) if now < *at + STEP => *sum += units,
                _ => spent.steps.push_back((now, units)),
            }
            return Ok(());
        }
        // Enough of the oldest has to be over a minute old.
        let mut left = spent.total + units - limit;
        for (at, old) in &spent.steps {
            if *old >= left {
                return Err((*at + STEP + WINDOW).saturating_duration_since(now));
            }
            left -= old;
        }
        // Not reached: the record adds up to `total`, and `units` is at most `limit`.
        Err(WINDOW)
    }
}

/// How many requests run at once, and the pause of the whole mailbox.
#[derive(Debug)]
pub(crate) struct Limiter {
    slots: Semaphore,
    paused_until: Mutex<Option<Instant>>,
}

impl Limiter {
    pub(crate) fn new(concurrent: usize) -> Self {
        Self {
            slots: Semaphore::new(concurrent.clamp(1, Semaphore::MAX_PERMITS)),
            paused_until: Mutex::new(None),
        }
    }

    /// Waits for the end of a pause and for a free slot, which is held as long as the permit lives.
    ///
    /// # Errors
    ///
    /// How much is left of a pause longer than `longest_wait`: it is not sat through.
    pub(crate) async fn slot(
        &self,
        longest_wait: Duration,
    ) -> Result<SemaphorePermit<'_>, Duration> {
        loop {
            while let Some(left) = self.pause_left() {
                if left > longest_wait {
                    return Err(left);
                }
                tokio::time::sleep(left).await;
            }
            let Ok(permit) = self.slots.acquire().await else {
                unreachable!("the limiter's semaphore is never closed")
            };
            // A pause may have begun while this request waited for its slot.
            if self.pause_left().is_none() {
                return Ok(permit);
            }
        }
    }

    /// Pauses every request of the mailbox for `wait` from now, unless a longer pause is on.
    pub(crate) fn pause(&self, wait: Duration) {
        let until = Instant::now() + wait;
        let mut paused = self
            .paused_until
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if paused.is_none_or(|current| current < until) {
            *paused = Some(until);
        }
    }

    fn pause_left(&self) -> Option<Duration> {
        let paused = *self
            .paused_until
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        paused
            .map(|until| until.saturating_duration_since(Instant::now()))
            .filter(|left| !left.is_zero())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use proptest::prelude::*;

    use super::*;

    const LONG: Duration = Duration::from_hours(1);

    #[tokio::test(start_paused = true)]
    async fn the_budget_is_spent_at_once_and_then_waited_for() {
        let budget = Budget::new(QuotaBudget::new(100, 20));
        let start = Instant::now();
        budget.spend(60, Priority::Background, None).await.unwrap();
        budget.spend(20, Priority::Background, None).await.unwrap();
        assert_eq!(start.elapsed(), Duration::ZERO);
        // The reserve is the user's.
        budget.spend(20, Priority::User, None).await.unwrap();
        assert_eq!(start.elapsed(), Duration::ZERO);
        budget.spend(1, Priority::User, None).await.unwrap();
        assert_eq!(start.elapsed(), WINDOW + STEP);
    }

    #[tokio::test(start_paused = true)]
    async fn a_wait_past_the_latest_moment_is_refused_and_takes_nothing() {
        let budget = Budget::new(QuotaBudget::new(100, 0));
        budget.spend(100, Priority::User, None).await.unwrap();
        let soon = Some(Instant::now() + Duration::from_secs(3));
        assert_eq!(
            budget.spend(10, Priority::User, soon).await,
            Err(WINDOW + STEP)
        );
        tokio::time::advance(WINDOW + STEP).await;
        budget.spend(100, Priority::User, soon).await.unwrap();
        // The queue itself may be too long.
        let budget = Arc::new(budget);
        let first = tokio::spawn({
            let budget = budget.clone();
            async move { budget.spend(100, Priority::User, None).await }
        });
        tokio::task::yield_now().await;
        let soon = Some(Instant::now() + Duration::from_secs(3));
        assert_eq!(budget.spend(1, Priority::User, soon).await, Err(WINDOW));
        first.await.unwrap().unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn odd_budgets_still_work() {
        // More than there is counts as all of it, and a budget of nothing is one unit.
        let budget = Budget::new(QuotaBudget::new(0, 50));
        budget.spend(500, Priority::Background, None).await.unwrap();
        let start = Instant::now();
        budget.spend(500, Priority::User, None).await.unwrap();
        assert_eq!(start.elapsed(), WINDOW + STEP);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        /// In no sixty seconds is more spent than allowed, whoever asks for how much and when.
        #[test]
        fn no_minute_costs_more_than_the_budget(
            asks in prop::collection::vec((1u32..150, any::<bool>(), 0u64..20_000), 1..40),
        ) {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_time()
                .start_paused(true)
                .build()
                .unwrap();
            let times: Vec<(Instant, u32)> = runtime.block_on(async {
                let budget = Arc::new(Budget::new(QuotaBudget::new(300, 100)));
                let tasks: Vec<_> = asks
                    .into_iter()
                    .map(|(units, user, after)| {
                        let budget = Arc::clone(&budget);
                        tokio::spawn(async move {
                            tokio::time::sleep(Duration::from_millis(after)).await;
                            let priority = if user { Priority::User } else { Priority::Background };
                            budget.spend(units, priority, None).await.unwrap();
                            (Instant::now(), units)
                        })
                    })
                    .collect();
                let mut times = Vec::new();
                for task in tasks {
                    times.push(task.await.unwrap());
                }
                times
            });
            for (start, _) in &times {
                let spent: u32 = times
                    .iter()
                    .filter(|(at, _)| at >= start && *at < *start + WINDOW)
                    .map(|(_, units)| units)
                    .sum();
                prop_assert!(spent <= 300, "{spent}");
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn slots_are_limited_and_a_pause_holds_everybody() {
        let limiter = Arc::new(Limiter::new(1));
        let start = Instant::now();
        let held = limiter.slot(LONG).await.unwrap();
        let waiting = tokio::spawn({
            let limiter = limiter.clone();
            async move {
                let _slot = limiter.slot(LONG).await.unwrap();
                Instant::now()
            }
        });
        tokio::task::yield_now().await;
        limiter.pause(Duration::from_secs(5));
        // A shorter pause does not shorten it.
        limiter.pause(Duration::from_secs(1));
        drop(held);
        assert_eq!(waiting.await.unwrap() - start, Duration::from_secs(5));
        limiter.pause(Duration::from_secs(120));
        assert_eq!(
            limiter.slot(Duration::from_secs(60)).await.unwrap_err(),
            Duration::from_secs(120)
        );
    }
}
