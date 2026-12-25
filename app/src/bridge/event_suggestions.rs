//! `EventSuggestions`: the QML list model of whom to invite, for what is typed in a row of an event's form (ARCHITECTURE §9.14). It is what
//! `Suggestions` is for a mail.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant};
use my_mail_core::utf16_marks;
use my_mail_core::writing::Suggestion;

use super::event_desk::{self as desk, EventDesk, FormId};
use super::event_forms::{form_of, run};
use super::event_guests::row_of;
use super::hub;
use super::message_text::letters;
use super::row_steps::{FIRST_ROLE, qt_index, replay, role_names, steps};
use super::values::text;
use super::writing_text::{in_order, mailbox};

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
        #[qproperty(QString, form_id, READ, WRITE = put_form_id, NOTIFY)]
        type EventSuggestions = super::EventSuggestionsRust;

        /// Which form it is.
        fn put_form_id(self: Pin<&mut EventSuggestions>, id: QString);

        /// Looks for people for what is typed in a row: `people` or `optional`.
        #[qinvokable]
        fn search(self: Pin<&mut EventSuggestions>, field: &QString, text: &QString);

        /// Shows nobody.
        #[qinvokable]
        fn clear(self: Pin<&mut EventSuggestions>);

        /// Invites the person of a row, where it was asked for.
        #[qinvokable]
        fn accept(self: Pin<&mut EventSuggestions>, row: i32);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut EventSuggestions>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut EventSuggestions>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut EventSuggestions>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut EventSuggestions>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut EventSuggestions>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(
            self: &EventSuggestions,
            row: i32,
            column: i32,
            parent: &QModelIndex,
        ) -> QModelIndex;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &EventSuggestions, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &EventSuggestions) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &EventSuggestions, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for EventSuggestions {}
    impl cxx_qt::Initialize for EventSuggestions {}
}

const ROLES: [&str; 5] = ["name", "address", "initials", "nameMarks", "addressMarks"];

/// The Rust side of `EventSuggestions`.
#[derive(Default)]
pub struct EventSuggestionsRust {
    form_id: QString,
    of: Option<FormId>,
    rows: Vec<Suggestion>,
}

impl cxx_qt::Initialize for qobject::EventSuggestions {
    fn initialize(self: Pin<&mut Self>) {
        hub::attach_event_suggestions(self.qt_thread());
    }
}

impl qobject::EventSuggestions {
    fn put_form_id(mut self: Pin<&mut Self>, id: QString) {
        if self.form_id != id {
            self.as_mut().rust_mut().of = form_of(&id);
            self.as_mut().rust_mut().form_id = id;
            self.as_mut().form_id_changed();
            self.refresh();
        }
    }

    /// Shows the people the desk has now.
    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        let next = self
            .of
            .map_or_else(Vec::new, |form| desk::with(|desk| desk.people_found(form)));
        let steps = steps(&self.rows, &next, |row| row.person.key());
        replay!(self, steps);
    }

    fn search(self: Pin<&mut Self>, name: &QString, typed: &QString) {
        if let (Some(form), Some(row)) = (self.of, row_of(&name.to_string())) {
            let typed = typed.to_string();
            run(|desk| desk.find_people(form, row, &typed));
            self.refresh();
        }
    }

    fn clear(self: Pin<&mut Self>) {
        // Said at every step of the keys; mostly there is nothing to take away.
        if let Some(id) = self.of {
            desk::with(|desk: &mut EventDesk| desk.no_people(id));
            self.refresh();
        }
    }

    fn accept(self: Pin<&mut Self>, row: i32) {
        if let (Some(id), Ok(row)) = (self.of, usize::try_from(row)) {
            run(|desk| desk.invite(id, row));
            self.refresh();
        }
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let row = usize::try_from(index.row()).ok();
        let Some(row) = row.and_then(|row| self.rows.get(row)) else {
            return QVariant::default();
        };
        let (name, address) = (row.person.label(), row.person.address().as_str());
        let marks = |of: &str, marks: &[(usize, usize)]| text(&utf16_marks(of, &in_order(marks)));
        match role - FIRST_ROLE {
            0 => text(name),
            1 => text(address),
            2 => text(&letters(&mailbox(&row.person))),
            3 if name == address => text(""),
            3 => marks(name, &row.name_marks),
            4 => marks(address, &row.address_marks),
            _ => QVariant::default(),
        }
    }

    fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        role_names(&ROLES)
    }

    fn row_count(&self, parent: &QModelIndex) -> i32 {
        if parent.is_valid() {
            0
        } else {
            qt_index(self.rows.len())
        }
    }
}
