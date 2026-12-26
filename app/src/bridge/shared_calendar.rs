//! `SharedCalendar`: the QML singleton of "Open a shared calendar…" (ARCHITECTURE §9.14, DESIGN §3.27), and the list model of the people under
//! its field. What it shows and does is worked out in `shared_calendar_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QStringList, QVariant};
use my_mail_core::calendar::CalendarEvent;
use my_mail_core::contacts::ContactsEvent;
use my_mail_core::writing::WritingEvent;
use my_mail_core::{AccountId, Command, Event, PermissionCommand};

use super::desktop::parent_window;
use super::hub;
use super::shared_calendar_view::{Action, Effect, Face, Line, SharedCalendarView};
use super::sign_in::send;
use super::values::{ToQt, list, list_model, object, show_face, text};
use crate::context;
use crate::dispatch::Delivery;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!(<QtCore/QAbstractListModel>);
        /// Qt's base class of list models.
        type QAbstractListModel;

        include!("cxx-qt-lib/qhash.h");
        /// Role numbers to role names.
        type QHash_i32_QByteArray = cxx_qt_lib::QHash<cxx_qt_lib::QHashPair_i32_QByteArray>;
        include!("cxx-qt-lib/qmodelindex.h");
        /// A position in a model.
        type QModelIndex = cxx_qt_lib::QModelIndex;
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qstringlist.h");
        /// A list of strings.
        type QStringList = cxx_qt_lib::QStringList;
        include!("cxx-qt-lib/qvariant.h");
        /// Any value.
        type QVariant = cxx_qt_lib::QVariant;
        include!("cxx-qt-lib/qvector.h");
        /// A list of role numbers.
        type QVector_i32 = cxx_qt_lib::QVector<i32>;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(QString, state, READ, NOTIFY)]
        #[qproperty(bool, by_keyboard, READ, NOTIFY)]
        #[qproperty(QStringList, accounts, READ, NOTIFY)]
        #[qproperty(i32, account, READ, NOTIFY)]
        #[qproperty(QString, address, READ, NOTIFY)]
        #[qproperty(QString, problem, READ, NOTIFY)]
        #[qproperty(bool, can_open, READ, NOTIFY)]
        #[qproperty(QString, permission_text, READ, NOTIFY)]
        #[qproperty(QString, title, READ, NOTIFY)]
        #[qproperty(QString, words, READ, NOTIFY)]
        #[qproperty(QString, person_name, READ, NOTIFY)]
        #[qproperty(QString, person_initials, READ, NOTIFY)]
        #[qproperty(QString, person_address, READ, NOTIFY)]
        #[qproperty(QString, waiting_text, READ, NOTIFY)]
        #[qproperty(QVariant, actions, READ, NOTIFY)]
        type SharedCalendar = super::SharedCalendarRust;

        /// By which account it is opened.
        #[qinvokable]
        fn set_account(self: Pin<&mut SharedCalendar>, index: i32);

        /// Whose calendar, as it is typed: people are looked for on this computer.
        #[qinvokable]
        fn set_address(self: Pin<&mut SharedCalendar>, text: &QString);

        /// Puts the people under the field away.
        #[qinvokable]
        fn clear(self: Pin<&mut SharedCalendar>);

        /// Takes the person of a row, or asks the company's directory.
        #[qinvokable]
        fn accept(self: Pin<&mut SharedCalendar>, row: i32);

        /// Opens the calendar of whoever stands in the field.
        #[qinvokable]
        fn open(self: Pin<&mut SharedCalendar>);

        /// Does what a button of a later step says.
        #[qinvokable]
        fn act(self: Pin<&mut SharedCalendar>, id: &QString);

        /// Esc, Cancel or ×: nothing goes on behind it.
        #[qinvokable]
        fn close(self: Pin<&mut SharedCalendar>);

        /// A screen reader is to hear this.
        #[qsignal]
        fn announcement(self: Pin<&mut SharedCalendar>, text: QString);

        /// `SignIn` has something to say that needs its card.
        #[qsignal]
        fn card_wanted(self: Pin<&mut SharedCalendar>);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut SharedCalendar>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut SharedCalendar>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut SharedCalendar>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut SharedCalendar>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut SharedCalendar>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &SharedCalendar, row: i32, column: i32, parent: &QModelIndex)
        -> QModelIndex;
        #[qinvokable]
        #[cxx_override]
        fn data(self: &SharedCalendar, index: &QModelIndex, role: i32) -> QVariant;
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &SharedCalendar) -> QHash_i32_QByteArray;
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &SharedCalendar, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for SharedCalendar {}
    impl cxx_qt::Initialize for SharedCalendar {}
}

const ROLES: [&str; 9] = [
    "kind",
    "name",
    "nameMarks",
    "address",
    "addressMarks",
    "initials",
    "trailing",
    "key",
    "company",
];

/// The Rust side of `SharedCalendar`.
pub struct SharedCalendarRust {
    state: QString,
    by_keyboard: bool,
    accounts: QStringList,
    account: i32,
    address: QString,
    problem: QString,
    can_open: bool,
    permission_text: QString,
    title: QString,
    words: QString,
    person_name: QString,
    person_initials: QString,
    person_address: QString,
    waiting_text: QString,
    actions: QVariant,
    rows: Vec<Line>,
    face: Face,
    view: SharedCalendarView,
}

impl ToQt for Vec<Action> {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        list(self.iter().map(|action| {
            object([
                ("id", text(action.id)),
                ("text", text(&action.text)),
                ("kind", text(action.kind)),
            ])
        }))
    }
}

impl Default for SharedCalendarRust {
    fn default() -> Self {
        let face = Face::default();
        Self {
            state: QString::default(),
            by_keyboard: face.by_keyboard,
            accounts: QStringList::default(),
            account: face.account,
            address: QString::default(),
            problem: QString::default(),
            can_open: face.can_open,
            permission_text: QString::default(),
            title: QString::default(),
            words: QString::default(),
            person_name: QString::default(),
            person_initials: QString::default(),
            person_address: QString::default(),
            waiting_text: QString::default(),
            actions: face.actions.to_qt(),
            rows: Vec::new(),
            face,
            view: SharedCalendarView::default(),
        }
    }
}

list_model!(qobject::SharedCalendar, Line, ROLES, cell);

/// What a row says of a role.
fn cell(row: &Line, role: &str) -> QVariant {
    match role {
        "kind" => text(row.kind),
        "name" => text(&row.name),
        "nameMarks" => text(&row.name_marks),
        "address" => text(&row.address),
        "addressMarks" => text(&row.address_marks),
        "initials" => text(&row.initials),
        "trailing" => text(&row.trailing),
        "key" => text(&row.key),
        "company" => text(&row.company),
        _ => QVariant::default(),
    }
}

/// What it has to do with.
fn concerns(event: &Event) -> bool {
    matches!(
        event,
        Event::Accounts(_)
            | Event::Permissions(_)
            | Event::SignIn { .. }
            | Event::Calendar(CalendarEvent::Shared { .. })
            | Event::Writing(WritingEvent::PeopleFound { .. })
            | Event::Contacts(ContactsEvent::Pane(_) | ContactsEvent::Directory { .. })
    )
}

impl cxx_qt::Initialize for qobject::SharedCalendar {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_shared_calendar(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!(
                "SharedCalendar created without an application context; it stays empty"
            );
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !concerns(event) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            match thread.queue(move |shared| shared.with(|view| view.apply(&event))) {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        send(Command::QueryAccounts);
    }
}

impl qobject::SharedCalendar {
    /// Lets the view logic do something, then shows what came of it, the step last, and does what follows.
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut SharedCalendarView)) {
        call(&mut self.as_mut().rust_mut().view);
        let (lines, face) = (self.view.lines(), self.view.face());
        if self.face.state != face.state {
            tracing::debug!(state = face.state, "shared calendar shown");
        }
        self.as_mut().show_rows(lines);
        show_face!(self, face, {
            by_keyboard => by_keyboard_changed,
            accounts => accounts_changed,
            account => account_changed,
            address => address_changed,
            problem => problem_changed,
            can_open => can_open_changed,
            permission_text => permission_text_changed,
            title => title_changed,
            words => words_changed,
            person_name => person_name_changed,
            person_initials => person_initials_changed,
            person_address => person_address_changed,
            waiting_text => waiting_text_changed,
            actions => actions_changed,
            state => state_changed,
        });
        let effects = self.as_mut().rust_mut().view.take_effects();
        for effect in effects {
            match effect {
                Effect::Send(command) => send(command),
                Effect::Allow(attempt, account, permission) => {
                    send(Command::Permission(PermissionCommand::Allow {
                        attempt,
                        account,
                        permission,
                        window: parent_window(),
                    }));
                }
                Effect::OpenPage => send(Command::OpenSignInPage {
                    window: parent_window(),
                }),
                Effect::Tell(notice) => hub::tell(notice),
                Effect::GoTo(calendar) => {
                    hub::calendars(move |calendars| calendars.go_to(calendar));
                }
                Effect::Write(letter) => letter.open(),
                Effect::HandOver(handed) => {
                    hub::sign_in(move |sign_in| sign_in.take_over(*handed));
                    // Once it says what the card shows.
                    let shown = self.qt_thread().queue(Self::card_wanted);
                    if shown.is_err() {
                        tracing::debug!("the window is closing");
                    }
                }
                Effect::Announce(words) => self.as_mut().announcement(QString::from(&words)),
            }
        }
    }

    /// "Open a shared calendar…" for this account; without one, for the first that has it.
    pub(crate) fn begin(self: Pin<&mut Self>, account: Option<AccountId>, by_keyboard: bool) {
        self.with(|view| view.begin(account, by_keyboard));
    }

    fn set_account(self: Pin<&mut Self>, index: i32) {
        self.with(|view| view.set_account(index));
    }

    fn set_address(self: Pin<&mut Self>, text: &QString) {
        let text = text.to_string();
        self.with(|view| view.set_address(&text));
    }

    fn clear(self: Pin<&mut Self>) {
        self.with(SharedCalendarView::no_people);
    }

    fn accept(self: Pin<&mut Self>, row: i32) {
        self.with(|view| view.accept(row));
    }

    fn open(self: Pin<&mut Self>) {
        self.with(SharedCalendarView::open);
    }

    fn act(self: Pin<&mut Self>, id: &QString) {
        let id = id.to_string();
        self.with(|view| view.act(&id));
    }

    fn close(self: Pin<&mut Self>) {
        self.with(SharedCalendarView::close);
    }
}
