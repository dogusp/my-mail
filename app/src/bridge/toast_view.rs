//! What the `Toasts` object shows and what becomes of each toast (DESIGN §3.8, §3.10). Plain
//! Rust, so it is tested without Qt; the `QObject` copies the view into properties and sends the
//! commands this returns.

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
    /// Its undo is its own button alone, and no step of the history.
    own_undo: bool,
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

    /// An account was removed: the Undo toast. The toast it replaces goes without its action.
    pub(crate) fn removed(&mut self, account: AccountId, address: &str) -> Option<Command> {
        let replaced = self.replace();
        self.removal = Some(account);
        self.show(
            format!("Removed {address} from my-mail. Its mail stays on the server."),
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
        let replaced = self.replace();
        self.show(problem_message(problem, listed), "", true, false);
        replaced
    }

    /// Something the reading pane has to say. The toast it replaces goes without its action.
    pub(crate) fn tell(&mut self, notice: Notice) -> Option<Command> {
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
        let replaced = self.tell(notice);
        let (action, offer) = second.unzip();
        self.second = offer;
        action
            .unwrap_or_default()
            .clone_into(&mut self.view.second_action_text);
        replaced
    }

    /// Something about a mail that was written. The words about one being sent change where they are,
    /// and once their toast has gone they do not come back.
    pub(crate) fn tell_writing(&mut self, told: Told) -> Option<Command> {
        let mine = self.view.showing && told.follows.is_some() && self.follows == told.follows;
        if !mine
            && !told.starts
            && (told.follows.is_some() && !told.ends || self.view.showing && told.ends)
        {
            return None;
        }
        let serial = self.view.serial;
        // The next second of a countdown is not news.
        let same = mine && self.view.kind == told.kind && self.view.held == told.held;
        let (action, offer) = told.offer.unzip();
        let replaced = self.tell(Notice {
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

    /// The message is not being sent any more: its toast goes. True when it was showing.
    pub(crate) fn sending_over(&mut self, draft: DraftId) -> bool {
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
        self.view.showing = false;
        self.follows = None;
        self.own_undo = false;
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

    /// A newer toast replaces the one showing: a removal waiting for it is finished.
    fn replace(&mut self) -> Option<Command> {
        self.offer = None;
        self.second = None;
        self.follows = None;
        self.own_undo = false;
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
    fn nothing_shows_at_first() {
        let toasts = Toasts::default();
        assert!(!toasts.view.showing);
        assert!(!toasts.removal_pending());
        assert_eq!(toasts.view.serial, 0);
    }

    #[test]
    fn a_removal_shows_undo_and_undo_brings_it_back() {
        let mut toasts = Toasts::default();
        let account = AccountId::random();
        assert_eq!(toasts.removed(account, "sam.lee@example.org"), None);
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
    fn an_undo_answered_with_the_list_again_ends_the_wait() {
        // The account was visible already, or the core knows nothing of it: the list comes again,
        // without it, and nothing shows.
        let mut toasts = Toasts::default();
        let account = AccountId::random();
        toasts.removed(account, "a@example.com");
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
        toasts.removed(account, "sam.lee@example.org");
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
        toasts.removed(account, "a@example.com");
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
        toasts.removed(account, "a@example.com");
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
        toasts.removed(account, "a@example.com");
        assert_eq!(
            toasts.tell_writing(first(sending(1, "Sending in 10 s"))),
            Some(Command::FinishRemovingAccount { account })
        );
        let show = Told {
            offer: Some(("Show", Offered::Outbox(draft_id(3)))),
            ..Told::new("It may have been sent".to_owned())
        };
        toasts.tell_writing(show);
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
            toasts.removed(account, "a@example.com");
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
        toasts.removed(first, "a@example.com");
        assert_eq!(
            toasts.removed(second, "b@example.com"),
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
        toasts.removed(AccountId::random(), "a@example.com");
        assert_eq!(toasts.view.serial, i32::MIN);
    }
}
