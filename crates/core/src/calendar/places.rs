//! Where the calendars of each account are, for those who change it and those who work there.
//!
//! An engine writes what one server said. If the account got another server meanwhile, that would be written among the calendars of
//! the new one. So whoever changes the server waits until nobody works with the old one ([`Places::change`]), and nobody begins
//! before the change is over ([`Places::work`]).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use my_mail_model::AccountId;
use tokio::sync::{OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock, watch};

/// The places. Cheap to clone; every clone is the same.
#[derive(Debug, Clone, Default)]
pub(crate) struct Places(Arc<Mutex<BTreeMap<AccountId, Place>>>);

#[derive(Debug, Clone, Default)]
struct Place {
    /// So many wait to change it. Whoever works stops then.
    waiting: watch::Sender<usize>,
    lock: Arc<RwLock<()>>,
}

/// Work with an account's calendars. While it is kept, they stay where they are.
#[derive(Debug)]
pub(crate) struct Working {
    waiting: watch::Receiver<usize>,
    _lock: OwnedRwLockReadGuard<()>,
}

impl Working {
    /// Ends when somebody waits to change where the calendars are: the work is to be ended then, and this dropped.
    pub(crate) async fn is_unwanted(&mut self) {
        if self.waiting.wait_for(|waiting| *waiting > 0).await.is_err() {
            // The account's place is there as long as my-mail runs.
            std::future::pending::<()>().await;
        }
    }
}

/// The calendars of an account are being put somewhere else. Nobody works with them until this is dropped.
#[derive(Debug)]
pub(crate) struct Changing {
    _lock: OwnedRwLockWriteGuard<()>,
}

/// Somebody waits, also when they give up.
struct Waiting<'a>(&'a watch::Sender<usize>);

impl<'a> Waiting<'a> {
    fn new(waiting: &'a watch::Sender<usize>) -> Self {
        waiting.send_modify(|waiting| *waiting += 1);
        Self(waiting)
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.send_modify(|waiting| *waiting -= 1);
    }
}

impl Places {
    fn of(&self, account: AccountId) -> Place {
        // Every change is one call; the map is whole either way.
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.entry(account).or_default().clone()
    }

    /// Waits until nobody works with the calendars of `account`; `None` when somebody still does after `within`.
    pub(crate) async fn change(&self, account: AccountId, within: Duration) -> Option<Changing> {
        let place = self.of(account);
        let _waiting = Waiting::new(&place.waiting);
        let lock = tokio::time::timeout(within, place.lock.write_owned()).await;
        lock.ok().map(|lock| Changing { _lock: lock })
    }

    /// Begins to work with the calendars of `account`, once nobody changes where they are.
    pub(crate) async fn work(&self, account: AccountId) -> Working {
        let place = self.of(account);
        Working {
            waiting: place.waiting.subscribe(),
            _lock: place.lock.read_owned().await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOON: Duration = Duration::from_millis(50);
    const PATIENCE: Duration = Duration::from_secs(20);

    #[tokio::test]
    async fn nobody_works_while_the_calendars_move() {
        let places = Places::default();
        let account = AccountId::random();
        let mut working = places.work(account).await;
        assert!(
            tokio::time::timeout(SOON, working.is_unwanted())
                .await
                .is_err()
        );
        // Another account has nothing to do with it.
        assert!(places.change(AccountId::random(), SOON).await.is_some());

        let others = places.clone();
        let changing = tokio::spawn(async move { others.change(account, PATIENCE).await });
        tokio::time::timeout(PATIENCE, working.is_unwanted())
            .await
            .unwrap();
        assert!(!changing.is_finished());
        drop(working);
        let changing = changing.await.unwrap().unwrap();
        assert!(
            tokio::time::timeout(SOON, places.work(account))
                .await
                .is_err()
        );
        drop(changing);
        let mut working = places.work(account).await;
        // What is over keeps nobody from working.
        assert!(
            tokio::time::timeout(SOON, working.is_unwanted())
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn work_that_does_not_end_stops_the_change_and_not_the_work_after_it() {
        let places = Places::default();
        let account = AccountId::random();
        let mut working = places.work(account).await;
        assert!(places.change(account, SOON).await.is_none());
        // Nobody waits any more.
        assert!(
            tokio::time::timeout(SOON, working.is_unwanted())
                .await
                .is_err()
        );
    }
}
