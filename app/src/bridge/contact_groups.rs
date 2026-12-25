//! `ContactGroups`: the QML singleton list model of the panel "Groups…" (DESIGN §3.38). What it shows is worked out in
//! `contact_groups_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::contacts::{ContactId, ContactsEvent};

use super::acting;
use super::contact_groups_view::{Face, GroupsView, Line};
use super::contacts_doing::{Does, carry_out, hear};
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
        #[qproperty(QString, page, READ, NOTIFY)]
        #[qproperty(i32, marked_row, READ, NOTIFY)]
        #[qproperty(QString, marked_text, READ, NOTIFY)]
        #[qproperty(QString, empty_text, READ, NOTIFY)]
        #[qproperty(QString, create_text, READ, NOTIFY)]
        #[qproperty(QString, new_name, READ, NOTIFY)]
        #[qproperty(QString, problem, READ, NOTIFY)]
        #[qproperty(QString, create_action_text, READ, NOTIFY)]
        type ContactGroups = super::ContactGroupsRust;

        /// Shows those that fit what is typed.
        #[qinvokable]
        fn search(self: Pin<&mut ContactGroups>, text: &QString);

        /// Moves the mark.
        #[qinvokable]
        fn move_mark(self: Pin<&mut ContactGroups>, step: i32);

        /// Sets the box of a row, or takes it away.
        #[qinvokable]
        fn toggle(self: Pin<&mut ContactGroups>, row: i32);

        /// The step that names a new one.
        #[qinvokable]
        fn start_create(self: Pin<&mut ContactGroups>);

        /// One step back.
        #[qinvokable]
        fn back(self: Pin<&mut ContactGroups>);

        /// Makes the group and puts them in.
        #[qinvokable]
        fn create(self: Pin<&mut ContactGroups>, name: &QString);

        /// It is not shown any more.
        #[qinvokable]
        fn close(self: Pin<&mut ContactGroups>);

        /// The new group is made.
        #[qsignal]
        fn finished(self: Pin<&mut ContactGroups>);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut ContactGroups>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut ContactGroups>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut ContactGroups>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut ContactGroups>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut ContactGroups>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &ContactGroups, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
        #[qinvokable]
        #[cxx_override]
        fn data(self: &ContactGroups, index: &QModelIndex, role: i32) -> QVariant;
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &ContactGroups) -> QHash_i32_QByteArray;
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &ContactGroups, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for ContactGroups {}
    impl cxx_qt::Initialize for ContactGroups {}
}

const ROLES: [&str; 6] = ["kind", "name", "box", "note", "marks", "spokenName"];

/// The Rust side of `ContactGroups`.
#[derive(Default)]
pub struct ContactGroupsRust {
    page: QString,
    marked_row: i32,
    marked_text: QString,
    empty_text: QString,
    create_text: QString,
    new_name: QString,
    problem: QString,
    create_action_text: QString,
    rows: Vec<Line>,
    face: Face,
    view: GroupsView,
}

impl cxx_qt::Initialize for qobject::ContactGroups {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_contact_groups(thread.clone());
        hear(
            "ContactGroups",
            |event| {
                matches!(
                    event,
                    ContactsEvent::Groups { .. }
                        | ContactsEvent::Did { .. }
                        | ContactsEvent::Undone { .. }
                        | ContactsEvent::NotDone(_)
                )
            },
            move |event| {
                thread
                    .queue(move |object| object.with(|view| view.apply(&event)))
                    .is_ok()
            },
        );
        self.refresh();
    }
}

list_model!(qobject::ContactGroups, Line, ROLES, cell);

/// What a row says of a role.
fn cell(row: &Line, role: &str) -> QVariant {
    match role {
        "kind" => text(row.kind),
        "name" => text(&row.name),
        "box" => text(row.state),
        "note" => text(row.note),
        "marks" => text(&row.marks),
        "spokenName" => text(&row.spoken_name),
        _ => QVariant::default(),
    }
}

impl qobject::ContactGroups {
    /// Lets the view logic do something, then shows what came of it and does what follows.
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut GroupsView)) {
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
        acting::with(|acting| self.as_mut().rust_mut().view.set_data(&acting.data.names()));
        let (lines, face) = (self.view.lines(), self.view.face());
        self.as_mut().show_rows(lines);
        show_face!(self, face, {
            page => page_changed,
            marked_row => marked_row_changed,
            marked_text => marked_text_changed,
            empty_text => empty_text_changed,
            create_text => create_text_changed,
            new_name => new_name_changed,
            problem => problem_changed,
            create_action_text => create_action_text_changed,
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

    fn start_create(self: Pin<&mut Self>) {
        self.with(GroupsView::start_create);
    }

    fn back(self: Pin<&mut Self>) {
        self.with(GroupsView::back);
    }

    fn create(self: Pin<&mut Self>, name: &QString) {
        let name = name.to_string();
        self.with(|view| view.create(&name));
    }

    fn close(self: Pin<&mut Self>) {
        self.with(GroupsView::close);
    }

    /// For these people.
    pub(crate) fn open(self: Pin<&mut Self>, contacts: Vec<ContactId>) {
        self.with(|view| view.open(contacts));
    }
}
