//! What becomes of the changes of one account's automatic replies: a state machine, pure. It gets the time,
//! reads nothing and sends nothing; the hub does what a [`Step`] says and reports back.
//!
//! It knows three things, and everything the page says and everything that is sent follows from them:
//!
//! - **what the server has**: what was proved last ([`Course::known`]), and every change since that had no
//!   answer and may have been made all the same ([`Course::open`]);
//! - **what the user wants last** ([`Course::last`]): one wish, and how far it got. A newer wish ends it;
//! - **what is on its way** ([`Course::sent`]): one change at a time, so that the server gets them in order.
//!
//! Nothing is called saved, on or off unless an answer or a reading proves it, against all that is open.

use jiff::tz::TimeZone;
use my_mail_model::{AccountId, Timestamp};
use my_mail_provider::AutomaticRepliesChange;
use serde::{Deserialize, Serialize};

use super::form::{self, Known, Outcome, Parts, Period, Refused};
use super::view::{Outside, RepliesForm, RepliesMistake, RepliesOn, RepliesPage, RepliesState};
use crate::reading::{Problem, ProblemReason};

/// How many readings may still show that a change without an answer was made: the server can be slower than
/// the first.
const LOOKS: u8 = 2;

/// When and where the user is.
#[derive(Debug, Clone)]
pub(super) struct Here {
    pub(super) now: Timestamp,
    pub(super) zone: TimeZone,
}

/// The form as the user changed it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Draft {
    #[serde(flatten)]
    pub(super) form: RepliesForm,
    /// What the user changed. The rest follows the server, where another device may change it meanwhile, and is never
    /// sent.
    #[serde(default = "all")]
    pub(super) touched: Parts,
    /// The texts the user changed that began as one of which a part is missing.
    #[serde(default)]
    pub(super) missing: [bool; 2],
}

/// An earlier version did not write down what was changed.
const fn all() -> Parts {
    Parts::ALL
}

/// What the user asks for.
#[derive(Clone, PartialEq, Eq)]
enum Wish {
    Save(Draft),
    TurnOff,
    /// Back to this.
    Undo(Known),
}

impl Wish {
    /// Whether both ask for the same.
    fn is_same(&self, other: &Self, one_text: bool) -> bool {
        match (self, other) {
            (Self::Save(one), Self::Save(other)) => {
                // One that held a text back is not the one that sends it.
                let texts = other.touched.texts.into_iter().zip(one.touched.texts);
                texts.into_iter().all(|(wanted, sent)| sent || !wanted)
                    && !form::differs(&one.form, &other.form, one_text)
            }
            (Self::TurnOff, Self::TurnOff) | (Self::Undo(_), Self::Undo(_)) => true,
            _ => false,
        }
    }
}

/// A change as it is sent.
#[derive(Clone)]
struct Change {
    number: u64,
    wish: Wish,
    /// All as it is to be, and the parts of it that were sent.
    wanted: Known,
    parts: Parts,
    /// What the server was known to have.
    before: Option<Known>,
}

/// A change without an answer.
#[derive(Clone)]
struct Open {
    change: Change,
    /// The server was not seen since: it may have this now.
    unseen: bool,
    looks: u8,
}

/// How far the last wish got.
#[derive(Clone)]
enum Stage {
    /// Something else is on its way.
    Waits,
    Sent,
    /// No answer, or a refusal while nobody knows what the server has: a reading decides.
    Unknown {
        problem: Problem,
        refused: bool,
        /// The user was told in the toast that nobody knows.
        told: bool,
    },
    /// The server does not have it.
    Failed {
        problem: Problem,
        refused: bool,
    },
    /// Nothing was sent.
    Mistaken(RepliesMistake),
}

#[derive(Clone)]
struct Last {
    wish: Wish,
    /// As it was sent, once it was.
    change: Option<Change>,
    stage: Stage,
}

/// What a toast says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Said {
    TurnedOff,
    TurnOffFailed(Problem),
    UndoFailed(Problem),
    Unsure { off: bool },
}

/// How a change that was sent ended.
pub(super) enum Ended {
    /// It was made, and this is what the server has.
    Made(Known),
    /// The server turned it away, or never got it.
    Refused(Problem),
    /// Nobody knows.
    Lost(Problem),
}

/// What is to be done after something happened.
#[derive(Default)]
pub(super) struct Step {
    pub(super) said: Vec<Said>,
    /// Send this, and report with the number how it ended.
    pub(super) send: Option<(u64, AutomaticRepliesChange)>,
    /// Read what the server has, now.
    pub(super) read: bool,
    /// And once more, soon.
    pub(super) look_again: bool,
}

/// What is kept on the disk.
#[derive(Clone, Default)]
pub(super) struct Kept {
    pub(super) known: Option<(Known, Timestamp)>,
    pub(super) draft: Option<Draft>,
    pub(super) before_off: Option<Known>,
}

/// When the server was seen last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seen {
    /// Not since the start: what was open before that is not kept.
    NotYet,
    /// Before the page opened, or before the connection went.
    Before,
    /// Since then.
    Now,
}

/// The automatic replies of an account.
#[derive(Clone)]
pub(super) struct Course {
    /// A personal account has one text for all, and so has every one at Gmail.
    one_text: bool,
    // ----- What the server has -----
    /// What was proved last, and when.
    known: Option<(Known, Timestamp)>,
    /// The form of `known`; made once, for texts can be long.
    shown: Option<RepliesForm>,
    /// The texts of `shown` of which a part is missing: the server has more than the editor can.
    missing: [bool; 2],
    /// The user was told that.
    told_missing: [bool; 2],
    open: Vec<Open>,
    seen: Seen,
    // ----- What the user wants -----
    last: Option<Last>,
    /// The form as it was changed; it is kept until the server has it or the user discards it.
    draft: Option<Draft>,
    /// What Undo brings back.
    before_off: Option<Known>,
    // ----- What is on its way -----
    sent: Option<Change>,
    last_number: u64,
    // ----- The page -----
    /// Why they could not be read.
    unread: Option<Problem>,
    outside_refused: bool,
    revision: u64,
}

impl Course {
    pub(super) fn new(one_text: bool, kept: Kept, here: &Here) -> Self {
        let mut own = Self {
            one_text,
            known: kept.known,
            shown: None,
            missing: [false; 2],
            told_missing: [false; 2],
            open: Vec::new(),
            seen: Seen::NotYet,
            last: None,
            draft: kept.draft,
            before_off: kept.before_off,
            sent: None,
            last_number: 0,
            unread: None,
            outside_refused: false,
            revision: 0,
        };
        own.make_form(here);
        own
    }

    pub(super) fn kept(&self) -> Kept {
        Kept {
            known: self.known.clone(),
            draft: self.draft.clone(),
            before_off: self.before_off.clone(),
        }
    }

    pub(super) fn known(&self) -> Option<&Known> {
        self.known.as_ref().map(|(known, _)| known)
    }

    /// The form as it is on the page.
    pub(super) fn form(&self) -> Option<&RepliesForm> {
        let draft = self.draft.as_ref().map(|draft| &draft.form);
        draft.or(self.shown.as_ref())
    }

    // ----- What the user does -----

    /// The page is seen: what it says is read now.
    pub(super) fn opened(&mut self) -> Step {
        self.unread = None;
        self.outdated();
        Step {
            read: true,
            ..Step::default()
        }
    }

    /// The user changed the form from `before` to `form`. What the page shows may be another one by now, when a
    /// reading crossed the change: then only the change is taken, and the page is to show both.
    pub(super) fn edit(&mut self, before: &RepliesForm, form: RepliesForm) {
        let one_text = self.one_text;
        let changed = form::difference(&form, before, one_text);
        let missing = self.missing_after(before, &form, changed);
        let form = if let Some(now) = self.form() {
            let has_crossed = form::differs(before, now, one_text);
            let mut now = now.clone();
            form::take(&mut now, &form, changed);
            if has_crossed {
                self.revision += 1;
            }
            now
        } else {
            form
        };
        let earlier = self.draft.as_ref().map(|draft| draft.touched);
        let mut touched = earlier.unwrap_or(Parts::NONE).or(changed);
        // Where something is on its way or open, the server may have something else than what is shown: then what is
        // as it was before is a change too.
        if let Some(shown) = &self.shown {
            let differs = form::difference(&form, shown, one_text);
            touched = touched.and(differs.or(self.uncertain()));
        }
        let as_shown = touched == Parts::NONE;
        self.draft = (!as_shown).then_some(Draft {
            form,
            touched,
            missing,
        });
        let is_over = match &self.last {
            Some(Last { stage, wish, .. }) => match stage {
                Stage::Mistaken(_) => true,
                Stage::Failed { .. } => as_shown && matches!(wish, Wish::Save(_)),
                _ => false,
            },
            None => false,
        };
        if is_over {
            self.last = None;
        }
    }

    /// Back to what the server has: every wish ends. What is on its way cannot be called back; what became of it
    /// is found out as ever.
    pub(super) fn discard(&mut self) {
        self.draft = None;
        self.last = None;
        self.revision += 1;
    }

    /// The texts of which a part is missing once `changed` of `before` is as in `form`.
    fn missing_after(&self, before: &RepliesForm, form: &RepliesForm, changed: Parts) -> [bool; 2] {
        let mut missing = self.missing();
        // One text can be put in the place of the other.
        if missing[0] && changed.texts[1] && form.everyone_else == before.organisation {
            missing[1] = true;
        }
        missing
    }

    /// The texts on the page of which a part is missing.
    fn missing(&self) -> [bool; 2] {
        [0, 1].map(|which| match &self.draft {
            Some(draft) if draft.touched.texts[which] => draft.missing[which],
            _ => self.missing[which],
        })
    }

    /// The user sees that a part of this text is missing: from now on what they make of it may take its place.
    pub(super) fn missing_was_told(&mut self, everyone_else: bool) {
        let which = usize::from(everyone_else);
        self.told_missing[which] = self.missing()[which];
    }

    /// The texts that are not sent, though they could be: the server has more of them than was seen here, and the user did not
    /// change them, or was not told.
    fn held_back(&self, draft: &Draft) -> [bool; 2] {
        let as_shown = match &self.shown {
            Some(shown) if self.missing != [false; 2] => form::same_texts(&draft.form, shown),
            _ => [false; 2],
        };
        let missing = self.missing();
        [0, 1].map(|which| {
            (self.missing[which] && as_shown[which])
                || (missing[which] && !self.told_missing[which])
        })
    }

    pub(super) fn save(&mut self, here: &Here) -> Step {
        let Some(form) = self.form().cloned() else {
            return Step::default();
        };
        let touched = self.draft.as_ref().map(|draft| draft.touched);
        let mut draft = Draft {
            form,
            touched: touched.unwrap_or(Parts::NONE),
            missing: self.missing(),
        };
        let held_back = Parts {
            texts: self.held_back(&draft),
            ..Parts::NONE
        };
        if !self.is_certain() {
            // What is shown may not be what the server has: what may have been changed there goes along, and the text
            // is kept until the server has it.
            draft.touched = draft.touched.or(self.uncertain().without(held_back));
            self.draft = (draft.touched != Parts::NONE).then(|| draft.clone());
        }
        let waits = draft.touched.and(held_back) != Parts::NONE;
        draft.touched = draft.touched.without(held_back);
        if draft.touched == Parts::NONE && waits {
            // There is nothing else to save. What was written stays.
            return Step::default();
        }
        if draft.touched == Parts::NONE {
            // Nothing was changed: this is what the button says.
            draft.touched = Parts::PERIOD;
        }
        self.wish(Wish::Save(draft), here)
    }

    pub(super) fn turn_off(&mut self, here: &Here) -> Step {
        if self.known.is_none() {
            return Step::default();
        }
        self.wish(Wish::TurnOff, here)
    }

    pub(super) fn undo(&mut self, here: &Here) -> Step {
        match self.before_off.clone() {
            Some(before) => self.wish(Wish::Undo(before), here),
            None => Step::default(),
        }
    }

    /// "Try again" and "Look again": sends only a save that is known to have failed and is what the user wants
    /// last. Everything else is looked for.
    pub(super) fn try_again(&mut self, here: &Here) -> Step {
        let failed = self.problem().is_some() && !self.in_doubt() && self.unread.is_none();
        if failed {
            return self.save(here);
        }
        self.unread = None;
        Step {
            read: true,
            ..Step::default()
        }
    }

    /// my-mail quits: what still waits is not sent any more. A form stays kept, and is there at the next start.
    pub(super) fn quits(&mut self) {
        self.last = None;
    }

    fn wish(&mut self, wish: Wish, here: &Here) -> Step {
        let on_its_way = self
            .sent
            .as_ref()
            .filter(|sent| sent.wish.is_same(&wish, self.one_text))
            .cloned();
        self.last = Some(Last {
            wish,
            stage: if on_its_way.is_some() {
                Stage::Sent
            } else {
                Stage::Waits
            },
            change: on_its_way,
        });
        self.go_on(here)
    }

    /// Sends the last wish when it waits and nothing is on its way.
    fn go_on(&mut self, here: &Here) -> Step {
        let mut step = Step::default();
        if self.sent.is_some() {
            return step;
        }
        let Some(last) = self
            .last
            .as_mut()
            .filter(|last| matches!(last.stage, Stage::Waits))
        else {
            return step;
        };
        let known = self.known.as_ref().map(|(known, _)| known);
        let (wanted, parts) = match &last.wish {
            Wish::Save(Draft { form, touched, .. }) => {
                self.outside_refused = false;
                let saved = known.zip(self.shown.as_ref());
                match form::read(form, *touched, saved, here.now, self.one_text) {
                    Ok(wanted) => (wanted, touched.as_sent()),
                    Err(Refused::Mistake(mistake)) => {
                        last.stage = Stage::Mistaken(mistake);
                        return step;
                    }
                    Err(Refused::Impossible) => {
                        last.stage = Stage::Failed {
                            problem: unexpected("The text is too long, or a time does not exist."),
                            refused: true,
                        };
                        return step;
                    }
                }
            }
            // The texts are not known to be the server's: another device may have written them since.
            Wish::TurnOff => match known {
                Some(known) => (
                    Known {
                        period: Period::Off,
                        ..known.clone()
                    },
                    Parts::PERIOD,
                ),
                None => return step,
            },
            Wish::Undo(before) => {
                // Turning off may have been on its way when it was asked for: then this is known since.
                let mut again = self.before_off.as_ref().unwrap_or(before).clone();
                if again.on(here.now) == RepliesOn::Off {
                    // Its time is over: "on" is what was asked for all the same.
                    again.period = Period::Always(Some(here.now));
                }
                (again, Parts::PERIOD)
            }
        };
        self.last_number += 1;
        let change = Change {
            number: self.last_number,
            wish: last.wish.clone(),
            wanted,
            parts,
            before: known.cloned(),
        };
        step.send = Some((change.number, change.wanted.to_send(parts, self.one_text)));
        last.stage = Stage::Sent;
        last.change = Some(change.clone());
        self.sent = Some(change);
        step
    }

    // ----- What happens -----

    /// The change `number` ended.
    pub(super) fn ended(&mut self, number: u64, ended: Ended, offline: bool, here: &Here) -> Step {
        let Some(change) = self.sent.take_if(|sent| sent.number == number) else {
            return Step::default();
        };
        let mut said = Vec::new();
        // It is still what the user wants last.
        let is_last = self
            .last
            .as_ref()
            .and_then(|last| last.change.as_ref())
            .is_some_and(|last| last.number == number);
        let mut read = self.seen != Seen::Now;
        match ended {
            Ended::Made(stored) => {
                let is_ignored = if matches!(change.wish, Wish::Save(_)) {
                    let sent = (&change.wanted, change.parts);
                    form::is_ignored(sent, &stored, &self.others(&change), here.now)
                } else {
                    self.verdict(&change, &stored, here) == Outcome::NotMade
                };
                // It may be an old answer. Else, without a connection they are read when it is back.
                read = is_ignored;
                if is_ignored {
                    // It says "done" and has something else.
                    self.learn(stored, None, offline, here);
                    if is_last {
                        said.extend(self.fail(unexpected("The change was not taken."), true));
                    }
                } else {
                    self.learn(stored, Some(&change), offline, here);
                    if is_last {
                        self.last = None;
                        if change.wish == Wish::TurnOff {
                            said.push(Said::TurnedOff);
                        }
                    }
                }
                self.looked();
            }
            Ended::Refused(problem) => {
                read |= problem.reason != ProblemReason::Offline || self.is_unseen();
                if is_last {
                    said.extend(self.refused(&change, problem, here));
                }
            }
            Ended::Lost(problem) => {
                read = true;
                self.open.push(Open {
                    change,
                    unseen: true,
                    looks: LOOKS,
                });
                if is_last && let Some(last) = &mut self.last {
                    last.stage = Stage::Unknown {
                        problem,
                        refused: false,
                        told: false,
                    };
                }
            }
        }
        // Before the next change goes out: after that, less is known again.
        self.settle();
        let mut step = self.go_on(here);
        // The answer to what goes out now says more than a reading before it.
        step.read = read && step.send.is_none();
        step.look_again = !self.open.is_empty();
        step.said = said;
        step
    }

    fn refused(&mut self, change: &Change, problem: Problem, here: &Here) -> Option<Said> {
        let is_off = |known: &Known| known.on(here.now) == RepliesOn::Off;
        let known = self.known().map(is_off);
        let is_save = matches!(change.wish, Wish::Save(_));
        let was_so = !is_save && known == Some(is_off(&change.wanted));
        if !self.is_unseen() && !was_so {
            return self.fail(problem, true);
        }
        // Something before it may have been made, or it was so already: a reading says what is true now.
        if let Some(last) = &mut self.last {
            last.stage = Stage::Unknown {
                problem,
                refused: true,
                told: false,
            };
        }
        None
    }

    fn fail(&mut self, problem: Problem, refused: bool) -> Option<Said> {
        let last = self.last.as_mut()?;
        last.stage = Stage::Failed {
            problem: problem.clone(),
            refused,
        };
        match last.wish {
            // The page says it.
            Wish::Save(_) => None,
            Wish::TurnOff => Some(Said::TurnOffFailed(problem)),
            Wish::Undo(_) => Some(Said::UndoFailed(problem)),
        }
    }

    /// What `stored`, which the server has, says about `change`.
    fn verdict(&self, change: &Change, stored: &Known, here: &Here) -> Outcome {
        if !matches!(change.wish, Wish::Save(_)) {
            // All that is said of these is that they are off, or on.
            let is_off = |known: &Known| known.on(here.now) == RepliesOn::Off;
            return if is_off(&change.wanted) == is_off(stored) {
                Outcome::Made
            } else {
                Outcome::NotMade
            };
        }
        let others = self.others(change);
        form::outcome(
            (&change.wanted, change.parts),
            stored,
            &others,
            self.one_text,
        )
    }

    /// All that the server may have had without `change`, and which parts of that are meant.
    fn others<'a>(&'a self, change: &'a Change) -> Vec<(&'a Known, Parts)> {
        let open = self.open.iter().map(|open| &open.change);
        let before = change.before.iter().map(|before| (before, Parts::ALL));
        open.filter(|other| other.number != change.number)
            .map(|other| (&other.wanted, other.parts))
            .chain(before)
            .collect()
    }

    /// The server was read and has `stored`.
    pub(super) fn was_read(&mut self, stored: Known, offline: bool, here: &Here) -> Step {
        let mut step = Step::default();
        let judged = self.last.as_ref().and_then(|last| {
            let change = last.change.clone()?;
            let (problem, refused, failed) = match &last.stage {
                Stage::Unknown {
                    problem, refused, ..
                } => (problem.clone(), *refused, false),
                Stage::Failed { problem, refused } => (problem.clone(), *refused, true),
                Stage::Waits | Stage::Sent | Stage::Mistaken(_) => return None,
            };
            let outcome = self.verdict(&change, &stored, here);
            Some((change, problem, refused, failed, outcome))
        });
        match judged {
            Some((change, _, refused, failed, Outcome::Made)) => {
                // Long after it, somebody else may have done the same.
                let is_ours = !refused && (!failed || self.is_open(change.number));
                let is_save = matches!(change.wish, Wish::Save(_));
                let made = (is_ours || is_save).then_some(&change);
                self.learn(stored, made, offline, here);
                self.last = None;
                if is_ours && change.wish == Wish::TurnOff {
                    step.said.push(Said::TurnedOff);
                }
            }
            Some((change, problem, refused, failed, outcome)) => {
                self.learn(stored, None, offline, here);
                if outcome == Outcome::NotMade || refused {
                    if !failed {
                        step.said.extend(self.fail(problem, refused));
                    }
                } else if !failed {
                    step.said.extend(self.unsure());
                } else if self.is_open(change.number)
                    && let Some(last) = &mut self.last
                {
                    // It may have been made after all, with other words.
                    last.stage = Stage::Unknown {
                        problem,
                        refused,
                        told: true,
                    };
                }
            }
            None => self.learn(stored, None, offline, here),
        }
        self.looked();
        self.settle();
        step.look_again = !self.open.is_empty();
        step
    }

    /// The server could not be read. `None`: there is no connection to ask with; once it is back, all are read.
    pub(super) fn was_not_read(&mut self, problem: Option<Problem>) -> Step {
        // A page that was read since it opened stays as it is: somebody may be writing in it.
        if self.seen != Seen::Now && problem.is_some() {
            self.unread = problem;
        }
        Step {
            said: self.unsure().into_iter().collect(),
            ..Step::default()
        }
    }

    /// Working something out failed, and what it would have said is lost: nothing is known of what was on its way, and what waited for it was not sent.
    pub(super) fn stumbled(&mut self, problem: Problem) -> Step {
        if let Some(change) = self.sent.take() {
            self.open.push(Open {
                change,
                unseen: true,
                looks: LOOKS,
            });
        }
        if let Some(last) = &mut self.last
            && matches!(last.stage, Stage::Sent)
        {
            last.stage = Stage::Unknown {
                problem: problem.clone(),
                refused: false,
                told: false,
            };
        }
        let is_waiting = self
            .last
            .as_ref()
            .is_some_and(|last| matches!(last.stage, Stage::Waits));
        let said = if is_waiting {
            self.fail(problem.clone(), true)
        } else {
            None
        };
        self.unread = Some(problem);
        Step {
            said: said.into_iter().collect(),
            ..Step::default()
        }
    }

    pub(super) fn went_offline(&mut self) {
        self.outdated();
    }

    /// What was seen may not be so any more.
    fn outdated(&mut self) {
        if self.seen == Seen::Now {
            self.seen = Seen::Before;
        }
    }

    /// What became of the last wish cannot be found out now. The page says so by itself.
    fn unsure(&mut self) -> Option<Said> {
        let last = self.last.as_mut()?;
        let Stage::Unknown { told, .. } = &mut last.stage else {
            return None;
        };
        if std::mem::replace(told, true) {
            return None;
        }
        match last.wish {
            Wish::Save(_) => None,
            Wish::TurnOff => Some(Said::Unsure { off: true }),
            Wish::Undo(_) => Some(Said::Unsure { off: false }),
        }
    }

    /// The server was seen.
    fn looked(&mut self) {
        self.open.retain_mut(|open| {
            open.unseen = false;
            open.looks -= 1;
            open.looks > 0
        });
    }

    fn is_open(&self, number: u64) -> bool {
        self.open.iter().any(|open| open.change.number == number)
    }

    /// Something was sent that the server may have, and that was not seen there or not since.
    fn is_unseen(&self) -> bool {
        self.open.iter().any(|open| open.unseen)
    }

    /// What was proved last is what the server has, as far as this computer changed it.
    fn is_certain(&self) -> bool {
        self.uncertain() == Parts::NONE
    }

    /// The parts of which that is not known.
    fn uncertain(&self) -> Parts {
        if self.seen == Seen::NotYet {
            return Parts::ALL;
        }
        let open = self.open.iter().filter(|open| open.unseen);
        let open = open.map(|open| &open.change);
        let parts = open.chain(&self.sent).map(|change| change.parts);
        parts.fold(Parts::NONE, Parts::or)
    }

    /// Where it is known what the server has, a form that says the same is no change any more, and nothing is left
    /// then that could not be saved.
    fn settle(&mut self) {
        let uncertain = self.uncertain();
        if let (Some(shown), Some(draft)) = (&self.shown, &mut self.draft) {
            let differs = form::difference(&draft.form, shown, self.one_text);
            draft.touched = draft.touched.and(differs.or(uncertain));
        }
        self.draft.take_if(|draft| draft.touched == Parts::NONE);
        if self.draft.is_none() && uncertain == Parts::NONE {
            self.last.take_if(|last| {
                matches!(
                    (&last.wish, &last.stage),
                    (Wish::Save(_), Stage::Failed { .. })
                )
            });
        }
    }

    /// The server has `stored`; `made` is the change that brought it there.
    fn learn(&mut self, stored: Known, made: Option<&Change>, offline: bool, here: &Here) {
        let before = self.known.take().map(|(known, _)| known);
        let refused = |change: &Change| {
            change.wanted.outside != Outside::Nobody && stored.outside == Outside::Nobody
        };
        let mut is_new = true;
        let known = if let Some(change) = made {
            match &change.wish {
                Wish::Save(saved) => {
                    self.outside_refused = refused(change);
                    // What was typed since is not saved.
                    if let Some(draft) = &mut self.draft {
                        let since = form::difference(&draft.form, &saved.form, self.one_text);
                        draft.touched = draft.touched.without(change.parts.without(since));
                    }
                    if let Some(shown) = &mut self.shown {
                        form::take(shown, &saved.form, change.parts);
                    }
                    self.before_off = None;
                }
                // They may have been off already: then there is still what they were before that.
                Wish::TurnOff => {
                    let was_on = before.filter(|before| before.on(here.now) != RepliesOn::Off);
                    self.before_off = was_on.or(self.before_off.take());
                }
                Wish::Undo(_) => self.before_off = None,
            }
            stored.with_memory_of(&change.wanted)
        } else if let Some(before) = before {
            let known = stored.with_memory_of(&before);
            is_new = known != before || self.shown.is_none();
            known
        } else {
            stored
        };
        self.known = Some((known, here.now));
        self.unread = None;
        // An answer from before the connection went away: they are read again when it is back.
        self.seen = if offline { Seen::Before } else { Seen::Now };
        if is_new {
            self.make_form(here);
        }
    }

    fn make_form(&mut self, here: &Here) {
        let Some((known, _)) = &self.known else {
            return;
        };
        let (mut form, missing) = known.shown(here.now, &here.zone, self.one_text);
        self.missing = missing;
        self.told_missing = [0, 1].map(|which| missing[which] && self.told_missing[which]);
        // A text that says the same stays as the editor has it, or it would load it again under the user's hands.
        if let Some(shown) = &self.shown {
            let same = Parts {
                texts: [true; 2],
                ..Parts::NONE
            };
            let same = same.without(form::difference(shown, &form, self.one_text));
            form::take(&mut form, shown, same);
        }
        let differs = |other: &RepliesForm| form::difference(other, &form, self.one_text);
        // What the user did not change is as the server has it, on the page too.
        let is_another = if let Some(draft) = &mut self.draft {
            let before = draft.form.clone();
            let changed = differs(&draft.form).without(draft.touched);
            form::take(&mut draft.form, &form, changed);
            // The other end of what the user chose stays while the server has no dates.
            draft.form != before
        } else {
            self.shown
                .as_ref()
                .is_none_or(|shown| differs(shown) != Parts::NONE)
        };
        if is_another {
            self.revision += 1;
        }
        self.shown = Some(form);
    }

    // ----- What the page says -----

    fn problem(&self) -> Option<&Problem> {
        match self.last.as_ref()? {
            Last {
                wish: Wish::Save(_),
                stage: Stage::Failed { problem, .. },
                ..
            } => Some(problem),
            _ => None,
        }
    }

    /// Nobody knows whether the server has what was changed last.
    fn in_doubt(&self) -> bool {
        let last = self.last.as_ref().map(|last| &last.stage);
        // While something is on its way, its answer will say it.
        matches!(last, Some(Stage::Unknown { .. })) || (self.sent.is_none() && self.is_unseen())
    }

    fn is_saving(&self) -> bool {
        let waits = |last: &Last| matches!(last.stage, Stage::Waits);
        let wish = self.sent.as_ref().map(|sent| &sent.wish);
        let next = self.last.as_ref().filter(|last| waits(last));
        matches!(wish, Some(Wish::Save(_)))
            || next.is_some_and(|last| matches!(last.wish, Wish::Save(_)))
    }

    fn state(&self, offline: bool) -> RepliesState {
        let known = self.known.as_ref().filter(|_| self.shown.is_some());
        let is_offline = |problem: &Problem| problem.reason == ProblemReason::Offline;
        match (&self.unread, known) {
            (Some(problem), _) if problem.reason == ProblemReason::NotAllowed => {
                RepliesState::NotAllowed
            }
            (Some(problem), Some((_, read_at))) if is_offline(problem) => {
                RepliesState::AsOf { read_at: *read_at }
            }
            (_, Some((_, read_at))) if offline => RepliesState::AsOf { read_at: *read_at },
            (Some(problem), _) => RepliesState::Unavailable(problem.clone()),
            (None, None) if offline => RepliesState::Unavailable(Problem {
                reason: ProblemReason::Offline,
                details: "There is no connection.".to_owned(),
            }),
            (None, Some(_)) if self.seen == Seen::Now => RepliesState::Current,
            (None, _) => RepliesState::Loading,
        }
    }

    pub(super) fn page(&self, account: AccountId, now: Timestamp, offline: bool) -> RepliesPage {
        let state = self.state(offline);
        let shows = matches!(state, RepliesState::Current | RepliesState::AsOf { .. });
        RepliesPage {
            account,
            form: self.form().filter(|_| shows).cloned(),
            state,
            revision: self.revision,
            on: self.known().map_or(RepliesOn::Off, |known| known.on(now)),
            changed: self.draft.is_some(),
            saving: self.is_saving(),
            problem: self.problem().cloned(),
            in_doubt: self.in_doubt(),
            mistake: match self.last.as_ref().map(|last| &last.stage) {
                Some(Stage::Mistaken(mistake)) => Some(*mistake),
                _ => None,
            },
            one_text: self.one_text,
            narrowed: self
                .known()
                .filter(|_| shows)
                .and_then(|known| known.narrowed),
            outside_refused: self.outside_refused,
            missing: self.missing(),
        }
    }
}

pub(super) fn unexpected(details: &str) -> Problem {
    Problem {
        reason: ProblemReason::Unexpected,
        details: details.to_owned(),
    }
}

#[cfg(test)]
#[path = "course_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "missing_tests.rs"]
mod missing_tests;
