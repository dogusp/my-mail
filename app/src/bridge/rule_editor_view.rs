//! The rule editor and its short form, "Mail like this one" (DESIGN §3.42). Plain Rust, tested without Qt.
//!
//! It holds the lines as they are typed. After each change the core says where the rule would run and what is
//! wrong with it, and how many messages in the Inbox it would catch now; the words come from `rules_text.rs`.
//! Saving goes through [`RulesView::change`](super::rules_view::RulesView::change), which asks first where that is
//! needed.

use my_mail_core::{
    AccountId, Command, Event, FolderId, FolderName, MessageId, Rule, RuleAction, RuleChecked,
    RuleFolder, RuleFound, RuleHome, RuleId, RuleLike, RuleLine, RuleMistake, RuleObstacle,
    RulesAt, RulesCommand, RulesEvent,
};

use super::acting::Acting;
use super::reading_view::{Notice, Offer};
use super::rule_lines::{
    ActionLine, Deed, Field, TestLine, What, deed_word, deeds, what_word, whats,
};
use super::rules_text::{self as words, phrases};

/// Which list of lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Group {
    Tests,
    Exceptions,
    Actions,
}

impl Group {
    pub(crate) fn of(name: &str) -> Option<Self> {
        match name {
            "test" => Some(Self::Tests),
            "exception" => Some(Self::Exceptions),
            "action" => Some(Self::Actions),
            _ => None,
        }
    }
}

/// A line as its fields show it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct LineFace {
    pub(crate) what: i32,
    pub(crate) whats: Vec<&'static str>,
    pub(crate) how: i32,
    pub(crate) hows: Vec<&'static str>,
    /// "none", "text", "choice" or "folder".
    pub(crate) field: &'static str,
    pub(crate) text: String,
    pub(crate) placeholder: &'static str,
    pub(crate) choice: i32,
    pub(crate) choices: Vec<String>,
    pub(crate) mistake: &'static str,
    /// Something is wrong with it, also where there are no words for it.
    pub(crate) is_wrong: bool,
}

/// Some of them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Lines(pub(crate) Vec<LineFace>);

/// What "Show them" lists: who a message is from, and its subject.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct FoundLines(pub(crate) Vec<(String, String)>);

/// What the object shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)] // one flag per property
pub(crate) struct Face {
    /// "like", "editor", or empty while nothing is open.
    pub(crate) page: &'static str,
    pub(crate) title: String,
    pub(crate) name: String,
    /// What the rule is called without a name: what it does.
    pub(crate) sentence: String,
    pub(crate) one_is_enough: bool,
    pub(crate) tests: Lines,
    pub(crate) exceptions: Lines,
    pub(crate) actions: Lines,
    /// Said where the conditions would be, while there is none.
    pub(crate) every_message: &'static str,
    /// Nothing is chosen to be done.
    pub(crate) action_mistake: &'static str,
    pub(crate) stops: bool,
    pub(crate) can_stop: bool,
    pub(crate) notice: String,
    pub(crate) notice_action: &'static str,
    pub(crate) runs_text: &'static str,
    pub(crate) runs_at_server: bool,
    pub(crate) also_text: String,
    pub(crate) also: bool,
    pub(crate) can_show_found: bool,
    pub(crate) found_shown: bool,
    pub(crate) found_title: String,
    pub(crate) found: FoundLines,
    pub(crate) found_more: String,
    pub(crate) can_save: bool,
    pub(crate) from_text: String,
    pub(crate) from_on: bool,
    pub(crate) word_text: String,
    pub(crate) word_on: bool,
    pub(crate) folder_text: String,
}

/// What the object does after a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Effect {
    Send(Command),
    /// Through the page's object, which asks first where that is needed.
    Change(RulesCommand),
    Tell(Notice),
    Announce(String),
    /// It opens, for "like" or "editor".
    Opened,
    /// It is done.
    Finished,
    /// Something is wrong: the focus goes to the first line that is.
    Refused,
}

/// The rule as it is written.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Draft {
    name: String,
    tests: Vec<TestLine>,
    one_is_enough: bool,
    exceptions: Vec<TestLine>,
    actions: Vec<ActionLine>,
    stops: bool,
    /// The rule that was opened; `None`: a new one.
    opened: Option<Box<Rule<RuleFolder>>>,
}

impl Draft {
    /// With one line of each kind to fill in.
    fn blank() -> Self {
        Self {
            tests: vec![TestLine::new(What::From)],
            actions: vec![ActionLine::new(Deed::Move)],
            ..Self::default()
        }
    }

    fn of(rule: &Rule<RuleFolder>) -> Self {
        Self {
            name: rule.name.clone(),
            tests: rule.tests.iter().map(TestLine::of).collect(),
            one_is_enough: rule.one_is_enough,
            exceptions: rule.exceptions.iter().map(TestLine::of).collect(),
            actions: ActionLine::all(&rule.actions),
            stops: rule.stops,
            opened: Some(Box::new(rule.clone())),
        }
    }

    fn rule(&self) -> Rule<RuleFolder> {
        Rule {
            name: match &self.opened {
                Some(opened) if opened.name == self.name => self.name.clone(),
                _ => self.name.trim().to_owned(),
            },
            tests: self.tests.iter().map(TestLine::test).collect(),
            one_is_enough: self.one_is_enough,
            exceptions: self.exceptions.iter().map(TestLine::test).collect(),
            actions: ActionLine::actions(&self.actions),
            stops: self.stops,
        }
    }

    /// Whether it says what it said when it was opened.
    fn is_as_opened(&self) -> bool {
        let opened = self.opened.as_deref();
        opened.is_some_and(|opened| *opened == self.rule())
    }

    /// Whether the rule that was opened ends the others.
    fn did_stop(&self) -> bool {
        self.opened.as_ref().is_some_and(|opened| opened.stops)
    }

    fn remove(&mut self, line: RuleLine) {
        fn from<T>(lines: &mut Vec<T>, at: usize) {
            if at < lines.len() {
                lines.remove(at);
            }
        }
        match line {
            RuleLine::Test(at) => from(&mut self.tests, at),
            RuleLine::Exception(at) => from(&mut self.exceptions, at),
            RuleLine::Action(at) => from(&mut self.actions, at),
        }
    }

    /// The first line of the rule's action at `action`, and how many it has.
    fn lines_of(&self, action: usize) -> Option<(usize, usize)> {
        let mut first = 0;
        for (at, lines) in ActionLine::by_action(&self.actions).enumerate() {
            if at == action {
                return Some((first, lines.len()));
            }
            first += lines.len();
        }
        None
    }

    /// The rule's action the line at `line` is of.
    fn action_of(&self, line: usize) -> usize {
        let mut last = 0;
        let of = ActionLine::by_action(&self.actions).position(|lines| {
            last += lines.len();
            line < last
        });
        of.unwrap_or(line)
    }

    /// Takes out what the core says is in the way; `is_one_label`: of several labels only the last.
    fn settle(&mut self, line: RuleLine, is_one_label: bool) {
        let RuleLine::Action(at) = line else {
            self.remove(line);
            return;
        };
        if let Some((first, count)) = self.lines_of(at) {
            let end = first + count;
            let first = if is_one_label { end - 1 } else { first };
            self.actions.drain(first..end);
        }
    }
}

/// What the short form starts from, and what is ticked in it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Like {
    mail: RuleLike,
    from: bool,
    word: bool,
}

impl Like {
    fn tests(&self) -> Vec<TestLine> {
        let from = self.mail.from.as_ref().filter(|_| self.from);
        let word = self.mail.word.as_ref().filter(|_| self.word);
        let from = from.map(|from| TestLine::of(&my_mail_core::RuleTest::From(vec![from.clone()])));
        let word =
            word.map(|word| TestLine::of(&my_mail_core::RuleTest::SubjectHas(vec![word.clone()])));
        from.into_iter().chain(word).collect()
    }
}

/// How many messages in the Inbox it would catch.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Found {
    count: u32,
    first: Vec<RuleFound>,
}

/// What became of Save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Press {
    NotYet,
    /// It was pressed: from then on what is wrong is said.
    Tried,
    /// It waits for the core.
    Waiting,
}

/// What is open.
#[derive(Debug, Clone, PartialEq)]
struct Open {
    account: AccountId,
    /// Which rule, with its version when it was opened; `None`: a new one.
    id: Option<(RuleId, i64)>,
    /// The short form, until "More…".
    like: Option<Like>,
    draft: Draft,
    /// As it was at first.
    before: Draft,
    also: bool,
    checked: Option<RuleChecked>,
    found: Option<Found>,
    found_shown: bool,
    save: Press,
}

#[derive(Debug, Default)]
pub(crate) struct EditorView {
    open: Option<Open>,
    /// What was closed with changes, for "Undo".
    discarded: Option<Open>,
    /// The number of the last question.
    request: u64,
    /// The last one about the rule as it is.
    checking: u64,
    /// The question that is on its way about the messages in the Inbox, and whether the rule was changed since: they
    /// are all looked through, so only one is asked at a time.
    finding: Option<(u64, bool)>,
    /// The question what a message's rule could look for.
    liking: Option<u64>,
    /// The line whose folder is being chosen.
    folder_for: Option<usize>,
    /// What the system writes between the thousands of a number.
    separator: String,
}

fn send(command: RulesCommand) -> Effect {
    Effect::Send(Command::Rules(command))
}

fn index(at: usize) -> i32 {
    i32::try_from(at).unwrap_or(-1)
}

fn at<T>(all: &[T], index: i32) -> Option<&T> {
    all.get(usize::try_from(index).ok()?)
}

fn ways(words: &[&'static str]) -> Vec<&'static str> {
    words.to_vec()
}

impl EditorView {
    pub(crate) fn write_numbers_with(&mut self, separator: String) {
        self.separator = separator;
    }

    /// The account whose folders can be chosen now.
    pub(crate) fn account(&self) -> Option<AccountId> {
        self.open.as_ref().map(|open| open.account)
    }

    // ----- What the core says -----

    /// Takes in `event`; `None` when it says nothing of this.
    pub(crate) fn apply(&mut self, event: &Event, acting: &Acting) -> Option<Vec<Effect>> {
        let event = match event {
            Event::Rules(event) => event,
            Event::Accounts(accounts) => {
                let is_here = |open: &Open| accounts.iter().any(|one| one.id == open.account);
                self.discarded.take_if(|open| !is_here(open));
                self.open.take_if(|open| !is_here(open))?;
                return Some(vec![Effect::Finished]);
            }
            _ => return None,
        };
        Some(match event {
            RulesEvent::Like { request, like } if self.liking == Some(*request) => {
                self.liking = None;
                match like {
                    Some(like) => self.open_like(like),
                    None => vec![Effect::Tell(Notice::error(
                        "This message was moved or deleted in another app.".to_owned(),
                    ))],
                }
            }
            RulesEvent::Checked { request, checked } if self.checking == *request => {
                let open = self.open.as_mut()?;
                // At Google there is no order: nothing ends the others. A rule that did when it was opened runs on this computer, and goes on.
                let was_there = open.draft.did_stop();
                if checked.server == Some(RulesAt::Google) && open.draft.stops && !was_there {
                    open.draft.stops = false;
                    open.checked = Some((**checked).clone());
                    return Some(self.changed());
                }
                let before = open.checked.replace((**checked).clone());
                let runs = |checked: &RuleChecked| words::runs(checked.runs);
                // The first time it is no news.
                match before.filter(|before| runs(before) != runs(checked)) {
                    Some(_) if checked.runs.is_some() => {
                        let face = self.face(acting);
                        let said = if face.notice.is_empty() {
                            face.runs_text.to_owned()
                        } else {
                            face.notice
                        };
                        vec![Effect::Announce(said)]
                    }
                    _ => Vec::new(),
                }
            }
            RulesEvent::Found {
                request,
                messages,
                first,
                ..
            } if self.finding.is_some_and(|(asked, _)| asked == *request) => {
                let is_old = self.finding.take().is_some_and(|(_, is_old)| is_old);
                let open = self.open.as_mut()?;
                if is_old {
                    return Some(self.find());
                }
                open.found = Some(Found {
                    count: u32::try_from(messages.len()).unwrap_or(u32::MAX),
                    first: first.clone(),
                });
                Vec::new()
            }
            // It says something else by now: what was written is about a rule that is not there any more.
            RulesEvent::Saved { account, .. } | RulesEvent::ChangedElsewhere { account, .. } => {
                let mine =
                    |open: &mut Open| open.save == Press::Waiting && open.account == *account;
                self.open.take_if(mine)?;
                vec![Effect::Finished]
            }
            RulesEvent::NotSaved { account, mistakes } => {
                let open = self.open.as_mut()?;
                if open.save != Press::Waiting || open.account != *account {
                    return None;
                }
                open.save = Press::Tried;
                if let Some(checked) = &mut open.checked {
                    checked.mistakes.clone_from(mistakes);
                }
                vec![Effect::Refused]
            }
            RulesEvent::Forbidden { .. } | RulesEvent::Gone | RulesEvent::Failed(_) => {
                self.not_sent();
                Vec::new()
            }
            _ => return None,
        })
    }

    /// The question before the first change was answered with Cancel, or the change was refused.
    pub(crate) fn not_sent(&mut self) {
        if let Some(open) = &mut self.open
            && open.save == Press::Waiting
        {
            open.save = Press::Tried;
        }
        // An answer that never comes keeps nobody waiting.
        if self.finding.is_some() {
            self.finding = None;
        }
    }

    // ----- Opening and closing -----

    /// "New rule…".
    pub(crate) fn start(&mut self, account: AccountId) -> Vec<Effect> {
        self.show(account, None, Draft::blank())
    }

    /// "Edit".
    pub(crate) fn edit(
        &mut self,
        account: AccountId,
        id: (RuleId, i64),
        rule: &Rule<RuleFolder>,
    ) -> Vec<Effect> {
        self.show(account, Some(id), Draft::of(rule))
    }

    fn show(&mut self, account: AccountId, id: Option<(RuleId, i64)>, draft: Draft) -> Vec<Effect> {
        self.open = Some(Open {
            account,
            id,
            like: None,
            before: draft.clone(),
            draft,
            also: false,
            checked: None,
            found: None,
            found_shown: false,
            save: Press::NotYet,
        });
        let mut effects = self.changed();
        effects.push(Effect::Opened);
        effects
    }

    /// "Always do this with such mail…".
    pub(crate) fn ask_like(&mut self, message: MessageId) -> Vec<Effect> {
        self.request += 1;
        self.liking = Some(self.request);
        vec![send(RulesCommand::Like {
            request: self.request,
            message,
        })]
    }

    fn open_like(&mut self, like: &RuleLike) -> Vec<Effect> {
        let like = Like {
            from: like.from.is_some(),
            // Without a sender it is all there is.
            word: like.from.is_none(),
            mail: like.clone(),
        };
        let account = like.mail.account;
        // Nothing of it can be told from others: the whole editor.
        if like.tests().is_empty() {
            return self.start(account);
        }
        let draft = Draft {
            tests: like.tests(),
            actions: vec![ActionLine::new(Deed::Move)],
            ..Draft::default()
        };
        let effects = self.show(account, None, draft);
        if let Some(open) = &mut self.open {
            open.like = Some(like);
            // One looked at such a message just now.
            open.also = true;
        }
        effects
    }

    /// "More…": the same rule in the whole editor.
    pub(crate) fn more(&mut self) -> Vec<Effect> {
        let Some(open) = &mut self.open else {
            return Vec::new();
        };
        if open.like.take().is_none() {
            return Vec::new();
        }
        open.save = Press::NotYet;
        vec![Effect::Opened]
    }

    /// Cancel, Esc or Close. What was written can be brought back.
    pub(crate) fn close(&mut self) -> Vec<Effect> {
        let Some(open) = self.open.take() else {
            return Vec::new();
        };
        self.folder_for = None;
        if open.like.is_some() || open.save == Press::Waiting || open.draft == open.before {
            return Vec::new();
        }
        self.discarded = Some(open);
        vec![Effect::Tell(Notice {
            text: "Changes discarded".to_owned(),
            offer: Some(("Undo", Offer::RuleEditor)),
            error: false,
            undoable: true,
        })]
    }

    /// "Undo" of that.
    pub(crate) fn bring_back(&mut self) -> Vec<Effect> {
        let Some(open) = self.discarded.take() else {
            return Vec::new();
        };
        self.open = Some(open);
        let mut effects = self.changed();
        effects.push(Effect::Opened);
        effects
    }

    // ----- Writing -----

    /// The rule says something else: the core is asked about it.
    fn changed(&mut self) -> Vec<Effect> {
        let Some(open) = &mut self.open else {
            return Vec::new();
        };
        self.request += 1;
        self.checking = self.request;
        let mut effects = vec![send(RulesCommand::Check {
            account: open.account,
            request: self.request,
            rule: open.draft.rule(),
        })];
        match &mut self.finding {
            Some((_, is_old)) => *is_old = true,
            None => effects.extend(self.find()),
        }
        effects
    }

    /// Has the messages in the Inbox counted that it fits. Not of a rule that is not finished.
    fn find(&mut self) -> Vec<Effect> {
        let Some(open) = &mut self.open else {
            return Vec::new();
        };
        let rule = open.draft.rule();
        let is_empty = |test: &my_mail_core::RuleTest| test.is_empty();
        if rule.tests.iter().any(is_empty) || rule.exceptions.iter().any(is_empty) {
            open.found = None;
            return Vec::new();
        }
        self.request += 1;
        self.finding = Some((self.request, false));
        vec![send(RulesCommand::Find {
            account: open.account,
            request: self.request,
            rule,
        })]
    }

    fn write(&mut self, change: impl FnOnce(&mut Draft)) -> Vec<Effect> {
        let Some(open) = &mut self.open else {
            return Vec::new();
        };
        let before = open.draft.clone();
        change(&mut open.draft);
        if open.draft == before {
            return Vec::new();
        }
        self.changed()
    }

    pub(crate) fn set_name(&mut self, name: &str) {
        // What a rule is called changes nothing the core has to look at.
        if let Some(open) = &mut self.open {
            name.clone_into(&mut open.draft.name);
        }
    }

    pub(crate) fn set_one_is_enough(&mut self, is_enough: bool) -> Vec<Effect> {
        self.write(|draft| draft.one_is_enough = is_enough)
    }

    pub(crate) fn set_stops(&mut self, stops: bool) -> Vec<Effect> {
        self.write(|draft| draft.stops = stops)
    }

    pub(crate) fn add(&mut self, group: Group) -> Vec<Effect> {
        self.write(|draft| match group {
            Group::Tests => draft.tests.push(TestLine::new(What::From)),
            Group::Exceptions => draft.exceptions.push(TestLine::new(What::From)),
            Group::Actions => {
                // A message goes to one place, so the next line does something else.
                let has_place = draft
                    .actions
                    .iter()
                    .any(|line| matches!(line.deed, Deed::Move | Deed::Delete));
                draft.actions.push(ActionLine::new(if has_place {
                    Deed::Read
                } else {
                    Deed::Move
                }));
            }
        })
    }

    fn line(group: Group, at: i32) -> Option<RuleLine> {
        let at = usize::try_from(at).ok()?;
        Some(match group {
            Group::Tests => RuleLine::Test(at),
            Group::Exceptions => RuleLine::Exception(at),
            Group::Actions => RuleLine::Action(at),
        })
    }

    pub(crate) fn remove(&mut self, group: Group, at: i32) -> Vec<Effect> {
        let Some(line) = Self::line(group, at) else {
            return Vec::new();
        };
        self.write(|draft| draft.remove(line))
    }

    fn with_test(
        &mut self,
        group: Group,
        at: i32,
        change: impl FnOnce(&mut TestLine),
    ) -> Vec<Effect> {
        let Ok(at) = usize::try_from(at) else {
            return Vec::new();
        };
        self.write(|draft| {
            let lines = match group {
                Group::Tests => &mut draft.tests,
                Group::Exceptions => &mut draft.exceptions,
                Group::Actions => return,
            };
            if let Some(line) = lines.get_mut(at) {
                change(line);
            }
        })
    }

    fn server(&self) -> Option<RulesAt> {
        self.open.as_ref()?.checked.as_ref()?.server
    }

    /// The first field of a line: what is looked at, or done.
    pub(crate) fn set_what(&mut self, group: Group, line: i32, what: i32) -> Vec<Effect> {
        let server = self.server();
        if group == Group::Actions {
            return self.write(|draft| {
                let Some(line) = usize::try_from(line)
                    .ok()
                    .and_then(|line| draft.actions.get_mut(line))
                else {
                    return;
                };
                if let Some(deed) = at(&deeds(server, line.deed), what) {
                    line.set_deed(*deed);
                }
            });
        }
        self.with_test(group, line, |line| {
            if let Some(what) = at(&whats(server, line.what), what) {
                line.set_what(*what);
            }
        })
    }

    pub(crate) fn set_how(&mut self, group: Group, line: i32, how: i32) -> Vec<Effect> {
        self.with_test(group, line, |line| {
            if let Ok(how) = usize::try_from(how) {
                line.set_how(how);
            }
        })
    }

    pub(crate) fn set_text(&mut self, group: Group, line: i32, text: &str) -> Vec<Effect> {
        let separator = self.separator.clone();
        self.with_test(group, line, |line| {
            if line.field() == Field::Text {
                line.write(text, &separator);
            }
        })
    }

    pub(crate) fn set_choice(
        &mut self,
        group: Group,
        line: i32,
        choice: i32,
        acting: &Acting,
    ) -> Vec<Effect> {
        let server = self.server();
        let Some(account) = self.account() else {
            return Vec::new();
        };
        let name = |names: &[String]| at(&choices(names, acting, account), choice).cloned();
        if group == Group::Actions {
            return self.write(|draft| {
                let line = usize::try_from(line)
                    .ok()
                    .and_then(|line| draft.actions.get_mut(line));
                if let Some(line) = line
                    && let Some(name) = name(&line.names)
                {
                    line.names = vec![name];
                }
            });
        }
        self.with_test(group, line, |line| {
            if line.what == What::Category {
                if let Some(name) = name(&line.names()) {
                    line.set_name(&name);
                }
            } else if let Ok(choice) = usize::try_from(choice)
                && choice < line.choices(server).len()
            {
                line.choice = choice;
            }
        })
    }

    /// The folder of this action is chosen next.
    pub(crate) fn choose_folder(&mut self, line: i32) {
        self.folder_for = usize::try_from(line).ok();
    }

    /// It was.
    pub(crate) fn folder_chosen(&mut self, folder: FolderId, name: &str) -> Vec<Effect> {
        let Some(line) = self.folder_for.take() else {
            return Vec::new();
        };
        let folder = RuleFolder {
            id: Some(folder),
            server: None,
            name: FolderName::new(name),
        };
        self.write(|draft| {
            if let Some(line) = draft.actions.get_mut(line) {
                line.folder = Some(folder);
            }
        })
    }

    pub(crate) fn set_also(&mut self, also: bool) {
        if let Some(open) = &mut self.open {
            open.also = also;
        }
    }

    pub(crate) fn show_found(&mut self, shown: bool) {
        if let Some(open) = &mut self.open {
            open.found_shown = shown;
        }
    }

    /// The boxes of the short form.
    pub(crate) fn tick(&mut self, what: &str, on: bool) -> Vec<Effect> {
        let Some(like) = self.open.as_mut().and_then(|open| open.like.as_mut()) else {
            return Vec::new();
        };
        match what {
            "from" => like.from = on,
            "word" => like.word = on,
            _ => return Vec::new(),
        }
        let tests = like.tests();
        self.write(|draft| draft.tests = tests)
    }

    /// The notice's button: the line that is in the way goes.
    pub(crate) fn settle(&mut self) -> Vec<Effect> {
        let checked = self.open.as_ref().and_then(|open| open.checked.as_ref());
        let line = checked.and_then(|checked| match checked.obstacles.first() {
            Some(why) if checked.runs.is_some() => words::line_of(why),
            _ => checked.not_here.last().copied(),
        });
        let first = checked.and_then(|checked| checked.obstacles.first());
        let is_one_label = matches!(first, Some(RuleObstacle::OneLabel(_)));
        line.map_or_else(Vec::new, |line| {
            self.write(|draft| draft.settle(line, is_one_label))
        })
    }

    pub(crate) fn save(&mut self) -> Vec<Effect> {
        let Some(open) = &mut self.open else {
            return Vec::new();
        };
        if open.save == Press::Waiting {
            return Vec::new();
        }
        open.save = Press::Tried;
        let is_wrong = open
            .checked
            .as_ref()
            .is_some_and(|checked| !checked.mistakes.is_empty());
        // What was not changed is not written either, so nothing of it can be wrong.
        let is_new = !open.draft.is_as_opened();
        if is_new && (is_wrong || open.has_own_mistake()) {
            return vec![Effect::Refused];
        }
        // Everything would be moved: the short form is about some mail.
        if open.like.is_some() && open.draft.tests.is_empty() {
            return Vec::new();
        }
        let mut rule = open.draft.rule();
        if open.like.is_some()
            && let Some(RuleAction::MoveTo(folder)) = rule.actions.first()
        {
            folder.name.as_str().clone_into(&mut rule.name);
        }
        open.save = Press::Waiting;
        vec![Effect::Change(RulesCommand::Save {
            account: open.account,
            id: open.id,
            rule,
            also_inbox: open.also,
        })]
    }

    // ----- What is shown -----

    pub(crate) fn face(&self, acting: &Acting) -> Face {
        let Some(open) = &self.open else {
            return Face::default();
        };
        let name = acting.data.name(open.account);
        let server = self.server();
        let rule = open.draft.rule();
        let count = open.found.as_ref().map(|found| found.count);
        let runs = open.checked.as_ref().and_then(|checked| checked.runs);
        let (notice, notice_action) = open.notice(&rule);
        let mut face = Face {
            page: if open.like.is_some() {
                "like"
            } else {
                "editor"
            },
            title: match (&open.like, open.id) {
                (Some(_), _) => "Mail like this one".to_owned(),
                (None, None) => format!("New rule for {name}"),
                (None, Some(_)) => phrases::edit_title(name),
            },
            name: open.draft.name.clone(),
            sentence: open
                .checked
                .as_ref()
                .filter(|checked| checked.mistakes.is_empty())
                .map_or_else(String::new, |checked| checked.sentence.clone()),
            one_is_enough: open.draft.one_is_enough,
            tests: open.test_lines(Group::Tests, acting),
            exceptions: open.test_lines(Group::Exceptions, acting),
            actions: open.action_lines(acting),
            every_message: if open.draft.tests.is_empty() {
                phrases::EVERY_MESSAGE
            } else {
                ""
            },
            action_mistake: if open.save != Press::NotYet && open.draft.actions.is_empty() {
                phrases::NO_ACTION
            } else {
                ""
            },
            stops: open.draft.stops,
            can_stop: server != Some(RulesAt::Google) || open.draft.did_stop(),
            notice,
            notice_action,
            runs_text: words::runs(runs),
            runs_at_server: runs.is_some_and(|runs| runs != RuleHome::Here),
            also_text: if open.like.is_some() {
                words::already_here(count)
            } else {
                words::also(count)
            },
            also: open.also,
            can_show_found: count.is_some_and(|count| count > 0),
            can_save: open.save != Press::Waiting
                && (open.like.is_none() || !open.draft.tests.is_empty()),
            ..Face::default()
        };
        face.found_shown = open.found_shown && face.can_show_found;
        if let Some(found) = open.found.as_ref().filter(|_| face.found_shown) {
            face.found_title = words::fitting(found.count);
            let line = |one: &RuleFound| {
                let subject = match one.subject.as_str() {
                    "" => "(No subject)",
                    subject => subject,
                };
                (one.from.clone(), subject.to_owned())
            };
            face.found = FoundLines(found.first.iter().map(line).collect());
            let shown = u32::try_from(found.first.len()).unwrap_or(u32::MAX);
            face.found_more = words::more(found.count.saturating_sub(shown));
        }
        if let Some(like) = &open.like {
            if let Some(from) = &like.mail.from {
                let who = if from.name.is_empty() {
                    &from.address
                } else {
                    &from.name
                };
                face.from_text = format!("From {who}");
                face.from_on = like.from;
            }
            if let Some(word) = &like.mail.word {
                face.word_text = format!("Subject has “{word}”");
                face.word_on = like.word;
            }
        }
        face.folder_text = open
            .draft
            .actions
            .first()
            .and_then(|line| line.folder.as_ref())
            .map_or_else(
                || phrases::CHOOSE_FOLDER.to_owned(),
                |folder| folder_name(folder, acting),
            );
        face
    }
}

/// The folder's name as it is now; the one it had when the rule was made, for one that is gone.
fn folder_name(folder: &RuleFolder, acting: &Acting) -> String {
    let known = folder.id.and_then(|id| acting.data.folder(id));
    known
        .map_or(folder.name.as_str(), |(_, row)| row.name.as_str())
        .to_owned()
}

/// The categories of the account, with those that a line names already.
fn choices(names: &[String], acting: &Acting, account: AccountId) -> Vec<String> {
    let categories = acting.categories(account).iter();
    let mut all: Vec<String> = categories
        .map(|category| category.name.as_str().to_owned())
        .collect();
    for name in names {
        if !all.contains(name) {
            all.push(name.clone());
        }
    }
    all
}

impl Open {
    /// Labels at Google, categories elsewhere.
    fn has_labels(&self) -> bool {
        let server = self.checked.as_ref().and_then(|checked| checked.server);
        server == Some(RulesAt::Google)
    }

    fn has_own_mistake(&self) -> bool {
        let lines = self.draft.tests.iter().chain(&self.draft.exceptions);
        lines.into_iter().any(|line| line.unclear().is_some())
    }

    /// What is wrong with a line, once Save was pressed.
    fn mistake(&self, line: RuleLine, rule: &Rule<RuleFolder>) -> Option<&'static str> {
        if self.save == Press::NotYet {
            return None;
        }
        let is_about = |mistake: &&RuleMistake| {
            matches!(mistake,
                RuleMistake::Empty(at) | RuleMistake::TooLong(at) | RuleMistake::NoFolder(at)
                | RuleMistake::SecondPlace(at) | RuleMistake::CannotMatch(at)
                    if *at == line)
        };
        let checked = self.checked.iter();
        let mistake = checked.flat_map(|checked| &checked.mistakes).find(is_about);
        match mistake {
            Some(RuleMistake::NoFolder(_)) if self.like.is_some() => Some(phrases::NO_FOLDER_ALONE),
            mistake => mistake.map(|mistake| words::mistake(*mistake, rule, self.has_labels())),
        }
    }

    /// Whether a mistake in the action at `action` is in `line`, where it has several: in one of its categories.
    fn is_wrong_itself(&self, action: usize, line: &ActionLine) -> bool {
        let of = self.draft.lines_of(action);
        of.is_none_or(|(_, count)| count < 2) || {
            let names = my_mail_core::RuleTest::InCategory(line.names.clone());
            names.is_empty() || names.is_too_long()
        }
    }

    fn test_lines(&self, group: Group, acting: &Acting) -> Lines {
        let server = self.checked.as_ref().and_then(|checked| checked.server);
        let has_labels = self.has_labels();
        let rule = self.draft.rule();
        let is_test = group == Group::Tests;
        let lines = if is_test {
            &self.draft.tests
        } else {
            &self.draft.exceptions
        };
        let line = |(place, line): (usize, &TestLine)| {
            let at = if is_test {
                RuleLine::Test(place)
            } else {
                RuleLine::Exception(place)
            };
            let whats = whats(server, line.what);
            let what = whats.iter().position(|what| *what == line.what);
            let mistake = match line.unclear().filter(|_| self.save != Press::NotYet) {
                Some(unclear) => Some(words::unclear(unclear)),
                None => self.mistake(at, &rule),
            };
            let mut face = LineFace {
                what: what.map_or(-1, index),
                whats: whats
                    .iter()
                    .map(|what| what_word(*what, has_labels))
                    .collect(),
                how: index(line.how),
                hows: ways(line.hows()),
                field: line.field().word(),
                text: line.text.clone(),
                placeholder: line.placeholder(),
                choice: index(line.choice),
                choices: line
                    .choices(server)
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                is_wrong: mistake.is_some(),
                mistake: mistake.unwrap_or_default(),
            };
            if line.what == What::Category {
                self.name_choices(&mut face, &line.names(), acting);
            }
            face
        };
        Lines(lines.iter().enumerate().map(line).collect())
    }

    /// The categories to choose from; what is chosen is said in the field.
    fn name_choices(&self, face: &mut LineFace, names: &[String], acting: &Acting) {
        face.choices = choices(names, acting, self.account);
        face.choice = match names {
            [name] => face
                .choices
                .iter()
                .position(|one| one == name)
                .map_or(-1, index),
            _ => -1,
        };
        face.text = names.join(", ");
        face.placeholder = if self.has_labels() {
            phrases::CHOOSE_LABEL
        } else {
            phrases::CHOOSE_CATEGORY
        };
    }

    fn action_lines(&self, acting: &Acting) -> Lines {
        let server = self.checked.as_ref().and_then(|checked| checked.server);
        let has_labels = self.has_labels();
        let rule = self.draft.rule();
        let line = |(place, line): (usize, &ActionLine)| {
            let deeds = deeds(server, line.deed);
            let what = deeds.iter().position(|deed| *deed == line.deed);
            let action = self.draft.action_of(place);
            let mistake = self
                .mistake(RuleLine::Action(action), &rule)
                .filter(|_| self.is_wrong_itself(action, line));
            let mut face = LineFace {
                what: what.map_or(-1, index),
                whats: deeds
                    .iter()
                    .map(|deed| deed_word(*deed, has_labels))
                    .collect(),
                field: line.field().word(),
                is_wrong: mistake.is_some(),
                mistake: mistake.unwrap_or_default(),
                ..LineFace::default()
            };
            match line.field() {
                Field::Folder => {
                    let folder = line.folder.as_ref();
                    face.text =
                        folder.map_or_else(String::new, |folder| folder_name(folder, acting));
                    face.placeholder = phrases::CHOOSE_FOLDER;
                }
                Field::Choice => self.name_choices(&mut face, &line.names, acting),
                Field::Text | Field::None => {}
            }
            face
        };
        Lines(self.draft.actions.iter().enumerate().map(line).collect())
    }

    /// Why it does not run at the server, or nowhere, and the way back.
    fn notice(&self, rule: &Rule<RuleFolder>) -> (String, &'static str) {
        let none = (String::new(), "");
        let Some(checked) = &self.checked else {
            return none;
        };
        if checked.mistakes.contains(&RuleMistake::RunsNowhere) {
            let button = if checked.not_here.is_empty() {
                ""
            } else {
                "Remove this line"
            };
            return (words::nowhere(checked.server), button);
        }
        match (checked.server, checked.runs, checked.obstacles.first()) {
            (Some(at), Some(RuleHome::Here), Some(why)) => words::runs_here(at, why, rule),
            _ => none,
        }
    }
}

#[cfg(test)]
#[path = "rule_editor_view_tests.rs"]
mod tests;
