//! `AccountPage`: the QML singleton behind an account's own page in Settings → Accounts (DESIGN §3.35). Its words are worked out
//! in `account_page_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::calendar::{CalendarCommand, CalendarEvent};
use my_mail_core::contacts::{ContactsCommand, ContactsEvent};
use my_mail_core::{
    AccountChange, AccountId, ActionCommand, ActionEvent, BesideCommand, BesideState, Command,
    Event, Leaving, MailEvent, SentCopy,
};

use super::account_page_view::{self as page, AccountPageView, PageNotice, Row, Works};
use super::acting;
use super::actions_text::act;
use super::adding_card::Question;
use super::beside_view::{self, Pressed};
use super::hub;
use super::label_rows::{LabelRow, label_values};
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
        #[qproperty(QVariant, question, READ, NOTIFY)]
        #[qproperty(QString, problem, READ, NOTIFY)]
        #[qproperty(QString, details, READ, NOTIFY)]
        #[qproperty(QVariant, labels, READ, NOTIFY)]
        #[qproperty(QString, labels_empty, READ, NOTIFY)]
        #[qproperty(bool, contacts_offered, READ, NOTIFY)]
        #[qproperty(bool, contacts_shown, READ, NOTIFY)]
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

        /// A line of a row's menu, by its place in `choices`.
        #[qinvokable]
        fn choose(self: &AccountPage, action: &QString, index: i32);

        /// The button of a row or of the notice: its `action`. Where there is a `question`, it is asked before the notice's, and the yes is
        /// "own-client-anyway".
        #[qinvokable]
        fn press(self: &AccountPage, action: &QString);

        /// Shows the labels that fit what is typed.
        #[qinvokable]
        fn find_labels(self: Pin<&mut AccountPage>, text: &QString);

        /// Shows the label of a row of `labels` in the folder list, or hides it there.
        #[qinvokable]
        fn toggle_label(self: &AccountPage, row: i32);
        /// Shows all of `labels` in the folder list, or hides them there: those that are listed now.
        #[qinvokable]
        fn show_labels(self: &AccountPage, shown: bool);
        /// Shows the account's contacts in my-mail, or leaves them at the server alone.
        #[qinvokable]
        fn set_contacts_shown(self: Pin<&mut AccountPage>, shown: bool);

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

impl ToQt for Question {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        object([
            ("title", text(self.title)),
            ("text", text(&self.text)),
            ("act", text(self.act)),
        ])
    }
}

impl ToQt for Vec<LabelRow> {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        label_values(self)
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
                (
                    "choices",
                    list(row.choices.iter().map(|choice| text(choice))),
                ),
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
    question: QVariant,
    problem: QString,
    details: QString,
    labels: QVariant,
    labels_empty: QString,
    contacts_offered: bool,
    contacts_shown: bool,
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
        object.question = face.question.to_qt();
        object.labels = face.labels.to_qt();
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
                    | Event::Contacts(ContactsEvent::Pane(_))
                    | Event::Calendar(CalendarEvent::Telling { .. })
                    | Event::Mail(
                        MailEvent::Folders(_)
                            | MailEvent::Did(
                                ActionEvent::FoldersNamed { .. } | ActionEvent::Categories(_)
                            )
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
            question => question_changed,
            details => details_changed,
            problem => problem_changed,
            labels => labels_changed,
            labels_empty => labels_empty_changed,
            contacts_offered => contacts_offered_changed,
            contacts_shown => contacts_shown_changed,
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
            Event::Contacts(ContactsEvent::Pane(pane)) => view.contacts_told(pane),
            Event::Calendar(CalendarEvent::Telling {
                account,
                server,
                choice,
            }) => view.telling_told(*account, *server, *choice),
            Event::Mail(MailEvent::Folders(folders)) => view.folders_told(folders),
            Event::Mail(MailEvent::Did(ActionEvent::Categories(told))) => {
                view.categories_told(told);
            }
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
                    if let Some(told) = acting.data.told_categories(account) {
                        view.categories_told(told);
                    }
                }
                found.is_some()
            });
            if is_here {
                send(Command::ShowAccount { account });
                send(Command::Calendar(CalendarCommand::Telling {
                    account: Some(account),
                }));
                // The switch, and the question for the permission, which "Not now" put off until here.
                send(Command::Contacts(ContactsCommand::AskLater {
                    account,
                    later: false,
                }));
                send(Command::Contacts(ContactsCommand::Pane));
                if view.has_beside() {
                    send(Command::Beside(BesideCommand::Show { account }));
                    hub::beside_card(move |card| card.page_shown(account));
                }
            }
        });
    }

    fn set_contacts_shown(self: Pin<&mut Self>, shown: bool) {
        if let Some(account) = self.view.account().map(|account| account.id) {
            send(Command::Contacts(ContactsCommand::SetShown {
                account,
                shown,
            }));
        }
    }

    fn press(&self, action: &QString) {
        let Some(account) = self.view.account().cloned() else {
            return;
        };
        match &*action.to_string() {
            page::SERVERS => hub::add_account(move |add| add.change_servers(&account)),
            page::SIGN_IN => hub::add_account(move |add| add.renew(&account)),
            // The page shows them itself.
            page::LABELS => {}
            // Without the page's question the core asks it itself.
            page::OWN_CLIENT => {
                hub::add_account(move |add| add.set_up_own_client(&account, Leaving::default()));
            }
            page::OWN_CLIENT_ANYWAY => {
                let agreed = self.view.leaving();
                hub::add_account(move |add| add.set_up_own_client(&account, agreed));
            }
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

    fn find_labels(self: Pin<&mut Self>, typed: &QString) {
        let typed = typed.to_string();
        self.with(|view| view.find_labels(&typed));
    }

    fn toggle_label(&self, row: i32) {
        let row = usize::try_from(row).ok();
        if let Some((account, label, shown)) = row.and_then(|row| self.view.toggle_label(row)) {
            send(act(ActionCommand::ShowLabels {
                account,
                labels: vec![(label, shown)],
            }));
        }
    }

    fn show_labels(&self, shown: bool) {
        if let Some((account, labels)) = self.view.show_labels(shown) {
            send(act(ActionCommand::ShowLabels { account, labels }));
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

    fn choose(&self, action: &QString, index: i32) {
        let index = usize::try_from(index).ok();
        let chosen = index.and_then(|index| self.view.chosen(&action.to_string(), index));
        if let Some(command) = chosen {
            send(Command::Calendar(command));
        }
    }

    /// Opens Settings at the page of this account.
    pub(crate) fn show_in_settings(self: Pin<&mut Self>, account: AccountId) {
        self.wanted(QString::from(&account.to_string()));
    }

    fn close(self: Pin<&mut Self>) {
        send(Command::Calendar(CalendarCommand::Telling {
            account: None,
        }));
        self.with(|view| *view = AccountPageView::default());
    }
}
