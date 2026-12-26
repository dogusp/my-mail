//! Settings → Rules (DESIGN §3.42): the rules of one account, every change to a rule on its way to the core, and
//! the toasts about them. Plain Rust, tested without Qt. The core has the rules and says what became of a change.
//!
//! Every change goes through here, the editor's too, because the first one at Microsoft is asked about: what the
//! core answers with [`RulesEvent::Warn`] is kept and sent again after "Change rules".

use my_mail_core::{
    AccountId, ActionCommand, Command, Event, Rule, RuleFolder, RuleHome, RuleId, RuleProblem,
    RuleRow, RulesAt, RulesCommand, RulesEvent, RulesPage, RulesState,
};

use super::actions_text::act;
use super::mail_data::MailData;
use super::reading_text::reason;
use super::reading_view::{Notice, Offer};
use super::rules_text::{self as words, phrases};

/// From how many messages on it is said how far running a rule is: fewer are done before it could be read.
const MANY: u32 = 500;

/// A line of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // one flag per thing the row shows
pub(crate) struct Line {
    pub(crate) title: String,
    pub(crate) sentence: String,
    pub(crate) problem: String,
    pub(crate) spoken: String,
    pub(crate) is_on: bool,
    pub(crate) is_locked: bool,
    pub(crate) can_switch: bool,
    /// It can be dragged to another place.
    pub(crate) can_move: bool,
    pub(crate) can_move_up: bool,
    pub(crate) can_move_down: bool,
    pub(crate) can_edit: bool,
    pub(crate) can_run: bool,
    pub(crate) can_delete: bool,
}

/// What the object shows beside the rows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Face {
    pub(crate) account_titles: Vec<String>,
    pub(crate) account: i32,
    /// "reading", "failed", "none" or "rules".
    pub(crate) state: &'static str,
    pub(crate) page_title: String,
    pub(crate) page_note: String,
    /// "microsoft", "google", or empty for an account whose rules all run here.
    pub(crate) server: &'static str,
    pub(crate) can_add: bool,
    /// The bar over the list: "offline", "forbidden", "refused", "failed", or empty.
    pub(crate) notice_kind: &'static str,
    pub(crate) notice: String,
    pub(crate) foot: &'static str,
    pub(crate) off_note: &'static str,
}

/// What the object does after a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Effect {
    Send(Command),
    Announce(String),
    Tell(Notice),
    /// How far running a rule is; `true` when it begins.
    Progress(Notice, bool),
    ProgressOver,
    /// The question before the first change at Microsoft.
    AskWarning,
    /// It was answered with Cancel: whoever waits for the change waits in vain.
    NotSent,
    /// The editor opens with this rule.
    /// The number is the rule's version: what is kept must be about what was shown.
    Edit(AccountId, (RuleId, i64), Box<Rule<RuleFolder>>),
}

/// A rule that was kept, until it is known what it did to the messages in the Inbox.
#[derive(Debug, Clone)]
struct Made {
    id: RuleId,
    rule: Rule<RuleFolder>,
}

#[derive(Debug, Default)]
pub(crate) struct RulesView {
    mail: MailData,
    /// How many pages show it: a new one opens before the one it replaces has gone.
    seen: u32,
    account: Option<AccountId>,
    page: Option<RulesPage>,
    /// The rules as the core told them last, while they are shown in another order already.
    before_move: Option<Vec<RuleRow>>,
    /// The change that was sent last: it may be answered with a question.
    last: Option<RulesCommand>,
    /// It waits for the answer to that question.
    asked: Option<(AccountId, RulesCommand)>,
    made: Option<Made>,
    /// The rule that is being kept, and whether for the messages in the Inbox too.
    saving: Option<(Rule<RuleFolder>, bool)>,
    /// It is said how far running a rule is.
    is_told: bool,
}

fn send(command: RulesCommand) -> Effect {
    Effect::Send(Command::Rules(command))
}

fn tell(text: String, offer: Option<(&'static str, Command)>) -> Effect {
    Effect::Tell(Notice {
        text,
        undoable: offer.is_some(),
        offer: offer.map(|(word, command)| (word, Offer::Send(command))),
        error: false,
    })
}

fn index(at: usize) -> i32 {
    i32::try_from(at).unwrap_or(-1)
}

impl RulesView {
    // ----- What the core says -----

    /// Takes in `event`; `None` when it says nothing of this.
    pub(crate) fn apply(&mut self, event: &Event) -> Option<Vec<Effect>> {
        let event = match event {
            Event::Rules(event) => event,
            event if self.mail.apply(event) => return Some(self.follow_accounts()),
            _ => return None,
        };
        Some(match event {
            RulesEvent::Page(page) => {
                if self.account == Some(page.account) {
                    self.page = Some((**page).clone());
                    self.before_move = None;
                }
                Vec::new()
            }
            RulesEvent::Warn { account } => {
                self.take_back_move();
                let Some(command) = self.last.take() else {
                    return Some(Vec::new());
                };
                self.asked = Some((*account, command));
                vec![Effect::AskWarning]
            }
            RulesEvent::Forbidden { .. } => {
                self.take_back_move();
                vec![Effect::Tell(Notice::error(phrases::FORBIDDEN.to_owned()))]
            }
            RulesEvent::Gone => {
                self.take_back_move();
                vec![Effect::Tell(Notice::error(phrases::GONE.to_owned()))]
            }
            RulesEvent::Failed(problem) => {
                self.take_back_move();
                let text =
                    phrases::failed(&reason(problem.reason, self.mail.server_name(self.account)));
                vec![Effect::Tell(Notice::error(text))]
            }
            // The page shows it as it is now, and says so.
            RulesEvent::ChangedElsewhere { .. } => {
                self.saving = None;
                Vec::new()
            }
            RulesEvent::Saved { id, is_new, .. } => self.saved(*id, *is_new),
            RulesEvent::Deleted { id, name } => vec![tell(
                format!("Deleted the rule {name}"),
                Some(("Undo", Command::Rules(RulesCommand::UndoDelete { id: *id }))),
            )],
            RulesEvent::Running {
                messages, percent, ..
            } => {
                if *messages < MANY {
                    return Some(Vec::new());
                }
                let notice = Notice {
                    text: words::sorting(*messages, *percent),
                    offer: Some(("Stop", Offer::Send(Command::Rules(RulesCommand::Stop)))),
                    error: false,
                    undoable: false,
                };
                vec![Effect::Progress(
                    notice,
                    !std::mem::replace(&mut self.is_told, true),
                )]
            }
            RulesEvent::Ran {
                id,
                messages,
                step,
                unread,
            } => {
                self.is_told = false;
                if let Some(made) = self.made.take_if(|made| made.id == *id) {
                    return Some(vec![tell(
                        words::made(&made.rule, *messages, *unread),
                        Some((
                            "Undo",
                            Command::Rules(RulesCommand::UndoMade {
                                id: *id,
                                step: *step,
                            }),
                        )),
                    )]);
                }
                let undo = step.map(|step| {
                    let step = Some(step);
                    ("Undo", act(ActionCommand::Undo { step }))
                });
                vec![tell(words::sorted(*messages, *unread), undo)]
            }
            RulesEvent::Stopped { id } => {
                let mut effects = Vec::new();
                if std::mem::take(&mut self.is_told) {
                    effects.push(Effect::ProgressOver);
                }
                if let Some(made) = self.made.take_if(|made| made.id == *id) {
                    effects.push(Self::only_made(&made));
                }
                effects
            }
            _ => return None,
        })
    }

    /// The toast of a rule that did nothing to the messages in the Inbox.
    fn only_made(made: &Made) -> Effect {
        let undo = RulesCommand::UndoMade {
            id: made.id,
            step: None,
        };
        tell(
            words::made(&made.rule, 0, 0),
            Some(("Undo", Command::Rules(undo))),
        )
    }

    fn saved(&mut self, id: RuleId, is_new: bool) -> Vec<Effect> {
        let Some((rule, also_inbox)) = self.saving.take() else {
            return Vec::new();
        };
        if !is_new {
            // What it does to the Inbox has a toast of its own.
            return Vec::new();
        }
        let made = Made { id, rule };
        if also_inbox {
            self.made = Some(made);
            return Vec::new();
        }
        vec![Self::only_made(&made)]
    }

    /// The account of the page may have left.
    fn follow_accounts(&mut self) -> Vec<Effect> {
        let here = |id| self.mail.account(id).is_some();
        if self.account.is_some_and(here) {
            return Vec::new();
        }
        self.forget();
        self.account = self.mail.accounts().first().map(|account| account.id);
        self.ask()
    }

    fn forget(&mut self) {
        self.page = None;
        self.before_move = None;
    }

    fn ask(&self) -> Vec<Effect> {
        let account = self.account.filter(|_| self.seen > 0);
        let open = account.map(|account| send(RulesCommand::Open { account }));
        open.into_iter().collect()
    }

    /// The core did not move it: it goes back.
    fn take_back_move(&mut self) {
        if let (Some(page), Some(rules)) = (&mut self.page, self.before_move.take()) {
            page.rules = rules;
        }
    }

    // ----- What the user does -----

    /// The page is seen, at the account it was left at.
    pub(crate) fn open(&mut self) -> Vec<Effect> {
        self.seen += 1;
        self.ask()
    }

    pub(crate) fn close(&mut self) -> Vec<Effect> {
        self.seen = self.seen.saturating_sub(1);
        if self.seen > 0 {
            return Vec::new();
        }
        self.forget();
        vec![send(RulesCommand::Close)]
    }

    pub(crate) fn select_account(&mut self, index: i32) -> Vec<Effect> {
        let account = usize::try_from(index)
            .ok()
            .and_then(|index| self.mail.accounts().get(index))
            .map(|account| account.id);
        if account.is_none() || account == self.account {
            return Vec::new();
        }
        self.forget();
        self.account = account;
        self.ask()
    }

    /// The account the page shows.
    pub(crate) fn account(&self) -> Option<AccountId> {
        self.account
    }

    /// Sends a change. It may be answered with a question first.
    pub(crate) fn change(&mut self, command: RulesCommand) -> Vec<Effect> {
        if let RulesCommand::Save {
            rule, also_inbox, ..
        } = &command
        {
            self.saving = Some((rule.clone(), *also_inbox));
        }
        self.last = Some(command.clone());
        vec![send(command)]
    }

    /// The question before the first change at Microsoft was answered.
    pub(crate) fn answer(&mut self, change: bool) -> Vec<Effect> {
        let Some((account, command)) = self.asked.take() else {
            return Vec::new();
        };
        if !change {
            return vec![Effect::NotSent];
        }
        let mut effects = vec![send(RulesCommand::ConfirmWarning { account })];
        effects.extend(self.change(command));
        effects
    }

    fn rule(&self, row: i32) -> Option<(usize, &RuleRow)> {
        let at = usize::try_from(row).ok()?;
        Some((at, self.page.as_ref()?.rules.get(at)?))
    }

    fn line(&self, row: i32) -> Option<(RuleId, Line)> {
        let (at, rule) = self.rule(row)?;
        Some((rule.id, self.lines().into_iter().nth(at)?))
    }

    /// Changes the rule in `row`, when `can` says so.
    fn on_row(
        &mut self,
        row: i32,
        can: impl Fn(&Line) -> bool,
        command: impl Fn(RuleId) -> RulesCommand,
    ) -> Vec<Effect> {
        match self.line(row) {
            Some((id, line)) if can(&line) => self.change(command(id)),
            _ => Vec::new(),
        }
    }

    pub(crate) fn switch(&mut self, row: i32, is_on: bool) -> Vec<Effect> {
        self.on_row(
            row,
            |line| line.can_switch && line.is_on != is_on,
            |id| RulesCommand::Switch { id, is_on },
        )
    }

    pub(crate) fn delete(&mut self, row: i32) -> Vec<Effect> {
        self.on_row(
            row,
            |line| line.can_delete,
            |id| RulesCommand::Delete { id },
        )
    }

    pub(crate) fn run_now(&mut self, row: i32) -> Vec<Effect> {
        self.on_row(row, |line| line.can_run, |id| RulesCommand::RunNow { id })
    }

    pub(crate) fn edit(&self, row: i32) -> Vec<Effect> {
        let can = self.line(row).is_some_and(|(_, line)| line.can_edit);
        self.rule(row)
            .filter(|_| can)
            .and_then(|(_, rule)| {
                Some(Effect::Edit(
                    self.account?,
                    (rule.id, rule.version),
                    Box::new(rule.rule.clone()),
                ))
            })
            .into_iter()
            .collect()
    }

    /// Puts a rule at another place: those at the server stay before those that run here. Shown at once.
    pub(crate) fn move_row(&mut self, from: i32, to: i32) -> Vec<Effect> {
        let Some((at, _)) = self.rule(from) else {
            return Vec::new();
        };
        let Some(range) = self.range_of(at) else {
            return Vec::new();
        };
        let to = usize::try_from(to).unwrap_or(0);
        let to = to.clamp(range.start, range.end - 1);
        let Some(page) = self.page.as_mut().filter(|_| to != at) else {
            return Vec::new();
        };
        self.before_move.get_or_insert_with(|| page.rules.clone());
        let rule = page.rules.remove(at);
        let id = rule.id;
        let said = words::moved(words::title(&rule), to, page.rules.len() + 1);
        page.rules.insert(to, rule);
        let mut effects = self.change(RulesCommand::Move {
            id,
            to: to - range.start,
        });
        effects.push(Effect::Announce(said));
        effects
    }

    /// The places the rule at `at` can have; `None` when it stays where it is.
    fn range_of(&self, at: usize) -> Option<std::ops::Range<usize>> {
        let page = self.page.as_ref()?;
        let rule = page.rules.get(at)?;
        // At Google there is no order, and one that cannot be changed here stays.
        if page.server == Some(RulesAt::Google) || page.is_forbidden || rule.lock.is_some() {
            return None;
        }
        let is_here = |row: &RuleRow| row.runs == RuleHome::Here;
        let same = |row: &&RuleRow| is_here(row) == is_here(rule);
        let start = page.rules.iter().position(|row| same(&row))?;
        let count = page.rules.iter().filter(same).count();
        Some(start..start + count)
    }

    /// The bar's button "Try again".
    pub(crate) fn try_again(&mut self) -> Vec<Effect> {
        match (self.refused().map(|(_, rule)| rule.id), self.account) {
            (Some(id), _) if self.face().notice_kind == "refused" => {
                self.change(RulesCommand::TryAgain { id })
            }
            (_, Some(account)) => vec![send(RulesCommand::Reload { account })],
            _ => Vec::new(),
        }
    }

    /// The bar's "Edit": the rule the server did not take.
    pub(crate) fn edit_refused(&self) -> Vec<Effect> {
        self.refused()
            .map_or_else(Vec::new, |(at, _)| self.edit(index(at)))
    }

    fn refused(&self) -> Option<(usize, &RuleRow)> {
        let rules = self.page.as_ref()?.rules.iter().enumerate();
        rules
            .into_iter()
            .find(|(_, rule)| rule.problem == Some(RuleProblem::Refused))
    }

    // ----- What is shown -----

    pub(crate) fn lines(&self) -> Vec<Line> {
        let Some(page) = &self.page else {
            return Vec::new();
        };
        let is_here = |id| {
            // Before the folders are known, none is said to be gone by name.
            self.mail.tree(page.account).is_none()
                || (self.mail.folder(id).is_some() && !self.mail.is_in_bin(id))
        };
        let count = page.rules.len();
        let rows = page.rules.iter().enumerate();
        rows.map(|(at, rule)| {
            let line = words::line(rule, page.server);
            let problem = words::problem(rule, is_here);
            let range = self.range_of(at);
            let is_locked = rule.lock.is_some();
            let is_free = !page.is_forbidden || rule.runs == RuleHome::Here;
            Line {
                title: words::title(rule).to_owned(),
                spoken: words::spoken(rule, at, count, &line, &problem),
                sentence: line,
                problem,
                is_on: rule.is_on,
                is_locked,
                can_switch: rule.can_switch && !is_locked && is_free,
                can_move: range.as_ref().is_some_and(|range| range.len() > 1),
                can_move_up: range.as_ref().is_some_and(|range| at > range.start),
                can_move_down: range.as_ref().is_some_and(|range| at + 1 < range.end),
                can_edit: !is_locked && is_free,
                can_run: rule.can_run_now,
                can_delete: rule.can_delete && is_free,
            }
        })
        .collect()
    }

    pub(crate) fn face(&self) -> Face {
        let accounts = self.mail.accounts();
        let name = self.account.map_or("", |account| self.mail.name(account));
        let mut face = Face {
            account_titles: accounts
                .iter()
                .map(|account| self.mail.name(account.id).to_owned())
                .collect(),
            account: accounts
                .iter()
                .position(|account| Some(account.id) == self.account)
                .map_or(-1, index),
            state: "reading",
            page_title: phrases::getting(name),
            ..Face::default()
        };
        let Some(page) = &self.page else {
            return face;
        };
        face.server = match page.server {
            Some(RulesAt::Microsoft) => "microsoft",
            Some(RulesAt::Google) => "google",
            None => "",
        };
        let failed = match &page.state {
            RulesState::Reading if page.rules.is_empty() => return face,
            RulesState::Unavailable(problem) => {
                Some(reason(problem.reason, self.mail.server_name(self.account)))
            }
            RulesState::Reading | RulesState::Ready => None,
        };
        face.can_add = !page.is_forbidden;
        if page.rules.is_empty() {
            (face.state, face.page_title, face.page_note) = match &failed {
                Some(why) => ("failed", phrases::not_got(name), why.clone()),
                None => (
                    "none",
                    format!("No rules for {name}"),
                    "A rule sorts new mail for you. The quickest way: right-click a message and choose “Always do this with such mail…”.".to_owned(),
                ),
            };
        } else {
            face.state = "rules";
            face.page_title.clear();
            face.foot = words::foot(page);
            face.off_note = words::off_note(page);
        }
        let server = words::server(page.server);
        (face.notice_kind, face.notice) = if page.is_forbidden {
            (
                "forbidden",
                "Your company doesn't allow changing rules from other programs. You can see them here.".to_owned(),
            )
        } else if let Some((_, rule)) = self.refused() {
            ("refused", words::refused(rule, page.server))
        } else if page.is_offline && page.server.is_some() {
            (
                "offline",
                format!("You're offline. Changes to rules at {server} are sent when you're back."),
            )
        } else if let Some(why) = failed.filter(|_| face.state == "rules") {
            ("failed", format!("{}. {why}", phrases::not_got(name)))
        } else {
            ("", String::new())
        };
        face
    }
}

#[cfg(test)]
#[path = "rules_view_tests.rs"]
mod tests;
