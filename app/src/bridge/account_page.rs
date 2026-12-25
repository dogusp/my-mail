//! `AccountPage`: the QML singleton behind an account's own page in Settings → Accounts (DESIGN §3.35). Its words are worked out
//! in `account_page_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::{
    AccountChange, AccountId, ActionEvent, BesideCommand, BesideState, Command, Event, MailEvent,
    SentCopy,
};

use super::account_page_view::{self as page, AccountPageView, PageNotice, Row, Works};
use super::acting;
use super::beside_view::{self, Pressed};
use super::hub;
use super::sign_in::send;
use super::values::{ToQt, list, object, show_face, text};
use crate::context;
use crate::dispatch::Delivery;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qvariant.h");
        /// Any value.
        type QVariant = cxx_qt_lib::QVariant;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(bool, shown, READ, NOTIFY)]
        #[qproperty(QString, title, READ, NOTIFY)]
        #[qproperty(QString, line, READ, NOTIFY)]
        #[qproperty(QVariant, works, READ, NOTIFY)]
        #[qproperty(QVariant, rows, READ, NOTIFY)]
        #[qproperty(QVariant, notice, READ, NOTIFY)]
        #[qproperty(QString, problem, READ, NOTIFY)]
        #[qproperty(QString, details, READ, NOTIFY)]
        type AccountPage = super::AccountPageRust;

        /// Shows the page of this account. `shown` turns false when the account is removed.
        #[qinvokable]
        fn open(self: Pin<&mut AccountPage>, account_id: &QString);

        /// Settings has to open at this account's page (a toast's "Show").
        #[qsignal]
        fn wanted(self: Pin<&mut AccountPage>, account_id: QString);

        /// What was typed into the field "Your name".
        #[qinvokable]
        fn rename(self: &AccountPage, name: &QString);

        /// The check box of a row.
        #[qinvokable]
        fn check(self: &AccountPage, action: &QString, checked: bool);

        /// The button of a row or of the notice: its `action`.
        #[qinvokable]
        fn press(self: &AccountPage, action: &QString);

        /// Back to the accounts.
        #[qinvokable]
        fn close(self: Pin<&mut AccountPage>);
    }

    impl cxx_qt::Threading for AccountPage {}
    impl cxx_qt::Initialize for AccountPage {}
}

impl ToQt for Vec<Works> {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        list(self.iter().map(|one| {
            object([
                ("text", text(one.text)),
                ("works", QVariant::from(&one.works)),
            ])
        }))
    }
}

impl ToQt for PageNotice {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        object([
            ("title", text(self.title)),
            ("text", text(self.text)),
            ("action", text(self.action)),
            ("button", text(self.button)),
        ])
    }
}

impl ToQt for Vec<Row> {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        list(self.iter().map(|row| {
            object([
                ("action", text(row.action)),
                ("title", text(row.title)),
                ("line", text(&row.line)),
                ("button", text(row.button)),
                ("warning", QVariant::from(&row.is_warning)),
                ("control", text(row.control.name())),
                ("value", text(&row.value)),
                ("checked", QVariant::from(&row.checked)),
            ])
        }))
    }
}

/// The Rust side of `AccountPage`.
#[derive(Default)]
pub struct AccountPageRust {
    shown: bool,
    title: QString,
    line: QString,
    works: QVariant,
    rows: QVariant,
    notice: QVariant,
    problem: QString,
    details: QString,
    face: page::Face,
    view: AccountPageView,
}

impl cxx_qt::Initialize for qobject::AccountPage {
    fn initialize(mut self: Pin<&mut Self>) {
        // Empty, not undefined, before there is an account to show.
        let face = page::Face::default();
        let mut object = self.as_mut().rust_mut();
        object.works = face.works.to_qt();
        object.rows = face.rows.to_qt();
        object.notice = face.notice.to_qt();
        let thread = self.qt_thread();
        hub::attach_account_page(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!("AccountPage created without an application context: it stays empty");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            let is_ours = matches!(
                event,
                Event::Accounts(_)
                    | Event::AccountPage { .. }
                    | Event::Beside(_)
                    | Event::Mail(
                        MailEvent::Folders(_) | MailEvent::Did(ActionEvent::FoldersNamed { .. })
                    )
            );
            if !is_ours {
                return Delivery::Delivered;
            }
            let event = event.clone();
            match thread.queue(move |page| page.told(&event)) {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
    }
}

impl qobject::AccountPage {
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut AccountPageView)) {
        call(&mut self.as_mut().rust_mut().view);
        let next = self.view.face();
        show_face!(self, next, {
            title => title_changed,
            line => line_changed,
            works => works_changed,
            rows => rows_changed,
            notice => notice_changed,
            details => details_changed,
            problem => problem_changed,
            shown => shown_changed,
        });
    }

    fn told(self: Pin<&mut Self>, event: &Event) {
        self.with(|view| match event {
            Event::Accounts(accounts) => {
                if view.accounts_told(accounts)
                    && let Some(account) = view.account()
                {
                    send(Command::ShowAccount {
                        account: account.id,
                    });
                }
            }
            Event::AccountPage { account, page } => view.page_told(*account, page),
            Event::Mail(MailEvent::Folders(folders)) => view.folders_told(folders),
            // The guesses have been looked at.
            Event::Mail(MailEvent::Did(ActionEvent::FoldersNamed { result: Ok(()), .. })) => {
                if let Some(account) = view.account() {
                    send(Command::ShowAccount {
                        account: account.id,
                    });
                }
            }
            Event::Beside(beside) => {
                // Nobody looked in this run: now somebody wants to know.
                if view.beside_told(beside)
                    && [&beside.calendars, &beside.contacts].contains(&&BesideState::Unknown)
                {
                    send(Command::Beside(BesideCommand::Look {
                        account: beside.account,
                    }));
                }
            }
            _ => {}
        });
    }

    fn open(self: Pin<&mut Self>, account_id: &QString) {
        if let Ok(account) = account_id.to_string().parse() {
            self.show(account);
        } else {
            tracing::debug!("an account's page without an account");
        }
    }

    /// Shows the page of this account.
    pub(crate) fn show(self: Pin<&mut Self>, account: AccountId) {
        self.with(|view| {
            let is_here = acting::with(|acting| {
                let found = acting.data.account(account);
                if let Some(summary) = found {
                    view.open(summary, acting.data.tree(account));
                }
                found.is_some()
            });
            if is_here {
                send(Command::ShowAccount { account });
                if view.has_beside() {
                    send(Command::Beside(BesideCommand::Show { account }));
                    hub::beside_card(move |card| card.page_shown(account));
                }
            }
        });
    }

    fn press(&self, action: &QString) {
        let Some(account) = self.view.account().cloned() else {
            return;
        };
        match &*action.to_string() {
            page::SERVERS => hub::add_account(move |add| add.change_servers(&account)),
            page::SIGN_IN => hub::add_account(move |add| add.renew(&account)),
            page::FOLDERS => hub::folder_roles(move |roles| roles.ask(account.id)),
            action => {
                let (Some(kind), Some(beside)) = (beside_view::kind_of(action), self.view.beside())
                else {
                    tracing::debug!("a button that is not on the page");
                    return;
                };
                match beside_view::pressed(account.id, beside, kind) {
                    Pressed::Send(command) => send(command),
                    Pressed::Renew => hub::add_account(move |add| add.renew(&account)),
                    Pressed::Open => {
                        let beside = beside.clone();
                        hub::beside_card(move |card| card.open(&account, &beside, kind));
                    }
                }
            }
        }
    }

    fn change(&self, change: AccountChange) {
        if let Some(account) = self.view.account() {
            send(Command::ChangeAccount {
                account: account.id,
                change,
            });
        }
    }

    fn rename(&self, name: &QString) {
        self.change(AccountChange::Name(name.to_string()));
    }

    fn check(&self, action: &QString, checked: bool) {
        if action.to_string() == page::SENT_COPY {
            self.change(AccountChange::SentCopy(if checked {
                SentCopy::Ours
            } else {
                SentCopy::Server
            }));
        } else {
            tracing::debug!("a check box that is not on the page");
        }
    }

    /// Opens Settings at the page of this account.
    pub(crate) fn show_in_settings(self: Pin<&mut Self>, account: AccountId) {
        self.wanted(QString::from(&account.to_string()));
    }

    fn close(self: Pin<&mut Self>) {
        self.with(|view| *view = AccountPageView::default());
    }
}
