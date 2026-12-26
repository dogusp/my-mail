//! `PeopleKeys`: the QML singleton of "People's keys" (ARCHITECTURE §9.18): the list, one person, and what is asked over it. What it
//! shows and does is worked out in `people_keys_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QStringList, QVariant};
use my_mail_core::{Event, Timestamp};

use super::desktop::parent_window;
use super::hub;
use super::people_keys_view::{
    Effect, Face, Groups, KeyHelp, KeyLine, PeopleKeysView, Row, reasons_text,
};
use super::reading_view::Notice;
use super::sign_in::send;
use super::values::{ToQt, list, list_model, object, show_face, text};
use super::when::Calendar;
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
        include!("cxx-qt-lib/qvector.h");
        /// A list of role numbers.
        type QVector_i32 = cxx_qt_lib::QVector<i32>;
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qvariant.h");
        /// Any value.
        type QVariant = cxx_qt_lib::QVariant;
        include!("cxx-qt-lib/qstringlist.h");
        /// A list of texts.
        type QStringList = cxx_qt_lib::QStringList;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(QString, state, READ, NOTIFY)]
        #[qproperty(QString, empty_text, READ, NOTIFY)]
        #[qproperty(bool, can_search, READ, NOTIFY)]
        #[qproperty(QString, failure, READ, NOTIFY)]
        #[qproperty(bool, adding, READ, NOTIFY)]
        #[qproperty(QString, file_problem, READ, NOTIFY)]
        #[qproperty(QString, wanted, READ, NOTIFY)]
        #[qproperty(QString, person, READ, NOTIFY)]
        #[qproperty(QString, person_initials, READ, NOTIFY)]
        #[qproperty(QString, person_address, READ, NOTIFY)]
        #[qproperty(QString, person_note, READ, NOTIFY)]
        #[qproperty(QVariant, person_keys, READ, NOTIFY)]
        #[qproperty(QString, person_hint, READ, NOTIFY)]
        #[qproperty(bool, always, READ, NOTIFY)]
        #[qproperty(QString, always_text, READ, NOTIFY)]
        #[qproperty(QString, step, READ, NOTIFY)]
        #[qproperty(i32, turn, READ, NOTIFY)]
        #[qproperty(QString, title, READ, NOTIFY)]
        #[qproperty(QString, message, READ, NOTIFY)]
        #[qproperty(QString, notice, READ, NOTIFY)]
        #[qproperty(QVariant, groups, READ, NOTIFY)]
        #[qproperty(QStringList, spoken, READ, NOTIFY)]
        #[qproperty(QString, groups_note, READ, NOTIFY)]
        #[qproperty(bool, busy, READ, NOTIFY)]
        #[qproperty(QString, busy_text, READ, NOTIFY)]
        #[qproperty(QString, problem, READ, NOTIFY)]
        type PeopleKeys = super::PeopleKeysRust;

        /// The page is seen; also "Try again".
        #[qinvokable]
        fn open(self: Pin<&mut PeopleKeys>);

        /// It is no longer seen.
        #[qinvokable]
        fn leave(self: Pin<&mut PeopleKeys>);

        /// Shows those whose name or address has this in it.
        #[qinvokable]
        fn search(self: Pin<&mut PeopleKeys>, text: &QString);

        /// Opens the person in this row.
        #[qinvokable]
        fn open_row(self: Pin<&mut PeopleKeys>, row: i32) -> bool;

        /// The company in this row isn't trusted any more; the toast has Undo.
        #[qinvokable]
        fn remove_row(self: Pin<&mut PeopleKeys>, row: i32);

        /// Lets the user choose a file with keys of others.
        #[qinvokable]
        fn choose_file(self: Pin<&mut PeopleKeys>);

        /// Shows the person with this address, once the page is here. The page has to be open.
        #[qinvokable]
        fn show_person(self: Pin<&mut PeopleKeys>, address: &QString);

        /// Back to the list.
        #[qinvokable]
        fn leave_person(self: Pin<&mut PeopleKeys>);

        /// The button of a key of the person: opens the step that compares it, or shows it.
        #[qinvokable]
        fn press(self: Pin<&mut PeopleKeys>, line: i32);

        /// Compares this key of this person over whatever is shown, for a mail that is written.
        #[qinvokable]
        fn compare(self: Pin<&mut PeopleKeys>, address: &QString, key: &QString);

        /// "Always encrypt to…".
        #[qinvokable]
        fn set_always(self: Pin<&mut PeopleKeys>, on: bool);

        /// Saves the person's key as a file.
        #[qinvokable]
        fn save(self: Pin<&mut PeopleKeys>);

        /// Removes the person's keys; the toast has Undo.
        #[qinvokable]
        fn remove_person(self: Pin<&mut PeopleKeys>);

        /// "They match", or "They don't".
        #[qinvokable]
        fn say(self: Pin<&mut PeopleKeys>, they_match: bool);

        /// "Trust it".
        #[qinvokable]
        fn trust(self: Pin<&mut PeopleKeys>);

        /// "Later", "Don't trust it", or Esc.
        #[qinvokable]
        fn close_step(self: Pin<&mut PeopleKeys>);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut PeopleKeys>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut PeopleKeys>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut PeopleKeys>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut PeopleKeys>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut PeopleKeys>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &PeopleKeys, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &PeopleKeys, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &PeopleKeys) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &PeopleKeys, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for PeopleKeys {}
    impl cxx_qt::Initialize for PeopleKeys {}
}

const ROLES: [&str; 6] = ["name", "initials", "address", "said", "sign", "company"];

/// The Rust side of `PeopleKeys`.
#[allow(clippy::struct_excessive_bools)] // one flag per property
pub struct PeopleKeysRust {
    state: QString,
    empty_text: QString,
    can_search: bool,
    failure: QString,
    adding: bool,
    file_problem: QString,
    wanted: QString,
    person: QString,
    person_initials: QString,
    person_address: QString,
    person_note: QString,
    person_keys: QVariant,
    person_hint: QString,
    always: bool,
    always_text: QString,
    step: QString,
    turn: i32,
    title: QString,
    message: QString,
    notice: QString,
    groups: QVariant,
    spoken: QStringList,
    groups_note: QString,
    busy: bool,
    busy_text: QString,
    problem: QString,
    rows: Vec<Row>,
    face: Face,
    view: PeopleKeysView,
}

impl Default for PeopleKeysRust {
    fn default() -> Self {
        let face = Face::default();
        Self {
            state: face.state.to_qt(),
            empty_text: face.empty_text.to_qt(),
            can_search: face.can_search.to_qt(),
            failure: face.failure.to_qt(),
            adding: face.adding.to_qt(),
            file_problem: face.file_problem.to_qt(),
            wanted: face.wanted.to_qt(),
            person: face.person.to_qt(),
            person_initials: face.person_initials.to_qt(),
            person_address: face.person_address.to_qt(),
            person_note: face.person_note.to_qt(),
            person_keys: face.person_keys.to_qt(),
            person_hint: face.person_hint.to_qt(),
            always: face.always.to_qt(),
            always_text: face.always_text.to_qt(),
            step: face.step.to_qt(),
            turn: face.turn.to_qt(),
            title: face.title.to_qt(),
            message: face.message.to_qt(),
            notice: face.notice.to_qt(),
            groups: face.groups.to_qt(),
            spoken: face.spoken.to_qt(),
            groups_note: face.groups_note.to_qt(),
            busy: face.busy.to_qt(),
            busy_text: face.busy_text.to_qt(),
            problem: face.problem.to_qt(),
            rows: Vec::new(),
            face,
            view: PeopleKeysView::default(),
        }
    }
}

impl ToQt for Groups {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        let line = |line: &Vec<String>| list(line.iter().map(|group| text(group)));
        list(self.0.iter().map(line))
    }
}

impl ToQt for Vec<KeyLine> {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        list(self.iter().map(|key| {
            object([
                ("name", text(key.name)),
                ("text", text(&key.text)),
                ("icon", text(key.icon)),
                ("action", text(key.action)),
            ])
        }))
    }
}

fn cell(row: &Row, role: &str) -> QVariant {
    text(match role {
        "name" => &row.name,
        "initials" => &row.initials,
        "address" => &row.address,
        "said" => &row.said.text,
        "sign" => row.said.icon,
        _ => return QVariant::from(&row.is_company),
    })
}

list_model!(qobject::PeopleKeys, Row, ROLES, cell);

impl cxx_qt::Initialize for qobject::PeopleKeys {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        let Some(context) = context::get() else {
            tracing::error!("PeopleKeys created without an application context; it stays empty");
            return;
        };
        hub::attach_people_keys(thread.clone());
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !matches!(event, Event::Keys(_) | Event::FileChosen { .. }) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            match thread.queue(move |people| people.with(|view, _| view.apply(&event))) {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
    }
}

impl qobject::PeopleKeys {
    /// Lets the view logic do something, then shows what came of it.
    fn with<R>(
        mut self: Pin<&mut Self>,
        call: impl FnOnce(&mut PeopleKeysView, &Calendar) -> R,
    ) -> R {
        let calendar = Calendar::system(Timestamp::now());
        let done = call(&mut self.as_mut().rust_mut().view, &calendar);
        let effects = self.as_mut().rust_mut().view.take_effects();
        let rows = self.view.rows(&calendar);
        self.as_mut().show_rows(rows);
        let next = self.view.face(&calendar);
        show_face!(self, next, {
            state => state_changed,
            empty_text => empty_text_changed,
            can_search => can_search_changed,
            failure => failure_changed,
            adding => adding_changed,
            file_problem => file_problem_changed,
            wanted => wanted_changed,
            person => person_changed,
            person_initials => person_initials_changed,
            person_address => person_address_changed,
            person_note => person_note_changed,
            person_keys => person_keys_changed,
            person_hint => person_hint_changed,
            always => always_changed,
            always_text => always_text_changed,
            step => step_changed,
            turn => turn_changed,
            title => title_changed,
            message => message_changed,
            notice => notice_changed,
            groups => groups_changed,
            spoken => spoken_changed,
            groups_note => groups_note_changed,
            busy => busy_changed,
            busy_text => busy_text_changed,
            problem => problem_changed,
        });
        for effect in effects {
            match effect {
                Effect::Send(command) => send(command),
                Effect::Tell(notice) => hub::tell(notice),
                Effect::TellReasons(reasons) => {
                    hub::tell(Notice::error(reasons_text(&reasons, &calendar)));
                }
            }
        }
        done
    }

    fn open(self: Pin<&mut Self>) {
        self.with(|view, _| view.open());
    }

    fn leave(self: Pin<&mut Self>) {
        self.with(|view, _| view.leave());
    }

    fn search(self: Pin<&mut Self>, text: &QString) {
        let text = text.to_string();
        self.with(|view, _| view.search(&text));
    }

    fn open_row(self: Pin<&mut Self>, row: i32) -> bool {
        usize::try_from(row).is_ok_and(|row| self.with(|view, _| view.open_row(row)))
    }

    fn remove_row(self: Pin<&mut Self>, row: i32) {
        if let Ok(row) = usize::try_from(row) {
            self.with(|view, _| view.remove_row(row));
        }
    }

    fn choose_file(self: Pin<&mut Self>) {
        self.with(|view, _| view.choose_file(parent_window()));
    }

    fn leave_person(self: Pin<&mut Self>) {
        self.with(|view, _| view.leave_person());
    }

    fn press(self: Pin<&mut Self>, line: i32) {
        if let Ok(line) = usize::try_from(line) {
            self.with(|view, calendar| view.press(line, calendar));
        }
    }

    fn compare(self: Pin<&mut Self>, address: &QString, key: &QString) {
        let (address, key) = (address.to_string(), key.to_string());
        self.with(|view, _| view.compare(address, key));
    }

    fn set_always(self: Pin<&mut Self>, on: bool) {
        self.with(|view, _| view.set_always(on));
    }

    fn save(self: Pin<&mut Self>) {
        self.with(|view, _| view.save(parent_window()));
    }

    fn remove_person(self: Pin<&mut Self>) {
        self.with(|view, _| view.remove_person());
    }

    fn say(self: Pin<&mut Self>, they_match: bool) {
        self.with(|view, _| view.say(they_match));
    }

    fn trust(self: Pin<&mut Self>) {
        self.with(|view, _| view.trust());
    }

    fn show_person(self: Pin<&mut Self>, address: &QString) {
        let address = address.to_string();
        self.with(|view, _| view.show_person_at(address));
    }

    /// A button at a message was pressed (DESIGN §3.39).
    pub(crate) fn help(self: Pin<&mut Self>, help: KeyHelp) {
        self.with(|view, _| view.help(help, parent_window()));
    }

    fn close_step(self: Pin<&mut Self>) {
        self.with(|view, _| view.close_step());
    }
}
