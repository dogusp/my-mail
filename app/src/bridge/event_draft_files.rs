//! `EventDraftFiles`: the QML list model of the files of an event that is written (ARCHITECTURE §9.14). They are the cards of the
//! writing window.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant};

use super::event_desk::{self as desk, FormId};
use super::event_forms::{form_of, run};
use super::hub;
use super::row_steps::{FIRST_ROLE, qt_index, replay, role_names, steps};
use super::values::text;
use super::writing_text::{Card, spoken_files};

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
        #[qproperty(i32, count, READ, NOTIFY)]
        #[qproperty(QString, problems, READ, NOTIFY)]
        type EventDraftFiles = super::EventDraftFilesRust;

        /// Which form it is.
        fn put_form_id(self: Pin<&mut EventDraftFiles>, id: QString);

        /// Something to say to screen readers: a file came, or one failed. What was wrong when the form was
        /// opened is in `problems`: nobody listens yet then.
        #[qsignal]
        fn announcement(self: Pin<&mut EventDraftFiles>, text: QString);

        /// Takes a file out; one that is being copied stops.
        #[qinvokable]
        fn remove_row(self: Pin<&mut EventDraftFiles>, row: i32);

        /// Copies a file that failed once more.
        #[qinvokable]
        fn try_again(self: Pin<&mut EventDraftFiles>, row: i32);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut EventDraftFiles>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut EventDraftFiles>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut EventDraftFiles>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut EventDraftFiles>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut EventDraftFiles>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(
            self: &EventDraftFiles,
            row: i32,
            column: i32,
            parent: &QModelIndex,
        ) -> QModelIndex;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &EventDraftFiles, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &EventDraftFiles) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &EventDraftFiles, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for EventDraftFiles {}
    impl cxx_qt::Initialize for EventDraftFiles {}
}

const ROLES: [&str; 5] = ["name", "note", "shortNote", "status", "progress"];

/// The Rust side of `EventDraftFiles`.
#[derive(Default)]
pub struct EventDraftFilesRust {
    form_id: QString,
    count: i32,
    problems: QString,
    of: Option<FormId>,
    rows: Vec<(i64, Card)>,
}

impl cxx_qt::Initialize for qobject::EventDraftFiles {
    fn initialize(self: Pin<&mut Self>) {
        hub::attach_event_draft_files(self.qt_thread());
    }
}

impl qobject::EventDraftFiles {
    fn put_form_id(mut self: Pin<&mut Self>, id: QString) {
        if self.form_id != id {
            self.as_mut().rust_mut().of = form_of(&id);
            self.as_mut().rust_mut().form_id = id;
            self.as_mut().form_id_changed();
            self.show(true);
        }
    }

    /// Shows the files the desk has now; those of a closed form stay as they are.
    pub(crate) fn refresh(self: Pin<&mut Self>) {
        self.show(false);
    }

    fn show(mut self: Pin<&mut Self>, opens: bool) {
        let next = self.of.and_then(|id| desk::with(|desk| desk.files(id)));
        if let Some(next) = next {
            let steps = steps(&self.rows, &next, |(id, _)| *id);
            if !steps.is_empty() {
                let states: Vec<_> = next.iter().map(|(_, card)| card.status).collect();
                tracing::debug!(?states, "files of a form shown");
            }
            let words = spoken_files(&self.rows, &next);
            replay!(self, steps);
            let count = qt_index(self.rows.len());
            if self.count != count {
                self.as_mut().rust_mut().count = count;
                self.as_mut().count_changed();
            }
            if opens {
                let wrong = |(_, card): &&(i64, Card)| matches!(card.status, "failed" | "refused");
                let wrong: Vec<_> = self.rows.iter().filter(wrong).cloned().collect();
                self.as_mut().rust_mut().problems = QString::from(&spoken_files(&[], &wrong));
                self.as_mut().problems_changed();
            } else if !words.is_empty() {
                self.as_mut().announcement(QString::from(&words));
            }
        }
    }

    fn remove_row(self: Pin<&mut Self>, row: i32) {
        if let (Some(id), Ok(row)) = (self.of, usize::try_from(row)) {
            run(|desk| desk.remove_file(id, row));
        }
    }

    fn try_again(self: Pin<&mut Self>, row: i32) {
        if let (Some(id), Ok(row)) = (self.of, usize::try_from(row)) {
            run(|desk| desk.try_file_again(id, row));
        }
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let row = usize::try_from(index.row()).ok();
        let Some((_, card)) = row.and_then(|row| self.rows.get(row)) else {
            return QVariant::default();
        };
        match role - FIRST_ROLE {
            0 => text(&card.name),
            1 => text(&card.note),
            2 => text(&card.short_note),
            3 => text(card.status),
            4 => QVariant::from(&card.progress),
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
