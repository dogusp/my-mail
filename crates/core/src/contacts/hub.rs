//! The contacts' hub: one task for the contacts of all accounts.
//!
//! **Nothing is kept but what is open**: a list with the rows in sight, a page, a small card, a form. When an engine says that something
//! changed they are read from the store again, at most ten times a second, and told when they are not what was told last.
//!
//! **A search in a directory runs beside it.** It is asked for by the user alone; the next one ends the one before, and its answer is told
//! and forgotten.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use my_mail_model::{
    AccountId, ContactGroupId, ContactId, ContactWork, DirectoryAnswer, ItemChangeId, Timestamp,
};
use my_mail_provider::ErrorKind;
use my_mail_provider::contacts::{ContactError, ContactRefusal};
use my_mail_store::{
    ContactOrder, FATE_UNKNOWN, ItemCall, ItemEnd, ItemState, Store, StoreError, WaitingItem,
    fields_changed_elsewhere,
};
use my_mail_sync::{Activity, CalendarStatus, ContactNotice, ProblemKind};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::accounts::Accounts;
use super::clients::{ContactClients, NoContacts};
use super::deeds::{Doing, Failure, Undo, of_step, send};
use super::engines::{Common, Engines, Heard};
use super::form::{FormCard, Trouble as FormTrouble};
use super::open_form::{About, OpenForm, Written};
use super::shown::{self, Asked};
use super::view::{
    Access, ContactsCommand, ContactsEvent, Deed, Directory, Form, FormState, Found, Listed,
    NotDone, Opened, Page, Pane, PaneAccount, PersonCard, Unsaved,
};
use super::{Input, Parts};
use crate::Event;
use crate::accounts::tokens::Mailboxes;
use crate::agenda::Trouble;
use crate::agenda::clock::{Clock, Now};
use crate::event::EventSink;
use crate::mail::Mailbox;
use crate::settings::{ContactSort, Settings};

/// How often it is looked whether the computer slept, when nothing else is to be done.
const LOOK_AROUND: i64 = 5 * 60_000;
/// What is open is read again this long after it was read, at the earliest.
const REST: Duration = Duration::from_millis(100);
/// After the store failed it is asked again.
const RETRY: Duration = Duration::from_secs(5);
/// Of so many people in the mail it is known whether one wrote to them.
pub(super) const MOST_KNOWN: u32 = 2000;
/// Whom one wrote to is looked up in the mail again after this.
const KNOWN_FOR: Duration = Duration::from_mins(5);
/// So many deeds can be taken back.
const MOST_UNDO: usize = 50;
/// A directory that has not answered by then doesn't.
const DIRECTORY_WAITS: Duration = Duration::from_secs(30);

/// How the contacts of an account stand.
#[derive(Debug, Default)]
struct State {
    trouble: Option<Trouble>,
    status: Option<CalendarStatus>,
}

/// What is open.
#[derive(Default)]
struct Open {
    list: Option<Asked>,
    /// The left pane is wanted: from the first list on, or by itself.
    pane: bool,
    page: Option<Opened>,
    card: Option<(String, String, Option<AccountId>)>,
    form: Option<OpenForm>,
}

/// What was told last.
#[derive(Default)]
struct Told {
    pane: Option<Pane>,
    list: Option<Listed>,
    page: Option<Page>,
    card: Option<PersonCard>,
    form: Option<Form>,
}

/// Whom one wrote to and who is in no contacts.
#[derive(Default)]
struct Recipients {
    /// Everybody one wrote to, as the mail had them then.
    all: Vec<Unsaved>,
    read_at: Option<Instant>,
    /// Those of them who are in no contacts.
    people: Vec<Unsaved>,
    is_looked_up: bool,
}

/// The answer of a directory.
struct Answered {
    request: u64,
    account: AccountId,
    found: Found,
}

struct Hub<M, C> {
    store: Store,
    mailboxes: watch::Receiver<Mailboxes<M>>,
    settings: watch::Receiver<Settings>,
    clock: Arc<C>,
    events: EventSink,
    engines: Engines<M>,
    states: BTreeMap<AccountId, State>,
    order: Vec<AccountId>,
    accounts: Accounts,
    /// What is known of the accounts has to be read again.
    accounts_again: bool,
    open: Open,
    told: Told,
    written: Recipients,
    reads_again: bool,
    rests_until: Instant,
    /// What was done, the latest last.
    done: VecDeque<(u64, Undo)>,
    next: u64,
    /// The searches that are under way, by who asked.
    directory: HashMap<u64, JoinHandle<()>>,
    answers: mpsc::UnboundedSender<Answered>,
    seen: Now,
}

/// Runs the hub until it is told to shut down, or nobody can tell it anything any more.
pub(super) async fn run<M: Mailbox, C: Clock>(
    parts: Parts<M, C>,
    mut inputs: mpsc::UnboundedReceiver<Input>,
) {
    let clock = Arc::new(parts.clock);
    let engines_clock = Arc::clone(&clock);
    let common = Common {
        clients: ContactClients {
            mail: parts.clients,
            store: parts.store.clone(),
        },
        places: parts.places,
        store: parts.store.clone(),
        network: parts.network,
        config: parts.config,
        clock: Arc::new(move || engines_clock.now().wall),
    };
    let (engines, mut heard) = Engines::new(common);
    let (answers, mut answered) = mpsc::unbounded_channel();
    let mut hub = Hub {
        store: parts.store,
        mailboxes: parts.mailboxes,
        settings: parts.settings,
        seen: clock.now(),
        clock,
        events: parts.events,
        engines,
        states: BTreeMap::new(),
        order: Vec::new(),
        accounts: Accounts::default(),
        accounts_again: true,
        open: Open::default(),
        told: Told::default(),
        written: Recipients::default(),
        reads_again: false,
        rests_until: Instant::now(),
        done: VecDeque::new(),
        next: 1,
        directory: HashMap::new(),
        answers,
    };
    hub.follow_accounts();
    let reply = loop {
        let wake = hub.turn().await;
        let (is_behind, rests_until) = (hub.is_behind(), hub.rests_until);
        tokio::select! {
            biased;
            input = inputs.recv() => match input {
                Some(Input::Command(command)) => hub.command(command).await,
                Some(Input::Imported(account)) => hub.engines.changed([account]),
                Some(Input::Looked) => {
                    // The provider's page for a permission was open in the browser, perhaps.
                    hub.changed_accounts();
                    hub.engines.look_again();
                }
                Some(Input::Shutdown(reply)) => break Some(reply),
                None => break None,
            },
            Ok(()) = hub.mailboxes.changed() => hub.follow_accounts(),
            Ok(()) = hub.settings.changed() => {
                hub.settings.mark_unchanged();
                hub.reads_again = true;
            }
            Some((account, first)) = heard.recv() => {
                let mut all = vec![(account, first)];
                // A first reading tells a lot, and all of it is one look into the store.
                while let Ok(more) = heard.try_recv() {
                    all.push(more);
                }
                for (account, heard) in all {
                    hub.hears(account, heard).await;
                }
            }
            Some(answer) = answered.recv() => hub.emit(ContactsEvent::Directory {
                request: answer.request,
                account: answer.account,
                found: answer.found,
            }),
            () = tokio::time::sleep_until(rests_until), if is_behind => {}
            () = hub.clock.until(wake) => {}
        }
    };
    for search in hub.directory.values() {
        search.abort();
    }
    hub.engines.stop().await;
    if let Some(reply) = reply {
        let _ = reply.send(());
    }
}

impl<M: Mailbox, C: Clock> Hub<M, C> {
    fn emit(&self, event: ContactsEvent) {
        self.events.emit(Event::Contacts(event));
    }

    // ----- Accounts and engines -----

    fn follow_accounts(&mut self) {
        let accounts = self.mailboxes.borrow_and_update().clone();
        self.order = accounts.iter().map(|(id, _)| *id).collect();
        let order = &self.order;
        self.states.retain(|id, _| order.contains(id));
        for id in order {
            self.states.entry(*id).or_default();
        }
        self.engines.follow(&accounts);
        self.changed_accounts();
    }

    fn changed_accounts(&mut self) {
        (self.accounts_again, self.reads_again) = (true, true);
    }

    async fn hears(&mut self, account: AccountId, heard: Heard) {
        let Some(state) = self.states.get_mut(&account) else {
            // It left.
            return;
        };
        match heard {
            Heard::Runs => state.trouble = None,
            Heard::Away(reason) => {
                state.trouble = match reason {
                    // It is over in a moment.
                    NoContacts::Changing => state.trouble,
                    // The pane says both of them in its own way.
                    NoContacts::Nowhere | NoContacts::NotAllowed => None,
                    NoContacts::KeyringLocked => Some(Trouble::KeyringLocked),
                    NoContacts::SignInAgain => Some(Trouble::SignInAgain),
                    NoContacts::Other(_) => Some(Trouble::NoAnswer),
                };
            }
            Heard::Notice(ContactNotice::Status(status)) => {
                state.trouble = trouble(&status.activity);
                state.status = Some(status);
            }
            Heard::Notice(ContactNotice::Contacts) => self.accounts_again = true,
            Heard::Notice(ContactNotice::SignInAgain { .. }) => {
                state.trouble = Some(Trouble::SignInAgain);
            }
            Heard::Notice(ContactNotice::Change { id, end }) => {
                if matches!(end, ItemEnd::Failed | ItemEnd::Question) {
                    self.ended(id).await;
                }
            }
        }
        self.reads_again = true;
    }

    /// Tells the user of a change that stopped.
    async fn ended(&self, id: ItemChangeId) {
        let stopped = async {
            let waiting = self.store.waiting_items().await?;
            // An import says itself what became of its own.
            let own = waiting.iter().find(|item| item.id == id && !item.is_import);
            match own {
                Some(item) => shown::stopped(&self.store, item).await,
                None => Ok(None),
            }
        };
        match stopped.await {
            Ok(Some(stopped)) => self.emit(ContactsEvent::Ended(Box::new(stopped))),
            // It is over by now.
            Ok(None) => {}
            Err(error) => tracing::warn!(%error, "a change that stopped cannot be read"),
        }
    }

    // ----- Commands -----

    async fn command(&mut self, command: ContactsCommand) {
        match command {
            ContactsCommand::Show {
                request,
                of,
                from,
                most,
            } => self.shows(Asked {
                request,
                of,
                from,
                most,
            }),
            ContactsCommand::Rows { from, most } => {
                if let Some(list) = &mut self.open.list {
                    (list.from, list.most) = (from, most);
                    self.at_once();
                }
            }
            ContactsCommand::Hide => {
                (self.open.list, self.open.page) = (None, None);
                (self.told.list, self.told.page) = (None, None);
            }
            ContactsCommand::Pane => {
                self.open.pane = true;
                self.told.pane = None;
                self.changed_accounts();
                self.at_once();
            }
            ContactsCommand::Where { contact } => self.place_of(contact).await,
            ContactsCommand::Open(opened) => {
                (self.open.page, self.told.page) = (Some(opened), None);
                self.at_once();
            }
            ContactsCommand::Close => (self.open.page, self.told.page) = (None, None),
            ContactsCommand::Card {
                address,
                name,
                account,
            } => {
                (self.open.card, self.told.card) = (Some((address, name, account)), None);
                self.at_once();
            }
            ContactsCommand::CloseCard => (self.open.card, self.told.card) = (None, None),
            ContactsCommand::Edit { form, contact } => {
                self.opens(OpenForm::new(form, About::There(contact)));
            }
            ContactsCommand::New {
                form,
                card,
                account,
            } => self.opens(OpenForm::new(form, About::New(card, account))),
            ContactsCommand::CloseForm => (self.open.form, self.told.form) = (None, None),
            ContactsCommand::Save {
                form,
                version,
                place,
                card,
                groups,
            } => {
                let saved = self.save(form, (version, &card, &groups), place).await;
                self.saved(form, saved);
            }
            ContactsCommand::Do(deed) => self.does(&deed).await,
            ContactsCommand::Undo { did } => self.undoes(did).await,
            ContactsCommand::Decide { change, theirs } => {
                self.settles(change, Settle::Decide { theirs }).await;
            }
            ContactsCommand::Again { change } => self.settles(change, Settle::Again).await,
            ContactsCommand::LetGo { change } => self.settles(change, Settle::LetGo).await,
            ContactsCommand::Groups { request, contacts } => {
                self.groups_for(request, contacts).await;
            }
            ContactsCommand::Beside {
                request,
                group,
                words,
            } => self.beside(request, group, &words).await,
            ContactsCommand::Twins => self.looks_for_twins().await,
            ContactsCommand::AskDirectory {
                request,
                account,
                words,
            } => self.asks(request, account, words).await,
            ContactsCommand::AskLater { account, later } => {
                let done = self.store.ask_for_contacts_later(account, later).await;
                self.said(done);
            }
            ContactsCommand::SetShown { account, shown } => self.switches(account, shown).await,
            ContactsCommand::Refresh => {
                self.changed_accounts();
                self.engines.refresh();
            }
        }
        let is_open = self.open.list.is_some() || self.open.page.is_some();
        self.engines.look(is_open);
    }

    /// An account's contacts are shown from now on, or not any more.
    async fn switches(&mut self, account: AccountId, shown: bool) {
        let done = self.store.set_contacts_shown(account, shown).await;
        if done.is_ok() {
            self.engines.show(account, shown);
        }
        self.said(done);
    }

    /// A list was opened. One that was asked for before the one that is open stays away.
    fn shows(&mut self, asked: Asked) {
        let last = self.open.list.as_ref().map_or(0, |list| list.request);
        if asked.request < last {
            return;
        }
        self.open.list = Some(asked);
        self.open.pane = true;
        self.told.list = None;
        self.at_once();
    }

    async fn groups_for(&mut self, request: u64, contacts: Vec<ContactId>) {
        let found = match self.fresh_accounts().await {
            Ok(()) => shown::choices(&self.store, &self.accounts, contacts).await,
            Err(error) => Err(error),
        };
        match found {
            Ok((groups, accounts)) => self.emit(ContactsEvent::Groups {
                request,
                groups,
                accounts,
            }),
            Err(error) => self.failed(&error),
        }
    }

    async fn beside(&self, request: u64, group: ContactGroupId, words: &str) {
        match shown::beside(&self.store, group, words, self.sorted_by()).await {
            Ok((people, is_cut)) => self.emit(ContactsEvent::Beside {
                request,
                group,
                people,
                is_cut,
            }),
            Err(error) => self.failed(&error),
        }
    }

    async fn looks_for_twins(&mut self) {
        let found = match self.fresh_accounts().await {
            Ok(()) => shown::twins(&self.store, &self.accounts).await,
            Err(error) => Err(error),
        };
        match found {
            Ok(twins) => self.emit(ContactsEvent::Twins(twins)),
            Err(error) => self.failed(&error),
        }
    }

    /// What was asked for is read without a rest.
    fn at_once(&mut self) {
        self.reads_again = true;
        self.rests_until = Instant::now();
    }

    /// The user said something about an account, and the pane tells it.
    fn said(&mut self, done: Result<(), StoreError>) {
        if let Err(error) = done {
            self.failed(&error);
        }
        self.open.pane = true;
        self.changed_accounts();
        self.at_once();
    }

    fn failed(&self, error: &StoreError) {
        tracing::warn!(%error, "the contacts' part of the database failed");
        self.emit(ContactsEvent::NotDone(NotDone::Disk));
    }

    fn opens(&mut self, form: OpenForm) {
        (self.open.form, self.told.form) = (Some(form), None);
        self.at_once();
    }

    fn sorted_by(&self) -> ContactOrder {
        match self.settings.borrow().contact_sort {
            ContactSort::FirstName => ContactOrder::FirstName,
            ContactSort::LastName => ContactOrder::LastName,
        }
    }

    async fn place_of(&self, contact: ContactId) {
        let Some(list) = &self.open.list else {
            return self.emit(ContactsEvent::At { contact, row: None });
        };
        let order = self.sorted_by();
        match shown::position(&self.store, contact, &list.of, order).await {
            Ok(row) => self.emit(ContactsEvent::At { contact, row }),
            Err(error) => self.failed(&error),
        }
    }

    /// Saves a form, once more when the server gave somebody new their id in between.
    async fn save(
        &mut self,
        form: u64,
        typed: (u64, &FormCard, &[my_mail_model::ContactGroupId]),
        place: Option<my_mail_model::ContactPlaceId>,
    ) -> Result<Option<Saved>, Failure> {
        match self.save_once(form, typed, place).await {
            Err(Failure::Not(NotDone::Gone)) => self.save_once(form, typed, place).await,
            saved => saved,
        }
    }

    async fn save_once(
        &mut self,
        form: u64,
        typed: (u64, &FormCard, &[my_mail_model::ContactGroupId]),
        place: Option<my_mail_model::ContactPlaceId>,
    ) -> Result<Option<Saved>, Failure> {
        self.fresh_accounts().await?;
        let Some(open) = self.open.form.as_ref().filter(|open| open.number == form) else {
            // It was saved or closed a moment ago.
            return Ok(None);
        };
        let now = self.clock.now().wall;
        let written = open
            .save(&self.store, &self.accounts, typed, place, now)
            .await?;
        let changes = match written {
            Written::Changes(changes) => changes,
            Written::Troubles(troubles) => return Ok(Some(Saved::Troubles(troubles))),
        };
        let accounts: Vec<AccountId> = changes.iter().map(|change| change.account).collect();
        let step = send(&self.store, changes, None).await?;
        let contact = match open.contact() {
            Some(contact) => step.map(|_| contact),
            None => of_step(&self.store, step)
                .await?
                .and_then(|item| item.contact),
        };
        self.engines.changed(accounts);
        Ok(Some(Saved::Yes(contact)))
    }

    fn saved(&mut self, form: u64, saved: Result<Option<Saved>, Failure>) {
        match saved {
            Ok(None) => {}
            Ok(Some(Saved::Troubles(troubles))) => {
                self.emit(ContactsEvent::NotSaved { form, troubles });
            }
            Ok(Some(Saved::Yes(contact))) => {
                (self.open.form, self.told.form) = (None, None);
                self.emit(ContactsEvent::Saved { form, contact });
                self.did_something();
            }
            Err(failure) => {
                self.not_done(failure);
                // It may show that whoever it is about is gone.
                self.at_once();
            }
        }
    }

    fn not_done(&self, failure: Failure) {
        match failure {
            Failure::Not(why) => self.emit(ContactsEvent::NotDone(why)),
            Failure::Store(error) => self.failed(&error),
        }
    }

    fn doing(&self) -> Doing<'_> {
        Doing {
            store: &self.store,
            accounts: &self.accounts,
            now: self.clock.now().wall,
        }
    }

    /// Something was changed here: it is shown at once, and those one wrote to are looked at anew.
    fn did_something(&mut self) {
        self.written.is_looked_up = false;
        self.at_once();
    }

    async fn does(&mut self, deed: &Deed) {
        if let Err(error) = self.fresh_accounts().await {
            return self.failed(&error);
        }
        match self.doing().does(deed).await {
            Ok(done) => {
                self.engines.changed(done.accounts);
                let did = done.undo.map(|undo| {
                    let did = self.next;
                    self.next += 1;
                    self.done.push_back((did, undo));
                    if self.done.len() > MOST_UNDO {
                        self.done.pop_front();
                    }
                    did
                });
                self.emit(ContactsEvent::Did {
                    did,
                    what: done.what,
                });
                self.did_something();
            }
            Err(failure) => self.not_done(failure),
        }
    }

    async fn undoes(&mut self, did: u64) {
        let found = self.done.iter().position(|(there, _)| *there == did);
        let undo = found.and_then(|place| self.done.remove(place));
        let Some((_, undo)) = undo else {
            return self.emit(ContactsEvent::Undone {
                did,
                in_time: false,
            });
        };
        let undone = match self.fresh_accounts().await {
            Ok(()) => self.doing().undoes(undo).await,
            Err(error) => Err(error.into()),
        };
        match undone {
            Ok(accounts) => {
                let in_time = accounts.is_some();
                self.engines.changed(accounts.into_iter().flatten());
                self.emit(ContactsEvent::Undone { did, in_time });
                self.did_something();
            }
            Err(failure) => self.not_done(failure),
        }
    }

    /// Ends a change that stopped, as the user said.
    async fn settles(&mut self, change: ItemChangeId, how: Settle) {
        let settled = async {
            let waiting = self.store.waiting_items().await?;
            let Some(item) = waiting
                .into_iter()
                .find(|item| item.id == change && !item.is_import)
            else {
                return Ok(None);
            };
            let is_done = settle(&self.store, &item, how).await?;
            Ok::<_, StoreError>(is_done.then_some(item.account))
        };
        match settled.await {
            Ok(Some(account)) => self.engines.changed([account]),
            // It goes on, or is over.
            Ok(None) => self.emit(ContactsEvent::NotDone(NotDone::Gone)),
            Err(error) => self.failed(&error),
        }
        self.did_something();
    }

    // ----- The directory -----

    async fn asks(&mut self, request: u64, account: AccountId, words: String) {
        let asker = request >> 32;
        if let Some(before) = self.directory.remove(&asker) {
            before.abort();
        }
        self.directory.retain(|_, search| !search.is_finished());
        if let Err(error) = self.fresh_accounts().await {
            return self.failed(&error);
        }
        let known = self.accounts.get(account).map(|known| &known.directory);
        let state = self.states.get(&account);
        let trouble = state.and_then(|state| state.trouble);
        let found = match known {
            None | Some(Directory::None) => Found::Closed,
            Some(Directory::Here {
                needs_permission: true,
                ..
            }) => Found::NotAllowed,
            Some(Directory::Here { .. }) if words.trim().is_empty() => Found::People {
                people: Vec::new(),
                is_cut: false,
            },
            Some(Directory::Here { .. }) => {
                if let Some(client) = self.engines.client(account) {
                    let answers = self.answers.clone();
                    let search = tokio::spawn(async move {
                        let people = client.search_directory(&words);
                        let found = match tokio::time::timeout(DIRECTORY_WAITS, people).await {
                            Ok(answer) => found(answer),
                            Err(_) => Found::Trouble(Trouble::NoAnswer),
                        };
                        let _ = answers.send(Answered {
                            request,
                            account,
                            found,
                        });
                    });
                    self.directory.insert(asker, search);
                    return;
                }
                Found::Trouble(trouble.unwrap_or(Trouble::NoAnswer))
            }
        };
        self.emit(ContactsEvent::Directory {
            request,
            account,
            found,
        });
    }

    // ----- Telling -----

    /// Something has to be read from the store, once the hub has rested.
    const fn is_behind(&self) -> bool {
        self.reads_again
    }

    /// Does what is due, tells what changed, and says when to look again at the latest.
    async fn turn(&mut self) -> Timestamp {
        let now = self.clock.now();
        if now.jumped_since(self.seen) {
            tracing::debug!("the computer slept, or its clock was set");
            self.engines.woke();
            self.reads_again = true;
        }
        self.seen = now;
        if self.reads_again && Instant::now() >= self.rests_until {
            // What is said to have changed meanwhile is read next time.
            self.reads_again = false;
            let rest = match self.read(now.wall).await {
                Ok(()) => REST,
                Err(error) => {
                    tracing::warn!(%error, "the contacts cannot be read from the database");
                    self.changed_accounts();
                    RETRY
                }
            };
            self.rests_until = Instant::now() + rest;
        }
        Timestamp::from_unix_millis(now.wall.unix_millis().saturating_add(LOOK_AROUND))
    }

    /// Reads what is known of the accounts, where it may be different.
    async fn fresh_accounts(&mut self) -> Result<(), StoreError> {
        if !self.accounts_again {
            return Ok(());
        }
        let now = Accounts::read(&self.store, &self.order).await?;
        self.accounts_again = false;
        for known in &now.0 {
            let before = self.accounts.get(known.account);
            // Something was allowed that wasn't: the client knows it from its beginning only.
            if before.is_some_and(|before| (before.access, before.can) != (known.access, known.can))
            {
                self.engines.anew(known.account);
            }
        }
        self.accounts = now;
        Ok(())
    }

    /// Reads what is open from the store, and tells what is not as it was told last.
    async fn read(&mut self, now: Timestamp) -> Result<(), StoreError> {
        self.fresh_accounts().await?;
        if self.open.pane {
            self.read_written().await?;
            let pane = self.pane().await?;
            if self.told.pane.as_ref() != Some(&pane) {
                self.emit(ContactsEvent::Pane(Box::new(pane.clone())));
                self.told.pane = Some(pane);
            }
        }
        if let Some(asked) = &self.open.list {
            let order = self.sorted_by();
            let unsaved = &self.written.people;
            let list = shown::listed(&self.store, asked, order, unsaved).await?;
            if self.told.list.as_ref() != Some(&list) {
                self.emit(ContactsEvent::Listed(Box::new(list.clone())));
                self.told.list = Some(list);
            }
        }
        if let Some(opened) = &self.open.page {
            let mut waiting = self.store.waiting_items().await?;
            waiting.retain(|item| !item.is_import);
            let page = shown::page(&self.store, &self.accounts, opened, &waiting, now).await?;
            if self.told.page.as_ref() != Some(&page) {
                self.emit(ContactsEvent::Page(Box::new(page.clone())));
                self.told.page = Some(page);
            }
        }
        if let Some((address, name, account)) = &self.open.card {
            let whom = (address.as_str(), name.as_str(), *account);
            let card = shown::card(&self.store, &self.accounts, whom, now).await?;
            if self.told.card.as_ref() != Some(&card) {
                self.emit(ContactsEvent::Card(Box::new(card.clone())));
                self.told.card = Some(card);
            }
        }
        if let Some(open) = &mut self.open.form {
            let mut form = open.read(&self.store, &self.accounts).await?;
            if form.state == FormState::Gone
                && let Some(before) = &self.told.form
            {
                // What was typed stays readable beside it.
                form.card = before.card.clone();
            }
            if self.told.form.as_ref() != Some(&form) {
                self.emit(ContactsEvent::Form(Box::new(form.clone())));
                self.told.form = Some(form);
            }
        }
        Ok(())
    }

    /// Whom one wrote to and who is in no contacts. While contacts are read for the first time everybody would be among them, and
    /// with every page fewer: it waits for the end of that.
    async fn read_written(&mut self) -> Result<(), StoreError> {
        let is_loading = self.states.values().any(State::is_loading);
        let is_known = |at: Instant| at.elapsed() < KNOWN_FOR;
        let written = &mut self.written;
        if !written.read_at.is_some_and(is_known) {
            let known = self.store.known_people(MOST_KNOWN).await?;
            let known = known.iter().filter(|person| person.written > 0);
            written.all = known.map(Unsaved::from).collect();
            written.read_at = Some(Instant::now());
            written.is_looked_up = false;
        }
        if written.is_looked_up && is_loading {
            return Ok(());
        }
        let addresses = written.all.iter().map(|one| one.address.clone());
        let there = self.store.contacts_with(addresses.collect()).await?;
        let unsaved = written.all.iter().zip(there);
        written.people = unsaved
            .filter(|(_, contact)| contact.is_none())
            .map(|(person, _)| person.clone())
            .collect();
        written.is_looked_up = true;
        Ok(())
    }

    async fn pane(&self) -> Result<Pane, StoreError> {
        let counts = self.store.contact_counts().await?;
        let groups = self.store.contact_groups().await?;
        let account = |known: &super::accounts::Known| {
            let state = self.states.get(&known.account);
            let status = state.and_then(|state| state.status.as_ref());
            let is_read = known.places.iter().all(|book| book.is_read);
            let trouble = state.and_then(|state| state.trouble);
            let is_here = known.access == Access::Here && known.is_shown;
            PaneAccount {
                account: known.account,
                access: known.access,
                is_asked_later: known.is_asked_later,
                is_shown: known.is_shown,
                people: counts.accounts.get(&known.account).copied().unwrap_or(0),
                groups: groups
                    .iter()
                    .filter(|group| group.account == known.account)
                    .cloned()
                    .collect(),
                places: known.places.iter().map(|book| book.place.clone()).collect(),
                can: known.can,
                directory: known.directory.clone(),
                is_loading: is_here && (known.places.is_empty() || !is_read) && trouble.is_none(),
                trouble: trouble.filter(|_| known.access == Access::Here),
                waiting: status.map_or(0, |status| shown::count(status.waiting)),
            }
        };
        Ok(Pane {
            all: counts.all,
            favourites: counts.favourites,
            unsaved: shown::count(self.written.people.len()),
            accounts: self.accounts.0.iter().map(account).collect(),
        })
    }
}

impl State {
    fn is_loading(&self) -> bool {
        let status = self.status.as_ref();
        self.trouble.is_none() && status.is_some_and(|status| status.is_first_load)
    }
}

/// What came of saving a form.
enum Saved {
    /// It is stored. Whom it was about, or made; `None` when nothing was different.
    Yes(Option<ContactId>),
    Troubles(Vec<FormTrouble>),
}

/// How a change that stopped is ended.
#[derive(Debug, Clone, Copy)]
enum Settle {
    Decide { theirs: bool },
    Again,
    LetGo,
}

/// Whether anything came of it.
async fn settle(store: &Store, item: &WaitingItem, how: Settle) -> Result<bool, StoreError> {
    let ItemCall::Contact(call) = &item.call else {
        return Ok(false);
    };
    let problem = item.problem.as_deref().unwrap_or_default();
    let fields = fields_changed_elsewhere(problem);
    let same = || store.replace_item_change(item.id, item.call.clone(), None);
    match (how, item.state) {
        (Settle::LetGo, ItemState::Question | ItemState::Failed) => {
            store.let_item_change_go(item.id).await
        }
        (Settle::Decide { theirs }, ItemState::Question) => match (theirs, fields) {
            (_, None) => Ok(false),
            // "Keep mine": the same wish, made of what it is now.
            (false, Some(_)) => same().await,
            (true, Some(fields)) => {
                let mut call = call.clone();
                if let ContactWork::Change { wish, .. } = &mut call.work {
                    let left = wish.without(&fields);
                    if !left.is_empty() && !fields.is_empty() {
                        **wish = left;
                        let call = ItemCall::Contact(call);
                        return store.replace_item_change(item.id, call, None).await;
                    }
                }
                store.let_item_change_go(item.id).await
            }
        },
        (Settle::Again, ItemState::Failed) => {
            store.retry_item_change(item.id).await?;
            Ok(true)
        }
        (Settle::Again, ItemState::Question) if problem == FATE_UNKNOWN => same().await,
        _ => Ok(false),
    }
}

/// What a directory's answer means for whoever searched.
fn found(answer: Result<DirectoryAnswer, ContactError>) -> Found {
    let error = match answer {
        Ok(answer) => {
            return Found::People {
                people: answer.people,
                is_cut: answer.is_cut,
            };
        }
        Err(error) => error,
    };
    tracing::debug!(%error, "the directory gave nothing");
    if matches!(error, ContactError::Refused(ContactRefusal::NoSuchThing(_))) {
        return Found::Closed;
    }
    match error.kind() {
        ErrorKind::PermissionMissing => Found::NotAllowed,
        ErrorKind::AccessDenied | ErrorKind::ApiDisabled => Found::Closed,
        ErrorKind::BlockedByAdmin => Found::Trouble(Trouble::Forbidden),
        ErrorKind::Offline | ErrorKind::PrivateServer => Found::Trouble(Trouble::Offline),
        ErrorKind::SignInAgain => Found::Trouble(Trouble::SignInAgain),
        _ => Found::Trouble(Trouble::NoAnswer),
    }
}

/// What the activity of an engine means for whoever looks at the contacts.
fn trouble(activity: &Activity) -> Option<Trouble> {
    match activity {
        Activity::Offline { .. } => Some(Trouble::Offline),
        Activity::Slow { .. } => Some(Trouble::NoAnswer),
        Activity::NeedsSignIn => Some(Trouble::SignInAgain),
        Activity::Problem { kind, .. } => Some(match kind {
            ProblemKind::KeyringLocked => Trouble::KeyringLocked,
            ProblemKind::MailboxUnavailable
            | ProblemKind::PermissionMissing
            | ProblemKind::ApiDisabled => Trouble::NoCalendar,
            ProblemKind::PrivateServer => Trouble::Offline,
            ProblemKind::AccessDenied => Trouble::Forbidden,
            _ => Trouble::NoAnswer,
        }),
        _ => None,
    }
}
