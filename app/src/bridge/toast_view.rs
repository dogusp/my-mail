//! What the `Toasts` object shows and what becomes of each toast (DESIGN §3.8, §3.10). Plain
//! Rust, so it is tested without Qt; the `QObject` copies the view into properties and sends the
//! commands this returns.

use std::collections::VecDeque;

use my_mail_core::{AccountAction, AccountId, AccountsProblem, Command};

use my_mail_core::writing::DraftId;

use super::reading_view::{Notice, Offer};
use super::writing_desk::{Offered, Told};

/// The `Toasts` properties.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // The QML properties.
pub(crate) struct ToastView {
    pub(crate) message: String,
    pub(crate) action_text: String,
    /// A button before that one.
    pub(crate) second_action_text: String,
    pub(crate) error: bool,
    pub(crate) undoable: bool,
    pub(crate) showing: bool,
    pub(crate) serial: i32,
    /// What it is about, for its icon; empty for none.
    pub(crate) kind: &'static str,
    /// What screen readers hear in place of the words; empty for the words.
    pub(crate) spoken: String,
    /// It stays until it is taken away here.
    pub(crate) held: bool,
}

/// What became of the toast showing, as the view reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// Its action (Undo).
    Act,
    /// Its second action.
    ActSecond,
    /// Dismiss.
    Dismiss,
    /// Its time ran out.
    Expire,
}

/// What a toast says that waits for its turn.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Words {
    Notice(Notice, Option<(&'static str, Offer)>),
    /// How far something is.
    Progress(Notice),
    Writing(Told),
}

/// A toast that waits, or that nobody may miss.
#[derive(Debug, Clone, PartialEq, Eq)]
struct InTurn {
    words: Words,
    /// Nobody may miss it: when another toast takes its place it comes back.
    comes_back: bool,
    /// Sent once the user is done with it.
    seen: Option<Command>,
}

impl InTurn {
    fn only_now(words: Words) -> Self {
        Self {
            words,
            comes_back: false,
            seen: None,
        }
    }
}

/// Whether that is all there is to it: no error, and nothing that can be taken back.
fn is_only_news(notice: &Notice) -> bool {
    let undo = matches!(notice.offer, Some(("Undo", _)));
    !(notice.error || notice.undoable || undo)
}

/// The toast showing, the account whose removal waits for it, and the account an Undo is
/// bringing back.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Toasts {
    pub(crate) view: ToastView,
    removal: Option<AccountId>,
    /// What the button of a toast of the reading pane does.
    offer: Option<Offer>,
    second: Option<Offer>,
    /// The message whose sending it follows.
    follows: Option<DraftId>,
    /// The step of a change in the calendar it can take back.
    step: Option<i64>,
    /// Its undo is its own button alone, and no step of the history.
    own_undo: bool,
    /// It says how far something is, and changes where it stands.
    is_progress: bool,
    /// The toast showing, when it is one that nobody may miss.
    this_turn: Option<InTurn>,
    /// Those that wait for the toast showing.
    turns: VecDeque<InTurn>,
    /// Undo was pressed and the core's list does not have the account back yet.
    restoring: Option<AccountId>,
}

impl Toasts {
    /// Whether a removed account may still come back: its removal waits for the toast, or an
    /// Undo waits for the core. The window stays on the accounts meanwhile, so it does not
    /// flash first start between Undo and the list that brings the account back.
    pub(crate) fn removal_pending(&self) -> bool {
        self.removal.is_some() || self.restoring.is_some()
    }

    /// Whether the toast showing offers an undo that the history of changes to mail does not have:
    /// an account that was removed, a message that is being sent, a draft that was discarded.
    pub(crate) fn offers_own_undo(&self) -> bool {
        self.view.showing && (self.removal.is_some() || self.own_undo)
    }

    /// The core sent its list. The core answers every Undo (ARCHITECTURE §5): with the list that
    /// has the account back, with the list again when it was visible already or is unknown, or
    /// with [`AccountsProblem`] when the removal is final. Any list after an Undo is therefore its
    /// answer (or newer than it), and ends the wait. True when it did.
    pub(crate) fn listed(&mut self) -> bool {
        self.restoring.take().is_some()
    }

    /// An account was removed: the Undo toast. `stopped` says which files are no longer brought
    /// into it. The toast it replaces goes without its action.
    pub(crate) fn removed(
        &mut self,
        account: AccountId,
        address: &str,
        stopped: &str,
    ) -> Option<Command> {
        let replaced = self.replace();
        self.removal = Some(account);
        self.show(
            format!("Removed {address} from my-mail. Its mail stays on the server.{stopped}"),
            "Undo",
            false,
            true,
        );
        replaced
    }

    /// An account action failed: an error toast that stays until dismissed. `listed` says whether
    /// the account is in the list the core sent last.
    pub(crate) fn problem(&mut self, problem: &AccountsProblem, listed: bool) -> Option<Command> {
        if self.restoring == Some(problem.account.id) {
            self.restoring = None;
        }
        let text = problem_message(problem, listed);
        if problem.action == AccountAction::Remove {
            // Several can fail at one start.
            return self.tell_in_turn(Notice::error(text), None);
        }
        let replaced = self.replace();
        self.show(text, "", true, false);
        replaced
    }

    /// Something that nobody may miss, though several of it can come at once. It waits for a toast that stays until it is dismissed, for
    /// one whose Undo would go with it, and for those before it. When another toast takes its place it comes back; `seen` is sent once the user is done with it
    /// ([`Self::go_on`]).
    pub(crate) fn tell_in_turn(
        &mut self,
        notice: Notice,
        seen: Option<Command>,
    ) -> Option<Command> {
        self.wait_for_turn(notice, None, seen)
    }

    /// The same, with a second button.
    pub(crate) fn tell_both_in_turn(
        &mut self,
        notice: Notice,
        second: (&'static str, Offer),
    ) -> Option<Command> {
        self.wait_for_turn(notice, Some(second), None)
    }

    fn wait_for_turn(
        &mut self,
        notice: Notice,
        second: Option<(&'static str, Offer)>,
        seen: Option<Command>,
    ) -> Option<Command> {
        let is_kept = self.this_turn.is_some()
            || self.view.error
            || self.view.undoable
            || self.view.held && !self.is_progress && self.follows.is_none();
        let waits = !self.turns.is_empty() || self.view.showing && is_kept;
        self.turns.push_back(InTurn {
            words: Words::Notice(notice, second),
            comes_back: true,
            seen,
        });
        if waits { None } else { self.next_turn() }
    }

    fn next_turn(&mut self) -> Option<Command> {
        let next = self.turns.pop_front()?;
        let replaced = match next.words.clone() {
            Words::Notice(notice, second) => self.say_with(notice, second),
            Words::Progress(notice) => self.say_progress(notice),
            Words::Writing(told) => self.say_writing(told),
        };
        self.this_turn = Some(next).filter(|next| next.comes_back);
        replaced
    }

    /// The toast may have gone: then the next one shows that waited for its turn. What is to be sent for the one that went.
    pub(crate) fn go_on(&mut self) -> Option<Command> {
        if self.view.showing {
            return None;
        }
        let gone = self.this_turn.take();
        // Nothing is showing, so nothing is replaced.
        self.next_turn();
        gone.and_then(|gone| gone.seen)
    }

    /// Something the reading pane has to say. The toast it replaces goes without its action; what is only news waits for a toast
    /// whose Undo would go with it.
    #[cfg(test)]
    pub(crate) fn tell(&mut self, notice: Notice) -> Option<Command> {
        self.tell_with(notice, None)
    }

    fn say(&mut self, notice: Notice) -> Option<Command> {
        let replaced = self.replace();
        let (action, offer) = notice.offer.unzip();
        self.offer = offer;
        // What is said here is no step of the mail's history: only the toast can take it back.
        self.own_undo = notice.undoable;
        self.show(
            notice.text,
            action.unwrap_or_default(),
            notice.error,
            notice.undoable,
        );
        replaced
    }

    /// The same, with a second button.
    pub(crate) fn tell_with(
        &mut self,
        notice: Notice,
        second: Option<(&'static str, Offer)>,
    ) -> Option<Command> {
        if self.offers_own_undo() && is_only_news(&notice) {
            // The newest is enough, as if each had taken the place of the one before.
            self.turns
                .retain(|turn| turn.comes_back || !matches!(turn.words, Words::Notice(..)));
            let words = Words::Notice(notice, second);
            self.turns.push_back(InTurn::only_now(words));
            return None;
        }
        self.say_with(notice, second)
    }

    fn say_with(
        &mut self,
        notice: Notice,
        second: Option<(&'static str, Offer)>,
    ) -> Option<Command> {
        let replaced = self.say(notice);
        let (action, offer) = second.unzip();
        self.second = offer;
        action
            .unwrap_or_default()
            .clone_into(&mut self.view.second_action_text);
        replaced
    }

    /// How far something is. The words change where they are; once their toast has gone they do not come back,
    /// until something else `begins`.
    pub(crate) fn tell_progress(&mut self, notice: Notice, begins: bool) -> Option<Command> {
        let mine = self.view.showing && self.is_progress;
        let waited = self.take_progress();
        if !mine && !begins && !waited {
            return None;
        }
        if !mine && self.offers_own_undo() {
            let words = Words::Progress(notice);
            self.turns.push_back(InTurn::only_now(words));
            return None;
        }
        self.say_progress(notice)
    }

    /// Takes what waits to say how far something is; false without any.
    fn take_progress(&mut self) -> bool {
        let before = self.turns.len();
        self.turns
            .retain(|turn| !matches!(turn.words, Words::Progress(_)));
        self.turns.len() < before
    }

    fn say_progress(&mut self, notice: Notice) -> Option<Command> {
        let mine = self.view.showing && self.is_progress;
        let serial = self.view.serial;
        let replaced = self.say(notice);
        self.is_progress = true;
        self.view.held = true;
        if mine {
            // Not news.
            self.view.serial = serial;
        }
        replaced
    }

    /// It is done or was stopped, and nothing is said about it. True when its toast was showing.
    pub(crate) fn progress_over(&mut self) -> bool {
        self.take_progress();
        let mine = self.view.showing && self.is_progress;
        if mine {
            self.view.showing = false;
            self.replace();
        }
        mine
    }

    /// Something about a mail that was written. The words about one being sent change where they are,
    /// and once their toast has gone they do not come back.
    pub(crate) fn tell_writing(&mut self, mut told: Told) -> Option<Command> {
        let about = told.follows.or(told.in_turn);
        // What waited to be said about this message, or to be said again, is old now.
        if let Some(draft) = about {
            told.starts |= self.take_writing(draft);
        }
        let mine = self.view.showing && about.is_some() && self.follows == about;
        if !mine
            && !told.starts
            && (told.follows.is_some() && !told.ends || self.view.showing && told.ends)
        {
            return None;
        }
        let comes_back = told.in_turn.is_some();
        // An error that comes by itself takes no undo away either; one the user has just caused is said at once.
        let waits = comes_back || !told.error && !told.undo;
        let turn = InTurn {
            comes_back,
            ..InTurn::only_now(Words::Writing(told.clone()))
        };
        if !mine && self.offers_own_undo() && waits {
            self.turns.push_back(turn);
            return None;
        }
        let replaced = self.say_writing(told);
        self.this_turn = Some(turn).filter(|turn| turn.comes_back);
        replaced
    }

    /// Takes what waits to be said about a message, and what would come back about it; false without any.
    fn take_writing(&mut self, draft: DraftId) -> bool {
        let is_old = |turn: &InTurn| match &turn.words {
            Words::Writing(told) => told.follows.or(told.in_turn) == Some(draft),
            Words::Notice(..) | Words::Progress(_) => false,
        };
        let before = self.turns.len();
        self.turns.retain(|turn| !is_old(turn));
        let would_come_back = self.this_turn.take_if(|turn| is_old(turn)).is_some();
        would_come_back || self.turns.len() < before
    }

    fn say_writing(&mut self, told: Told) -> Option<Command> {
        let mine = self.view.showing && told.follows.is_some() && self.follows == told.follows;
        let serial = self.view.serial;
        // The next second of a countdown is not news.
        let same = mine && self.view.kind == told.kind && self.view.held == told.held;
        let (action, offer) = told.offer.unzip();
        let replaced = self.say(Notice {
            text: told.text,
            offer: action.zip(offer.map(|offer| match offer {
                Offered::Write(command) => Offer::Send(Command::Writing(command)),
                Offered::All(commands) => Offer::SendAll(commands),
                Offered::Outbox(draft) => Offer::Outbox(draft),
            })),
            error: told.error,
            undoable: told.undo,
        });
        self.view.kind = told.kind;
        self.view.spoken = told.spoken;
        self.view.held = told.held;
        self.follows = told.follows;
        self.own_undo = told.undo;
        if same {
            self.view.serial = serial;
        }
        replaced
    }

    /// A change in the calendar that can be taken back until its time is over. `starts` for its first words; the seconds after them
    /// are no news, and once the toast has gone they do not come back.
    pub(crate) fn tell_step(
        &mut self,
        step: i64,
        notice: Notice,
        second: Option<(&'static str, Offer)>,
        starts: bool,
    ) -> Option<Command> {
        if starts {
            let replaced = self.say_with(notice, second);
            self.view.held = true;
            self.step = Some(step);
            return replaced;
        }
        if self.view.showing && self.step == Some(step) {
            self.view.message = notice.text;
        }
        None
    }

    /// It can't be taken back any more, or was: its toast goes. True when it was showing.
    pub(crate) fn step_over(&mut self, step: i64) -> bool {
        let mine = self.view.showing && self.step == Some(step);
        if mine {
            self.view.showing = false;
            self.replace();
        }
        mine
    }

    /// The message is not being sent any more: its toast goes. True when it was showing.
    pub(crate) fn sending_over(&mut self, draft: DraftId) -> bool {
        self.take_writing(draft);
        let mine = self.view.showing && self.follows == Some(draft);
        if mine {
            self.view.showing = false;
            self.replace();
        }
        mine
    }

    /// What the user did with the toast; what it means, if anything. Ignored when no toast
    /// shows (a late report from a toast that was already replaced).
    pub(crate) fn outcome(&mut self, outcome: Outcome) -> Option<Offer> {
        if !self.view.showing {
            return None;
        }
        // Writing to those who are told takes nothing back: the change can be, as long as its toast counts.
        if outcome == Outcome::ActSecond && self.step.is_some() {
            self.view.second_action_text.clear();
            return self.second.take();
        }
        self.view.showing = false;
        self.follows = None;
        self.step = None;
        self.own_undo = false;
        self.is_progress = false;
        let (first, second) = (self.offer.take(), self.second.take());
        let offer = match outcome {
            Outcome::Act => first,
            Outcome::ActSecond => second,
            Outcome::Dismiss | Outcome::Expire => None,
        };
        let Some(account) = self.removal.take() else {
            return offer;
        };
        Some(Offer::Send(match outcome {
            Outcome::Act => {
                self.restoring = Some(account);
                Command::UndoRemoveAccount { account }
            }
            Outcome::ActSecond | Outcome::Dismiss | Outcome::Expire => {
                Command::FinishRemovingAccount { account }
            }
        }))
    }

    /// A newer toast replaces the one showing: a removal waiting for it is finished, and one that nobody may miss comes back after it.
    fn replace(&mut self) -> Option<Command> {
        if let Some(this) = self.this_turn.take() {
            self.turns.push_front(this);
        }
        self.offer = None;
        self.second = None;
        self.follows = None;
        self.step = None;
        self.own_undo = false;
        self.is_progress = false;
        self.removal
            .take()
            .map(|account| Command::FinishRemovingAccount { account })
    }

    fn show(&mut self, message: String, action: &str, error: bool, undoable: bool) {
        self.view = ToastView {
            message,
            action_text: action.to_owned(),
            second_action_text: String::new(),
            error,
            undoable,
            showing: true,
            serial: self.view.serial.wrapping_add(1),
            ..ToastView::default()
        };
    }
}

/// An account action that failed, in plain words (DESIGN §6: what happened, then what follows).
/// The technical cause is in the core's log, not in the toast.
pub(crate) fn problem_message(problem: &AccountsProblem, listed: bool) -> String {
    let address = &problem.account.address;
    match problem.action {
        AccountAction::Move => {
            format!("Couldn't move {address}. The list is back as it was.")
        }
        AccountAction::Remove if listed => {
            format!("Couldn't remove {address}. It's still in my-mail; try again.")
        }
        AccountAction::Remove => format!(
            "Couldn't finish removing {address}. my-mail finishes it the next time it starts."
        ),
        AccountAction::Undo => format!("Couldn't bring back {address}. It stays removed."),
    }
}

#[cfg(test)]
mod tests {
    use my_mail_core::{AccountKind, AccountSummary};

    use super::*;

    fn summary(address: &str) -> AccountSummary {
        AccountSummary {
            id: AccountId::random(),
            display_name: "Sam Lee".into(),
            address: address.into(),
            initials: "SL".into(),
            kind: AccountKind::Personal,
            server: None,
            own_registration: false,
            needs_sign_in: false,
        }
    }

    fn problem(action: AccountAction) -> AccountsProblem {
        AccountsProblem {
            action,
            account: summary("sam.lee@example.org"),
            details: "database is locked".into(),
        }
    }

    #[test]
    fn a_change_in_the_calendar_counts_down_in_one_toast() {
        use my_mail_core::calendar::CalendarCommand;

        let undo = || Offer::Send(Command::Calendar(CalendarCommand::Undo { step: 7 }));
        let notice = |seconds: u8| Notice {
            text: format!("Deleted, {seconds} s"),
            offer: Some(("Undo", undo())),
            error: false,
            undoable: true,
        };
        let mut toasts = Toasts::default();
        assert_eq!(toasts.tell_step(7, notice(10), None, true), None);
        let first = toasts.view.clone();
        assert!(first.showing && first.held && first.undoable);
        assert!(toasts.offers_own_undo(), "Ctrl+Z takes it back");
        toasts.tell_step(7, notice(9), None, false);
        assert_eq!(toasts.view.message, "Deleted, 9 s");
        assert_eq!(toasts.view.serial, first.serial, "no news");
        assert_eq!(toasts.outcome(Outcome::Act), Some(undo()));
        // The user is done with it: the next second doesn't bring it back.
        toasts.tell_step(7, notice(8), None, false);
        assert!(!toasts.view.showing);

        toasts.tell_step(8, notice(10), None, true);
        assert!(!toasts.step_over(7), "another one's");
        assert!(toasts.step_over(8));
        assert!(!toasts.view.showing);
        assert_eq!(toasts.outcome(Outcome::Act), None);

        // Something else is said meanwhile: that stays.
        toasts.tell_step(9, notice(10), None, true);
        toasts.tell(Notice::error("Something else".to_owned()));
        toasts.tell_step(9, notice(9), None, false);
        assert!(!toasts.step_over(9));
        assert_eq!(toasts.view.message, "Something else");
    }

    #[test]
    fn what_nobody_may_miss_is_said_one_after_the_other() {
        let account = AccountId::random;
        let (one, two, three) = (account(), account(), account());
        // Any command will do.
        let seen = |account| Some(Command::FinishRemovingAccount { account });
        let notice = |text: &str| Notice {
            error: false,
            ..Notice::error(text.to_owned())
        };
        let mut toasts = Toasts::default();
        assert_eq!(toasts.tell_in_turn(notice("One"), seen(one)), None);
        assert_eq!(toasts.tell_in_turn(notice("Two"), seen(two)), None);
        toasts.tell_in_turn(notice("Three"), seen(three));
        assert_eq!(toasts.view.message, "One");
        assert_eq!(toasts.go_on(), None, "it is showing");
        let serial = toasts.view.serial;
        assert_eq!(toasts.outcome(Outcome::Expire), None);
        assert_eq!(toasts.go_on(), seen(one));
        assert_eq!((&*toasts.view.message, toasts.view.showing), ("Two", true));
        assert_ne!(toasts.view.serial, serial);

        // Something else takes its place: nobody has seen it for sure, so it comes back.
        toasts.tell(notice("Moved"));
        assert_eq!(toasts.go_on(), None);
        assert_eq!(toasts.view.message, "Moved");
        toasts.outcome(Outcome::Dismiss);
        assert_eq!(toasts.go_on(), None, "Two was not seen");
        assert_eq!(toasts.view.message, "Two");
        toasts.outcome(Outcome::Dismiss);
        assert_eq!(toasts.go_on(), seen(two));
        assert_eq!(toasts.view.message, "Three");
        toasts.outcome(Outcome::Dismiss);
        assert_eq!(toasts.go_on(), seen(three));
        assert!(!toasts.view.showing);
        assert_eq!(toasts.go_on(), None, "only once");
        assert!(!toasts.view.showing);
    }

    #[test]
    fn a_message_beside_a_change_leaves_its_undo() {
        let undo = || Offer::Copy("undo".to_owned());
        let notice = |seconds: u64| Notice {
            text: format!("Telling 5 people about the new time in {seconds} s"),
            offer: Some(("Undo", undo())),
            error: false,
            undoable: true,
        };
        let write = || Some(("Add a message", Offer::Copy("write".to_owned())));
        let mut toasts = Toasts::default();
        toasts.tell_step(7, notice(10), write(), true);
        assert_eq!(toasts.view.second_action_text, "Add a message");
        assert_eq!(
            toasts.outcome(Outcome::ActSecond),
            Some(Offer::Copy("write".to_owned()))
        );
        assert!(toasts.view.showing && toasts.view.undoable && toasts.offers_own_undo());
        // Once is enough, and the next second doesn't bring it back.
        toasts.tell_step(7, notice(9), write(), false);
        assert_eq!(
            toasts.view.message,
            "Telling 5 people about the new time in 9 s"
        );
        assert_eq!(toasts.view.second_action_text, "");
        assert_eq!(toasts.outcome(Outcome::ActSecond), None);
        assert_eq!(toasts.outcome(Outcome::Act), Some(undo()));
        assert!(!toasts.view.showing);
    }

    #[test]
    fn both_buttons_of_what_nobody_may_miss_come_with_its_turn() {
        let send = |text: &str| Offer::Copy(text.to_owned());
        let mut toasts = Toasts::default();
        toasts.tell(Notice::error("The disk is full.".to_owned()));
        let notice = Notice {
            offer: Some(("Try again", send("again"))),
            ..Notice::error("Couldn't move “Lunch”.".to_owned())
        };
        assert_eq!(
            toasts.tell_both_in_turn(notice, ("Show", send("show"))),
            None
        );
        assert_eq!(toasts.view.second_action_text, "");
        for (outcome, offer) in [(Outcome::ActSecond, "show"), (Outcome::Act, "again")] {
            let mut toasts = toasts.clone();
            toasts.outcome(Outcome::Dismiss);
            toasts.go_on();
            assert_eq!(toasts.view.message, "Couldn't move “Lunch”.");
            let (first, second) = (&toasts.view.action_text, &toasts.view.second_action_text);
            assert_eq!((first.as_str(), second.as_str()), ("Try again", "Show"));
            assert_eq!(toasts.outcome(outcome), Some(send(offer)));
        }
    }

    #[test]
    fn what_nobody_may_miss_waits_for_what_stays_until_it_is_dismissed() {
        let failed = || Notice::error("Couldn't archive “Lunch”.".to_owned());
        // It takes the place of what goes by itself.
        let mut toasts = Toasts::default();
        toasts.tell(Notice {
            error: false,
            ..Notice::error("Archived “Lunch”".to_owned())
        });
        toasts.tell_in_turn(failed(), None);
        assert_eq!(toasts.view.message, failed().text);
        // An error, and what is said only once, stay.
        let mut toasts = Toasts::default();
        toasts.tell(Notice::error("The disk is full.".to_owned()));
        toasts.tell_in_turn(failed(), None);
        assert_eq!(toasts.view.message, "The disk is full.");
        toasts.outcome(Outcome::Dismiss);
        toasts.go_on();
        assert_eq!(toasts.view.message, failed().text);
        let mut toasts = Toasts::default();
        toasts.tell_writing(Told {
            text: "“Lunch” wasn't sent".to_owned(),
            spoken: String::new(),
            kind: "warning",
            offer: None,
            error: false,
            undo: false,
            held: true,
            follows: None,
            in_turn: None,
            starts: true,
            ends: false,
        });
        toasts.tell_in_turn(failed(), None);
        assert_eq!(toasts.view.message, "“Lunch” wasn't sent");
    }

    /// The toasts that can take something back and that nothing else can: each with what is showing while it stands.
    fn with_an_undo() -> Vec<Toasts> {
        let undoable = || Notice {
            offer: Some(("Undo", Offer::Send(Command::QueryAccounts))),
            error: false,
            undoable: true,
            ..Notice::error("Draft discarded".to_owned())
        };
        let mut all = [(); 4].map(|()| Toasts::default());
        all[0].removed(AccountId::random(), "a@example.com", "");
        all[1].tell(undoable());
        all[2].tell_step(7, undoable(), None, true);
        all[3].tell_writing(first(sending(1, "Sending in 10 s")));
        all.into()
    }

    #[test]
    fn what_nobody_may_miss_takes_no_undo_away() {
        for mut toasts in with_an_undo() {
            let before = toasts.view.clone();
            assert_eq!(
                toasts.tell_in_turn(Notice::error("One".to_owned()), None),
                None
            );
            assert_eq!(toasts.go_on(), None);
            assert_eq!(toasts.view, before);
            assert!(toasts.offers_own_undo());
            // Its undo still does what it says.
            assert!(toasts.outcome(Outcome::Act).is_some());
            toasts.go_on();
            assert_eq!((&*toasts.view.message, toasts.view.error), ("One", true));
        }
        // Each way such a toast ends lets the next one through.
        let [mut removal, _, mut step, mut sending] =
            <[Toasts; 4]>::try_from(with_an_undo()).expect("four");
        for toasts in [&mut removal, &mut step, &mut sending] {
            toasts.tell_in_turn(Notice::error("One".to_owned()), None);
        }
        assert!(matches!(
            removal.outcome(Outcome::Expire),
            Some(Offer::Send(Command::FinishRemovingAccount { .. }))
        ));
        assert!(step.step_over(7));
        assert!(sending.sending_over(draft_id(1)));
        for toasts in [&mut removal, &mut step, &mut sending] {
            toasts.go_on();
            assert_eq!(toasts.view.message, "One");
        }
    }

    #[test]
    fn what_is_only_news_takes_no_undo_away() {
        let news = |text: &str| Notice {
            offer: Some(("Show", Offer::Copy("show".into()))),
            error: false,
            ..Notice::error(text.to_owned())
        };
        let second = || Some(("Always for this sender", Offer::Copy("always".into())));
        for mut toasts in with_an_undo() {
            let before = toasts.view.clone();
            assert_eq!(toasts.tell(news("Saved")), None);
            assert_eq!(toasts.tell_with(news("Saved again"), second()), None);
            assert_eq!(toasts.go_on(), None);
            assert_eq!(toasts.view, before);
            toasts.outcome(Outcome::Dismiss);
            assert_eq!(toasts.go_on(), None);
            // The newest, and only that one.
            assert_eq!(toasts.view.message, "Saved again");
            assert_eq!(toasts.view.second_action_text, "Always for this sender");
            // When something takes its place it doesn't come back.
            toasts.tell(news("Copied"));
            assert_eq!(toasts.view.message, "Copied");
            toasts.outcome(Outcome::Dismiss);
            toasts.go_on();
            assert!(!toasts.view.showing);
        }
        // An error and a newer undo are shown at once: Ctrl+Z takes back what was done last.
        for mut toasts in with_an_undo() {
            toasts.tell(Notice::error("The disk is full.".to_owned()));
            assert_eq!(toasts.view.message, "The disk is full.");
        }
        for mut toasts in with_an_undo() {
            toasts.tell(Notice {
                offer: Some(("Undo", Offer::Send(Command::QueryAccounts))),
                ..news("Archived")
            });
            assert_eq!(toasts.view.message, "Archived");
        }
    }

    #[test]
    fn a_message_whose_words_wait_is_said_as_it_is_by_then() {
        let quiet = |text: &str| Told {
            undo: false,
            offer: None,
            ..sending(2, text)
        };
        let waiting = || {
            let mut toasts = Toasts::default();
            toasts.removed(AccountId::random(), "a@example.com", "");
            assert_eq!(toasts.tell_writing(first(quiet("Sending…"))), None);
            assert!(toasts.view.message.starts_with("Removed"));
            toasts
        };
        let ends = |mut toasts: Toasts| {
            toasts.outcome(Outcome::Dismiss);
            toasts.go_on();
            toasts.view
        };
        let view = ends(waiting());
        assert_eq!((&*view.message, view.held), ("Sending…", true));
        let mut toasts = waiting();
        toasts.tell_writing(sent(2));
        let view = ends(toasts);
        assert_eq!((&*view.message, view.kind), ("Sent", "success"));
        assert!(!view.held);
        let mut toasts = waiting();
        assert!(!toasts.sending_over(draft_id(2)), "it was not showing");
        assert!(!ends(toasts).showing);
        // An error the user has just caused waits for nothing.
        let mut toasts = waiting();
        toasts.tell_writing(Told {
            error: true,
            ends: true,
            ..quiet("Couldn't send it")
        });
        assert_eq!(toasts.view.message, "Couldn't send it");
        assert!(
            !ends(toasts).showing,
            "and nothing is left of the old words"
        );
    }

    /// A message that could not be sent, which nobody asked about just now.
    fn failed(draft: i64, text: &str) -> Told {
        Told {
            offer: Some(("Show", Offered::Outbox(draft_id(draft)))),
            error: true,
            in_turn: Some(draft_id(draft)),
            ..Told::new(text.to_owned())
        }
    }

    #[test]
    fn a_message_that_could_not_be_sent_takes_no_undo_away() {
        for mut toasts in with_an_undo() {
            let before = toasts.view.clone();
            assert_eq!(toasts.tell_writing(failed(8, "Couldn't send “Plan”")), None);
            assert_eq!(
                toasts.tell_writing(failed(9, "Couldn't send “Lunch”")),
                None
            );
            assert_eq!(toasts.go_on(), None);
            assert_eq!(toasts.view, before);
            // Its undo still does what it says.
            assert!(toasts.outcome(Outcome::Act).is_some());
            toasts.go_on();
            assert_eq!(
                (&*toasts.view.message, toasts.view.error),
                ("Couldn't send “Plan”", true)
            );
            // Something else takes its place: it comes back, and the other one after it.
            toasts.tell(Notice::error("The disk is full.".to_owned()));
            assert_eq!(toasts.view.message, "The disk is full.");
            toasts.outcome(Outcome::Dismiss);
            toasts.go_on();
            assert_eq!(toasts.view.message, "Couldn't send “Plan”");
            let show = Some(Offer::Outbox(draft_id(8)));
            assert_eq!(toasts.outcome(Outcome::Act), show);
            toasts.go_on();
            assert_eq!(toasts.view.message, "Couldn't send “Lunch”");
            toasts.outcome(Outcome::Dismiss);
            toasts.go_on();
            assert!(!toasts.view.showing);
        }
    }

    #[test]
    fn a_message_that_could_not_be_sent_is_said_at_once_where_no_undo_would_go() {
        let mut toasts = Toasts::default();
        toasts.tell_writing(sent(1));
        toasts.tell_writing(failed(8, "Couldn't send “Plan”"));
        assert_eq!(toasts.view.message, "Couldn't send “Plan”");
        // The second takes its place, and the first is said again.
        toasts.tell_writing(failed(9, "Couldn't send “Lunch”"));
        assert_eq!(toasts.view.message, "Couldn't send “Lunch”");
        toasts.outcome(Outcome::Dismiss);
        toasts.go_on();
        assert_eq!(toasts.view.message, "Couldn't send “Plan”");
        // The undo of its own sending can do nothing any more.
        let mut toasts = Toasts::default();
        toasts.tell_writing(first(sending(8, "Sending in 1 s")));
        toasts.tell_writing(failed(8, "Couldn't send “Plan”"));
        assert_eq!(toasts.view.message, "Couldn't send “Plan”");
        assert!(!toasts.offers_own_undo());
    }

    #[test]
    fn an_error_the_user_has_just_caused_is_said_at_once() {
        for mut toasts in with_an_undo() {
            toasts.tell_writing(Told {
                in_turn: None,
                ..failed(8, "Couldn't open the draft.")
            });
            assert_eq!(toasts.view.message, "Couldn't open the draft.");
            toasts.outcome(Outcome::Dismiss);
            toasts.go_on();
            assert!(!toasts.view.showing);
        }
    }

    #[test]
    fn a_newer_word_about_the_message_replaces_that_it_could_not_be_sent() {
        let waiting = || {
            let mut toasts = Toasts::default();
            toasts.removed(AccountId::random(), "a@example.com", "");
            toasts.tell_writing(failed(8, "Couldn't send “Plan”"));
            assert!(toasts.offers_own_undo());
            toasts
        };
        let then = |toasts: &mut Toasts| {
            toasts.outcome(Outcome::Dismiss);
            toasts.go_on();
            toasts.view.message.clone()
        };
        // It failed once more, for another reason.
        let mut toasts = waiting();
        toasts.tell_writing(failed(8, "Couldn't send “Plan”: it is too large"));
        assert_eq!(then(&mut toasts), "Couldn't send “Plan”: it is too large");
        toasts.outcome(Outcome::Dismiss);
        toasts.go_on();
        assert!(!toasts.view.showing, "only the newer one");
        // It went out after all.
        let mut toasts = waiting();
        toasts.tell_writing(sent(8));
        assert_eq!(then(&mut toasts), "Sent");
        toasts.outcome(Outcome::Dismiss);
        toasts.go_on();
        assert!(!toasts.view.showing);
        // The user took it back or deleted it.
        let mut toasts = waiting();
        toasts.sending_over(draft_id(8));
        assert!(toasts.offers_own_undo(), "the other toast stays");
        toasts.outcome(Outcome::Dismiss);
        toasts.go_on();
        assert!(!toasts.view.showing);
        // Another message's words change nothing.
        let mut toasts = waiting();
        toasts.tell_writing(sent(9));
        assert_eq!(then(&mut toasts), "Couldn't send “Plan”");
        // Neither does it come back once it was showing and is old.
        toasts.tell_writing(first(sending(8, "Sending in 10 s")));
        assert_eq!(toasts.view.message, "Sending in 10 s");
        toasts.tell_writing(sent(8));
        toasts.outcome(Outcome::Expire);
        toasts.go_on();
        assert!(!toasts.view.showing);
    }

    #[test]
    fn two_removals_that_fail_at_one_start_are_both_said() {
        let mut toasts = Toasts::default();
        toasts.problem(&problem(AccountAction::Remove), false);
        let mut other = problem(AccountAction::Remove);
        other.account = summary("lena@example.org");
        toasts.problem(&other, false);
        assert!(toasts.view.message.contains("sam.lee@example.org"));
        toasts.outcome(Outcome::Dismiss);
        toasts.go_on();
        assert!(toasts.view.message.contains("lena@example.org"));
        assert!(toasts.view.error);
    }

    #[test]
    fn nothing_shows_at_first() {
        let toasts = Toasts::default();
        assert!(!toasts.view.showing);
        assert!(!toasts.removal_pending());
        assert_eq!(toasts.view.serial, 0);
    }

    #[test]
    fn a_removal_says_what_is_no_longer_brought_in() {
        let mut toasts = Toasts::default();
        let stopped = " Bringing in old-mail.pst has stopped.";
        toasts.removed(AccountId::random(), "sam.lee@example.org", stopped);
        assert_eq!(
            toasts.view.message,
            "Removed sam.lee@example.org from my-mail. Its mail stays on the server. Bringing in old-mail.pst has stopped."
        );
    }

    #[test]
    fn a_removal_shows_undo_and_undo_brings_it_back() {
        let mut toasts = Toasts::default();
        let account = AccountId::random();
        assert_eq!(toasts.removed(account, "sam.lee@example.org", ""), None);
        assert_eq!(
            toasts.view,
            ToastView {
                message: "Removed sam.lee@example.org from my-mail. Its mail stays on the server."
                    .into(),
                action_text: "Undo".into(),
                second_action_text: String::new(),
                error: false,
                undoable: true,
                showing: true,
                serial: 1,
                ..ToastView::default()
            }
        );
        assert!(toasts.removal_pending());
        assert_eq!(
            toasts.outcome(Outcome::Act),
            Some(Offer::Send(Command::UndoRemoveAccount { account }))
        );
        assert!(!toasts.view.showing);
        assert!(toasts.removal_pending(), "until the core answers");
        assert!(toasts.listed(), "the list with it back");
        assert!(!toasts.removal_pending());
        assert!(!toasts.listed(), "only once");
        // A second report about the same toast changes nothing.
        assert_eq!(toasts.outcome(Outcome::Expire), None);
    }

    #[test]
    fn how_far_something_is_changes_where_it_stands() {
        let far = |percent: u8| Notice {
            text: format!("Sorting 1,240 messages… {percent}%"),
            offer: Some(("Stop", Offer::Copy("stop".into()))),
            error: false,
            undoable: false,
        };
        let mut toasts = Toasts::default();
        assert_eq!(toasts.tell_progress(far(0), false), None);
        assert!(!toasts.view.showing, "nothing has begun");
        toasts.tell_progress(far(1), true);
        let serial = toasts.view.serial;
        assert!(toasts.view.showing && toasts.view.held);
        toasts.tell_progress(far(38), false);
        assert_eq!(toasts.view.message, "Sorting 1,240 messages… 38%");
        assert_eq!(toasts.view.serial, serial, "no news");
        assert_eq!(
            toasts.outcome(Outcome::Act),
            Some(Offer::Copy("stop".into()))
        );
        toasts.tell_progress(far(40), false);
        assert!(!toasts.view.showing, "it does not come back");
        assert!(!toasts.progress_over());
        // What is said meanwhile stays.
        toasts.tell_progress(far(1), true);
        let account = AccountId::random();
        toasts.removed(account, "a@example.com", "");
        toasts.tell_progress(far(2), false);
        assert!(!toasts.view.message.starts_with("Sorting"));
        assert!(!toasts.progress_over());
        // It waits for the account's Undo, and says then how far it is by then.
        assert_eq!(toasts.tell_progress(far(1), true), None);
        toasts.tell_progress(far(50), false);
        assert!(toasts.view.message.starts_with("Removed"));
        assert_eq!(
            toasts.outcome(Outcome::Expire),
            Some(Offer::Send(Command::FinishRemovingAccount { account }))
        );
        toasts.go_on();
        assert_eq!(toasts.view.message, "Sorting 1,240 messages… 50%");
        toasts.tell_progress(far(51), false);
        assert_eq!(toasts.view.message, "Sorting 1,240 messages… 51%");
        assert!(toasts.progress_over() && !toasts.view.showing);
        // Over before its turn: nothing is said.
        toasts.removed(account, "a@example.com", "");
        toasts.tell_progress(far(1), true);
        assert!(!toasts.progress_over());
        toasts.outcome(Outcome::Dismiss);
        toasts.go_on();
        assert!(!toasts.view.showing);
    }

    #[test]
    fn an_undo_answered_with_the_list_again_ends_the_wait() {
        // The account was visible already, or the core knows nothing of it: the list comes again,
        // without it, and nothing shows.
        let mut toasts = Toasts::default();
        let account = AccountId::random();
        toasts.removed(account, "a@example.com", "");
        toasts.outcome(Outcome::Act);
        assert!(toasts.removal_pending());
        let serial = toasts.view.serial;
        assert!(toasts.listed());
        assert!(!toasts.removal_pending());
        assert_eq!(toasts.view.serial, serial, "no toast");
        assert!(!toasts.view.showing);
    }

    #[test]
    fn an_undo_too_late_shows_that_it_stays_removed() {
        let mut toasts = Toasts::default();
        let account = AccountId::random();
        toasts.removed(account, "sam.lee@example.org", "");
        toasts.outcome(Outcome::Act);
        let mut late = problem(AccountAction::Undo);
        late.account.id = account;
        late.details = "the account was already removed for good, with its sign-in".into();
        assert_eq!(toasts.problem(&late, false), None, "nothing more to finish");
        assert!(!toasts.removal_pending());
        assert!(toasts.view.showing);
        assert!(toasts.view.error);
        assert!(!toasts.view.undoable);
        assert_eq!(
            toasts.view.message,
            "Couldn't bring back sam.lee@example.org. It stays removed."
        );
    }

    #[test]
    fn an_undo_that_fails_ends_the_wait() {
        let mut toasts = Toasts::default();
        let account = AccountId::random();
        toasts.removed(account, "a@example.com", "");
        toasts.outcome(Outcome::Act);
        assert!(toasts.removal_pending());
        let mut failed = problem(AccountAction::Undo);
        failed.account.id = AccountId::random();
        toasts.problem(&failed, false);
        assert!(toasts.removal_pending(), "a problem with another account");
        failed.account.id = account;
        toasts.problem(&failed, false);
        assert!(!toasts.removal_pending());
    }

    #[test]
    fn a_notice_offers_what_it_says_until_it_goes() {
        let account = AccountId::random();
        let notice = Notice {
            text: "Couldn't open your browser.".into(),
            offer: Some(("Copy the link", Offer::Copy("https://example.com/".into()))),
            error: true,
            undoable: false,
        };
        let mut toasts = Toasts::default();
        toasts.removed(account, "a@example.com", "");
        assert_eq!(
            toasts.tell(notice.clone()),
            Some(Command::FinishRemovingAccount { account })
        );
        assert_eq!(
            toasts.view,
            ToastView {
                message: "Couldn't open your browser.".into(),
                action_text: "Copy the link".into(),
                second_action_text: String::new(),
                error: true,
                undoable: false,
                showing: true,
                serial: 2,
                ..ToastView::default()
            }
        );
        let link = Offer::Copy("https://example.com/".into());
        assert_eq!(toasts.outcome(Outcome::Act), Some(link));
        assert_eq!(toasts.outcome(Outcome::Act), None, "once");
        for outcome in [Outcome::Dismiss, Outcome::Expire] {
            toasts.tell(notice.clone());
            assert_eq!(toasts.outcome(outcome), None);
        }
        // Another toast has another button.
        toasts.tell(notice);
        toasts.problem(&problem(AccountAction::Move), true);
        assert_eq!(toasts.outcome(Outcome::Act), None);
    }

    #[test]
    fn a_second_button_does_its_own_thing() {
        let notice = || Notice {
            text: "Moved to Other".into(),
            offer: Some(("Undo", Offer::Send(Command::QueryAccounts))),
            error: false,
            undoable: true,
        };
        let second = || Some(("Always for this sender", Offer::Copy("always".into())));
        let mut toasts = Toasts::default();
        toasts.tell_with(notice(), second());
        assert_eq!(toasts.view.second_action_text, "Always for this sender");
        assert_eq!(
            toasts.outcome(Outcome::ActSecond),
            Some(Offer::Copy("always".into()))
        );
        toasts.tell_with(notice(), second());
        assert_eq!(
            toasts.outcome(Outcome::Act),
            Some(Offer::Send(Command::QueryAccounts))
        );
        // The next toast has only its own.
        toasts.tell_with(notice(), second());
        toasts.tell(notice());
        assert_eq!(toasts.view.second_action_text, "");
        assert_eq!(toasts.outcome(Outcome::ActSecond), None);
    }

    #[test]
    fn what_only_the_toast_can_take_back_is_its_own_to_undo() {
        let answer = |undoable| Notice {
            text: "Accepted".to_owned(),
            offer: Some(("Undo", Offer::Send(Command::QueryAccounts))),
            error: false,
            undoable,
        };
        let mut toasts = Toasts::default();
        assert!(!toasts.offers_own_undo());
        toasts.tell(answer(true));
        assert!(toasts.offers_own_undo());
        // Another toast without one, and then none.
        toasts.tell(answer(false));
        assert!(!toasts.offers_own_undo());
        toasts.tell(answer(true));
        toasts.outcome(Outcome::Expire);
        assert!(!toasts.offers_own_undo());
    }

    fn draft_id(id: i64) -> DraftId {
        DraftId::from_raw(id).expect("a draft's id")
    }

    fn sending(draft: i64, text: &str) -> Told {
        Told {
            offer: Some((
                "Undo",
                Offered::Write(my_mail_core::writing::WritingCommand::QueryOutbox),
            )),
            undo: true,
            held: true,
            follows: Some(draft_id(draft)),
            ..Told::new(text.to_owned())
        }
    }

    fn first(told: Told) -> Told {
        Told {
            starts: true,
            ..told
        }
    }

    fn sent(draft: i64) -> Told {
        Told {
            kind: "success",
            follows: Some(draft_id(draft)),
            ends: true,
            ..Told::new("Sent".to_owned())
        }
    }

    #[test]
    fn a_countdown_changes_its_words_and_ends_as_sent() {
        let mut toasts = Toasts::default();
        toasts.tell_writing(first(sending(1, "Sending in 10 s")));
        let serial = toasts.view.serial;
        assert!(toasts.view.held && toasts.view.undoable && toasts.offers_own_undo());
        toasts.tell_writing(sending(1, "Sending in 9 s"));
        assert_eq!(toasts.view.message, "Sending in 9 s");
        assert_eq!(toasts.view.serial, serial, "it is the same toast");
        toasts.tell_writing(sent(1));
        assert_eq!(
            (&*toasts.view.message, toasts.view.kind),
            ("Sent", "success")
        );
        assert_ne!(toasts.view.serial, serial);
        assert!(!toasts.view.held && !toasts.offers_own_undo());
    }

    #[test]
    fn a_countdown_that_was_put_away_does_not_come_back() {
        let mut toasts = Toasts::default();
        toasts.tell_writing(first(sending(1, "Sending in 10 s")));
        assert!(toasts.outcome(Outcome::Dismiss).is_none());
        toasts.tell_writing(sending(1, "Sending in 9 s"));
        assert!(!toasts.view.showing);
        // That it went is still said.
        toasts.tell_writing(sent(1));
        assert!(toasts.view.showing);
        // But not over what is newer.
        toasts.tell(Notice::error("Something else".to_owned()));
        toasts.tell_writing(sending(1, "Sending in 8 s"));
        toasts.tell_writing(sent(1));
        assert_eq!(toasts.view.message, "Something else");
        assert_eq!(toasts.view.kind, "");
        // Another message is news.
        toasts.tell_writing(first(sending(2, "Sending in 10 s")));
        assert_eq!(toasts.view.message, "Sending in 10 s");
        toasts.tell_writing(sent(1));
        assert!(toasts.view.held, "the first one's end is not the second's");
    }

    #[test]
    fn a_countdown_goes_with_its_message() {
        let mut toasts = Toasts::default();
        toasts.tell_writing(first(sending(1, "Sending in 10 s")));
        assert!(!toasts.sending_over(draft_id(2)));
        assert!(toasts.sending_over(draft_id(1)));
        assert!(!toasts.view.showing && !toasts.sending_over(draft_id(1)));
        toasts.tell_writing(first(sending(1, "Sending in 10 s")));
        assert!(matches!(
            toasts.outcome(Outcome::Act),
            Some(Offer::Send(Command::Writing(_)))
        ));
        assert!(!toasts.offers_own_undo());
        toasts.tell_writing(sending(1, "Sending in 9 s"));
        assert!(!toasts.view.showing, "a second that came too late");
        // An account that was removed for a toast about writing is removed for good.
        let account = AccountId::random();
        toasts.removed(account, "a@example.com", "");
        assert_eq!(
            toasts.tell_writing(first(sending(1, "Sending in 10 s"))),
            Some(Command::FinishRemovingAccount { account })
        );
        let show = Told {
            offer: Some(("Show", Offered::Outbox(draft_id(3)))),
            ..Told::new("It may have been sent".to_owned())
        };
        toasts.tell_writing(show);
        assert!(toasts.view.undoable, "it takes no undo away");
        toasts.outcome(Outcome::Dismiss);
        toasts.go_on();
        assert_eq!(
            toasts.outcome(Outcome::Act),
            Some(Offer::Outbox(draft_id(3)))
        );
    }

    #[test]
    fn a_removal_without_undo_is_finished() {
        for outcome in [Outcome::Dismiss, Outcome::Expire] {
            let mut toasts = Toasts::default();
            let account = AccountId::random();
            toasts.removed(account, "a@example.com", "");
            assert_eq!(
                toasts.outcome(outcome),
                Some(Offer::Send(Command::FinishRemovingAccount { account }))
            );
            assert!(!toasts.removal_pending());
        }
    }

    #[test]
    fn a_newer_toast_finishes_the_removal_it_replaces() {
        let mut toasts = Toasts::default();
        let first = AccountId::random();
        let second = AccountId::random();
        toasts.removed(first, "a@example.com", "");
        assert_eq!(
            toasts.removed(second, "b@example.com", ""),
            Some(Command::FinishRemovingAccount { account: first })
        );
        assert_eq!(toasts.view.serial, 2);
        assert!(toasts.view.message.contains("b@example.com"));
        assert_eq!(
            toasts.problem(&problem(AccountAction::Move), true),
            Some(Command::FinishRemovingAccount { account: second })
        );
        assert_eq!(toasts.view.serial, 3);
        assert!(!toasts.removal_pending());
        // An error toast's own outcome means nothing to the core.
        assert_eq!(toasts.outcome(Outcome::Dismiss), None);
        assert!(!toasts.view.showing);
    }

    #[test]
    fn problems_are_error_toasts_in_plain_words() {
        let mut toasts = Toasts::default();
        toasts.problem(&problem(AccountAction::Move), true);
        assert!(toasts.view.error);
        assert!(!toasts.view.undoable);
        assert_eq!(toasts.view.action_text, "");
        assert!(toasts.view.showing);
        assert_eq!(
            problem_message(&problem(AccountAction::Move), true),
            "Couldn't move sam.lee@example.org. The list is back as it was."
        );
        assert_eq!(
            problem_message(&problem(AccountAction::Remove), true),
            "Couldn't remove sam.lee@example.org. It's still in my-mail; try again."
        );
        assert_eq!(
            problem_message(&problem(AccountAction::Remove), false),
            "Couldn't finish removing sam.lee@example.org. my-mail finishes it the next time it \
             starts."
        );
        assert_eq!(
            problem_message(&problem(AccountAction::Undo), false),
            "Couldn't bring back sam.lee@example.org. It stays removed."
        );
        // The technical cause stays out of the toast.
        for action in [
            AccountAction::Move,
            AccountAction::Remove,
            AccountAction::Undo,
        ] {
            assert!(!problem_message(&problem(action), true).contains("database"));
        }
    }

    #[test]
    fn the_serial_wraps_instead_of_overflowing() {
        let mut toasts = Toasts::default();
        toasts.view.serial = i32::MAX;
        toasts.removed(AccountId::random(), "a@example.com", "");
        assert_eq!(toasts.view.serial, i32::MIN);
    }
}
