//! The hub of rules: one task. What the user wants is in the store before anything else happens; the hub sees to it that it reaches the
//! server, that what the server has is read, and that new mail has its turn. Each is a task of its own, one at a time for an account, and
//! each can be cut off at any moment: what it left is found in the store.

use std::collections::BTreeMap;
use std::time::Duration;

use my_mail_model::{
    AccountId, MessageId, Rule, RuleFolder, RuleId, RuleLock, RulePerson, StepId, Timestamp,
    rule_text,
};
use my_mail_provider::{Client, RulesAt};
use my_mail_store::{KeptRule, RuleSaved, Store, StoreError, Touched, mail_actions};
use my_mail_sync::Connectivity;
use tokio::sync::{mpsc, watch};
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::Instant;

use super::form::{self, RuleHome};
use super::send::{self, Ended};
use super::sort::{self, Sorted};
use super::view::{RuleFound, RuleLike, RuleRow, RulesCommand, RulesEvent, RulesPage, RulesState};
use super::{Input, Pace, Parts};
use crate::Event;
use crate::accounts::tokens::Mailboxes;
use crate::event::EventSink;
use crate::mail::clients::Clients;
use crate::mail::{self, At, Mailbox};
use crate::reading::{Problem, ProblemReason};

/// The longest one timer runs: the clock can be set meanwhile, and the computer sleeps.
const LOOK_AGAIN: Duration = Duration::from_mins(1);
/// The two clocks are not read at the same moment: not a little too early.
const JUST_AFTER: Duration = Duration::from_millis(5);

/// The rules of an account.
struct Own<M> {
    mailbox: M,
    /// Whose server runs rules.
    server: Option<RulesAt>,
    /// What is under way.
    syncing: Option<AbortHandle>,
    sorting: Option<AbortHandle>,
    /// When the server is to be asked next, and whether for its list too.
    sync_at: Option<Instant>,
    /// When a deletion can't be taken back any more, and is to be sent.
    delete_at: Option<Instant>,
    lists: bool,
    /// When mail that waits is to be looked at next.
    sort_at: Option<Instant>,
    /// Why the server's could not be read last.
    problem: Option<Problem>,
    is_forbidden: bool,
}

/// A rule that runs on the Inbox.
struct Run {
    id: RuleId,
    account: AccountId,
    work: AbortHandle,
}

/// What a task has to say. Each names the task it is of, so that one that was cut off changes nothing.
enum Report {
    Synced(AccountId, Ended),
    Sorted(AccountId, Result<Sorted, StoreError>),
    Ran(
        RuleId,
        Box<Result<Option<(my_mail_store::Acted, u32)>, StoreError>>,
    ),
    /// Everything was said already.
    Told,
}

pub(super) struct Hub<M> {
    store: Store,
    clients: Clients<M>,
    mailboxes: watch::Receiver<Mailboxes<M>>,
    network: watch::Receiver<Connectivity>,
    mail: Option<mpsc::UnboundedSender<mail::Input>>,
    pace: Pace,
    events: EventSink,
    accounts: BTreeMap<AccountId, Own<M>>,
    /// The account the page shows.
    page: Option<AccountId>,
    told: Option<RulesPage>,
    /// Something of what is shown may have changed.
    is_stale: bool,
    run: Option<Run>,
    tasks: JoinSet<Report>,
    /// Says that something was written.
    written: watch::Receiver<u64>,
    /// When the hub looks what that was.
    look_at: Option<Instant>,
    read_at: Instant,
}

impl<M: Mailbox> Hub<M> {
    pub(super) fn new(parts: Parts<M>) -> Self {
        let written = parts.store.written();
        Self {
            store: parts.store,
            clients: parts.clients,
            mailboxes: parts.mailboxes,
            network: parts.network,
            mail: parts.mail,
            pace: parts.pace,
            events: parts.events,
            accounts: BTreeMap::new(),
            page: None,
            told: None,
            is_stale: false,
            run: None,
            tasks: JoinSet::new(),
            written,
            look_at: None,
            read_at: Instant::now() + parts.pace.every,
        }
    }

    /// Runs until it is told to shut down, or nobody can tell it anything any more.
    pub(super) async fn run(mut self, mut inputs: mpsc::UnboundedReceiver<Input>) {
        self.follow_accounts().await;
        loop {
            self.begin_what_is_due();
            self.tell().await;
            let next = self.next_moment();
            let look_at = self.look_at;
            tokio::select! {
                biased;
                input = inputs.recv() => match input {
                    Some(Input::Command(command)) => self.command(command).await,
                    Some(Input::Shutdown(reply)) => {
                        // Every step of a task is whole in the store, and what is on its way is found out at the next start.
                        self.tasks.shutdown().await;
                        let _ = reply.send(());
                        return;
                    }
                    None => return,
                },
                Ok(()) = self.mailboxes.changed() => self.follow_accounts().await,
                Ok(()) = self.network.changed() => self.network_changed(),
                Some(done) = self.tasks.join_next_with_id(), if !self.tasks.is_empty() => match done {
                    Ok((task, report)) => self.reported(task, report),
                    Err(error) => {
                        if error.is_panic() {
                            tracing::error!("a task about rules failed");
                        }
                        self.broke(error.id());
                    }
                },
                () = tokio::time::sleep_until(next) => {}
                () = tokio::time::sleep_until(look_at.unwrap_or(next)), if look_at.is_some() => {
                    self.look().await;
                }
                Ok(()) = self.written.changed(), if look_at.is_none() => {
                    self.look_at = Some(Instant::now() + self.pace.look);
                }
            }
        }
    }

    fn is_offline(&self) -> bool {
        *self.network.borrow() == Connectivity::Offline
    }

    fn emit(&self, event: RulesEvent) {
        self.events.emit(Event::Rules(event));
    }

    // ----- Accounts and the network -----

    async fn follow_accounts(&mut self) {
        let now = self.mailboxes.borrow_and_update().clone();
        let mut before = std::mem::take(&mut self.accounts);
        for (id, mailbox) in now {
            let own = match before.remove(&id) {
                Some(own) if own.mailbox.is_same(&mailbox) => own,
                old => {
                    if let Some(old) = old {
                        old.stop();
                    }
                    let server = self.server_of(id, &mailbox).await;
                    Own::new(mailbox, server)
                }
            };
            self.accounts.insert(id, own);
        }
        // What is due from before is written down.
        self.look_at = Some(Instant::now());
        for (id, own) in before {
            own.stop();
            if self.run.as_ref().is_some_and(|run| run.account == id) {
                self.stop_run();
            }
        }
        self.is_stale = true;
    }

    /// Whose server runs rules for this account, as far as it was permitted.
    async fn server_of(&self, id: AccountId, mailbox: &M) -> Option<RulesAt> {
        let at = match mailbox.at() {
            At::Microsoft => RulesAt::Microsoft,
            At::Gmail(..) => RulesAt::Google,
            At::Server(..) | At::Paused | At::Over | At::Unknown => return None,
        };
        match self.store.capabilities(id).await {
            Ok(can) => can.server_rules.then_some(at),
            Err(error) => {
                tracing::warn!(%error, "what an account can do could not be read");
                Some(at)
            }
        }
    }

    fn network_changed(&mut self) {
        let now = *self.network.borrow_and_update();
        if now != Connectivity::Offline {
            for own in self.accounts.values_mut() {
                own.sync_at = Some(Instant::now());
                own.sort_at = Some(Instant::now());
            }
        }
        self.is_stale = true;
    }

    // ----- What is due -----

    /// Something was written: is there new mail for the rules here, or a folder a rule waited for?
    async fn look(&mut self) {
        self.look_at = None;
        self.written.mark_unchanged();
        self.is_stale = true;
        let now = Instant::now();
        for (id, own) in &mut self.accounts {
            let waits = async {
                let (mails, later) = self.store.rule_mail(*id, 1, Timestamp::now()).await?;
                let rules = self.store.rules(*id).await?;
                let to_send = rules
                    .iter()
                    .any(|rule| !rule.is_sent && rule.problem.is_none());
                let deletion = self.store.rule_deletion_due(*id).await?;
                Ok::<_, StoreError>((!mails.is_empty(), later, to_send, deletion))
            };
            match waits.await {
                Ok((mail, later, to_send, deletion)) => {
                    // Kept by itself: whatever is sent before does not make up for it.
                    own.delete_at = deletion.map(|at| until(at) + JUST_AFTER);
                    if mail {
                        own.sort_at = Some(now);
                    } else if let Some(later) = later {
                        own.sort_at = Some(own.sort_at.unwrap_or(until(later)).min(until(later)));
                    }
                    if to_send && own.sync_at.is_none() {
                        own.sync_at = Some(now);
                    }
                }
                Err(StoreError::Closed) => return,
                Err(error) => {
                    tracing::warn!(%error, "it could not be read whether mail waits for a rule");
                    own.sort_at = Some(now + self.pace.again);
                }
            }
        }
    }

    fn next_moment(&self) -> Instant {
        let own = self.accounts.values();
        let due = own.flat_map(|own| {
            // One that is under way comes back by itself.
            let sync = own.sync_at.filter(|_| own.syncing.is_none());
            let sort = own.sort_at.filter(|_| own.sorting.is_none());
            [sync, sort, own.delete_at]
        });
        let longest = Instant::now() + LOOK_AGAIN;
        due.flatten().fold(self.read_at.min(longest), Instant::min)
    }

    fn begin_what_is_due(&mut self) {
        let now = Instant::now();
        if self.read_at <= now {
            self.read_at = now + self.pace.every;
            for own in self.accounts.values_mut() {
                own.wants_list();
            }
        }
        let is_offline = self.is_offline();
        let again = self.pace.again;
        for (id, own) in &mut self.accounts {
            let id = *id;
            if own.delete_at.is_some_and(|at| at <= now) {
                own.delete_at = None;
                // A server that is waited for already is not asked before that because of it.
                own.sync_at.get_or_insert(now);
            }
            if own.sync_at.is_some_and(|at| at <= now) && own.syncing.is_none() {
                own.sync_at = None;
                // The connection says itself when it is back.
                if own.server.is_some() && !is_offline {
                    match self.clients.mailbox(id, &own.mailbox) {
                        Ok(client) => {
                            let (store, lists) =
                                (self.store.clone(), std::mem::take(&mut own.lists));
                            own.syncing = Some(self.tasks.spawn(async move {
                                Report::Synced(id, send::sync(&store, &client, id, lists).await)
                            }));
                        }
                        Err(error) => own.problem = Some(Problem::from_provider(&error)),
                    }
                }
            }
            if own.sort_at.is_some_and(|at| at <= now) && own.sorting.is_none() {
                own.sort_at = None;
                let client = client(&self.clients, id, own, is_offline);
                let store = self.store.clone();
                own.sorting = Some(self.tasks.spawn(async move {
                    Report::Sorted(id, sort::sort(&store, client.as_ref(), id, again).await)
                }));
            }
        }
    }

    // ----- What tasks say -----

    fn reported(&mut self, task: tokio::task::Id, report: Report) {
        self.is_stale = true;
        let is_it = |work: &mut AbortHandle| work.id() == task;
        match report {
            Report::Told => {}
            Report::Synced(id, ended) => {
                let again = Instant::now() + self.pace.again;
                let Some(own) = self.accounts.get_mut(&id) else {
                    return;
                };
                if own.syncing.take_if(is_it).is_none() {
                    return;
                }
                own.problem = None;
                match ended {
                    Ended::Well
                    | Ended::Store(StoreError::Closed | StoreError::NotFound { .. }) => {}
                    Ended::Lost => self.emit(RulesEvent::Gone),
                    Ended::Forbidden => {
                        own.is_forbidden = true;
                        self.emit(RulesEvent::Forbidden { account: id });
                    }
                    Ended::Server(error) => {
                        let problem = Problem::from_provider(&error);
                        tracing::debug!(reason = ?problem.reason, "rules could not be read or sent");
                        if problem.reason == ProblemReason::SignInAgain {
                            own.mailbox.refused(error.claims().map(str::to_owned));
                        } else {
                            own.lists = true;
                            // Whatever became due while it was asked: it said just now that it can't.
                            own.sync_at = Some(again);
                        }
                        own.problem = Some(problem);
                    }
                    Ended::Store(error) => {
                        tracing::warn!(%error, "rules could not be kept");
                        own.problem = Some(Problem::from_store(&error));
                        own.sync_at = Some(again);
                    }
                }
            }
            Report::Sorted(id, sorted) => {
                let again = Instant::now() + self.pace.again;
                let Some(own) = self.accounts.get_mut(&id) else {
                    return;
                };
                if own.sorting.take_if(is_it).is_none() {
                    return;
                }
                match sorted {
                    Ok(sorted) => {
                        if let Some(later) = sorted.later.map(until) {
                            own.sort_at = Some(own.sort_at.map_or(later, |at| at.min(later)));
                        }
                        self.touched(sorted.touched);
                    }
                    Err(StoreError::Closed) => {}
                    Err(error) => {
                        tracing::warn!(%error, "new mail could not be sorted");
                        own.sort_at = Some(again);
                    }
                }
            }
            Report::Ran(id, result) => {
                if self.run.take_if(|run| run.work.id() == task).is_none() {
                    return;
                }
                match *result {
                    // The rule was changed on the way.
                    Ok(None) => self.emit(RulesEvent::Stopped { id }),
                    Ok(Some((acted, unread))) => {
                        self.touched(acted.touched);
                        let done = acted.done;
                        self.emit(RulesEvent::Ran {
                            id,
                            messages: done.as_ref().map_or(0, |done| done.messages),
                            step: done.map(|done| done.step),
                            unread,
                        });
                    }
                    Err(error) => self.failed(&error),
                }
            }
        }
    }

    /// A task ended without a word.
    fn broke(&mut self, task: tokio::task::Id) {
        let again = Instant::now() + self.pace.again;
        for own in self.accounts.values_mut() {
            if own.syncing.take_if(|work| work.id() == task).is_some() {
                own.lists = true;
                own.sync_at = Some(again);
            }
            if own.sorting.take_if(|work| work.id() == task).is_some() {
                own.sort_at = Some(again);
            }
        }
        if let Some(run) = self.run.take_if(|run| run.work.id() == task) {
            self.emit(RulesEvent::Stopped { id: run.id });
        }
    }

    /// Tells the hub of mail, which shows it and has it sent.
    fn touched(&self, touched: Touched) {
        if !touched.is_empty()
            && let Some(mail) = &self.mail
        {
            let _ = mail.send(mail::Input::Touched(touched));
        }
    }

    fn failed(&self, error: &StoreError) {
        tracing::warn!(%error, "a rule could not be kept or run");
        self.emit(RulesEvent::Failed(Problem::from_store(error)));
    }

    // ----- Commands -----

    async fn command(&mut self, command: RulesCommand) {
        self.is_stale = true;
        if let Err(error) = self.obey(command).await {
            self.failed(&error);
        }
    }

    async fn obey(&mut self, command: RulesCommand) -> Result<(), StoreError> {
        match command {
            RulesCommand::Open { account } | RulesCommand::Reload { account } => {
                self.page = Some(account);
                self.told = None;
                if let Some(own) = self.accounts.get_mut(&account) {
                    own.is_forbidden = false;
                    own.wants_list();
                }
            }
            RulesCommand::Close => self.page = None,
            RulesCommand::Check {
                account,
                request,
                rule,
            } => {
                let server = self.accounts.get(&account).and_then(|own| own.server);
                let folders = self.folder_ids(account).await?;
                let checked = Box::new(form::check(&rule, server, &folders));
                self.emit(RulesEvent::Checked { request, checked });
            }
            RulesCommand::Find {
                account,
                request,
                rule,
            } => self.find(account, request, rule),
            RulesCommand::Like { request, message } => {
                let like = self.like(message).await?.map(Box::new);
                self.emit(RulesEvent::Like { request, like });
            }
            RulesCommand::Save {
                account,
                id,
                rule,
                also_inbox,
            } => self.save(account, id, rule, also_inbox).await?,
            RulesCommand::UndoMade { id, step } => self.undo_made(id, step).await?,
            RulesCommand::Switch { id, is_on } => {
                if let Some(rule) = self.may_change(id).await? {
                    let done = self.store.switch_rule(id, is_on, Timestamp::now()).await?;
                    self.after(rule.account, done);
                }
            }
            RulesCommand::Delete { id } => {
                if let Some(rule) = self.may_change(id).await? {
                    let at = later(self.pace.undo);
                    let done = self.store.delete_rule(id, at).await?;
                    if done {
                        self.stop_run_of(id);
                        let name = name_of(&rule);
                        self.emit(RulesEvent::Deleted { id, name });
                    }
                    // Once Undo is over it is sent: the look at what was written finds out when.
                    self.after(rule.account, done);
                }
            }
            RulesCommand::UndoDelete { id } => {
                if !self.store.bring_rule_back(id).await? {
                    self.emit(RulesEvent::Gone);
                }
            }
            RulesCommand::Move { id, to } => {
                if let Some(rule) = self.may_change(id).await? {
                    // Where it is already, nothing is to be done.
                    self.store.move_rule(id, to).await?;
                    self.after(rule.account, true);
                }
            }
            RulesCommand::RunNow { id } => match self.store.rule(id).await? {
                Some(rule) if can_run_here(&rule) => self.start_run(&rule),
                _ => self.emit(RulesEvent::Gone),
            },
            RulesCommand::Stop => self.stop_run(),
            RulesCommand::TryAgain { id } => {
                let rule = self.store.rule(id).await?;
                self.store.rule_problem(id, None).await?;
                if let Some(rule) = rule {
                    // At Google the switch went back when it was refused.
                    if rule.at_server && !rule.is_on && rule.problem.is_some() {
                        self.store.switch_rule(id, true, Timestamp::now()).await?;
                    }
                    self.after(rule.account, true);
                }
            }
            RulesCommand::ConfirmWarning { account } => {
                self.store.rule_warning_seen(account).await?;
            }
        }
        Ok(())
    }

    /// The rule, when the user may change it now; else they are told why not.
    async fn may_change(&self, id: RuleId) -> Result<Option<KeptRule>, StoreError> {
        let Some(rule) = self.store.rule(id).await? else {
            self.emit(RulesEvent::Gone);
            return Ok(None);
        };
        let may = !rule.at_server || self.may_change_server(rule.account).await?;
        Ok(may.then_some(rule))
    }

    /// Whether rules at the server of `account` may be changed now; else the user is told why not.
    async fn may_change_server(&self, account: AccountId) -> Result<bool, StoreError> {
        let own = self.accounts.get(&account);
        if own.is_some_and(|own| own.is_forbidden) {
            self.emit(RulesEvent::Forbidden { account });
            return Ok(false);
        }
        let is_microsoft = own.is_some_and(|own| own.server == Some(RulesAt::Microsoft));
        if is_microsoft && !self.store.rule_account(account).await?.is_warned {
            self.emit(RulesEvent::Warn { account });
            return Ok(false);
        }
        Ok(true)
    }

    /// Something of `account`'s rules was changed, or could not be.
    fn after(&mut self, account: AccountId, done: bool) {
        if !done {
            self.emit(RulesEvent::Gone);
        } else if let Some(own) = self.accounts.get_mut(&account) {
            own.sync_at = Some(Instant::now());
        }
    }

    async fn save(
        &mut self,
        account: AccountId,
        id: Option<(RuleId, i64)>,
        rule: Rule<RuleFolder>,
        also_inbox: bool,
    ) -> Result<(), StoreError> {
        let Some(own) = self.accounts.get(&account) else {
            self.emit(RulesEvent::Gone);
            return Ok(());
        };
        let there = match id {
            Some((id, _)) => self.store.rule(id).await?,
            None => None,
        };
        // Nothing was changed, so nothing is written, whatever is thought of the rule by now.
        if let (Some((id, version)), Some(there)) = (id, &there)
            && there.version == version
            && there.account == account
            && there.rule.is_unchanged_from(&rule)
        {
            self.saved(account, id, false, also_inbox).await?;
            return Ok(());
        }
        let server = own.server;
        let folders = self.folder_ids(account).await?;
        let checked = form::check(&rule, server, &folders);
        let Some(runs) = checked.runs else {
            let mistakes = checked.mistakes;
            self.emit(RulesEvent::NotSaved { account, mistakes });
            return Ok(());
        };
        let at_server = runs != RuleHome::Here;
        let was_there = there.is_some_and(|rule| rule.at_server);
        if (at_server || was_there) && !self.may_change_server(account).await? {
            return Ok(());
        }
        // The store tidies up what is new in it, and only that. At Google a rule may have no name, and its sentence is shown.
        let mut rule = rule;
        let is_nameless = rule_text(&rule.name).is_empty();
        if is_nameless && self.server_at(account) != Some(RulesAt::Google) {
            rule.name = checked.sentence;
        }
        let now = Timestamp::now();
        let saved = self
            .store
            .save_rule(account, id, at_server, rule, now)
            .await?;
        let saved = match saved {
            RuleSaved::Kept(saved) => saved,
            RuleSaved::ChangedElsewhere => {
                if let Some((id, _)) = id {
                    self.emit(RulesEvent::ChangedElsewhere { account, id });
                }
                return Ok(());
            }
            RuleSaved::Gone => {
                self.after(account, false);
                return Ok(());
            }
        };
        // It is another rule now than the one that is being run.
        self.stop_run_of(saved);
        self.after(account, true);
        self.saved(account, saved, id.is_none(), also_inbox).await
    }

    /// The rule is kept as the user wants it; `also_inbox`: it is run on the messages there, too.
    async fn saved(
        &mut self,
        account: AccountId,
        saved: RuleId,
        is_new: bool,
        also_inbox: bool,
    ) -> Result<(), StoreError> {
        self.emit(RulesEvent::Saved {
            account,
            id: saved,
            is_new,
        });
        if also_inbox && let Some(rule) = self.store.rule(saved).await? {
            if can_run_here(&rule) {
                self.start_run(&rule);
            } else {
                // Its action is one only the server has, and no server does it to old mail.
                self.emit(RulesEvent::Ran {
                    id: saved,
                    messages: 0,
                    step: None,
                    unread: 0,
                });
            }
        }
        Ok(())
    }

    fn server_at(&self, account: AccountId) -> Option<RulesAt> {
        self.accounts.get(&account).and_then(|own| own.server)
    }

    async fn undo_made(&mut self, id: RuleId, step: Option<StepId>) -> Result<(), StoreError> {
        self.stop_run_of(id);
        if let Some(rule) = self.store.rule(id).await? {
            self.store.delete_rule(id, Timestamp::now()).await?;
            self.after(rule.account, true);
        }
        if let Some(step) = step
            && let Some(undone) = self.store.undo(Some(step)).await?
        {
            self.touched(undone.touched);
        }
        Ok(())
    }

    // ----- The Inbox -----

    /// What a rule for mail like `message` can look for.
    async fn like(&self, message: MessageId) -> Result<Option<RuleLike>, StoreError> {
        let mail = self.store.message(message).await?;
        Ok(mail.map(|mail| RuleLike {
            account: mail.account,
            from: mail
                .from
                .map(|from| RulePerson {
                    // A name that is an address says nothing, and may say something wrong.
                    name: if from.name.looks_like_address() {
                        String::new()
                    } else {
                        from.name.as_str().to_owned()
                    },
                    address: from.address.as_str().to_owned(),
                })
                // What stands there may be no address.
                .filter(|from| from.has_address() || from.has_exchange_address()),
            // A rule may stand at the server, where nobody is to read a word of a subject that is hidden inside.
            word: (!mail.hides_subject)
                .then(|| form::telling_word(mail.subject.as_str()))
                .flatten(),
        }))
    }

    async fn folder_ids(&self, account: AccountId) -> Result<form::FolderIds, StoreError> {
        let folders = self.store.folders(account).await?;
        let ids = folders.into_iter();
        Ok(ids.map(|folder| (folder.id, folder.server_id)).collect())
    }

    fn find(&mut self, account: AccountId, request: u64, rule: Rule<RuleFolder>) {
        let (store, events) = (self.store.clone(), self.events.clone());
        let is_told = form::check(&rule, None, &form::FolderIds::new())
            .not_here
            .is_empty();
        self.tasks.spawn(async move {
            let found = if is_told {
                sort::find::<M>(&store, None, account, &rule, |_, _| {}).await
            } else {
                Ok(sort::Fitting::default())
            };
            let found = match found {
                Ok(found) => {
                    let first = found
                        .look
                        .mails
                        .iter()
                        .take(RuleFound::SHOWN)
                        .map(|mail| mail.id);
                    let first = store.mails_for_rules(first.collect()).await;
                    first.map(|first| (found, first))
                }
                Err(error) => Err(error),
            };
            events.emit(Event::Rules(match found {
                Ok((found, first)) => RulesEvent::Found {
                    request,
                    messages: found.look.mails.iter().map(|mail| mail.id).collect(),
                    first: first
                        .into_iter()
                        .map(|mail| RuleFound {
                            from: mail
                                .from
                                .map_or_else(String::new, |from| from.label().to_owned()),
                            subject: mail.subject,
                        })
                        .collect(),
                    unread: found.unread,
                },
                Err(error) => RulesEvent::Failed(Problem::from_store(&error)),
            }));
            Report::Told
        });
    }

    /// Runs a rule on the Inbox; one that runs already is stopped, with nothing changed.
    fn start_run(&mut self, rule: &KeptRule) {
        self.stop_run();
        let (id, account) = (rule.id, rule.account);
        let is_offline = self.is_offline();
        let Some(own) = self.accounts.get(&account) else {
            return;
        };
        let client = client(&self.clients, account, own, is_offline);
        let (store, events) = (self.store.clone(), self.events.clone());
        let rule = rule.clone();
        let work = self.tasks.spawn(async move {
            let tell = |messages, percent| {
                events.emit(Event::Rules(RulesEvent::Running {
                    id,
                    messages,
                    percent,
                }));
            };
            let ran = sort::run(&store, client.as_ref(), &rule, tell).await;
            Report::Ran(id, Box::new(ran))
        });
        self.run = Some(Run { id, account, work });
    }

    fn stop_run(&mut self) {
        if let Some(run) = self.run.take() {
            run.work.abort();
            self.emit(RulesEvent::Stopped { id: run.id });
        }
    }

    fn stop_run_of(&mut self, id: RuleId) {
        if self.run.as_ref().is_some_and(|run| run.id == id) {
            self.stop_run();
        }
    }

    // ----- Telling -----

    async fn tell(&mut self) {
        if !std::mem::take(&mut self.is_stale) {
            return;
        }
        let Some(account) = self.page else {
            return;
        };
        let page = match self.page_of(account).await {
            Ok(page) => page,
            Err(StoreError::Closed) => return,
            Err(error) => RulesPage {
                state: RulesState::Unavailable(Problem::from_store(&error)),
                ..RulesPage::no_account(account)
            },
        };
        if self.told.as_ref() != Some(&page) {
            self.emit(RulesEvent::Page(Box::new(page.clone())));
            self.told = Some(page);
        }
    }

    async fn page_of(&self, account: AccountId) -> Result<RulesPage, StoreError> {
        let Some(own) = self.accounts.get(&account) else {
            return Ok(RulesPage::no_account(account));
        };
        let was_read = self.store.rule_account(account).await?.read_at.is_some();
        let rules = self.store.rules(account).await?;
        let is_offline = self.is_offline();
        let state = match (&own.problem, own.server) {
            // It is said once, and what is known is shown.
            (Some(problem), Some(_)) if problem.reason != ProblemReason::Offline => {
                RulesState::Unavailable(problem.clone())
            }
            (_, Some(_)) if !was_read && !is_offline => RulesState::Reading,
            _ => RulesState::Ready,
        };
        Ok(RulesPage {
            account,
            server: own.server,
            state,
            rules: rules
                .into_iter()
                .map(|rule| line(rule, own.server))
                .collect(),
            is_offline,
            is_forbidden: own.is_forbidden,
        })
    }
}

fn line(kept: KeptRule, server: Option<RulesAt>) -> RuleRow {
    let is_google = server == Some(RulesAt::Google);
    let runs = match (kept.at_server, is_google) {
        (false, _) => RuleHome::Here,
        (true, true) => RuleHome::Google,
        (true, false) => RuleHome::Microsoft,
    };
    let is_fixed = kept.lock == Some(RuleLock::ReadOnly);
    RuleRow {
        id: kept.id,
        name: kept.rule.name.clone(),
        sentence: form::sentence(&kept.rule),
        runs,
        is_on: kept.is_on,
        // Off is deleted at Google, and what my-mail has no words for could not be made again.
        can_switch: !is_fixed && (kept.lock.is_none() || !is_google),
        can_delete: !is_fixed,
        can_run_now: can_run_here(&kept),
        version: kept.version,
        lock: kept.lock,
        problem: kept.problem,
        is_waiting: !kept.is_sent,
        rule: kept.rule,
    }
}

/// Whether this computer can do what the rule does.
fn can_run_here(rule: &KeptRule) -> bool {
    rule.lock.is_none()
        && !rule.is_folder_gone()
        && mail_actions(&rule.rule).is_some_and(|actions| !actions.is_empty())
        && form::lines_not_here(&rule.rule).is_empty()
}

fn name_of(rule: &KeptRule) -> String {
    if rule.rule.name.is_empty() {
        form::sentence(&rule.rule)
    } else {
        rule.rule.name.clone()
    }
}

/// The client of an account; `None` without a connection.
fn client<M: Mailbox>(
    clients: &Clients<M>,
    id: AccountId,
    own: &Own<M>,
    is_offline: bool,
) -> Option<Client<M>> {
    if is_offline {
        return None;
    }
    clients.mailbox(id, &own.mailbox).ok()
}

fn later(wait: Duration) -> Timestamp {
    let wait = i64::try_from(wait.as_millis()).unwrap_or(i64::MAX);
    Timestamp::from_unix_millis(Timestamp::now().unix_millis().saturating_add(wait))
}

/// The moment of `at` on the clock timers go by.
fn until(at: Timestamp) -> Instant {
    let wait = at
        .unix_millis()
        .saturating_sub(Timestamp::now().unix_millis());
    let wait = Duration::from_millis(u64::try_from(wait).unwrap_or(0));
    Instant::now() + wait.min(LOOK_AGAIN)
}

impl<M> Own<M> {
    fn new(mailbox: M, server: Option<RulesAt>) -> Self {
        let now = Some(Instant::now());
        Self {
            mailbox,
            server,
            syncing: None,
            sorting: None,
            sync_at: now,
            delete_at: None,
            lists: true,
            // Mail that came while my-mail was closed, or that waited when it ended.
            sort_at: now,
            problem: None,
            is_forbidden: false,
        }
    }

    fn wants_list(&mut self) {
        self.lists = true;
        self.sync_at = Some(Instant::now());
    }

    fn stop(&self) {
        for work in [&self.syncing, &self.sorting].into_iter().flatten() {
            work.abort();
        }
    }
}
