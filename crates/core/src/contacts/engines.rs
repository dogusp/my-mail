//! An engine for the contacts of each account, begun and ended with the account.
//!
//! Each account has a task of its own here ([`Keeper`]) that makes the client, runs the engine, and passes on what the hub says. It begins
//! anew when the account signed in again, got other servers, or allowed something it had not; the engine before has ended by then, so there
//! are never two. Its client is lent to a search in the directory meanwhile ([`Engines::client`]), so an account has one and its limits hold for
//! both.
//!
//! **Nothing is asked for at a provider that my-mail may not read contacts at** ([`NoContacts::NotAllowed`]): the user allows it first.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use my_mail_model::AccountId;
use my_mail_store::Store;
use my_mail_sync::{
    Backoff, CalendarConfig, Clock, Connectivity, ContactEngine, ContactNotice, ContactParts,
};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::clients::{Client, ContactClients, NoContacts};
use crate::accounts::tokens::Mailboxes;
use crate::calendar::places::{Places, Working};
use crate::mail::{At, Mailbox};

/// What the engines tell the hub, with the account it is about.
#[derive(Debug)]
pub(super) enum Heard {
    /// An engine did or found something.
    Notice(ContactNotice),
    /// An engine runs now: what kept it from running is over.
    Runs,
    /// There is none, for this reason.
    Away(NoContacts),
}

/// What the task of an account is told.
#[derive(Debug, Clone)]
enum Tell<M> {
    /// This signs in for the account from now on.
    Mailbox(M),
    Look(bool),
    Show(bool),
    /// Everything anew, the client too: the account may allow more than before.
    Anew,
    Refresh,
    Changed,
    Woke,
}

type Tells<M> = mpsc::UnboundedSender<Tell<M>>;

/// The clients of the accounts whose engines run.
struct Running<M>(Mutex<BTreeMap<AccountId, Client<M>>>);

impl<M> Running<M> {
    fn all(&self) -> MutexGuard<'_, BTreeMap<AccountId, Client<M>>> {
        // Every change is one call; the map is whole either way.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What every engine works with.
pub(super) struct Common<M> {
    pub(super) clients: ContactClients<M>,
    pub(super) places: Places,
    pub(super) store: Store,
    pub(super) network: watch::Receiver<Connectivity>,
    pub(super) config: CalendarConfig,
    pub(super) clock: Clock,
}

impl<M: Clone> Clone for Common<M> {
    fn clone(&self) -> Self {
        Self {
            clients: self.clients.clone(),
            places: self.places.clone(),
            store: self.store.clone(),
            network: self.network.clone(),
            config: self.config,
            clock: Arc::clone(&self.clock),
        }
    }
}

struct Slot<M> {
    mailbox: M,
    tells: Tells<M>,
    task: JoinHandle<()>,
}

/// The engines of all accounts.
pub(super) struct Engines<M> {
    common: Common<M>,
    running: Arc<Running<M>>,
    slots: BTreeMap<AccountId, Slot<M>>,
    /// The tasks of accounts that left, until they are over.
    leaving: Vec<(AccountId, JoinHandle<()>)>,
    heard: mpsc::UnboundedSender<(AccountId, Heard)>,
    is_open: bool,
}

impl<M: Mailbox> Engines<M> {
    /// None yet. What they tell comes out of the receiver.
    pub(super) fn new(common: Common<M>) -> (Self, mpsc::UnboundedReceiver<(AccountId, Heard)>) {
        let (heard, receiver) = mpsc::unbounded_channel();
        let engines = Self {
            common,
            running: Arc::new(Running(Mutex::default())),
            slots: BTreeMap::new(),
            leaving: Vec::new(),
            heard,
            is_open: false,
        };
        (engines, receiver)
    }

    /// These are the accounts now, with what signs in for them.
    pub(super) fn follow(&mut self, accounts: &Mailboxes<M>) {
        let is_there = |id: &AccountId| accounts.iter().any(|(there, _)| there == id);
        let left: Vec<AccountId> = self
            .slots
            .keys()
            .copied()
            .filter(|id| !is_there(id))
            .collect();
        self.leaving.retain(|(_, task)| !task.is_finished());
        for id in left {
            if let Some(slot) = self.slots.remove(&id) {
                // Without anybody to tell it anything it ends.
                self.leaving.push((id, slot.task));
            }
        }
        for (id, mailbox) in accounts {
            if let Some(slot) = self.slots.get_mut(id) {
                if !slot.mailbox.is_same(mailbox) {
                    slot.mailbox = mailbox.clone();
                    let _ = slot.tells.send(Tell::Mailbox(mailbox.clone()));
                }
                continue;
            }
            // One that comes back at once waits for the end of its engine from before.
            let before = self.leaving.iter().position(|(there, _)| there == id);
            let before = before.map(|place| self.leaving.swap_remove(place).1);
            let (tells, told) = mpsc::unbounded_channel();
            let keeper = Keeper {
                account: *id,
                mailbox: mailbox.clone(),
                common: self.common.clone(),
                running: Arc::clone(&self.running),
                told,
                heard: self.heard.clone(),
                is_open: self.is_open,
                failures: 0,
            };
            let task = tokio::spawn(async move {
                if let Some(before) = before {
                    let _ = before.await;
                }
                keeper.keep().await;
            });
            let slot = Slot {
                mailbox: mailbox.clone(),
                tells,
                task,
            };
            self.slots.insert(*id, slot);
        }
    }

    fn tell_all(&self, tell: &Tell<M>) {
        for slot in self.slots.values() {
            // One whose task is over has no store any more.
            let _ = slot.tells.send(tell.clone());
        }
    }

    fn tell(&self, account: AccountId, tell: Tell<M>) {
        if let Some(slot) = self.slots.get(&account) {
            let _ = slot.tells.send(tell);
        }
    }

    /// The contacts are on the screen, or are not.
    pub(super) fn look(&mut self, is_open: bool) {
        if self.is_open != is_open {
            self.is_open = is_open;
            self.tell_all(&Tell::Look(is_open));
        }
    }

    /// The window came to the front: what is on the screen is looked at once more.
    pub(super) fn look_again(&self) {
        if self.is_open {
            self.tell_all(&Tell::Look(true));
        }
    }

    /// Everything is read again, also at accounts where there was something in the way.
    pub(super) fn refresh(&self) {
        self.tell_all(&Tell::Refresh);
    }

    /// The account may allow more than it did: its client is made anew.
    pub(super) fn anew(&self, account: AccountId) {
        self.tell(account, Tell::Anew);
    }

    /// The account's contacts are shown from now on, or are not.
    pub(super) fn show(&self, account: AccountId, is_shown: bool) {
        self.tell(account, Tell::Show(is_shown));
    }

    /// Something of these accounts waits to be sent.
    pub(super) fn changed(&self, accounts: impl IntoIterator<Item = AccountId>) {
        for account in accounts {
            self.tell(account, Tell::Changed);
        }
    }

    /// The computer woke, or its clock was set.
    pub(super) fn woke(&self) {
        self.tell_all(&Tell::Woke);
    }

    /// The contacts of an account whose engine runs.
    pub(super) fn client(&self, account: AccountId) -> Option<Client<M>> {
        self.running.all().get(&account).cloned()
    }

    /// Ends all of them, and waits until none touches the store any more.
    pub(super) async fn stop(self) {
        let Self { slots, leaving, .. } = self;
        let tasks: Vec<JoinHandle<()>> = slots.into_values().map(|slot| slot.task).collect();
        for task in tasks
            .into_iter()
            .chain(leaving.into_iter().map(|(_, task)| task))
        {
            if task.await.is_err() {
                tracing::error!("the contacts of an account had failed");
            }
        }
    }
}

/// How it goes on after an engine, or after there was none.
enum Next {
    /// From the start, with what is known now.
    Anew,
    /// The account left, or the hub is over.
    End,
}

/// The engine of one account.
struct Keeper<M: Mailbox> {
    account: AccountId,
    mailbox: M,
    common: Common<M>,
    running: Arc<Running<M>>,
    told: mpsc::UnboundedReceiver<Tell<M>>,
    heard: mpsc::UnboundedSender<(AccountId, Heard)>,
    is_open: bool,
    failures: u32,
}

impl<M: Mailbox> Keeper<M> {
    async fn keep(mut self) {
        loop {
            let places = self.common.places.clone();
            let working = places.work(self.account);
            let next = tokio::select! {
                working = working => self.turn(working).await,
                // Whoever has the place may be waiting for the account's work to end.
                tell = self.told.recv() => self.without(tell).unwrap_or(Next::Anew),
            };
            if matches!(next, Next::End) {
                return;
            }
        }
    }

    fn hear(&self, heard: Heard) {
        // The hub may be over; then nobody needs to hear it.
        let _ = self.heard.send((self.account, heard));
    }

    /// Tells what an engine that signed in with `mailbox` said, as the calendars' do.
    ///
    /// **An answer counts only for the sign-in it was asked with.** One to a request of before a new sign-in can come after it, and says
    /// nothing about the new one.
    fn hear_of(&self, mailbox: &M, notice: ContactNotice) {
        // One sign-in is for mail and contacts at Microsoft and Google alone. Everywhere else it is the contacts' own password, and the mail
        // goes on.
        if let ContactNotice::SignInAgain { claims } = &notice
            && matches!(mailbox.at(), At::Microsoft | At::Gmail(..))
        {
            mailbox.refused(claims.clone());
        }
        self.hear(Heard::Notice(notice));
    }

    /// Takes in what it is told while no engine runs. `None`: nothing of it says that one could run now.
    fn without(&mut self, tell: Option<Tell<M>>) -> Option<Next> {
        match tell {
            None => return Some(Next::End),
            Some(Tell::Mailbox(mailbox)) => {
                self.mailbox = mailbox;
                self.failures = 0;
                return Some(Next::Anew);
            }
            Some(Tell::Refresh | Tell::Anew) => {
                self.failures = 0;
                return Some(Next::Anew);
            }
            Some(Tell::Look(is_open)) => self.is_open = is_open,
            // Whoever begins looks at everything, and reads what is shown from the store.
            Some(Tell::Changed | Tell::Show(_) | Tell::Woke) => {}
        }
        None
    }

    /// Makes the client and runs the engine, or waits until that may be possible.
    async fn turn(&mut self, mut working: Working) -> Next {
        let (clients, mailbox) = (self.common.clients.clone(), self.mailbox.clone());
        let account = self.account;
        let made = async move {
            let client = clients.make(account, &mailbox).await?;
            let known = clients.store.contact_accounts().await?;
            let is_shown = known.get(&account).is_none_or(|known| known.is_shown);
            Ok::<_, NoContacts>((client, is_shown))
        };
        tokio::pin!(made);
        let made = loop {
            tokio::select! {
                made = &mut made => break made,
                () = working.is_unwanted() => return Next::Anew,
                tell = self.told.recv() => {
                    // What is shown is read just now, so it could be missed.
                    let is_shown = matches!(tell, Some(Tell::Show(_)));
                    match self.without(tell) {
                        Some(next) => return next,
                        None if is_shown => return Next::Anew,
                        None => {}
                    }
                }
            }
        };
        match made {
            Ok((client, is_shown)) => self.run(client, is_shown, working).await,
            Err(reason) => self.wait(reason, working).await,
        }
    }

    async fn run(&mut self, client: Client<M>, is_shown: bool, mut working: Working) -> Next {
        self.failures = 0;
        self.hear(Heard::Runs);
        let (notices, mut told) = mpsc::unbounded_channel();
        let engine = ContactEngine::start(ContactParts {
            account: self.account,
            contacts: client.clone(),
            store: self.common.store.clone(),
            network: self.common.network.clone(),
            notices,
            is_open: self.is_open,
            is_shown,
            config: self.common.config,
            clock: Arc::clone(&self.common.clock),
        });
        self.running.all().insert(self.account, client);
        // What was told since the client was made is told the engine now.
        let (next, before) = loop {
            tokio::select! {
                () = working.is_unwanted() => break (Next::Anew, None),
                Some((_, notice)) = told.recv() => self.hear_of(&self.mailbox, notice),
                tell = self.told.recv() => match tell {
                    None => break (Next::End, None),
                    Some(Tell::Mailbox(mailbox)) => {
                        let before = std::mem::replace(&mut self.mailbox, mailbox);
                        break (Next::Anew, Some(before));
                    }
                    Some(Tell::Anew) => break (Next::Anew, None),
                    Some(Tell::Look(is_open)) => {
                        self.is_open = is_open;
                        engine.look(is_open);
                    }
                    Some(Tell::Show(is_shown)) => engine.show(is_shown),
                    Some(Tell::Refresh) => engine.refresh(),
                    Some(Tell::Changed) => engine.changed(),
                    Some(Tell::Woke) => engine.woke(),
                }
            }
        };
        self.running.all().remove(&self.account);
        engine.stop().await;
        // What it did last is told as well.
        let asked_with = before.as_ref().unwrap_or(&self.mailbox);
        while let Ok((_, notice)) = told.try_recv() {
            self.hear_of(asked_with, notice);
        }
        // Whoever changes the account waits until nobody has these.
        drop((before, working));
        next
    }

    /// There is no engine. Some reasons go by themselves, and nobody says when.
    async fn wait(&mut self, reason: NoContacts, mut working: Working) -> Next {
        tracing::debug!(account = %self.account, %reason, "nobody can look into the contacts");
        let goes_by_itself = matches!(reason, NoContacts::KeyringLocked | NoContacts::Other(_));
        self.hear(Heard::Away(reason));
        self.failures = self.failures.saturating_add(1);
        let Backoff { first, longest } = self.common.config.backoff;
        let doubled = first.saturating_mul(2_u32.saturating_pow(self.failures - 1));
        let again = Instant::now() + doubled.min(longest);
        loop {
            tokio::select! {
                () = working.is_unwanted() => return Next::Anew,
                () = tokio::time::sleep_until(again), if goes_by_itself => return Next::Anew,
                tell = self.told.recv() => {
                    if let Some(next) = self.without(tell) {
                        return next;
                    }
                }
            }
        }
    }
}
