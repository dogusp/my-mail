//! What the interface sends to and hears from the hub of rules (`docs/ARCHITECTURE.md` §9.11, `docs/DESIGN.md` §3.42).

use std::fmt;

use my_mail_model::{
    AccountId, MessageId, Rule, RuleFolder, RuleId, RuleLock, RulePerson, StepId, Subject,
};
use my_mail_provider::RulesAt;
use my_mail_store::RuleProblem;

pub use super::form::{RuleChecked, RuleHome, RuleMistake};
use crate::reading::Problem;

/// About the rules of the accounts. Answered with [`RulesEvent`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RulesCommand {
    /// The page shows this account: read its rules now. Answered with [`RulesEvent::Page`], then again whenever something changes.
    Open {
        /// Whose.
        account: AccountId,
    },
    /// The page is closed.
    Close,
    /// Look at a rule while it is written. Answered with [`RulesEvent::Checked`].
    Check {
        /// Whose it will be.
        account: AccountId,
        /// Comes back with the answer.
        request: u64,
        /// As it is now.
        rule: Rule<RuleFolder>,
    },
    /// "Show them": which messages in the Inbox it would fit. Answered with [`RulesEvent::Found`].
    Find {
        /// Whose it will be.
        account: AccountId,
        /// Comes back with the answer.
        request: u64,
        /// As it is now.
        rule: Rule<RuleFolder>,
    },
    /// "Always do this with such mail…": what a rule for mail like this one can look for. Answered with [`RulesEvent::Like`].
    Like {
        /// Comes back with the answer.
        request: u64,
        /// The message.
        message: MessageId,
    },
    /// Keep it.
    Save {
        /// Whose.
        account: AccountId,
        /// Which one, with the [`RuleRow::version`] the editor was opened with; `None`: a new one.
        id: Option<(RuleId, i64)>,
        /// What it says.
        rule: Rule<RuleFolder>,
        /// "Also for the messages already in the Inbox".
        also_inbox: bool,
    },
    /// Undo of a rule just made, with what it did to the messages in the Inbox.
    UndoMade {
        /// Which one.
        id: RuleId,
        /// The step of [`RulesEvent::Ran`].
        step: Option<StepId>,
    },
    /// Switch it.
    Switch {
        /// Which one.
        id: RuleId,
        /// On or off.
        is_on: bool,
    },
    /// Delete it. The server hears of it once Undo is over.
    Delete {
        /// Which one.
        id: RuleId,
    },
    /// Undo of [`Self::Delete`].
    UndoDelete {
        /// Which one.
        id: RuleId,
    },
    /// Put it at another place.
    Move {
        /// Which one.
        id: RuleId,
        /// Counted from 0, among those that run where it runs.
        to: usize,
    },
    /// "Run now on the Inbox".
    RunNow {
        /// Which one.
        id: RuleId,
    },
    /// Stop that. Nothing was moved yet.
    Stop,
    /// "Try again" at a rule with a problem.
    TryAgain {
        /// Which one.
        id: RuleId,
    },
    /// "Try again" of the page.
    Reload {
        /// Whose.
        account: AccountId,
    },
    /// "Change rules" in the question [`RulesEvent::Warn`].
    ConfirmWarning {
        /// Whose.
        account: AccountId,
    },
}

/// Whether the rules of an account can be shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RulesState {
    /// They are read for the first time.
    Reading,
    /// They are shown.
    Ready,
    /// They could not be read from the server; those known before are shown.
    Unavailable(Problem),
}

/// A line of the page.
#[derive(Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
pub struct RuleRow {
    /// Which one.
    pub id: RuleId,
    /// Its name; empty at Google without one: the sentence takes its place.
    pub name: String,
    /// What it does, as a sentence.
    pub sentence: String,
    /// Where it runs.
    pub runs: RuleHome,
    /// Whether it is on.
    pub is_on: bool,
    /// Whether it can be switched here.
    pub can_switch: bool,
    /// Whether it can be deleted here.
    pub can_delete: bool,
    /// Whether it can be run on the Inbox now.
    pub can_run_now: bool,
    /// Why it cannot be edited here.
    pub lock: Option<RuleLock>,
    /// What is wrong with it.
    pub problem: Option<RuleProblem>,
    /// The server has not heard of the last change yet.
    pub is_waiting: bool,
    /// Another number whenever it says something else.
    pub version: i64,
    /// For the editor. Of a locked one only what my-mail has words for.
    pub rule: Rule<RuleFolder>,
}

impl fmt::Debug for RuleRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RuleRow")
            .field("id", &self.id)
            .field("runs", &self.runs)
            .field("is_on", &self.is_on)
            .field("lock", &self.lock)
            .field("problem", &self.problem)
            .field("is_waiting", &self.is_waiting)
            .finish_non_exhaustive()
    }
}

/// The rules of an account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RulesPage {
    /// Whose.
    pub account: AccountId,
    /// Whose server runs rules; `None`: all of them run on this computer.
    pub server: Option<RulesAt>,
    /// Whether they are there.
    pub state: RulesState,
    /// Them, in the order they run: those at the server first.
    pub rules: Vec<RuleRow>,
    /// There is no connection: changes at the server are sent later.
    pub is_offline: bool,
    /// The organisation lets no other program change rules.
    pub is_forbidden: bool,
}

/// A message a rule would fit, as "Show them" lists it.
#[derive(Clone, PartialEq, Eq)]
pub struct RuleFound {
    /// Who it says it is from: the name, or the address without one; empty without either.
    pub from: String,
    /// Its subject.
    pub subject: Subject,
}

impl RuleFound {
    /// How many are listed.
    pub const SHOWN: usize = 4;
}

impl fmt::Debug for RuleFound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RuleFound(<redacted>)")
    }
}

/// What a rule for mail like a message can look for.
#[derive(Clone, PartialEq, Eq)]
pub struct RuleLike {
    /// Whose message it is.
    pub account: AccountId,
    /// Who it says it is from.
    pub from: Option<RulePerson>,
    /// A word of its subject that says what it is about, in small letters.
    pub word: Option<String>,
}

impl fmt::Debug for RuleLike {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RuleLike")
            .field("account", &self.account)
            .finish_non_exhaustive()
    }
}

/// What became of the rules.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RulesEvent {
    /// The page as it is now.
    Page(Box<RulesPage>),
    /// The answer to [`RulesCommand::Check`].
    Checked {
        /// The command's.
        request: u64,
        /// What there is to say.
        checked: Box<RuleChecked>,
    },
    /// The answer to [`RulesCommand::Find`].
    Found {
        /// The command's.
        request: u64,
        /// The messages it fits, the newest first.
        messages: Vec<MessageId>,
        /// What the first [`RuleFound::SHOWN`] of them are.
        first: Vec<RuleFound>,
        /// How many nobody can tell, as their text is not on this computer.
        unread: u32,
    },
    /// The answer to [`RulesCommand::Like`]; `None` when the message is gone.
    Like {
        /// The command's.
        request: u64,
        /// What it has.
        like: Option<Box<RuleLike>>,
    },
    /// Nothing was done: the user has to be told first that changing rules outside Outlook can delete others. After
    /// [`RulesCommand::ConfirmWarning`] the command is sent again.
    Warn {
        /// Whose.
        account: AccountId,
    },
    /// Nothing was done: the organisation does not allow it.
    Forbidden {
        /// Whose.
        account: AccountId,
    },
    /// It was not kept: this has to be put right.
    NotSaved {
        /// Whose.
        account: AccountId,
        /// What.
        mistakes: Vec<RuleMistake>,
    },
    /// It was not kept: meanwhile the rule was changed elsewhere, and nobody saw what it says now. The page says so at the rule.
    ChangedElsewhere {
        /// Whose.
        account: AccountId,
        /// Which one.
        id: RuleId,
    },
    /// It is kept.
    Saved {
        /// Whose.
        account: AccountId,
        /// Which one.
        id: RuleId,
        /// It is a new one.
        is_new: bool,
    },
    /// It is deleted, and can be brought back for a while.
    Deleted {
        /// Which one.
        id: RuleId,
        /// How it was called; its sentence without a name.
        name: String,
    },
    /// How far running it on the Inbox is.
    Running {
        /// Which one.
        id: RuleId,
        /// How many messages there are.
        messages: u32,
        /// How far.
        percent: u8,
    },
    /// It was run on the Inbox.
    Ran {
        /// Which one.
        id: RuleId,
        /// How many messages it fitted and changed.
        messages: u32,
        /// For Undo; `None` when nothing was changed.
        step: Option<StepId>,
        /// How many were left alone, as their text could not be read.
        unread: u32,
    },
    /// It was stopped before anything was changed.
    Stopped {
        /// Which one.
        id: RuleId,
    },
    /// The rule is not there any more, or cannot be changed here.
    Gone,
    /// The database could not do it.
    Failed(Problem),
}

impl RulesEvent {
    /// The event's name without its contents, for logs.
    pub(crate) const fn kind(&self) -> &'static str {
        match self {
            Self::Page(_) => "RulesPage",
            Self::Checked { .. } => "RuleChecked",
            Self::Found { .. } => "RuleFound",
            Self::Like { .. } => "RuleLike",
            Self::Warn { .. } => "RulesWarn",
            Self::Forbidden { .. } => "RulesForbidden",
            Self::NotSaved { .. } => "RuleNotSaved",
            Self::ChangedElsewhere { .. } => "RuleChangedElsewhere",
            Self::Saved { .. } => "RuleSaved",
            Self::Deleted { .. } => "RuleDeleted",
            Self::Running { .. } => "RuleRunning",
            Self::Ran { .. } => "RuleRan",
            Self::Stopped { .. } => "RuleStopped",
            Self::Gone => "RuleGone",
            Self::Failed(_) => "RuleFailed",
        }
    }
}
