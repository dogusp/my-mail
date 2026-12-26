//! What the user does to mail, in the hub: the commands of `docs/ARCHITECTURE.md` §9.6, what is told
//! after them and after the server answered, and the snoozed messages whose time has come.
//!
//! The store applies an action at once and keeps it for the server; the engines send it. The hub
//! only passes on: it names the lists, keeps the one open question, and tells what changed right
//! away, without the pause that gathers what the sync finds.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use my_mail_model::{
    AccountId, ConfirmFolderError, ConfirmedFolders, FolderId, FolderRole, LabelId, MailAction,
    MessageId, ServerId, StepId, Timestamp,
};
use my_mail_store::{Acted, Chosen, Deletion, LongWait, StepFailure, StoreError, Touched};
use tokio::time::Instant;

use super::super::Mailbox;
use super::super::actions::{
    AccountCategories, ActionCommand, ActionEvent, ActionUndone, CategoryProblem, FolderProblem,
    MOST_DRAGGED, NamedFolder, Question, QuestionId, Selection, SelectionFacts, UndoHistory,
    WaitingChanges,
};
use super::super::view::MailEvent;
use super::{Hub, unreadable};
use crate::accounts::error_details;
use crate::{notify, reading, storage};

/// The longest wait before the snoozed messages are looked at again: the computer may have slept
/// meanwhile, or its clock been set, which no timer notices.
const LOOK_AGAIN: Duration = Duration::from_mins(1);

/// What waits for longer than this is said also where nothing is known to be wrong (DESIGN §3.1).
const LONG: Duration = Duration::from_hours(24);

/// The state of the actions.
#[derive(Debug, Default)]
pub(super) struct Acting {
    /// The question asked last, until it is answered.
    question: Option<(QuestionId, Deletion)>,
    questions: u64,
    /// What was told last.
    waiting: Option<WaitingChanges>,
    long: Vec<LongWait>,
    /// That is told again, also when it is the same.
    long_again: bool,
    history: Option<UndoHistory>,
    /// Somebody shows what failed. The core runs before the interface is there.
    is_heard: bool,
    /// What was said in this run to have failed, and the user has not seen yet.
    failures: BTreeMap<StepId, StepFailure>,
    categories: BTreeMap<AccountId, AccountCategories>,
}

impl Acting {
    /// Tell everything again.
    pub(super) fn forget_told(&mut self) {
        self.waiting = None;
        self.long_again = true;
        self.history = None;
        self.categories.clear();
    }

    /// `account` is not shown any more.
    pub(super) fn account_left(&mut self, account: AccountId) {
        self.categories.remove(&account);
    }
}

impl<M: Mailbox> Hub<M> {
    /// The first thing in a run: the history is of the run before.
    pub(super) async fn begin_acting(&mut self) {
        if let Err(error) = self.store.clear_history().await {
            tracing::warn!(%error, "the undo history of the last run could not be cleared");
        }
        self.stale.steps = true;
        self.wake().await;
    }

    fn did(&self, event: ActionEvent) {
        self.emit(MailEvent::Did(event));
    }

    /// The messages a selection names; `None` when its list is not the open one.
    fn chosen(&self, selection: Selection) -> Option<Chosen> {
        let view = |list| {
            self.open
                .as_ref()
                .filter(|open| open.list == list)
                .map(|open| open.view)
        };
        Some(match selection {
            Selection::Messages(ids) => Chosen::Messages(ids),
            Selection::Rows {
                list,
                rows,
                messages,
                up_to,
            } => Chosen::Rows {
                view: view(list)?,
                rows,
                messages,
                up_to,
            },
            Selection::AllBut {
                list,
                rows,
                messages,
                up_to,
            } => Chosen::AllBut {
                view: view(list)?,
                rows,
                messages,
                up_to,
            },
        })
    }

    pub(super) async fn act(&mut self, command: ActionCommand) {
        match command {
            ActionCommand::DescribeSelection { request, selection } => {
                let facts = self.describe(selection).await;
                self.did(ActionEvent::Selection { request, facts });
            }
            ActionCommand::NameMessages { request, selection } => {
                let messages = self.name_messages(selection).await;
                self.did(ActionEvent::MessagesNamed { request, messages });
            }
            ActionCommand::NameFolders {
                request,
                account,
                folders,
            } => {
                let result = self.name_folders(account, folders).await;
                if let Err(problem) = &result {
                    tracing::debug!(?problem, "the folders were not named");
                }
                self.did(ActionEvent::FoldersNamed { request, result });
            }
            ActionCommand::Act { selection, action } => {
                if let Some(chosen) = self.chosen(selection) {
                    self.act_on(chosen, action).await;
                }
            }
            ActionCommand::Undo { step } => self.undo(step).await,
            ActionCommand::Listen => {
                self.acting.is_heard = true;
                self.stale.steps = true;
                self.tell_at = Some(Instant::now());
            }
            ActionCommand::Seen { failure } => {
                match self.store.failure_was_told(failure).await {
                    Ok(()) => {
                        self.acting.failures.remove(&failure);
                    }
                    // It is said once more after the next start, and not before.
                    Err(error) => {
                        tracing::warn!(%error, "it could not be written down that the user was told");
                    }
                }
            }
            ActionCommand::TryAgain { failure } => {
                let acted = self.store.try_again(failure).await;
                self.acted(acted);
            }
            ActionCommand::Answer { question, yes } => self.answer(question, yes).await,
            ActionCommand::AlwaysForSender { step } => {
                match self.store.always_for_sender(step).await {
                    Ok(0) => {}
                    Ok(_) => self.after(&Touched::default()),
                    Err(error) => self.not_done(&error),
                }
            }
            ActionCommand::MarkAllRead { scope } => {
                let acted = self.store.mark_all_read(scope).await;
                self.acted(acted);
            }
            ActionCommand::MarkAccountRead { account } => {
                let acted = self.store.mark_account_read(account).await;
                self.acted(acted);
            }
            ActionCommand::EmptyFolder { folder } => {
                let acted = self.store.empty_folder(folder).await;
                self.acted(acted);
            }
            organising => self.organise(organising).await,
        }
    }

    /// The commands about folders and categories themselves.
    async fn organise(&mut self, command: ActionCommand) {
        match command {
            ActionCommand::DeleteFolder { folder } => self.delete_folder(folder).await,
            ActionCommand::CreateFolder {
                request,
                account,
                parent,
                name,
                then_move,
            } => {
                let then_move = then_move.and_then(|selection| self.chosen(selection));
                let created = self
                    .store
                    .create_folder(account, parent, name, then_move)
                    .await;
                let created = created.map(|made| made.map(|(folder, acted)| (Some(folder), acted)));
                self.folder_answer(request, None, created);
            }
            ActionCommand::RenameFolder {
                request,
                folder,
                name,
            } => {
                let renamed = self.store.rename_folder(folder, name).await;
                let renamed = renamed.map(|done| done.map(|acted| (None, acted)));
                self.folder_answer(request, Some(folder), renamed);
            }
            ActionCommand::MoveFolder {
                request,
                folder,
                parent,
            } => {
                let moved = self.store.move_folder(folder, parent).await;
                let moved = moved.map(|done| done.map(|acted| (None, acted)));
                self.folder_answer(request, Some(folder), moved);
            }
            ActionCommand::CreateCategory {
                request,
                account,
                name,
                colour,
                add_to,
            } => {
                let add_to = add_to.and_then(|selection| self.chosen(selection));
                let created = self
                    .store
                    .create_category(account, name, colour, add_to)
                    .await;
                let result = match created {
                    Ok(Ok(acted)) => {
                        self.stale.categories.insert(account);
                        self.acted(Ok(acted));
                        Ok(())
                    }
                    Ok(Err(problem)) => Err(problem.into()),
                    Err(error) => {
                        tracing::warn!(%error, "a category could not be created");
                        Err(CategoryProblem::from(&error))
                    }
                };
                self.did(ActionEvent::CategoryAnswer { request, result });
            }
            ActionCommand::RecolourCategory {
                account,
                name,
                colour,
            } => {
                let changed = self
                    .store
                    .change_category(account, name, Some(colour))
                    .await;
                self.category_changed(account, changed);
            }
            ActionCommand::ShowLabels { account, labels } => {
                self.show_labels(account, labels).await;
            }
            ActionCommand::DeleteCategory { account, name } => {
                let changed = self.store.change_category(account, name, None).await;
                self.category_changed(account, changed);
            }
            // `act` did these.
            ActionCommand::DescribeSelection { .. }
            | ActionCommand::NameMessages { .. }
            | ActionCommand::NameFolders { .. }
            | ActionCommand::Act { .. }
            | ActionCommand::Undo { .. }
            | ActionCommand::Listen
            | ActionCommand::Seen { .. }
            | ActionCommand::TryAgain { .. }
            | ActionCommand::Answer { .. }
            | ActionCommand::AlwaysForSender { .. }
            | ActionCommand::MarkAllRead { .. }
            | ActionCommand::MarkAccountRead { .. }
            | ActionCommand::EmptyFolder { .. } => {}
        }
    }

    async fn delete_folder(&mut self, folder: FolderId) {
        match self.store.delete_folder(folder).await {
            Ok(Ok(acted)) => self.acted(Ok(acted)),
            // The menus offer it for no such folder: it went, or got its role, a moment ago,
            // and the pane says so.
            Ok(Err(problem)) => {
                tracing::debug!(%problem, "a folder was not deleted");
                self.after(&Touched::default());
            }
            Err(error) => self.not_done(&error),
        }
    }

    /// The labels the folder pane shows; the list of them is told again in any case.
    async fn show_labels(&mut self, account: AccountId, labels: Vec<(LabelId, bool)>) {
        if let Err(error) = self.store.show_labels(account, labels).await {
            self.not_done(&error);
        }
        self.stale.categories.insert(account);
        self.schedule();
    }

    async fn describe(&self, selection: Selection) -> SelectionFacts {
        let Some(chosen) = self.chosen(selection) else {
            return SelectionFacts::default();
        };
        match self.store.describe(chosen).await {
            Ok(facts) => facts,
            Err(error) => {
                unreadable(&error);
                SelectionFacts::default()
            }
        }
    }

    async fn name_messages(&self, selection: Selection) -> Vec<MessageId> {
        let Some(chosen) = self.chosen(selection) else {
            return Vec::new();
        };
        match self.store.name_chosen(chosen, MOST_DRAGGED).await {
            Ok(messages) => messages.unwrap_or_default(),
            Err(error) => {
                unreadable(&error);
                Vec::new()
            }
        }
    }

    async fn act_on(&mut self, chosen: Chosen, action: MailAction) {
        let categories = matches!(action, MailAction::Categories { .. });
        let acted = self.store.act(chosen, action).await;
        if categories && let Ok(acted) = &acted {
            self.stale.categories.extend(&acted.touched.accounts);
        }
        self.acted(acted);
    }

    async fn undo(&mut self, step: Option<StepId>) {
        match self.store.undo(step).await {
            Ok(Some(undone)) => {
                // Categories may have been part of it.
                self.stale.categories.extend(self.running.keys());
                // A folder that stays, and nothing that came back: that is a failure, told as one.
                if undone.messages > 0 || !undone.folder_stays {
                    self.did(ActionEvent::Undone(ActionUndone {
                        kind: undone.kind,
                        messages: undone.messages,
                        account: undone.account,
                        back_in: undone.back_in,
                    }));
                }
                self.after(&undone.touched);
            }
            // Its toast outlived it: what can be undone is told again.
            Ok(None) => {
                self.acting.history = None;
                self.after(&Touched::default());
            }
            Err(error) => self.not_done(&error),
        }
    }

    async fn answer(&mut self, question: QuestionId, yes: bool) {
        // An answer to an older question must not delete what the newer one is about.
        if self
            .acting
            .question
            .as_ref()
            .is_none_or(|(asked, _)| *asked != question)
        {
            return;
        }
        let Some((_, deletion)) = self.acting.question.take() else {
            return;
        };
        if yes {
            let acted = self.store.delete_forever(deletion).await;
            self.acted(acted);
        }
    }

    /// Tells what came of an action.
    fn acted(&mut self, acted: Result<Acted, StoreError>) {
        match acted {
            Ok(acted) => {
                if let Some(done) = acted.done {
                    self.did(ActionEvent::Done(done.into()));
                }
                if let Some(deletion) = acted.ask {
                    self.acting.questions += 1;
                    let question = QuestionId(self.acting.questions);
                    self.did(ActionEvent::Ask(Question::about(question, &deletion)));
                    self.acting.question = Some((question, deletion));
                }
                self.after(&acted.touched);
            }
            Err(error) => self.not_done(&error),
        }
    }

    fn not_done(&mut self, error: &StoreError) {
        tracing::warn!(%error, "what the user did could not be kept; nothing was changed");
        self.did(ActionEvent::NotDone {
            details: error_details(error),
        });
        self.after(&Touched::default());
    }

    fn folder_answer(
        &mut self,
        request: u64,
        folder: Option<my_mail_model::FolderId>,
        done: Result<
            Result<(Option<my_mail_model::FolderId>, Acted), my_mail_store::FolderProblem>,
            StoreError,
        >,
    ) {
        let result = match done {
            Ok(Ok((created, acted))) => {
                self.acted(Ok(acted));
                // A created folder is always named; the others are the ones asked about.
                created.or(folder).ok_or(FolderProblem::Gone)
            }
            Ok(Err(problem)) => Err(problem.into()),
            Err(error) => {
                tracing::warn!(%error, "a folder could not be created or changed");
                Err(FolderProblem::from(&error))
            }
        };
        self.did(ActionEvent::FolderAnswer { request, result });
    }

    /// The new folders are made first: a role can only be given to a folder that is there.
    async fn name_folders(
        &mut self,
        account: AccountId,
        folders: Vec<(FolderRole, NamedFolder)>,
    ) -> Result<(), FolderProblem> {
        let mut roles = BTreeSet::new();
        let mut ids = BTreeSet::new();
        for (role, folder) in &folders {
            if !ConfirmedFolders::ROLES.contains(role) {
                return Err(FolderProblem::Standard);
            }
            let is_new = match folder {
                NamedFolder::This(id) => ids.insert(*id),
                NamedFolder::New(_) => true,
            };
            if !roles.insert(*role) || !is_new {
                return Err(FolderProblem::NamedTwice);
            }
        }
        // Those that are there are looked up before anything is made.
        let mut named = Vec::new();
        for id in ids {
            named.push((id, self.server_id(account, id).await?));
        }
        let mut confirmed = Vec::new();
        for (role, folder) in folders {
            let server_id = match folder {
                NamedFolder::This(id) => named
                    .iter()
                    .find_map(|(one, server_id)| (*one == id).then(|| server_id.clone())),
                NamedFolder::New(name) => {
                    let made = self.store.create_folder(account, None, name, None).await;
                    let (id, acted) = made.map_err(|error| FolderProblem::from(&error))??;
                    self.acted(Ok(acted));
                    Some(self.server_id(account, id).await?)
                }
            };
            confirmed.push((role, server_id.ok_or(FolderProblem::Gone)?));
        }
        let confirmed = ConfirmedFolders::new(confirmed).map_err(|error| match error {
            ConfirmFolderError::Role => FolderProblem::Standard,
            ConfirmFolderError::Twice => FolderProblem::NamedTwice,
        })?;
        self.store
            .set_confirmed_folders(account, confirmed)
            .await
            .map_err(|error| FolderProblem::from(&error))?;
        self.after(&Touched {
            accounts: BTreeSet::from([account]),
            ..Touched::default()
        });
        Ok(())
    }

    /// What the server calls a folder of `account`.
    async fn server_id(
        &self,
        account: AccountId,
        folder: FolderId,
    ) -> Result<ServerId, FolderProblem> {
        match self.store.folder(folder).await {
            Ok(Some(found)) if found.account == account => Ok(found.server_id),
            Ok(_) => Err(FolderProblem::Gone),
            Err(error) => Err(FolderProblem::from(&error)),
        }
    }

    fn category_changed(
        &mut self,
        account: AccountId,
        changed: Result<Result<Acted, my_mail_store::CategoryProblem>, StoreError>,
    ) {
        // The list is told again whatever came of it: what the user sees is then what there is.
        self.acting.categories.remove(&account);
        self.stale.categories.insert(account);
        self.labels_changed();
        match changed {
            Ok(Ok(acted)) => self.acted(Ok(acted)),
            Ok(Err(problem)) => {
                tracing::debug!(%problem, "a category was not changed");
                self.after(&Touched::default());
            }
            Err(error) => self.not_done(&error),
        }
    }

    /// Something was done here: it is told at once and sent.
    fn after(&mut self, touched: &Touched) {
        self.touched(touched);
        for engine in self.engines() {
            engine.changed();
        }
        // Commands that wait already come first, so a held key is told once for several.
        self.tell_at = Some(Instant::now());
    }

    /// Notes what is no longer as it was told.
    pub(super) fn touched(&mut self, touched: &Touched) {
        self.stale.steps = true;
        if touched.is_empty() {
            return;
        }
        self.stale.folders.extend(&touched.accounts);
        self.stale.favourites = true;
        if let Some(open) = &mut self.open {
            let changed: Vec<_> = touched.messages.iter().copied().collect();
            open.changes.changed(&changed);
            open.changes.removed(&touched.removed);
            self.stale.list = true;
        }
        self.tell_reading();
    }

    /// The open message follows.
    pub(super) fn tell_reading(&self) {
        if let Some(reading) = &self.news.reading {
            // It ends only with the core.
            let _ = reading.send(reading::Input::Changed);
        }
        if let Some(storage) = &self.news.storage {
            let _ = storage.send(storage::Input::Changed);
        }
    }

    // ----- Snoozed messages -----

    /// Brings back what is due, and plans the next look.
    pub(super) async fn wake(&mut self) {
        match self.store.wake(Timestamp::now()).await {
            Ok(woken) if woken.is_empty() => {}
            Ok(woken) => {
                // What came back is told of like mail that came in; once, whosever it is.
                if let Some(account) = woken.accounts.first() {
                    self.tell_notify(notify::Input::Came {
                        account: *account,
                        messages: woken.messages.iter().copied().collect(),
                    });
                }
                self.after(&woken);
            }
            Err(error) => {
                unreadable(&error);
            }
        }
        // What is due and did not come back cannot yet: its folder list or its row is not here.
        self.plan_wake(LOOK_AGAIN).await;
        if let Err(error) = self.tell_long().await {
            unreadable(&error);
        }
    }

    async fn tell_long(&mut self) -> Result<(), StoreError> {
        let now = Timestamp::now().unix_millis();
        let long = i64::try_from(LONG.as_millis()).unwrap_or(i64::MAX);
        let before = Timestamp::from_unix_millis(now.saturating_sub(long));
        let waits = self.store.waiting_since(before).await?;
        if std::mem::take(&mut self.acting.long_again) || self.acting.long != waits {
            self.acting.long.clone_from(&waits);
            self.did(ActionEvent::WaitsLong(waits));
        }
        Ok(())
    }

    /// Plans when to look for snoozed messages next: at the earliest time there is, or after `overdue`
    /// when that has passed.
    async fn plan_wake(&mut self, overdue: Duration) {
        let next = match self.store.next_wake().await {
            Ok(next) => next,
            Err(error) => {
                unreadable(&error);
                None
            }
        };
        let left = next.map_or(LOOK_AGAIN, |next| {
            let millis = next
                .unix_millis()
                .saturating_sub(Timestamp::now().unix_millis());
            u64::try_from(millis).map_or(overdue, Duration::from_millis)
        });
        self.wake_at = Instant::now() + left.min(LOOK_AGAIN);
    }

    // ----- Telling -----

    /// Tells the failures, what waits, what can be undone and the categories, as far as they
    /// changed. `false` when some could not be read: they stay stale.
    pub(super) async fn tell_acting(&mut self) -> bool {
        let mut read = true;
        if std::mem::take(&mut self.stale.steps)
            && let Err(error) = self.tell_steps().await
        {
            self.stale.steps = unreadable(&error);
            read = false;
        }
        for account in std::mem::take(&mut self.stale.categories) {
            if !self.running.contains_key(&account) {
                continue;
            }
            let read_now = async {
                let tags = self.store.capabilities(account).await?.tags;
                Ok((tags, self.store.categories(account).await?))
            };
            match read_now.await {
                Ok((tags, categories)) => {
                    let now = AccountCategories {
                        account,
                        tags,
                        categories,
                    };
                    if self.acting.categories.get(&account) != Some(&now) {
                        self.acting.categories.insert(account, now.clone());
                        self.did(ActionEvent::Categories(now));
                    }
                }
                // Its removal is being finished.
                Err(StoreError::NotFound { .. }) => {}
                Err(error) => {
                    if unreadable(&error) {
                        self.stale.categories.insert(account);
                    }
                    read = false;
                }
            }
        }
        read
    }

    async fn tell_steps(&mut self) -> Result<(), StoreError> {
        // Also before anybody listens: what a rule could not do is noted with the rule by this.
        let failures = self.store.failures().await?;
        let is_heard = self.acting.is_heard;
        for failure in failures.into_iter().filter(|_| is_heard) {
            // It stays among them until the user has seen it, and may have failed once more since.
            let said = self.acting.failures.insert(failure.step, failure.clone());
            if said.as_ref() != Some(&failure) {
                self.did(ActionEvent::Failed(failure.into()));
            }
        }
        let waiting = WaitingChanges {
            changes: self.store.waiting_steps().await?,
        };
        if self.acting.waiting != Some(waiting) {
            self.acting.waiting = Some(waiting);
            self.did(ActionEvent::Waiting(waiting));
        }
        self.tell_long().await?;
        let history = UndoHistory {
            newest: self.store.undoable().await?,
        };
        if self.acting.history.as_ref() != Some(&history) {
            self.acting.history = Some(history.clone());
            self.did(ActionEvent::History(history));
        }
        // Its time may have passed while this was told: then it comes back right after.
        self.plan_wake(Duration::ZERO).await;
        Ok(())
    }
}
