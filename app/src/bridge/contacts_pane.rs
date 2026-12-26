//! `ContactsPane`: the QML singleton list model of the left pane while contacts are shown (DESIGN §3.37). What it shows is worked out in
//! `contacts_pane_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::contacts::{ContactGroupId, ContactsEvent};

use super::acting;
use super::contacts_doing::{carry_out, hear};
use super::contacts_pane_view::{Face, Line, PaneView};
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
        #[qproperty(i32, edit_row, READ, NOTIFY)]
        #[qproperty(QString, edit_text, READ, NOTIFY)]
        #[qproperty(QString, edit_problem, READ, NOTIFY)]
        #[qproperty(QVariant, menu, READ, NOTIFY)]
        type ContactsPane = super::ContactsPaneRust;

        /// Shows the contacts of a row; an account folds or unfolds.
        #[qinvokable]
        fn choose(self: Pin<&mut ContactsPane>, row: i32);

        /// Folds the rows of an account away, or back.
        #[qinvokable]
        fn set_expanded(self: Pin<&mut ContactsPane>, row: i32, open: bool);

        /// Fills the menu of a row.
        #[qinvokable]
        fn open_menu(self: Pin<&mut ContactsPane>, row: i32);

        /// Does what the menu offers.
        #[qinvokable]
        fn run_menu(self: Pin<&mut ContactsPane>, command: &QString);

        /// The name of a group is typed where it stands.
        #[qinvokable]
        fn rename(self: Pin<&mut ContactsPane>, row: i32);

        /// That is its name now.
        #[qinvokable]
        fn accept_name(self: Pin<&mut ContactsPane>, text: &QString);

        /// It keeps the one it has.
        #[qinvokable]
        fn cancel_name(self: Pin<&mut ContactsPane>);

        /// Deletes a group; nothing else can be.
        #[qinvokable]
        fn delete_row(self: Pin<&mut ContactsPane>, row: i32);

        /// Signs an account in again.
        #[qinvokable]
        fn sign_in_again(self: Pin<&mut ContactsPane>, row: i32);

        /// The form for somebody new.
        #[qinvokable]
        fn new_contact(self: Pin<&mut ContactsPane>);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut ContactsPane>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut ContactsPane>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut ContactsPane>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut ContactsPane>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut ContactsPane>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &ContactsPane, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
        #[qinvokable]
        #[cxx_override]
        fn data(self: &ContactsPane, index: &QModelIndex, role: i32) -> QVariant;
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &ContactsPane) -> QHash_i32_QByteArray;
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &ContactsPane, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for ContactsPane {}
    impl cxx_qt::Initialize for ContactsPane {}
}

const ROLES: [&str; 13] = [
    "kind",
    "name",
    "provider",
    "count",
    "icon",
    "current",
    "expandable",
    "expanded",
    "sign",
    "isLoading",
    "readOnly",
    "needsSignIn",
    "spokenName",
];

/// The Rust side of `ContactsPane`.
#[derive(Default)]
pub struct ContactsPaneRust {
    edit_row: i32,
    edit_text: QString,
    edit_problem: QString,
    menu: QVariant,
    rows: Vec<Line>,
    face: Face,
    /// What the debug log was told last.
    told: (usize, i32),
    view: PaneView,
}

impl cxx_qt::Initialize for qobject::ContactsPane {
    fn initialize(mut self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_contacts_pane(thread.clone());
        hear(
            "ContactsPane",
            |event| matches!(event, ContactsEvent::Pane(_)),
            move |event| {
                thread
                    .queue(move |object| object.with(|view| view.apply(&event)))
                    .is_ok()
            },
        );
        // Empty, not undefined: only what differs is given to Qt after this.
        let mut object = self.as_mut().rust_mut();
        let first = Face::default();
        object.menu = super::values::ToQt::to_qt(&first.menu);
        self.refresh();
    }
}

list_model!(qobject::ContactsPane, Line, ROLES, cell);

/// What a row says of a role.
fn cell(row: &Line, role: &str) -> QVariant {
    match role {
        "kind" => text(row.kind),
        "name" => text(&row.name),
        "provider" => text(&row.provider),
        "count" => text(&row.count),
        "icon" => text(row.icon),
        "current" => QVariant::from(&row.current),
        "expandable" => QVariant::from(&row.expandable),
        "expanded" => QVariant::from(&row.expanded),
        "sign" => text(row.sign),
        "isLoading" => QVariant::from(&row.is_loading),
        "readOnly" => QVariant::from(&row.read_only),
        "needsSignIn" => QVariant::from(&row.needs_sign_in),
        "spokenName" => text(&row.spoken_name),
        _ => QVariant::default(),
    }
}

impl qobject::ContactsPane {
    /// Lets the view logic do something, then shows what came of it and does what follows.
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut PaneView)) {
        call(&mut self.as_mut().rust_mut().view);
        self.as_mut().refresh();
        let effects = self.as_mut().rust_mut().view.take_effects();
        for does in effects {
            carry_out(does);
        }
    }

    /// Shows the view as it is now, its rows before its words.
    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        acting::with(|acting| self.as_mut().rust_mut().view.set_data(&acting.data.names()));
        let (lines, face) = (self.view.lines(), self.view.face());
        self.as_mut().show_rows(lines);
        show_face!(self, face, {
            edit_row => edit_row_changed,
            edit_text => edit_text_changed,
            edit_problem => edit_problem_changed,
            menu => menu_changed,
        });
        let told = (self.rows.len(), self.face.edit_row);
        if self.told != told {
            tracing::debug!(rows = told.0, naming = told.1, "contact places shown");
            self.as_mut().rust_mut().told = told;
        }
    }

    fn choose(self: Pin<&mut Self>, row: i32) {
        self.with(|view| view.choose(row));
    }

    fn set_expanded(self: Pin<&mut Self>, row: i32, open: bool) {
        self.with(|view| view.set_expanded(row, open));
    }

    fn open_menu(self: Pin<&mut Self>, row: i32) {
        self.with(|view| view.open_menu(row));
    }

    fn run_menu(self: Pin<&mut Self>, command: &QString) {
        let command = command.to_string();
        self.with(|view| view.run_menu(&command));
    }

    fn rename(self: Pin<&mut Self>, row: i32) {
        self.with(|view| view.rename(row));
    }

    fn accept_name(self: Pin<&mut Self>, text: &QString) {
        let text = text.to_string();
        self.with(|view| view.accept_name(&text));
    }

    fn cancel_name(self: Pin<&mut Self>) {
        self.with(PaneView::cancel_name);
    }

    fn delete_row(self: Pin<&mut Self>, row: i32) {
        self.with(|view| view.delete_row(row));
    }

    fn sign_in_again(self: Pin<&mut Self>, row: i32) {
        self.with(|view| view.sign_in_again(row));
    }

    fn new_contact(self: Pin<&mut Self>) {
        self.with(PaneView::new_contact);
    }

    /// The name of a group is typed anew.
    pub(crate) fn rename_group(self: Pin<&mut Self>, group: ContactGroupId) {
        self.with(|view| view.rename_group(group));
    }

    /// All of them are shown, from another place.
    pub(crate) fn show_all(self: Pin<&mut Self>) {
        self.with(PaneView::show_all);
    }

    pub(crate) fn show_group(self: Pin<&mut Self>, group: ContactGroupId) {
        self.with(|view| view.show_group(group));
    }
}
