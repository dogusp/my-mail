//! The storage hub: one task that follows the setting, keeps the disk tidy and answers the page.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use my_mail_model::AccountId;
use my_mail_store::{Store, StoreError};
use tokio::sync::{Notify, mpsc};
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::Instant;

use super::worker::Worker;
use super::{Input, NEARLY_FULL, Parts, StorageCommand, StorageEvent, directory};
use crate::mail::Mailbox;
use crate::{Event, KeepOffline};

/// How often what is too old is removed.
const TIDY_EVERY: Duration = Duration::from_hours(6);

pub(super) struct Hub<M> {
    parts: Parts<M>,
    /// For how long mail is kept, as it was acted on last.
    keep: KeepOffline,
    tasks: JoinSet<()>,
    workers: BTreeMap<AccountId, (M, AbortHandle)>,
    news: Arc<Notify>,
    fetched: mpsc::UnboundedSender<()>,
    fetches: mpsc::UnboundedReceiver<()>,
    /// The page is open.
    page: bool,
    /// What the page was told last.
    told: Option<StorageEvent>,
    tell_at: Option<Instant>,
    tidy_at: Instant,
}

impl<M: Mailbox> Hub<M> {
    pub(super) fn new(parts: Parts<M>) -> Self {
        let (fetched, receiver) = mpsc::unbounded_channel();
        let keep = parts.settings.borrow().keep_offline;
        Self {
            parts,
            keep,
            tasks: JoinSet::new(),
            workers: BTreeMap::new(),
            news: Arc::default(),
            fetched,
            fetches: receiver,
            page: false,
            told: None,
            tell_at: None,
            tidy_at: Instant::now(),
        }
    }

    /// Runs until it is told to shut down, or nobody can tell it anything any more.
    pub(super) async fn run(mut self, mut inputs: mpsc::UnboundedReceiver<Input>) {
        let first = Instant::now() + self.parts.pace.first;
        let mut started = false;
        loop {
            let tell_at = self.tell_at;
            tokio::select! {
                biased;
                input = inputs.recv() => match input {
                    Some(Input::Command(command)) => self.command(command).await,
                    Some(Input::Changed) => {
                        self.news.notify_waiters();
                        self.tell_soon();
                    }
                    Some(Input::Shutdown(reply)) => {
                        self.tasks.shutdown().await;
                        let _ = reply.send(());
                        return;
                    }
                    None => return,
                },
                Ok(()) = self.parts.settings.changed() => self.setting_changed().await,
                Ok(()) = self.parts.mailboxes.changed() => if started { self.staff() },
                Some(()) = self.fetches.recv() => self.tell_soon(),
                Some(done) = self.tasks.join_next(), if !self.tasks.is_empty() => {
                    if let Err(error) = done && error.is_panic() {
                        tracing::error!("a task of the storage hub failed");
                    }
                }
                () = tokio::time::sleep_until(first), if !started => {
                    started = true;
                    self.staff();
                }
                () = tokio::time::sleep_until(tell_at.unwrap_or(first)), if tell_at.is_some() => {
                    self.tell_at = None;
                    self.tell().await;
                }
                () = tokio::time::sleep_until(self.tidy_at) => {
                    self.tidy_at = Instant::now() + TIDY_EVERY;
                    let (store, months) = (self.parts.store.clone(), self.keep.months());
                    self.tasks.spawn(async move { tidy(&store, months, false).await });
                }
            }
        }
    }

    fn emit(&self, event: StorageEvent) {
        self.parts.events.emit(Event::Storage(event));
    }

    /// Gives every account its worker.
    fn staff(&mut self) {
        let mailboxes = self.parts.mailboxes.borrow_and_update().clone();
        self.workers.retain(|account, (mailbox, work)| {
            let same = |(id, now): &(AccountId, M)| id == account && now.is_same(mailbox);
            let stays = mailboxes.iter().any(same);
            if !stays {
                work.abort();
            }
            stays
        });
        for (account, mailbox) in mailboxes {
            if self.workers.contains_key(&account) {
                continue;
            }
            let worker = Worker {
                store: self.parts.store.clone(),
                clients: self.parts.clients.clone(),
                account,
                mailbox: mailbox.clone(),
                months: self.keep.months(),
                network: self.parts.network.clone(),
                metered: self.parts.metered.clone(),
                waited_for: self.parts.waited_for.clone(),
                locks: self.parts.locks.clone(),
                calendars: self.parts.calendars.clone(),
                directory: directory(&self.parts.store),
                free_space: self.parts.free_space,
                pace: self.parts.pace,
                news: Arc::clone(&self.news),
                fetched: self.fetched.clone(),
            };
            let work = self.tasks.spawn(worker.run());
            self.workers.insert(account, (mailbox, work));
        }
    }

    /// Stops the workers; true when there were any.
    fn dismiss(&mut self) -> bool {
        let workers = std::mem::take(&mut self.workers);
        for (_, work) in workers.values() {
            work.abort();
        }
        !workers.is_empty()
    }

    async fn setting_changed(&mut self) {
        let keep = self.parts.settings.borrow_and_update().keep_offline;
        let before = std::mem::replace(&mut self.keep, keep);
        if before == keep {
            return;
        }
        let working = self.dismiss();
        // The user chose how long: what "Free up space" took is wanted again.
        if let Err(error) = self.parts.store.fetch_ahead_again().await {
            tracing::warn!(%error, "how long mail is kept could not be noted");
        }
        let forever = u32::MAX;
        if keep.months().unwrap_or(forever) < before.months().unwrap_or(forever) {
            tidy(&self.parts.store, keep.months(), true).await;
        }
        if working {
            self.staff();
        }
        self.tell_soon();
    }

    async fn command(&mut self, command: StorageCommand) {
        match command {
            StorageCommand::Query => {
                self.page = true;
                self.told = None;
                self.tell().await;
            }
            StorageCommand::Close => {
                self.page = false;
                self.tell_at = None;
            }
            StorageCommand::FreeUp => {
                // Nothing is fetched meanwhile that would go again at once.
                let working = self.dismiss();
                match self.parts.store.free_up().await {
                    Ok(bytes) => self.emit(StorageEvent::Freed { bytes }),
                    Err(error) => {
                        tracing::warn!(%error, "the kept texts and files could not be removed");
                        self.emit(StorageEvent::FreeUpFailed);
                    }
                }
                if working {
                    self.staff();
                }
                self.tell().await;
            }
        }
    }

    fn tell_soon(&mut self) {
        if self.page && self.tell_at.is_none() {
            self.tell_at = Some(Instant::now() + self.parts.pace.tell);
        }
    }

    /// Tells the page the room that is taken, if it is another.
    async fn tell(&mut self) {
        if !self.page {
            return;
        }
        let store = &self.parts.store;
        let known = async {
            let accounts = store.space().await?;
            Ok::<_, StoreError>((accounts, store.freed_within(self.keep.months()).await?))
        };
        let (accounts, freed) = match known.await {
            Ok(known) => known,
            Err(error) => {
                tracing::warn!(%error, "the room mail takes could not be read");
                return;
            }
        };
        let free = (self.parts.free_space)(&directory(&self.parts.store));
        let space = StorageEvent::Space {
            accounts,
            free,
            nearly_full: free.is_some_and(|free| free < NEARLY_FULL),
            freed,
        };
        if self.told.as_ref() != Some(&space) {
            self.told = Some(space.clone());
            self.emit(space);
        }
    }
}

async fn tidy(store: &Store, months: Option<u32>, at_once: bool) {
    match store.tidy_bodies(months, at_once).await {
        Ok(()) | Err(StoreError::Closed) => {}
        Err(error) => tracing::warn!(%error, "kept texts and files could not be tidied up"),
    }
}
