//! What the bridge objects share on Qt's thread: how the last sign-in was started (for "Try
//! again"), whether the window must keep showing the accounts although the core's list may be
//! empty (a removal waiting for its toast, DESIGN §3.10; a sign-in started over the accounts),
//! and the `Session` objects to tell when that changes.
//!
//! The state is [`Shared`], plain Rust and tested without Qt. Every bridge object lives on Qt's
//! thread and so does the one `Shared` value: it is thread-local, and `Session` is told through
//! its `qt_thread()` handle, which queues the change after the current call (and so after every
//! event already queued, ARCHITECTURE §9.1).

use std::cell::RefCell;

use cxx_qt::CxxQtThread;

use super::session::qobject::Session;
use super::sign_in_view::Start;

/// The state the bridge objects share.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Shared {
    /// How the last sign-in was started; `None` before any.
    last_start: Option<Start>,
    /// A removed account may still come back: its toast shows, or its Undo waits for the core.
    removal_pending: bool,
    /// A sign-in started while the accounts were on screen runs: they stay on screen until it is
    /// over, so its dialog is never left over first start.
    sign_in_over_accounts: bool,
    /// What `Session` shows now.
    accounts_on_screen: bool,
}

impl Shared {
    /// A sign-in starts now: remember it for "Try again". One started over the accounts keeps
    /// them on screen until it is over; true when that changed what the window must show.
    pub(crate) fn started(&mut self, start: Start) -> bool {
        self.last_start = Some(start);
        let hold = self.sign_in_over_accounts || self.accounts_on_screen;
        std::mem::replace(&mut self.sign_in_over_accounts, hold) != hold
    }

    /// What "Try again" starts: the last sign-in, or my-mail's own registration before any.
    pub(crate) fn try_again(&self) -> Start {
        self.last_start.clone().unwrap_or(Start::Ours)
    }

    /// The sign-in on screen is over (`SignIn.finished`). True when the window may show
    /// something else now.
    pub(crate) fn sign_in_over(&mut self) -> bool {
        std::mem::take(&mut self.sign_in_over_accounts)
    }

    /// A removal starts or stops waiting. True when that changed anything.
    pub(crate) fn set_removal_pending(&mut self, pending: bool) -> bool {
        std::mem::replace(&mut self.removal_pending, pending) != pending
    }

    /// Whether the window keeps the accounts on screen whatever the core's list says.
    pub(crate) fn holds_accounts(&self) -> bool {
        self.removal_pending || self.sign_in_over_accounts
    }

    /// `Session` shows the accounts, or not.
    pub(crate) fn shown(&mut self, accounts: bool) {
        self.accounts_on_screen = accounts;
    }
}

#[derive(Default)]
struct Hub {
    shared: Shared,
    sessions: Vec<CxxQtThread<Session>>,
}

thread_local! {
    static HUB: RefCell<Hub> = RefCell::new(Hub::default());
}

fn with<R>(f: impl FnOnce(&mut Hub) -> R) -> R {
    HUB.with(|hub| f(&mut hub.borrow_mut()))
}

/// `Session` wants to hear when what the window keeps on screen changes.
pub(crate) fn attach_session(thread: CxxQtThread<Session>) {
    with(|hub| hub.sessions.push(thread));
}

/// Reads the shared state.
pub(crate) fn read<R>(f: impl FnOnce(&Shared) -> R) -> R {
    with(|hub| f(&hub.shared))
}

/// Changes the shared state; when `f` says that changed what the window shows, `Session` works
/// it out again after the current call.
pub(crate) fn change(f: impl FnOnce(&mut Shared) -> bool) {
    let sessions = with(|hub| {
        if f(&mut hub.shared) {
            hub.sessions.clone()
        } else {
            Vec::new()
        }
    });
    if sessions.is_empty() {
        return;
    }
    let alive: Vec<_> = sessions
        .into_iter()
        .filter(|thread| thread.queue(Session::refresh_screen).is_ok())
        .collect();
    with(|hub| hub.sessions = alive);
}

#[cfg(test)]
mod tests {
    use my_mail_core::{AccountId, AccountKind, AccountSummary, Command, ParentWindow};

    use super::*;
    use crate::bridge::sign_in_view::{Start, organisation};

    fn summary() -> AccountSummary {
        AccountSummary {
            id: AccountId::random(),
            display_name: "Alex Morgan".to_owned(),
            address: "alex.morgan@example.com".to_owned(),
            initials: "AM".to_owned(),
            kind: AccountKind::WorkOrSchool,
            own_registration: false,
            needs_sign_in: true,
        }
    }

    fn command(start: &Start) -> Command {
        start.command(ParentWindow::default())
    }

    #[test]
    fn try_again_before_any_start_is_ours() {
        assert_eq!(Shared::default().try_again(), Start::Ours);
    }

    #[test]
    fn try_again_after_sign_in_again_signs_the_same_account_in_again() {
        // Sign in again → the wrong account (state 11) → Try again.
        let account = summary();
        let mut shared = Shared::default();
        shared.started(Start::Again(account.clone()));
        let again = shared.try_again();
        assert_eq!(again, Start::Again(account.clone()));
        assert!(matches!(
            command(&again),
            Command::SignInAgain { account: id, .. } if id == account.id
        ));
        // Trying again remembers it again.
        shared.started(again);
        assert_eq!(shared.try_again(), Start::Again(account));
    }

    #[test]
    fn an_add_after_an_organisation_start_goes_back_to_ours() {
        let mut shared = Shared::default();
        let theirs = organisation("aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee", "example.org")
            .expect("a checked registration");
        shared.started(theirs.clone());
        assert_eq!(shared.try_again(), theirs);
        shared.started(Start::Ours);
        assert_eq!(shared.try_again(), Start::Ours);
        assert!(matches!(
            command(&shared.try_again()),
            Command::StartSignIn {
                target: my_mail_core::SignInTarget::Ours,
                ..
            }
        ));
    }

    #[test]
    fn a_sign_in_started_over_the_accounts_keeps_them_until_it_is_over() {
        let mut shared = Shared::default();
        shared.shown(true);
        assert!(shared.started(Start::Ours), "the window is told");
        assert!(shared.holds_accounts());
        // The last account's toast ends meanwhile: the accounts stay.
        assert!(shared.set_removal_pending(true));
        assert!(shared.set_removal_pending(false));
        assert!(shared.holds_accounts());
        // Try again while it runs changes nothing.
        assert!(!shared.started(shared.try_again()));
        assert!(shared.sign_in_over());
        assert!(!shared.holds_accounts());
        assert!(!shared.sign_in_over(), "once");
    }

    #[test]
    fn a_sign_in_from_first_start_holds_nothing() {
        let mut shared = Shared::default();
        shared.shown(false);
        assert!(!shared.started(Start::Ours));
        assert!(!shared.holds_accounts());
        assert!(!shared.sign_in_over());
    }

    #[test]
    fn a_removal_holds_the_accounts_while_it_waits() {
        let mut shared = Shared::default();
        assert!(!shared.set_removal_pending(false), "no change");
        assert!(shared.set_removal_pending(true));
        assert!(shared.holds_accounts());
        assert!(!shared.set_removal_pending(true), "no change");
        assert!(shared.set_removal_pending(false));
        assert!(!shared.holds_accounts());
    }
}
