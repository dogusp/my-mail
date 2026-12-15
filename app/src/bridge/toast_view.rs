//! What the `Toasts` object shows and what becomes of each toast (DESIGN §3.8, §3.10). Plain
//! Rust, so it is tested without Qt; the `QObject` copies the view into properties and sends the
//! commands this returns.

use my_mail_core::{AccountAction, AccountId, AccountsProblem, Command};

/// The `Toasts` properties.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ToastView {
    pub(crate) message: String,
    pub(crate) action_text: String,
    pub(crate) error: bool,
    pub(crate) undoable: bool,
    pub(crate) showing: bool,
    pub(crate) serial: i32,
}

/// What became of the toast showing, as the view reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// Its action (Undo).
    Act,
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

    /// What the user did with the toast; the command it means, if any. Ignored when no toast
    /// shows (a late report from a toast that was already replaced).
    pub(crate) fn outcome(&mut self, outcome: Outcome) -> Option<Command> {
        if !self.view.showing {
            return None;
        }
        self.view.showing = false;
        let account = self.removal.take()?;
        Some(match outcome {
            Outcome::Act => {
                self.restoring = Some(account);
                Command::UndoRemoveAccount { account }
            }
            Outcome::Dismiss | Outcome::Expire => Command::FinishRemovingAccount { account },
        })
    }

    /// A newer toast replaces the one showing: a removal waiting for it is finished.
    fn replace(&mut self) -> Option<Command> {
        self.removal
            .take()
            .map(|account| Command::FinishRemovingAccount { account })
    }

    fn show(&mut self, message: String, action: &str, error: bool, undoable: bool) {
        self.view = ToastView {
            message,
            action_text: action.to_owned(),
            error,
            undoable,
            showing: true,
            serial: self.view.serial.wrapping_add(1),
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
                error: false,
                undoable: true,
                showing: true,
                serial: 1,
            }
        );
        assert!(toasts.removal_pending());
        assert_eq!(
            toasts.outcome(Outcome::Act),
            Some(Command::UndoRemoveAccount { account })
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
    fn a_removal_without_undo_is_finished() {
        for outcome in [Outcome::Dismiss, Outcome::Expire] {
            let mut toasts = Toasts::default();
            let account = AccountId::random();
            toasts.removed(account, "a@example.com");
            assert_eq!(
                toasts.outcome(outcome),
                Some(Command::FinishRemovingAccount { account })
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
