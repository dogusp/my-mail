//! `DraftFiles`: the QML list model of the files of a draft (ARCHITECTURE §9.7).

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant};
use my_mail_core::writing::ComposeId;

use super::compose::{draft_of, run};
use super::hub;
use super::row_steps::{FIRST_ROLE, qt_index, replay, role_names, steps};
use super::values::text;
use super::writing_desk as desk;
use super::writing_text::{Card, card, spoken_files};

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
        #[qproperty(QString, draft_id, READ, WRITE = put_draft_id, NOTIFY)]
        #[qproperty(i32, count, READ, NOTIFY)]
        #[qproperty(QString, problems, READ, NOTIFY)]
        type DraftFiles = super::DraftFilesRust;

        /// Which draft it is.
        fn put_draft_id(self: Pin<&mut DraftFiles>, id: QString);

        /// Something to say to screen readers: a file came, or one failed. What was wrong when the draft was
        /// opened is in `problems`: nobody listens yet then.
        #[qsignal]
        fn announcement(self: Pin<&mut DraftFiles>, text: QString);

        /// Takes a file out; one that is uploading stops.
        #[qinvokable]
        fn remove_row(self: Pin<&mut DraftFiles>, row: i32);

        /// Uploads a file that failed once more.
        #[qinvokable]
        fn try_again(self: Pin<&mut DraftFiles>, row: i32);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut DraftFiles>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut DraftFiles>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut DraftFiles>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut DraftFiles>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut DraftFiles>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &DraftFiles, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &DraftFiles, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &DraftFiles) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &DraftFiles, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for DraftFiles {}
    impl cxx_qt::Initialize for DraftFiles {}
}

const ROLES: [&str; 5] = ["name", "note", "shortNote", "status", "progress"];

/// The Rust side of `DraftFiles`.
#[derive(Default)]
pub struct DraftFilesRust {
    draft_id: QString,
    count: i32,
    problems: QString,
    of: Option<ComposeId>,
    rows: Vec<(i64, Card)>,
}

impl cxx_qt::Initialize for qobject::DraftFiles {
    fn initialize(self: Pin<&mut Self>) {
        hub::attach_draft_files(self.qt_thread());
    }
}

impl qobject::DraftFiles {
    fn put_draft_id(mut self: Pin<&mut Self>, id: QString) {
        if self.draft_id != id {
            self.as_mut().rust_mut().of = draft_of(&id);
            self.as_mut().rust_mut().draft_id = id;
            self.as_mut().draft_id_changed();
            self.show(true);
        }
    }

    /// Shows the files the desk has now; those of a closed draft stay as they are.
    pub(crate) fn refresh(self: Pin<&mut Self>) {
        self.show(false);
    }

    fn show(mut self: Pin<&mut Self>, opens: bool) {
        let next = self.of.and_then(|id| {
            desk::with(|desk| {
                let files = desk.files(id)?.iter();
                Some(files.map(|file| (file.id, card(file))).collect::<Vec<_>>())
            })
        });
        if let Some(next) = next {
            let steps = steps(&self.rows, &next, |(id, _)| *id);
            if !steps.is_empty() {
                let states: Vec<_> = next.iter().map(|(_, card)| card.status).collect();
                tracing::debug!(?states, "draft files shown");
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
