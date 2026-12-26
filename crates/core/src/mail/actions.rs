//! What the user does to mail, as the interface sends it and as it is told what came of it
//! (`docs/ARCHITECTURE.md` §9.6). The rules are the store's; this module only names lists and questions
//! the way the interface knows them.

use my_mail_model::{
    AccountId, ActionKind, CategoryColour, CategoryName, FailureReason, FolderId, FolderName,
    FolderRole, LabelId, MailAction, MessageId, StepId, Subject, Tags,
};
use my_mail_store::{
    ChosenFacts, Deletion, HistoryStep, LongWait, StepDone, StepFailure, StoreError,
};

use super::view::ListId;
use crate::accounts::error_details;

/// So many messages can be dragged out of my-mail at once.
pub const MOST_DRAGGED: usize = 100;

/// Which messages. "Select all" names what it leaves out, so nobody lists 100 000 ids.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selection {
    /// Exactly these, wherever they are.
    Messages(Vec<MessageId>),
    /// Rows of the open list, and single messages.
    Rows {
        /// The list. One that is not the open one selects nothing.
        list: ListId,
        /// Its rows, named by their messages. In a list of conversations each stands for the messages
        /// it counts.
        rows: Vec<MessageId>,
        /// Messages selected one by one, inside expanded conversations.
        messages: Vec<MessageId>,
        /// The last [`SelectionFacts::up_to`](ChosenFacts::up_to) heard: what came in after it is
        /// not touched.
        up_to: Option<MessageId>,
    },
    /// Everything the open list holds, but for these.
    AllBut {
        /// The list.
        list: ListId,
        /// The rows left out.
        rows: Vec<MessageId>,
        /// The messages left out.
        messages: Vec<MessageId>,
        /// As in [`Selection::Rows`].
        up_to: Option<MessageId>,
    },
}

/// What is known about a selection.
pub type SelectionFacts = ChosenFacts;

/// The interface's number for a question it was asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct QuestionId(pub u64);

/// A command about what the user does to mail ([`MailCommand::Do`](super::MailCommand::Do)).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ActionCommand {
    /// Say what is known about a selection. Always answered, with [`ActionEvent::Selection`].
    DescribeSelection {
        /// The interface's number for the request, repeated in the answer.
        request: u64,
        /// The selection.
        selection: Selection,
    },
    /// Say which messages a selection has, to drag them out of my-mail. Always answered, with
    /// [`ActionEvent::MessagesNamed`].
    NameMessages {
        /// The interface's number for the request, repeated in the answer.
        request: u64,
        /// The selection.
        selection: Selection,
    },
    /// Do something to messages: at once here, then on the server.
    Act {
        /// To these.
        selection: Selection,
        /// This.
        action: MailAction,
    },
    /// Take a step back; `None`: the newest one.
    Undo {
        /// The step.
        step: Option<StepId>,
    },
    /// Whoever shows what failed is there: every [`ActionEvent::Failed`] that nobody was told of comes now, and none before.
    Listen,
    /// The user was told of a failure. Until then it comes again in every run.
    Seen {
        /// The step of the [`ActionFailed`].
        failure: StepId,
    },
    /// Do again what a step could not.
    TryAgain {
        /// The step of the [`ActionFailed`].
        failure: StepId,
    },
    /// The answer to a [`Question`].
    Answer {
        /// The question; an older one than the last is not answered any more.
        question: QuestionId,
        /// Delete them, or not.
        yes: bool,
    },
    /// After a move to Focused or Other: future mail of the senders goes there too.
    AlwaysForSender {
        /// The step that moved.
        step: StepId,
    },
    /// Mark everything in a folder or a favourite as read.
    MarkAllRead {
        /// Which.
        scope: my_mail_model::ListScope,
    },
    /// Empty a folder.
    EmptyFolder {
        /// The folder.
        folder: FolderId,
    },
    /// Create a folder. Answered with [`ActionEvent::FolderAnswer`].
    CreateFolder {
        /// The interface's number for the request, repeated in the answer.
        request: u64,
        /// In this account,
        account: AccountId,
        /// inside this folder; `None`: at the top.
        parent: Option<FolderId>,
        /// Its name, as typed.
        name: String,
        /// Moved into it in the same step.
        then_move: Option<Selection>,
    },
    /// Say which folder of an account is which ("Which folder is which?", `docs/DESIGN.md` §3.33), in place of what was said
    /// before; a role that is not named is the server's to say. The guesses are the roles in
    /// [`MailEvent::Folders`](crate::MailEvent::Folders). Answered with [`ActionEvent::FoldersNamed`].
    NameFolders {
        /// The interface's number for the request, repeated in the answer.
        request: u64,
        /// The account.
        account: AccountId,
        /// Sent mail, drafts, deleted mail, junk and the archive, each with its folder.
        folders: Vec<(FolderRole, NamedFolder)>,
    },
    /// Mark everything in every folder of an account as read.
    MarkAccountRead {
        /// The account.
        account: AccountId,
    },
    /// Rename a folder. Answered with [`ActionEvent::FolderAnswer`].
    RenameFolder {
        /// As in [`ActionCommand::CreateFolder`].
        request: u64,
        /// The folder.
        folder: FolderId,
        /// Its new name, as typed.
        name: String,
    },
    /// Move a folder. Answered with [`ActionEvent::FolderAnswer`].
    MoveFolder {
        /// As in [`ActionCommand::CreateFolder`].
        request: u64,
        /// The folder.
        folder: FolderId,
        /// Into this one; `None`: to the top.
        parent: Option<FolderId>,
    },
    /// Delete a folder.
    DeleteFolder {
        /// The folder.
        folder: FolderId,
    },
    /// Add a category to an account's list. Answered with [`ActionEvent::CategoryAnswer`].
    CreateCategory {
        /// The interface's number for the request, repeated in the answer.
        request: u64,
        /// The account.
        account: AccountId,
        /// Its name, as typed.
        name: String,
        /// Its colour.
        colour: CategoryColour,
        /// Given to these in the same step.
        add_to: Option<Selection>,
    },
    /// Give a category another colour.
    RecolourCategory {
        /// The account.
        account: AccountId,
        /// The category.
        name: CategoryName,
        /// The colour.
        colour: CategoryColour,
    },
    /// Show labels of an account in the folder pane (`true`) or hide them there ("Labels in the folder list"). The answer is
    /// [`ActionEvent::Categories`], where each says whether it is shown.
    ShowLabels {
        /// The account.
        account: AccountId,
        /// Those that change.
        labels: Vec<(LabelId, bool)>,
    },
    /// Take a category off an account's list. Messages keep its name.
    DeleteCategory {
        /// The account.
        account: AccountId,
        /// The category.
        name: CategoryName,
    },
}

/// What came of what the user did ([`MailEvent::Did`](super::MailEvent::Did)).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ActionEvent {
    /// What is known about a selection.
    Selection {
        /// The request's number.
        request: u64,
        /// The facts; those of nothing when the list is not open, or cannot be read.
        facts: SelectionFacts,
    },
    /// The messages of a selection.
    MessagesNamed {
        /// The request's number.
        request: u64,
        /// The messages. None when there are more than [`MOST_DRAGGED`], when one is only on this computer, or when the
        /// list is not open or cannot be read.
        messages: Vec<MessageId>,
    },
    /// Something was done.
    Done(ActionDone),
    /// A step was taken back.
    Undone(ActionUndone),
    /// A step, or a part of it, failed for good: those messages are back as the server has them.
    Failed(ActionFailed),
    /// The mail database refused: nothing was changed.
    NotDone {
        /// The technical detail.
        details: String,
    },
    /// Something that cannot be taken back waits for a yes.
    Ask(Question),
    /// What came of creating, renaming or moving a folder.
    FolderAnswer {
        /// The request's number.
        request: u64,
        /// The folder, or why not.
        result: Result<FolderId, FolderProblem>,
    },
    /// What came of saying which folder is which.
    FoldersNamed {
        /// The request's number.
        request: u64,
        /// Why not. Nothing was said about any folder then; folders made for it stay.
        result: Result<(), FolderProblem>,
    },
    /// What came of creating a category.
    CategoryAnswer {
        /// The request's number.
        request: u64,
        /// Why not.
        result: Result<(), CategoryProblem>,
    },
    /// An account's categories changed.
    Categories(AccountCategories),
    /// How much the server does not have yet changed.
    Waiting(WaitingChanges),
    /// What has waited for more than a day, by accounts, the longest wait first: also changes in calendars and to contacts. It is looked at
    /// once a minute, as nothing happens when a day is over.
    WaitsLong(Vec<LongWait>),
    /// What `Ctrl+Z` takes back changed.
    History(UndoHistory),
}

impl ActionEvent {
    /// The event's name without its contents, for logs.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Selection { .. } => "Mail::Selection",
            Self::MessagesNamed { .. } => "Mail::MessagesNamed",
            Self::Done(_) => "Mail::Done",
            Self::Undone(_) => "Mail::Undone",
            Self::Failed(_) => "Mail::Failed",
            Self::NotDone { .. } => "Mail::NotDone",
            Self::Ask(_) => "Mail::Ask",
            Self::FolderAnswer { .. } => "Mail::FolderAnswer",
            Self::FoldersNamed { .. } => "Mail::FoldersNamed",
            Self::CategoryAnswer { .. } => "Mail::CategoryAnswer",
            Self::Categories(_) => "Mail::Categories",
            Self::Waiting(_) => "Mail::Waiting",
            Self::WaitsLong(_) => "Mail::WaitsLong",
            Self::History(_) => "Mail::History",
        }
    }
}

/// A step that was done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionDone {
    /// The step, for its Undo.
    pub step: StepId,
    /// What it was.
    pub kind: ActionKind,
    /// How many messages it changed.
    pub messages: u32,
    /// The subject, of one message.
    pub subject: Option<Subject>,
    /// The account it was done in; `None` when there were several. What is a category at one is a label at another
    /// ([`Capabilities::tags`](my_mail_model::Capabilities)).
    pub account: Option<AccountId>,
    /// Whether a toast says so. Reading or flagging one message shows in its row.
    pub toast: bool,
    /// Whether it can be undone.
    pub undo: bool,
    /// Whether the toast offers "Always for this sender".
    pub always_for: bool,
}

impl From<StepDone> for ActionDone {
    fn from(done: StepDone) -> Self {
        let in_the_row = matches!(done.kind, ActionKind::Read(_) | ActionKind::Flag(_));
        Self {
            toast: done.messages > 1 || !in_the_row,
            always_for: done.undo && matches!(done.kind, ActionKind::Focus(_)),
            step: done.step,
            kind: done.kind,
            messages: done.messages,
            subject: done.subject,
            account: done.account,
            undo: done.undo,
        }
    }
}

/// A step that was taken back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionUndone {
    /// What it was.
    pub kind: ActionKind,
    /// How many messages changed back.
    pub messages: u32,
    /// The account; `None` when there were several.
    pub account: Option<AccountId>,
    /// The folder they are back in, when it is one.
    pub back_in: Option<FolderName>,
}

/// What failed of a step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionFailed {
    /// The step, for [`ActionCommand::TryAgain`].
    pub failure: StepId,
    /// What it was.
    pub kind: ActionKind,
    /// How many messages it failed for; 0 when it was about a folder, a category or a sender.
    pub failed: u32,
    /// Of how many.
    pub messages: u32,
    /// The subject, of one message.
    pub subject: Option<Subject>,
    /// The account, when it is one; `None` also for a folder.
    pub account: Option<AccountId>,
    /// The folder the messages are back in, when it is one.
    pub back_in: Option<FolderName>,
    /// Why.
    pub reason: FailureReason,
    /// Whether trying again can help.
    pub try_again: bool,
    /// The technical detail.
    pub details: Option<String>,
}

impl From<StepFailure> for ActionFailed {
    fn from(failure: StepFailure) -> Self {
        Self {
            failure: failure.step,
            kind: failure.kind,
            failed: failure.failed,
            messages: failure.messages,
            subject: failure.subject,
            account: failure.account,
            back_in: failure.back_in,
            reason: failure.reason,
            try_again: my_mail_store::can_try_again(failure.reason),
            details: failure.details,
        }
    }
}

/// Something that cannot be taken back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    /// Its number, for [`ActionCommand::Answer`]. A newer question replaces it.
    pub question: QuestionId,
    /// What it is about.
    pub kind: QuestionKind,
    /// How many messages are deleted when the answer is yes: exactly these, whatever comes in
    /// meanwhile.
    pub messages: u32,
}

/// What a [`Question`] is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuestionKind {
    /// Messages.
    Messages,
    /// Everything in a folder.
    Empty {
        /// Its name.
        folder: FolderName,
    },
    /// A folder and everything in it.
    Folder {
        /// Its name.
        folder: FolderName,
    },
}

impl Question {
    pub(super) fn about(question: QuestionId, deletion: &Deletion) -> Self {
        let kind = match (deletion.folder().cloned(), deletion.whole_folder()) {
            (Some(folder), true) => QuestionKind::Folder { folder },
            (Some(folder), false) => QuestionKind::Empty { folder },
            (None, _) => QuestionKind::Messages,
        };
        Self {
            question,
            kind,
            messages: deletion.messages(),
        }
    }
}

/// The folder for a role.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NamedFolder {
    /// This one.
    This(FolderId),
    /// "Make a new one: Archive": at the top, with this name.
    New(String),
}

/// Why a folder could not be created, renamed or moved, or have a role.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum FolderProblem {
    /// There is one with the name there.
    NameTaken,
    /// The name is empty.
    NoName,
    /// The name is too long.
    NameTooLong,
    /// Every mailbox has it: it keeps its name and its place. The inbox can't be named for another role either.
    Standard,
    /// One folder was named for two roles, or a role twice.
    NamedTwice,
    /// A folder cannot be inside itself.
    InsideItself,
    /// The folder, or the one it was to be in, is gone.
    Gone,
    /// The account's folders have not been read yet.
    NotReadYet,
    /// The mail database failed.
    Storage {
        /// The technical detail.
        details: String,
    },
}

impl From<my_mail_store::FolderProblem> for FolderProblem {
    fn from(problem: my_mail_store::FolderProblem) -> Self {
        use my_mail_store::FolderProblem as Stored;
        match problem {
            Stored::NameTaken => Self::NameTaken,
            Stored::NoName => Self::NoName,
            Stored::NameTooLong => Self::NameTooLong,
            Stored::Standard => Self::Standard,
            Stored::InsideItself => Self::InsideItself,
            Stored::Gone => Self::Gone,
            Stored::NotReadYet => Self::NotReadYet,
        }
    }
}

impl From<&StoreError> for FolderProblem {
    fn from(error: &StoreError) -> Self {
        match error {
            StoreError::FolderNotFound { .. } | StoreError::NotFound { .. } => Self::Gone,
            StoreError::InboxStaysInbox { .. } => Self::Standard,
            error => Self::Storage {
                details: error_details(error),
            },
        }
    }
}

/// Why a category could not be created.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum CategoryProblem {
    /// There is one with the name.
    NameTaken,
    /// The name is empty.
    NoName,
    /// The name is too long.
    NameTooLong,
    /// The category, or its account, is gone.
    Gone,
    /// The mail database failed.
    Storage {
        /// The technical detail.
        details: String,
    },
}

impl From<my_mail_store::CategoryProblem> for CategoryProblem {
    fn from(problem: my_mail_store::CategoryProblem) -> Self {
        use my_mail_store::CategoryProblem as Stored;
        match problem {
            Stored::NameTaken => Self::NameTaken,
            Stored::NoName => Self::NoName,
            Stored::NameTooLong => Self::NameTooLong,
            Stored::Gone => Self::Gone,
        }
    }
}

impl From<&StoreError> for CategoryProblem {
    fn from(error: &StoreError) -> Self {
        match error {
            StoreError::NotFound { .. } => Self::Gone,
            error => Self::Storage {
                details: error_details(error),
            },
        }
    }
}

/// An account's list of categories, by name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountCategories {
    /// The account.
    pub account: AccountId,
    /// What they are there: categories, Gmail's labels, or a server's keywords.
    pub tags: Tags,
    /// The categories.
    pub categories: Vec<Category>,
}

/// A category of an account's list: its name, its colour and how many messages here have it.
pub type Category = my_mail_store::ListedCategory;

/// What the server does not have yet, of all accounts together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WaitingChanges {
    /// How many steps, as the user did them: a hundred messages archived together are one.
    pub changes: u32,
}

/// What can be undone.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UndoHistory {
    /// The newest step; `None`: nothing to undo yet.
    pub newest: Option<HistoryStep>,
}
