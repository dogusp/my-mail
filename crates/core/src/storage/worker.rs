//! The quiet worker of one account: it fetches what is not on this computer yet, the newest first, one
//! thing at a time, and only while nothing is in the way: a connection that is there and costs nothing,
//! room on the disk, and nobody waiting for a message.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use my_mail_model::{AccountId, MessageId};
use my_mail_store::{Store, StoreError};
use my_mail_sync::Connectivity;
use tokio::sync::{Notify, mpsc, watch};

use super::{FreeSpace, NEARLY_FULL, Pace};
use crate::mail::Mailbox;
use crate::mail::clients::Clients;
use crate::reading::ahead::{self, Ahead};
use crate::reading::{Calendars, Locks};

/// How many messages are looked up at a time.
const PAGE: usize = 50;

pub(super) struct Worker<M> {
    pub(super) store: Store,
    pub(super) clients: Clients<M>,
    pub(super) account: AccountId,
    pub(super) mailbox: M,
    /// For how many months mail is kept; `None` for good.
    pub(super) months: Option<u32>,
    pub(super) network: watch::Receiver<Connectivity>,
    pub(super) metered: watch::Receiver<bool>,
    pub(super) waited_for: watch::Receiver<bool>,
    pub(super) locks: Locks,
    /// What takes over what a mail says of a meeting as soon as it is here.
    pub(super) calendars: Option<Calendars<M>>,
    pub(super) directory: PathBuf,
    pub(super) free_space: FreeSpace,
    pub(super) pace: Pace,
    /// Rung when there may be something new.
    pub(super) news: Arc<Notify>,
    /// Hears when something was fetched.
    pub(super) fetched: mpsc::UnboundedSender<()>,
}

impl<M: Mailbox> Worker<M> {
    /// Works until it is stopped, or the account has to sign in again (then there is a new worker).
    pub(super) async fn run(mut self) {
        // What cannot be had or kept is not asked for again in this run.
        let mut skipped = HashSet::new();
        loop {
            // News that comes during the round starts another.
            let news = Arc::clone(&self.news);
            let news = news.notified();
            match self.round(&mut skipped).await {
                Ok(true) => news.await,
                Ok(false) | Err(StoreError::Closed) => return,
                Err(error) => {
                    tracing::warn!(%error, "what is to be kept could not be looked up");
                    tokio::time::sleep(self.pace.again).await;
                }
            }
        }
    }

    /// Goes through everything once; false when the account has to sign in again.
    async fn round(&mut self, skipped: &mut HashSet<MessageId>) -> Result<bool, StoreError> {
        let mut before = None;
        loop {
            // Looked up when it can be fetched: there may be newer mail by then.
            self.clear().await;
            let page = self
                .store
                .to_fetch_ahead(self.account, self.months, before, PAGE)
                .await?;
            let Some((at, last)) = page.last() else {
                return Ok(true);
            };
            before = Some((*at, last.message()));
            for (_, what) in page {
                // The text comes first, then the files it names, in the next round.
                while !skipped.contains(&what.message()) {
                    self.clear().await;
                    let Ok(client) = self.clients.mailbox(self.account, &self.mailbox) else {
                        return Ok(false);
                    };
                    let done = ahead::fetch(
                        &self.store,
                        &client,
                        &self.mailbox,
                        self.account,
                        (&self.locks, self.calendars.as_ref()),
                        &what,
                    )
                    .await;
                    match done {
                        Ahead::Done => {
                            let _ = self.fetched.send(());
                            if matches!(what, my_mail_store::ToFetch::Body(_)) {
                                self.news.notify_waiters();
                            }
                            break;
                        }
                        Ahead::Skip => {
                            skipped.insert(what.message());
                            // Should all of them fail, nobody is asked for each at full speed.
                            tokio::time::sleep(self.pace.between * 10).await;
                        }
                        Ahead::Later => tokio::time::sleep(self.pace.again).await,
                        Ahead::Stop => return Ok(false),
                    }
                }
                tokio::time::sleep(self.pace.between).await;
            }
        }
    }

    /// Waits until nothing is in the way.
    async fn clear(&mut self) {
        loop {
            // A sender that is gone went with the core.
            let _ = self
                .network
                .wait_for(|network| *network != Connectivity::Offline)
                .await;
            let _ = self.metered.wait_for(|metered| !metered).await;
            let _ = self.waited_for.wait_for(|waited_for| !waited_for).await;
            if (self.free_space)(&self.directory).is_none_or(|free| free >= NEARLY_FULL) {
                let clear = *self.network.borrow() != Connectivity::Offline
                    && !*self.metered.borrow()
                    && !*self.waited_for.borrow();
                if clear {
                    return;
                }
            } else {
                tokio::time::sleep(self.pace.again).await;
            }
        }
    }
}
