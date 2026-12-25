//! An engine for the calendars of each account, begun and ended with the account.
//!
//! Each account has a task of its own here ([`Keeper`]) that makes the client, runs the engine, and passes on what the hub says. It
//! begins anew when the account signed in again, got other servers, or its calendars went to another server; the engine before has
//! ended by then, so there are never two. Whatever signs in for the account is let go of only after that.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use my_mail_model::AccountId;
use my_mail_provider::calendar::{Calendars, Span};
use my_mail_provider::gmail::AnyTokens;
use my_mail_store::Store;
use my_mail_sync::{
    Backoff, CalendarConfig, CalendarEngine, CalendarNotice, CalendarParts, Clock, Connectivity,
    OtherAccounts,
};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::clients::{CalendarClients, Client, NoCalendars};
use super::mails::Mailer;
use super::places::{Places, Working};
use crate::accounts::tokens::Mailboxes;
use crate::mail::{At, Mailbox};

/// What the engines tell the hub, with the account it is about.
#[derive(Debug)]
pub(super) enum Heard {
    /// An engine did or found something.
    Notice(CalendarNotice),
    /// An engine runs now: what kept it from running is over.
    Runs,
    /// There is none, for this reason.
    Away(NoCalendars),
}

/// What the task of an account is told.
#[derive(Debug, Clone)]
enum Tell<M> {
    /// This signs in for the account from now on.
    Mailbox(M),
    Look(Option<Span>),
    Refresh,
    Changed,
    MeetingMail,
    Woke(Option<String>),
}

type Tells<M> = mpsc::UnboundedSender<Tell<M>>;

/// An account whose engine runs. Only the hub keeps an account's task going, so what tells it here is a weak one.
type Neighbour<M> = (Client<M>, mpsc::WeakUnboundedSender<Tell<M>>);

/// The calendars of the accounts whose engines run, for a move from one to another.
struct Running<M>(Mutex<BTreeMap<AccountId, Neighbour<M>>>);

impl<M> Running<M> {
    fn all(&self) -> MutexGuard<'_, BTreeMap<AccountId, Neighbour<M>>> {
        // Every change is one call; the map is whole either way.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<M: Mailbox> OtherAccounts<M, AnyTokens> for Running<M> {
    fn calendars(&self, account: AccountId) -> Option<Calendars<M, AnyTokens>> {
        Some(self.all().get(&account)?.0.clone())
    }

    fn changed(&self, account: AccountId) {
        let tells = self
            .all()
            .get(&account)
            .and_then(|(_, tells)| tells.upgrade());
        if let Some(tells) = tells {
            // One that has just ended looks at everything when it begins again.
            let _ = tells.send(Tell::Changed);
        }
    }
}

/// What every engine works with.
pub(super) struct Common<M> {
    pub(super) clients: CalendarClients<M>,
    pub(super) places: Places,
    pub(super) store: Store,
    pub(super) mailer: Arc<Mailer>,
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
            mailer: Arc::clone(&self.mailer),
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
    zone: String,
    look: Option<Span>,
}

impl<M: Mailbox> Engines<M> {
    /// None yet. What they tell comes out of the receiver.
    pub(super) fn new(
        common: Common<M>,
        zone: String,
    ) -> (Self, mpsc::UnboundedReceiver<(AccountId, Heard)>) {
        let (heard, receiver) = mpsc::unbounded_channel();
        let engines = Self {
            common,
            running: Arc::new(Running(Mutex::default())),
            slots: BTreeMap::new(),
            leaving: Vec::new(),
            heard,
            zone,
            look: None,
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
                own: tells.downgrade(),
                told,
                heard: self.heard.clone(),
                zone: self.zone.clone(),
                look: self.look,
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

    fn tell(&self, tell: &Tell<M>) {
        for slot in self.slots.values() {
            // One whose task is over has no store any more.
            let _ = slot.tells.send(tell.clone());
        }
    }

    /// The part of the calendar that is on the screen.
    pub(super) fn look(&mut self, span: Option<Span>) {
        if self.look != span {
            self.look = span;
            self.tell(&Tell::Look(span));
        }
    }

    /// The window came to the front: what is on the screen is looked at once more.
    pub(super) fn look_again(&self) {
        if self.look.is_some() {
            self.tell(&Tell::Look(self.look));
        }
    }

    /// The calendars themselves are others now, or shown and hidden: every engine looks into the store which ones it has to read.
    pub(super) fn listed_anew(&self) {
        self.tell(&Tell::Look(self.look));
    }

    /// Everything is read again, also at accounts where there was something in the way.
    pub(super) fn refresh(&self) {
        self.tell(&Tell::Refresh);
    }

    /// The same for one account. Where nobody can look into the calendars it is tried again, and [`Heard`] says what came of it.
    pub(super) fn refresh_account(&self, account: AccountId) {
        if let Some(slot) = self.slots.get(&account) {
            let _ = slot.tells.send(Tell::Refresh);
        }
    }

    /// Whether the system says that there is no network.
    pub(super) fn is_offline(&self) -> bool {
        *self.common.network.borrow() == Connectivity::Offline
    }

    /// The calendars of every account that can be asked now.
    pub(super) fn clients(&self) -> Vec<(AccountId, Client<M>)> {
        let running = self.running.all();
        let clients = running.iter();
        clients
            .map(|(id, (client, _))| (*id, client.clone()))
            .collect()
    }

    /// Something was done with the changes of this account in the store.
    pub(super) fn changed(&self, account: AccountId) {
        if let Some(slot) = self.slots.get(&account) {
            // One that has just ended looks at everything when it begins again.
            let _ = slot.tells.send(Tell::Changed);
        }
    }

    /// A mail about a meeting came into this account.
    pub(super) fn meeting_mail(&self, account: AccountId) {
        if let Some(slot) = self.slots.get(&account) {
            let _ = slot.tells.send(Tell::MeetingMail);
        }
    }

    /// The computer woke, its clock was set, or it is in another time zone now.
    pub(super) fn woke(&mut self, zone: &str) {
        let is_other = self.zone != zone;
        if is_other {
            zone.clone_into(&mut self.zone);
        }
        self.tell(&Tell::Woke(is_other.then(|| self.zone.clone())));
    }

    /// The zone they count in.
    pub(super) fn zone(&self) -> &str {
        &self.zone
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
                tracing::error!("the calendars of an account had failed");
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
    /// For the others, to tell it that something came into its calendars.
    own: mpsc::WeakUnboundedSender<Tell<M>>,
    told: mpsc::UnboundedReceiver<Tell<M>>,
    heard: mpsc::UnboundedSender<(AccountId, Heard)>,
    zone: String,
    look: Option<Span>,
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

    /// Tells what an engine that signed in with `mailbox` said.
    ///
    /// **An answer counts only for the sign-in it was asked with.** One to a request of before a new sign-in can come after it, and says
    /// nothing about the new one.
    fn hear_of(&self, mailbox: &M, notice: CalendarNotice) {
        // One sign-in is for mail and calendars at Microsoft and Google alone. Everywhere else it is the calendars' own password, and the
        // mail goes on.
        if let CalendarNotice::SignInAgain { claims } = &notice
            && matches!(mailbox.at(), At::Microsoft | At::Gmail(..))
        {
            mailbox.refused(claims.clone());
        }
        self.hear(Heard::Notice(notice));
    }

    fn hear(&self, heard: Heard) {
        // The hub may be over; then nobody needs to hear it.
        let _ = self.heard.send((self.account, heard));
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
            Some(Tell::Refresh) => {
                self.failures = 0;
                return Some(Next::Anew);
            }
            Some(Tell::Look(look)) => self.look = look,
            Some(Tell::Woke(zone)) => {
                if let Some(zone) = zone {
                    self.zone = zone;
                }
            }
            // Whoever begins looks at everything.
            Some(Tell::Changed | Tell::MeetingMail) => {}
        }
        None
    }

    /// Makes the client and runs the engine, or waits until that may be possible.
    async fn turn(&mut self, mut working: Working) -> Next {
        let (clients, mailbox) = (self.common.clients.clone(), self.mailbox.clone());
        let account = self.account;
        let made = async move { clients.make(account, &mailbox).await };
        tokio::pin!(made);
        let made = loop {
            tokio::select! {
                made = &mut made => break made,
                () = working.is_unwanted() => return Next::Anew,
                tell = self.told.recv() => {
                    if let Some(next) = self.without(tell) {
                        return next;
                    }
                }
            }
        };
        match made {
            Ok(client) => self.run(client, working).await,
            Err(reason) => self.wait(reason, working).await,
        }
    }

    async fn run(&mut self, client: Client<M>, mut working: Working) -> Next {
        self.failures = 0;
        let (notices, mut told) = mpsc::unbounded_channel();
        let engine = CalendarEngine::start(CalendarParts {
            account: self.account,
            calendars: client.clone(),
            others: Arc::<Running<M>>::clone(&self.running),
            mails: Arc::<Mailer>::clone(&self.common.mailer),
            store: self.common.store.clone(),
            network: self.common.network.clone(),
            notices,
            zone: self.zone.clone(),
            look: self.look,
            config: self.common.config,
            clock: Arc::clone(&self.common.clock),
        });
        let entry = (client, self.own.clone());
        self.running.all().insert(self.account, entry);
        // Whoever hears of it can ask at once.
        self.hear(Heard::Runs);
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
                    Some(Tell::Look(look)) => {
                        self.look = look;
                        engine.look(look);
                    }
                    Some(Tell::Refresh) => engine.refresh(),
                    Some(Tell::Changed) => engine.changed(),
                    Some(Tell::MeetingMail) => engine.meeting_mail(),
                    Some(Tell::Woke(zone)) => {
                        if let Some(zone) = &zone {
                            zone.clone_into(&mut self.zone);
                        }
                        engine.woke(zone);
                    }
                }
            }
        };
        // No event is moved into it any more.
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
    async fn wait(&mut self, reason: NoCalendars, mut working: Working) -> Next {
        tracing::debug!(account = %self.account, %reason, "nobody can look into the calendars");
        let goes_by_itself = matches!(reason, NoCalendars::KeyringLocked | NoCalendars::Other(_));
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
