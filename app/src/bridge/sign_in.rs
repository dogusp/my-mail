//! `SignIn`: the QML singleton for the sign-in in progress (ARCHITECTURE §9.2, DESIGN §3.3).
//!
//! Its properties follow the core's [`Event::SignIn`] through [`SignInView`]; its invokables
//! send the account commands. Every sign-in starts here (first start, Settings → Add an account,
//! a row's Sign in again), so state 1 shows in the same call that starts it, and "Try again"
//! starts the one last started. The clipboard and the window's id come from the desktop shim.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use my_mail_core::{AccountId, AccountSummary, Command, Event, SignInAttempt, SignInState};

use super::desktop::{ffi::copy_to_clipboard, parent_window};
use super::hub;
use super::import_text;
use super::shared_calendar_view::Handed;
use super::sign_in_view::{
    CONSENT_ASKS, CONSENT_CLOSE, CONSENT_ID_LABEL, CONSENT_LEAD, Finished, SignInView, Start,
    client_id_problem, organisation, state, tenant_problem,
};
use crate::context;
use crate::dispatch::Delivery;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(QString, state, READ, NOTIFY)]
        #[qproperty(QString, authorize_url, READ, NOTIFY)]
        #[qproperty(bool, link_ready, READ, NOTIFY)]
        #[qproperty(bool, auto_retry, READ, NOTIFY)]
        #[qproperty(QString, error_summary, READ, NOTIFY)]
        #[qproperty(QString, details, READ, NOTIFY)]
        #[qproperty(QString, account_name, READ, NOTIFY)]
        #[qproperty(QString, account_address, READ, NOTIFY)]
        #[qproperty(QString, account_initials, READ, NOTIFY)]
        #[qproperty(QString, account_kind, READ, NOTIFY)]
        #[qproperty(QString, client_id, READ, NOTIFY)]
        #[qproperty(QString, consent_message, READ, NOTIFY)]
        #[qproperty(QString, consent_lead, READ, CONSTANT)]
        #[qproperty(QString, consent_link, READ, NOTIFY)]
        #[qproperty(QString, consent_asks, READ, CONSTANT)]
        #[qproperty(QString, consent_id_label, READ, CONSTANT)]
        #[qproperty(QString, consent_close, READ, CONSTANT)]
        type SignIn = super::SignInRust;

        /// The sign-in shown is over: it ended with `account_id` (added, signed in again, or "Go
        /// to it"), or without an account (empty). The sign-in dialog closes on it.
        #[qsignal]
        fn finished(self: Pin<&mut SignIn>, account_id: QString);

        /// Sign in with my-mail's registration (add an account).
        #[qinvokable]
        fn start(self: Pin<&mut SignIn>);

        /// "Sign in again" for the account with this id (a row of Settings → Accounts).
        #[qinvokable]
        fn sign_in_again(self: Pin<&mut SignIn>, account_id: &QString);

        /// Asks this account of Microsoft in the browser whether old mail may be brought into it.
        #[qinvokable]
        fn allow_import(self: Pin<&mut SignIn>, account_id: &QString, what: &QString);

        /// Sign in with the organisation's own registration (both fields already checked).
        #[qinvokable]
        fn start_with(self: Pin<&mut SignIn>, client_id: &QString, tenant: &QString);

        /// "" when `text` is an application (client) id, else the line to show under it.
        #[qinvokable]
        fn client_id_problem(self: &SignIn, text: &QString) -> QString;

        /// "" when `text` is a directory (tenant) id or a domain, else the line to show.
        #[qinvokable]
        fn tenant_problem(self: &SignIn, text: &QString) -> QString;

        /// Back, Cancel, or the sign-in dialog closed: stop whatever waits.
        #[qinvokable]
        fn cancel(self: Pin<&mut SignIn>);

        /// Open the sign-in page in the browser again.
        #[qinvokable]
        fn open_again(self: Pin<&mut SignIn>);

        /// Start again the way the last sign-in was started.
        #[qinvokable]
        fn try_again(self: Pin<&mut SignIn>);

        /// State 5: show the account that is already here.
        #[qinvokable]
        fn go_to_account(self: Pin<&mut SignIn>);

        /// State 9: save the held sign-in now that the keyring may be unlocked.
        #[qinvokable]
        fn continue_sign_in(self: Pin<&mut SignIn>);

        /// Copies `authorizeUrl`, while `linkReady` only.
        #[qinvokable]
        fn copy_link(self: &SignIn);

        /// Copies `errorSummary`.
        #[qinvokable]
        fn copy_error_summary(self: &SignIn);

        /// Copies `details`.
        #[qinvokable]
        fn copy_details(self: &SignIn);

        /// Copies `consentMessage`.
        #[qinvokable]
        fn copy_consent_message(self: &SignIn);
    }

    impl cxx_qt::Threading for SignIn {}
    impl cxx_qt::Initialize for SignIn {}
}

/// The Rust side of `SignIn`.
pub struct SignInRust {
    state: QString,
    authorize_url: QString,
    link_ready: bool,
    auto_retry: bool,
    error_summary: QString,
    details: QString,
    account_name: QString,
    account_address: QString,
    account_initials: QString,
    account_kind: QString,
    client_id: QString,
    consent_message: QString,
    consent_lead: QString,
    consent_link: QString,
    consent_asks: QString,
    consent_id_label: QString,
    consent_close: QString,
    view: SignInView,
    /// The account that was asked for a permission, until the core says that the browser opens.
    unanswered: Option<AccountId>,
    /// The core's last list, for "Sign in again" to name its account.
    accounts: Vec<AccountSummary>,
}

impl Default for SignInRust {
    fn default() -> Self {
        let view = SignInView::default();
        Self {
            state: QString::from(view.state),
            authorize_url: QString::default(),
            link_ready: view.link_ready,
            auto_retry: view.auto_retry,
            error_summary: QString::default(),
            details: QString::default(),
            account_name: QString::default(),
            account_address: QString::default(),
            account_initials: QString::default(),
            account_kind: QString::default(),
            client_id: QString::from(&view.client_id),
            consent_message: QString::from(&view.consent_message),
            consent_lead: QString::from(CONSENT_LEAD),
            consent_link: QString::from(&view.consent_link),
            consent_asks: QString::from(CONSENT_ASKS),
            consent_id_label: QString::from(CONSENT_ID_LABEL),
            consent_close: QString::from(CONSENT_CLOSE),
            view,
            unanswered: None,
            accounts: Vec::new(),
        }
    }
}

impl cxx_qt::Initialize for qobject::SignIn {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_sign_in(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!("SignIn created without an application context; it stays empty");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !matches!(
                event,
                Event::SignIn { .. } | Event::Accounts(_) | Event::Permissions(_)
            ) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            match thread.queue(move |sign_in| sign_in.apply(&event)) {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        // "Sign in again" names its account from the list: ask for the current one.
        send(Command::QueryAccounts);
    }
}

/// Sends `command` to the core; a core that stopped is logged, the window is closing then.
pub(crate) fn send(command: Command) {
    let Some(context) = context::get() else {
        tracing::error!("no application context: a command was dropped");
        return;
    };
    if let Err(error) = context.commands.send(command) {
        tracing::warn!(%error, "the core did not take a command");
    }
}

impl qobject::SignIn {
    fn apply(mut self: Pin<&mut Self>, event: &Event) {
        match event {
            Event::SignIn {
                attempt,
                state: next,
            } => {
                // What is late for a sign-in that another one took the place of.
                if hub::read(|shared| !shared.is_latest(*attempt)) {
                    tracing::debug!("news of a sign-in that is over");
                    return;
                }
                self.as_mut().rust_mut().unanswered = None;
                let (view, finished) = self.view.after(next);
                self.as_mut().show(&view);
                match finished {
                    Some(Finished::Account(account)) => self.over(Some(account)),
                    Some(Finished::Nothing) => self.over(None),
                    None => {}
                }
            }
            // Allowed already: no browser opens, and this is all the core says.
            Event::Permissions(told) if self.unanswered == Some(told.account) => {
                self.as_mut().rust_mut().unanswered = None;
                let (view, _) = self.view.after(&SignInState::Idle);
                self.as_mut().show(&view);
                self.over(None);
            }
            Event::Accounts(list) => {
                self.as_mut().rust_mut().accounts.clone_from(list);
                // The last account went while "signed in" was the state: that card has nothing
                // left to say, and first start shows again. Only the view goes back; the core has
                // nothing to stop.
                if list.is_empty() && self.view.state == state::SIGNED_IN {
                    let (view, _) = self.view.after(&SignInState::Idle);
                    self.show(&view);
                }
            }
            _ => {}
        }
    }

    /// The sign-in shown is over, with an account or without: the window may show something else
    /// now (a sign-in started over the accounts kept them on screen until here).
    fn over(self: Pin<&mut Self>, account: Option<AccountId>) {
        tracing::debug!(with_account = account.is_some(), "sign-in finished");
        hub::change(hub::Shared::sign_in_over);
        self.finished(account.map_or_else(QString::default, |account| {
            QString::from(&account.to_string())
        }));
    }

    /// Starts `start`: state 1, without its links, shows before this returns.
    fn begin(mut self: Pin<&mut Self>, start: Start) {
        self.as_mut().rust_mut().unanswered = match &start {
            Start::Further(account, _) => Some(account.id),
            _ => None,
        };
        let attempt = SignInAttempt::next();
        let command = start.command(attempt, parent_window());
        let view = self.view.starting(start.account());
        hub::change(|shared| shared.started(attempt, start));
        self.show(&view);
        send(command);
    }

    /// Goes on with a sign-in that something else began, from where it is: "Try again" asks for the same permission once more.
    pub(crate) fn take_over(mut self: Pin<&mut Self>, handed: Handed) {
        let Handed {
            attempt,
            account,
            permission,
            state,
        } = handed;
        let view = self.view.starting(Some(&account));
        hub::change(|shared| shared.started(attempt, Start::Further(account, permission)));
        self.as_mut().show(&view);
        self.apply(&Event::SignIn { attempt, state });
    }

    fn start(self: Pin<&mut Self>) {
        self.begin(Start::Ours);
    }

    fn sign_in_again(self: Pin<&mut Self>, account_id: &QString) {
        let id = account_id.to_string();
        let Some(account) = self
            .accounts
            .iter()
            .find(|account| account.id.to_string() == id)
            .cloned()
        else {
            tracing::debug!("sign in again for an account that is not listed");
            return;
        };
        if !account.kind.is_microsoft() {
            // Its cards are those of `AddAccount`.
            hub::add_account(move |add| add.renew(&account));
            return;
        }
        self.begin(Start::Again(account));
    }

    fn allow_import(self: Pin<&mut Self>, account_id: &QString, what: &QString) {
        let Some(permission) = import_text::permission(&what.to_string()) else {
            tracing::debug!("an import needs no such permission");
            return;
        };
        let id = account_id.to_string();
        let account = self
            .accounts
            .iter()
            .find(|account| account.id.to_string() == id);
        let Some(account) = account.cloned() else {
            tracing::debug!("a permission for an account that is not listed");
            return;
        };
        self.begin(Start::Further(account, permission));
    }

    fn start_with(self: Pin<&mut Self>, client_id: &QString, tenant: &QString) {
        if let Some(start) = organisation(&client_id.to_string(), &tenant.to_string()) {
            self.begin(start);
        } else {
            tracing::debug!("an unchecked registration was not started");
        }
    }

    fn client_id_problem(&self, text: &QString) -> QString {
        QString::from(client_id_problem(&text.to_string()))
    }

    fn tenant_problem(&self, text: &QString) -> QString {
        QString::from(tenant_problem(&text.to_string()))
    }

    fn cancel(self: Pin<&mut Self>) {
        // A sign-in that worked is over already: its card has nothing to say to whoever adds the next account.
        if self.view.state == state::SIGNED_IN {
            let (view, _) = self.view.after(&SignInState::Idle);
            self.show(&view);
        }
        send(Command::CancelSignIn {
            attempt: hub::read(hub::Shared::attempt),
        });
    }

    fn open_again(self: Pin<&mut Self>) {
        send(Command::OpenSignInPage {
            window: parent_window(),
        });
    }

    fn try_again(self: Pin<&mut Self>) {
        let start = hub::read(hub::Shared::try_again);
        self.begin(start);
    }

    fn go_to_account(self: Pin<&mut Self>) {
        if self.view.state != state::ALREADY_HERE {
            return;
        }
        if let Some(account) = self.view.account {
            self.over(Some(account));
        }
    }

    fn continue_sign_in(self: Pin<&mut Self>) {
        send(Command::ContinueSignIn);
    }

    fn copy_link(&self) {
        // Without the page's link (starting, finishing) there is nothing a browser could use.
        if !self.link_ready {
            return;
        }
        copy_to_clipboard(&self.authorize_url);
    }

    fn copy_error_summary(&self) {
        copy_to_clipboard(&self.error_summary);
    }

    fn copy_details(&self) {
        copy_to_clipboard(&self.details);
    }

    fn copy_consent_message(&self) {
        copy_to_clipboard(&self.consent_message);
    }

    /// Copies `next` into the properties and notifies those that changed.
    fn show(mut self: Pin<&mut Self>, next: &SignInView) {
        let previous = std::mem::replace(&mut self.as_mut().rust_mut().view, next.clone());
        macro_rules! text {
            ($field:ident, $notify:ident) => {
                if previous.$field != next.$field {
                    self.as_mut().rust_mut().$field = QString::from(&next.$field);
                    self.as_mut().$notify();
                }
            };
        }
        text!(authorize_url, authorize_url_changed);
        text!(error_summary, error_summary_changed);
        text!(details, details_changed);
        text!(account_name, account_name_changed);
        text!(account_address, account_address_changed);
        text!(account_initials, account_initials_changed);
        text!(account_kind, account_kind_changed);
        text!(client_id, client_id_changed);
        text!(consent_message, consent_message_changed);
        text!(consent_link, consent_link_changed);
        if previous.link_ready != next.link_ready {
            self.as_mut().rust_mut().link_ready = next.link_ready;
            self.as_mut().link_ready_changed();
        }
        if previous.auto_retry != next.auto_retry {
            self.as_mut().rust_mut().auto_retry = next.auto_retry;
            self.as_mut().auto_retry_changed();
        }
        // The state last, so a view that redraws on it sees its values already.
        if previous.state != next.state {
            self.as_mut().rust_mut().state = QString::from(next.state);
            self.as_mut().state_changed();
        }
        tracing::debug!(
            state = next.state,
            link_ready = next.link_ready,
            auto_retry = next.auto_retry,
            "sign-in shown"
        );
    }
}
