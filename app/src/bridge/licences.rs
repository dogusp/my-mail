//! `Licences`: the QML singleton list model of my-mail's own licence and those of everything it is made
//! with (ARCHITECTURE §9.13). The core has their texts.

use core::pin::Pin;

use cxx_qt::CxxQtType;
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::{Licence, licences};

use super::about_view::licence_name;
use super::values::{FIRST_ROLE, role_names, text};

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
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(i32, current_row, READ, NOTIFY)]
        #[qproperty(QString, text, READ, NOTIFY)]
        type Licences = super::LicencesRust;

        /// Before the page opens: my-mail's own licence, or the first of the others.
        #[qinvokable]
        fn show(self: Pin<&mut Licences>, own: bool);

        /// Shows the text of the one in this row.
        #[qinvokable]
        fn select_row(self: Pin<&mut Licences>, row: i32);
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &Licences, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &Licences) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &Licences, parent: &QModelIndex) -> i32;
    }
}

const ROLES: [&str; 2] = ["name", "licence"];

/// The Rust side of `Licences`.
pub struct LicencesRust {
    current_row: i32,
    text: QString,
}

impl Default for LicencesRust {
    fn default() -> Self {
        Self {
            current_row: 0,
            text: QString::from(at(0).map_or("", |own| own.text)),
        }
    }
}

fn at(row: i32) -> Option<&'static Licence> {
    licences().get(usize::try_from(row).ok()?)
}

impl qobject::Licences {
    fn show(self: Pin<&mut Self>, own: bool) {
        self.select_row(i32::from(!own));
    }

    fn select_row(mut self: Pin<&mut Self>, row: i32) {
        let Some(licence) = at(row).filter(|_| row != self.current_row) else {
            return;
        };
        {
            let mut rust = self.as_mut().rust_mut();
            rust.current_row = row;
            rust.text = QString::from(licence.text);
        }
        self.as_mut().current_row_changed();
        self.text_changed();
    }

    fn data(&self, index: &cxx_qt_lib::QModelIndex, role: i32) -> QVariant {
        match (at(index.row()), role - FIRST_ROLE) {
            (Some(licence), 0) => text(licence.name),
            (Some(licence), 1) => text(&licence_name(licence.licence)),
            _ => QVariant::default(),
        }
    }

    fn role_names(&self) -> cxx_qt_lib::QHash<cxx_qt_lib::QHashPair_i32_QByteArray> {
        role_names(&ROLES)
    }

    fn row_count(&self, parent: &cxx_qt_lib::QModelIndex) -> i32 {
        if parent.is_valid() {
            0
        } else {
            i32::try_from(licences().len()).unwrap_or(i32::MAX)
        }
    }
}
