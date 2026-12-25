//! `Recipients`: the QML list model of one field of a draft: To, Cc or Bcc (ARCHITECTURE §9.7).

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant};
use my_mail_core::writing::{ComposeId, Field, RecipientEntry};

use super::compose::{draft_of, run};
use super::draft_protection_view::Mark;
use super::hub;
use super::reading_text::clean;
use super::row_steps::{FIRST_ROLE, qt_index, replay, role_names, steps};
use super::values::text;
use super::writing_desk::{self as desk, Desk};
use super::writing_text::{entry_text, field, spoken_entry};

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
        #[qproperty(QString, field, READ, WRITE = put_field, NOTIFY)]
        #[qproperty(i32, count, READ, NOTIFY)]
        type Recipients = super::RecipientsRust;

        /// Which draft it is.
        fn put_draft_id(self: Pin<&mut Recipients>, id: QString);

        /// Which field: `to`, `cc` or `bcc`.
        fn put_field(self: Pin<&mut Recipients>, field: QString);

        /// Takes the whole entries out of what is typed or pasted, and gives back the rest.
        #[qinvokable]
        fn typed(self: Pin<&mut Recipients>, text: &QString) -> QString;

        /// Takes all of what is typed.
        #[qinvokable]
        fn commit(self: Pin<&mut Recipients>, text: &QString);

        /// Removes a recipient.
        #[qinvokable]
        fn remove_row(self: Pin<&mut Recipients>, row: i32);

        /// Removes a recipient and gives it as text, to be edited.
        #[qinvokable]
        fn take_back(self: Pin<&mut Recipients>, row: i32) -> QString;
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut Recipients>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut Recipients>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut Recipients>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut Recipients>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut Recipients>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &Recipients, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &Recipients, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &Recipients) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &Recipients, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for Recipients {}
    impl cxx_qt::Initialize for Recipients {}
}

const ROLES: [&str; 5] = ["name", "address", "invalid", "spokenName", "readable"];

/// The Rust side of `Recipients`.
#[derive(Default)]
pub struct RecipientsRust {
    draft_id: QString,
    field: QString,
    count: i32,
    of: Option<(ComposeId, Field)>,
    rows: Vec<(RecipientEntry, Mark)>,
}

impl cxx_qt::Initialize for qobject::Recipients {
    fn initialize(self: Pin<&mut Self>) {
        hub::attach_recipients(self.qt_thread());
    }
}

impl qobject::Recipients {
    fn put_draft_id(mut self: Pin<&mut Self>, id: QString) {
        if self.draft_id != id {
            self.as_mut().rust_mut().draft_id = id;
            self.as_mut().draft_id_changed();
            self.find();
        }
    }

    fn put_field(mut self: Pin<&mut Self>, field: QString) {
        if self.field != field {
            self.as_mut().rust_mut().field = field;
            self.as_mut().field_changed();
            self.find();
        }
    }

    fn find(mut self: Pin<&mut Self>) {
        let of = draft_of(&self.draft_id).zip(field(&self.field.to_string()));
        self.as_mut().rust_mut().of = of;
        self.refresh();
    }

    /// Shows the people the desk has now; those of a closed draft stay as they are.
    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        let next = self
            .of
            .and_then(|(id, field)| desk::with(|desk| desk.entries(id, field)));
        if let Some(next) = next {
            let steps = steps(&self.rows, &next, |(entry, _)| entry_text(entry));
            replay!(self, steps);
            let count = qt_index(self.rows.len());
            if self.count != count {
                self.as_mut().rust_mut().count = count;
                self.as_mut().count_changed();
            }
        }
    }

    /// Lets the desk do something with the field, and shows it here at once: the keys go on from it.
    fn change<R: Default>(
        self: Pin<&mut Self>,
        call: impl FnOnce(&mut Desk, ComposeId, Field) -> R,
    ) -> R {
        let Some((id, field)) = self.of else {
            return R::default();
        };
        let result = run(|desk| call(desk, id, field));
        self.refresh();
        result
    }

    fn typed(self: Pin<&mut Self>, text: &QString) -> QString {
        let text = text.to_string();
        QString::from(&self.change(|desk, id, field| desk.typed(id, field, &text)))
    }

    fn commit(self: Pin<&mut Self>, text: &QString) {
        let text = text.to_string();
        self.change(|desk, id, field| desk.add(id, field, &text));
    }

    fn remove_row(self: Pin<&mut Self>, row: i32) {
        self.take_back(row);
    }

    fn take_back(self: Pin<&mut Self>, row: i32) -> QString {
        let Ok(row) = usize::try_from(row) else {
            return QString::default();
        };
        QString::from(&self.change(|desk, id, field| desk.remove(id, field, row)))
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let row = usize::try_from(index.row()).ok();
        let Some((entry, mark)) = row.and_then(|row| self.rows.get(row)) else {
            return QVariant::default();
        };
        let person = entry.recipient();
        match role - FIRST_ROLE {
            0 => text(&clean(entry.label())),
            1 => text(&person.map_or_else(String::new, |person| clean(person.address().as_str()))),
            2 => QVariant::from(&person.is_none()),
            3 => text(&format!("{}{}", spoken_entry(entry), mark.spoken())),
            4 => text(mark.icon()),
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
