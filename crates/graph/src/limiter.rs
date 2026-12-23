//! One mailbox's share of Microsoft Graph: a few requests at a time, and a pause for all of them
//! while Microsoft says to wait.
//!
//! Outlook limits each app and mailbox to "four concurrent requests" and 10 000 requests in ten
//! minutes (<https://learn.microsoft.com/graph/throttling-limits>, "Outlook service limits").
//! Every request of a [`GraphClient`](crate::GraphClient) and its clones goes through one
//! limiter. A throttled answer pauses the whole mailbox, not only the request that got it:
//! Microsoft keeps counting the requests of a throttled client, so the others must not go on.

use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::{OwnedSemaphorePermit, Semaphore, SemaphorePermit};
use tokio::time::{Duration, Instant};

/// The limiter of one mailbox.
#[derive(Debug)]
pub(crate) struct Limiter {
    slots: Arc<Semaphore>,
    /// How many slots there are.
    limit: usize,
    /// No request starts before this moment.
    paused_until: Mutex<Option<Instant>>,
}

impl Limiter {
    /// At most `concurrent` requests at once (at least one).
    pub(crate) fn new(concurrent: usize) -> Self {
        let limit = concurrent.clamp(1, Semaphore::MAX_PERMITS);
        Self {
            slots: Arc::new(Semaphore::new(limit)),
            limit,
            paused_until: Mutex::new(None),
        }
    }

    /// Waits for the end of a pause and for `weight` free slots (at least one, at most all there
    /// are): a batch is one request that Microsoft Graph runs as several at once. They are held as long as the
    /// returned permit lives: for the request and the reading of its answer, never for a wait
    /// before a retry.
    ///
    /// A pause longer than `longest_wait` is not sat through: the request is not sent, and the
    /// error is how much of the pause is left (Microsoft may ask a mailbox to wait for minutes;
    /// the sync engine schedules the work for later instead of holding a task that long).
    pub(crate) async fn slots(
        &self,
        weight: usize,
        longest_wait: Duration,
    ) -> Result<SemaphorePermit<'_>, Duration> {
        let weight = u32::try_from(weight.clamp(1, self.limit)).unwrap_or(u32::MAX);
        loop {
            self.wait_out_pause(longest_wait).await?;
            let Ok(permit) = self.slots.acquire_many(weight).await else {
                unreachable!("the limiter's semaphore is never closed")
            };
            // A pause may have begun while this request waited for its slot.
            if self.pause_left().is_none() {
                return Ok(permit);
            }
            drop(permit);
        }
    }

    /// One slot that lives on its own, for [`GraphClient::in_hand`](crate::GraphClient::in_hand).
    pub(crate) async fn slot_to_keep(
        &self,
        longest_wait: Duration,
    ) -> Result<OwnedSemaphorePermit, Duration> {
        loop {
            self.wait_out_pause(longest_wait).await?;
            let Ok(permit) = Arc::clone(&self.slots).acquire_owned().await else {
                unreachable!("the limiter's semaphore is never closed")
            };
            if self.pause_left().is_none() {
                return Ok(permit);
            }
            drop(permit);
        }
    }

    /// The turn of a request whose slot is there already: only a pause of the mailbox holds it up.
    pub(crate) async fn within<'a>(
        &self,
        turn: &'a Semaphore,
        longest_wait: Duration,
    ) -> Result<SemaphorePermit<'a>, Duration> {
        loop {
            self.wait_out_pause(longest_wait).await?;
            let Ok(permit) = turn.acquire().await else {
                unreachable!("the semaphore of what is in hand is never closed")
            };
            if self.pause_left().is_none() {
                return Ok(permit);
            }
            drop(permit);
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

    /// How long the current pause still lasts.
    fn pause_left(&self) -> Option<Duration> {
        let paused = *self
            .paused_until
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        paused
            .map(|until| until.saturating_duration_since(Instant::now()))
            .filter(|left| !left.is_zero())
    }

    async fn wait_out_pause(&self, longest_wait: Duration) -> Result<(), Duration> {
        while let Some(left) = self.pause_left() {
            if left > longest_wait {
                return Err(left);
            }
            tokio::time::sleep(left).await;
        }
        Ok(())
    }

    /// How many requests could start now (for the tests).
    #[cfg(test)]
    pub(crate) fn free_slots(&self) -> usize {
        self.slots.available_permits()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// Longer than any pause of these tests.
    const LONG: Duration = Duration::from_secs(3600);

    #[tokio::test(start_paused = true)]
    async fn no_more_than_the_limit_run_at_once() {
        let limiter = Arc::new(Limiter::new(4));
        let running = Arc::new(AtomicUsize::new(0));
        let most = Arc::new(AtomicUsize::new(0));
        let mut tasks = Vec::new();
        for _ in 0..12 {
            let (limiter, running, most) = (limiter.clone(), running.clone(), most.clone());
            tasks.push(tokio::spawn(async move {
                let _slot = limiter.slots(1, LONG).await.unwrap();
                let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                most.fetch_max(now, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(100)).await;
                running.fetch_sub(1, Ordering::SeqCst);
            }));
        }
        let started = Instant::now();
        for task in tasks {
            task.await.unwrap();
        }
        assert_eq!(most.load(Ordering::SeqCst), 4);
        // Twelve requests of 100 ms, four at a time: three rounds.
        assert_eq!(started.elapsed(), Duration::from_millis(300));
        assert_eq!(limiter.free_slots(), 4);
    }

    #[tokio::test(start_paused = true)]
    async fn a_pause_holds_back_every_request() {
        let limiter = Limiter::new(4);
        let started = Instant::now();
        limiter.pause(Duration::from_secs(10));
        // A shorter pause does not shorten it.
        limiter.pause(Duration::from_secs(2));
        drop(limiter.slots(1, LONG).await.unwrap());
        assert_eq!(started.elapsed(), Duration::from_secs(10));
        // Over: the next starts at once.
        drop(limiter.slots(1, LONG).await.unwrap());
        assert_eq!(started.elapsed(), Duration::from_secs(10));
        // A longer pause extends it.
        limiter.pause(Duration::from_secs(1));
        limiter.pause(Duration::from_secs(5));
        drop(limiter.slots(1, LONG).await.unwrap());
        assert_eq!(started.elapsed(), Duration::from_secs(15));
    }

    #[tokio::test(start_paused = true)]
    async fn a_pause_that_begins_while_waiting_for_a_slot_is_obeyed() {
        let limiter = Arc::new(Limiter::new(1));
        let held = limiter.slots(1, LONG).await.unwrap();
        let waiting = {
            let limiter = limiter.clone();
            tokio::spawn(async move {
                let _slot = limiter.slots(1, LONG).await.unwrap();
                Instant::now()
            })
        };
        tokio::task::yield_now().await;
        let started = Instant::now();
        // The request holding the slot is throttled: it pauses the mailbox and lets go.
        limiter.pause(Duration::from_secs(3));
        drop(held);
        let began = waiting.await.unwrap();
        assert_eq!(began - started, Duration::from_secs(3));
    }

    #[tokio::test(start_paused = true)]
    async fn a_pause_longer_than_the_caller_waits_is_reported_not_waited_out() {
        let limiter = Limiter::new(4);
        let started = Instant::now();
        limiter.pause(Duration::from_secs(120));
        let left = limiter.slots(1, Duration::from_secs(60)).await.unwrap_err();
        assert_eq!(left, Duration::from_secs(120));
        assert_eq!(started.elapsed(), Duration::ZERO, "it returned at once");
        assert_eq!(limiter.free_slots(), 4);
        // Once the rest fits, it is waited out.
        tokio::time::sleep(Duration::from_secs(70)).await;
        drop(limiter.slots(1, Duration::from_secs(60)).await.unwrap());
        assert_eq!(started.elapsed(), Duration::from_secs(120));
        // Exactly the ceiling is waited out.
        limiter.pause(Duration::from_secs(60));
        drop(limiter.slots(1, Duration::from_secs(60)).await.unwrap());
        assert_eq!(started.elapsed(), Duration::from_secs(180));
    }

    #[tokio::test(start_paused = true)]
    async fn a_batch_takes_the_slots_of_its_requests() {
        let limiter = Limiter::new(4);
        let batch = limiter.slots(3, LONG).await.unwrap();
        assert_eq!(limiter.free_slots(), 1);
        drop(batch);
        // More than there are is all of them, none is one.
        let all = limiter.slots(20, LONG).await.unwrap();
        assert_eq!(limiter.free_slots(), 0);
        drop(all);
        let one = limiter.slots(0, LONG).await.unwrap();
        assert_eq!(limiter.free_slots(), 3);
        drop(one);
    }

    #[test]
    fn zero_means_one() {
        assert_eq!(Limiter::new(0).free_slots(), 1);
    }
}
