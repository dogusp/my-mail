//! `GroupPeople`: the QML singleton list model of the panel "Add people…" (DESIGN §3.38). What it shows is worked out in
//! `group_people_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::contacts::{ContactGroupId, ContactsEvent};

use super::contacts_doing::{Does, carry_out, hear};
use super::group_people_view::{Face, Line, PeopleView};
use super::hub;
use super::values::{list_model, show_face, text};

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
        #[qproperty(QString, title, READ, NOTIFY)]
        #[qproperty(bool, can_search, READ, NOTIFY)]
        #[qproperty(bool, boxes, READ, NOTIFY)]
        #[qproperty(i32, marked_row, READ, NOTIFY)]
        #[qproperty(QString, marked_text, READ, NOTIFY)]
        #[qproperty(QString, empty_text, READ, NOTIFY)]
        #[qproperty(QString, act_text, READ, NOTIFY)]
        #[qproperty(QString, back_text, READ, NOTIFY)]
        type GroupPeople = super::GroupPeopleRust;

        /// Shows those that fit what is typed.
        #[qinvokable]
        fn search(self: Pin<&mut GroupPeople>, text: &QString);

        /// Moves the mark.
        #[qinvokable]
        fn move_mark(self: Pin<&mut GroupPeople>, step: i32);

        /// Sets the box of a row, or takes it away.
        #[qinvokable]
        fn toggle(self: Pin<&mut GroupPeople>, row: i32);

        /// Adds those that are ticked.
        #[qinvokable]
        fn act(self: Pin<&mut GroupPeople>);

        /// It is not shown any more.
        #[qinvokable]
        fn close(self: Pin<&mut GroupPeople>);

        /// They are added.
        #[qsignal]
        fn finished(self: Pin<&mut GroupPeople>);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut GroupPeople>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut GroupPeople>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut GroupPeople>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut GroupPeople>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut GroupPeople>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &GroupPeople, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
        #[qinvokable]
        #[cxx_override]
        fn data(self: &GroupPeople, index: &QModelIndex, role: i32) -> QVariant;
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &GroupPeople) -> QHash_i32_QByteArray;
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &GroupPeople, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for GroupPeople {}
    impl cxx_qt::Initialize for GroupPeople {}
}

const ROLES: [&str; 8] = [
    "contactKey",
    "name",
    "secondLine",
    "initials",
    "box",
    "marks",
    "secondMarks",
    "spokenName",
];

/// The Rust side of `GroupPeople`.
#[derive(Default)]
pub struct GroupPeopleRust {
    title: QString,
    can_search: bool,
    boxes: bool,
    marked_row: i32,
    marked_text: QString,
    empty_text: QString,
    act_text: QString,
    back_text: QString,
    rows: Vec<Line>,
    face: Face,
    view: PeopleView,
}

impl cxx_qt::Initialize for qobject::GroupPeople {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_group_people(thread.clone());
        hear(
            "GroupPeople",
            |event| matches!(event, ContactsEvent::Beside { .. }),
            move |event| {
                thread
                    .queue(move |object| object.with(|view| view.apply(&event)))
                    .is_ok()
            },
        );
        self.refresh();
    }
}

list_model!(qobject::GroupPeople, Line, ROLES, cell);

/// What a row says of a role.
fn cell(row: &Line, role: &str) -> QVariant {
    match role {
        "contactKey" => text(&row.contact_key),
        "name" => text(&row.name),
        "secondLine" => text(&row.second),
        "initials" => text(&row.initials),
        "box" => text(row.state),
        "marks" => text(&row.marks),
        "secondMarks" => text(&row.second_marks),
        "spokenName" => text(&row.spoken_name),
        _ => QVariant::default(),
    }
}

impl qobject::GroupPeople {
    /// Lets the view logic do something, then shows what came of it and does what follows.
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut PeopleView)) {
        call(&mut self.as_mut().rust_mut().view);
        self.as_mut().refresh();
        let effects = self.as_mut().rust_mut().view.take_effects();
        for does in effects {
            match does {
                Does::Finished => self.as_mut().finished(),
                does => carry_out(does),
            }
        }
    }

    /// Shows the view as it is now, its rows before its words.
    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        let (lines, face) = (self.view.lines(), self.view.face());
        self.as_mut().show_rows(lines);
        show_face!(self, face, {
            title => title_changed,
            can_search => can_search_changed,
            boxes => boxes_changed,
            marked_row => marked_row_changed,
            marked_text => marked_text_changed,
            empty_text => empty_text_changed,
            act_text => act_text_changed,
            back_text => back_text_changed,
        });
    }

    fn search(self: Pin<&mut Self>, text: &QString) {
        let text = text.to_string();
        self.with(|view| view.search(&text));
    }

    fn move_mark(self: Pin<&mut Self>, step: i32) {
        self.with(|view| view.move_mark(step));
    }

    fn toggle(self: Pin<&mut Self>, row: i32) {
        self.with(|view| view.toggle(row));
    }

    fn act(self: Pin<&mut Self>) {
        self.with(PeopleView::act);
    }

    fn close(self: Pin<&mut Self>) {
        self.with(PeopleView::close);
    }

    /// For this group.
    pub(crate) fn open(self: Pin<&mut Self>, group: ContactGroupId, name: String) {
        self.with(|view| view.open(group, name));
    }
}
