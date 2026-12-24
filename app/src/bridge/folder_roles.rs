//! `FolderRoles`: the QML singleton behind "Which folder is which?" (DESIGN §3.34), after an account was added at a server that
//! doesn't say, and from the account's own page. What it shows is worked out in `folder_roles_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::{AccountId, ActionEvent, Event, MailEvent};

use super::acting;
use super::actions_text::act;
use super::folder_roles_view::{FolderRolesView, Row};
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
        #[qproperty(bool, busy, READ, NOTIFY)]
        #[qproperty(bool, can_confirm, READ, NOTIFY)]
        #[qproperty(QString, problem, READ, NOTIFY)]
        #[qproperty(QVariant, rows, READ, NOTIFY)]
        type FolderRoles = super::FolderRolesRust;

        /// Asks about the folders of this account.
        #[qinvokable]
        fn open(self: Pin<&mut FolderRoles>, account_id: &QString);

        /// A choice in one of the rows.
        #[qinvokable]
        fn choose(self: Pin<&mut FolderRoles>, row: i32, choice: i32);

        /// "Looks right". `shown` turns false when the core has done it.
        #[qinvokable]
        fn confirm(self: Pin<&mut FolderRoles>);

        /// `Esc`: nothing is said about any folder.
        #[qinvokable]
        fn close(self: Pin<&mut FolderRoles>);
    }

    impl cxx_qt::Threading for FolderRoles {}
    impl cxx_qt::Initialize for FolderRoles {}
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Face {
    shown: bool,
    busy: bool,
    can_confirm: bool,
    problem: String,
    rows: Rows,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Rows(Vec<Row>);

impl ToQt for Rows {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        list(self.0.iter().map(|row| {
            object([
                ("label", text(row.label)),
                (
                    "choices",
                    list(row.choices.iter().map(|choice| text(choice))),
                ),
                (
                    "choice",
                    QVariant::from(&i32::try_from(row.choice).unwrap_or(0)),
                ),
                ("problem", text(&row.problem)),
            ])
        }))
    }
}

/// The Rust side of `FolderRoles`.
#[derive(Default)]
pub struct FolderRolesRust {
    shown: bool,
    busy: bool,
    can_confirm: bool,
    problem: QString,
    rows: QVariant,
    face: Face,
    view: FolderRolesView,
}

impl cxx_qt::Initialize for qobject::FolderRoles {
    fn initialize(mut self: Pin<&mut Self>) {
        // Empty, not undefined, before there is a question.
        self.as_mut().rust_mut().rows = Rows::default().to_qt();
        let thread = self.qt_thread();
        hub::attach_folder_roles(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!(
                "FolderRoles created without an application context: no folder can be named"
            );
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            let is_ours = matches!(
                event,
                Event::Accounts(_)
                    | Event::Mail(
                        MailEvent::Folders(_) | MailEvent::Did(ActionEvent::FoldersNamed { .. })
                    )
            );
            if !is_ours {
                return Delivery::Delivered;
            }
            let event = event.clone();
            match thread.queue(move |roles| roles.told(&event)) {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
    }
}

impl qobject::FolderRoles {
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut FolderRolesView)) {
        call(&mut self.as_mut().rust_mut().view);
        let next = Face {
            shown: self.view.is_shown(),
            busy: self.view.is_busy(),
            can_confirm: self.view.can_confirm(),
            problem: self.view.problem().to_owned(),
            rows: Rows(self.view.rows()),
        };
        show_face!(self, next, {
            rows => rows_changed,
            problem => problem_changed,
            busy => busy_changed,
            can_confirm => can_confirm_changed,
            shown => shown_changed,
        });
    }

    fn told(self: Pin<&mut Self>, event: &Event) {
        self.with(|view| match event {
            Event::Accounts(accounts) => {
                view.forget(|id| accounts.iter().any(|account| account.id == id));
            }
            Event::Mail(MailEvent::Folders(tree)) => view.told(tree),
            Event::Mail(MailEvent::Did(ActionEvent::FoldersNamed { request, result })) => {
                view.answered(*request, result);
            }
            _ => {}
        });
    }

    /// Asks about this account's folders as soon as they are known.
    pub(crate) fn ask(self: Pin<&mut Self>, account: AccountId) {
        self.with(|view| {
            acting::with(|acting| view.ask(account, acting.data.tree(account)));
        });
    }

    fn open(self: Pin<&mut Self>, account_id: &QString) {
        if let Ok(account) = account_id.to_string().parse() {
            self.ask(account);
        } else {
            tracing::debug!("folders asked for without an account");
        }
    }

    fn choose(self: Pin<&mut Self>, row: i32, choice: i32) {
        self.with(|view| {
            if let (Ok(row), Ok(choice)) = (usize::try_from(row), usize::try_from(choice)) {
                view.choose(row, choice);
            }
        });
    }

    fn confirm(self: Pin<&mut Self>) {
        let request = acting::with(acting::Acting::ask);
        let mut command = None;
        self.with(|view| command = view.confirm(request));
        if let Some(command) = command {
            send(act(command));
        }
    }

    fn close(self: Pin<&mut Self>) {
        self.with(|view| *view = FolderRolesView::default());
    }
}
