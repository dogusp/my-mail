//! `ReadingPart`: a list inside a message of the reading pane, such as its attachments: the value of
//! a role of `Reading` (ARCHITECTURE §9.5). QML never makes one; `Reading` does, one for each
//! list of each row, and keeps it as long as the row.

use core::pin::Pin;

use cxx_qt::CxxQtType;
use cxx_qt_lib::{
    QByteArray, QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant, QVector,
};

use super::reading_view::{Cell, Cells};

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
        type ReadingPart = super::ReadingPartRust;
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut ReadingPart>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut ReadingPart>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut ReadingPart>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut ReadingPart>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut ReadingPart>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &ReadingPart, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
        /// Deletes the object once nothing of the current call needs it.
        #[inherit]
        #[cxx_name = "deleteLater"]
        fn delete_later(self: Pin<&mut ReadingPart>);
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &ReadingPart, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &ReadingPart) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &ReadingPart, parent: &QModelIndex) -> i32;
    }

    #[namespace = "rust::cxxqtlib1"]
    unsafe extern "C++" {
        include!("cxx-qt-lib/common.h");

        #[cxx_name = "make_unique"]
        fn new_reading_part() -> UniquePtr<ReadingPart>;
    }
}

const FIRST_ROLE: i32 = 256;

/// The Rust side of `ReadingPart`.
#[derive(Default)]
pub struct ReadingPartRust {
    roles: &'static [&'static str],
    rows: Cells,
}

fn qt_index(index: usize) -> i32 {
    i32::try_from(index).unwrap_or(i32::MAX)
}

impl qobject::ReadingPart {
    /// Names the roles; before any row is shown.
    pub(crate) fn set_roles(self: Pin<&mut Self>, roles: &'static [&'static str]) {
        self.rust_mut().roles = roles;
    }

    /// Shows `rows`: those that differ change where they are, and rows come or go at the end.
    pub(crate) fn update(mut self: Pin<&mut Self>, mut rows: Cells) {
        let root = QModelIndex::default();
        let (old, new) = (self.rows.len(), rows.len());
        if new < old {
            // SAFETY: the range is not empty, and exactly those rows go between the two calls.
            unsafe {
                self.as_mut()
                    .begin_remove_rows(&root, qt_index(new), qt_index(old - 1));
                self.as_mut().rust_mut().rows.truncate(new);
                self.as_mut().end_remove_rows();
            }
        }
        let more = rows.split_off(old.min(new));
        for (at, row) in rows.into_iter().enumerate() {
            if self.rows[at] != row {
                self.as_mut().rust_mut().rows[at] = row;
                let index = self.index(qt_index(at), 0, &root);
                self.as_mut()
                    .data_changed(&index, &index, &QVector::default());
            }
        }
        if !more.is_empty() {
            // SAFETY: the range is not empty, and exactly those rows come between the two calls.
            unsafe {
                self.as_mut()
                    .begin_insert_rows(&root, qt_index(old), qt_index(new - 1));
                self.as_mut().rust_mut().rows.extend(more);
                self.end_insert_rows();
            }
        }
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let place = |at: i32| usize::try_from(at).ok();
        let cell = place(index.row())
            .and_then(|row| self.rows.get(row))
            .and_then(|row| row.get(place(role - FIRST_ROLE)?));
        match cell {
            Some(Cell::Text(text)) => QVariant::from(&QString::from(text)),
            Some(Cell::Number(number)) => QVariant::from(number),
            Some(Cell::Real(number)) => QVariant::from(number),
            Some(Cell::Flag(flag)) => QVariant::from(flag),
            None => QVariant::default(),
        }
    }

    fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        let mut roles = QHash::<QHashPair_i32_QByteArray>::default();
        for (role, name) in (FIRST_ROLE..).zip(self.roles) {
            roles.insert(role, QByteArray::from(*name));
        }
        roles
    }

    fn row_count(&self, parent: &QModelIndex) -> i32 {
        if parent.is_valid() {
            0
        } else {
            qt_index(self.rows.len())
        }
    }
}
