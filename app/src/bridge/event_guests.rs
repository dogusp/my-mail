//! `EventGuests`: the QML list model of one row of people of an event's form: those who are needed, or the optional ones (ARCHITECTURE §9.14).

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant};
use my_mail_core::writing::RecipientEntry;

use super::event_desk::{self as desk, EventDesk, FormId, Row};
use super::event_forms::{form_of, run};
use super::hub;
use super::reading_text::clean;
use super::row_steps::{FIRST_ROLE, qt_index, replay, role_names, steps};
use super::values::text;
use super::writing_text::{entry_text, spoken_entry};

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
        #[qproperty(QString, field, READ, WRITE = put_field, NOTIFY)]
        #[qproperty(i32, count, READ, NOTIFY)]
        type EventGuests = super::EventGuestsRust;

        /// Which form it is.
        fn put_form_id(self: Pin<&mut EventGuests>, id: QString);

        /// Which row: `people` or `optional`.
        fn put_field(self: Pin<&mut EventGuests>, field: QString);

        /// Takes the whole entries out of what is typed or pasted, and gives back the rest.
        #[qinvokable]
        fn typed(self: Pin<&mut EventGuests>, text: &QString) -> QString;

        /// Takes all of what is typed.
        #[qinvokable]
        fn commit(self: Pin<&mut EventGuests>, text: &QString);

        /// Takes somebody out.
        #[qinvokable]
        fn remove_row(self: Pin<&mut EventGuests>, row: i32);

        /// Takes somebody out and gives them as text, to be edited.
        #[qinvokable]
        fn take_back(self: Pin<&mut EventGuests>, row: i32) -> QString;
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut EventGuests>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut EventGuests>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut EventGuests>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut EventGuests>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut EventGuests>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &EventGuests, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &EventGuests, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &EventGuests) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &EventGuests, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for EventGuests {}
    impl cxx_qt::Initialize for EventGuests {}
}

const ROLES: [&str; 6] = [
    "name",
    "address",
    "invalid",
    "spokenName",
    "readable",
    "isGroup",
];

/// The Rust side of `EventGuests`.
#[derive(Default)]
pub struct EventGuestsRust {
    form_id: QString,
    field: QString,
    count: i32,
    of: Option<(FormId, Row)>,
    rows: Vec<RecipientEntry>,
}

pub(crate) fn row_of(field: &str) -> Option<Row> {
    match field {
        "people" => Some(Row::People),
        "optional" => Some(Row::Optional),
        _ => None,
    }
}

impl cxx_qt::Initialize for qobject::EventGuests {
    fn initialize(self: Pin<&mut Self>) {
        hub::attach_event_guests(self.qt_thread());
    }
}

impl qobject::EventGuests {
    fn put_form_id(mut self: Pin<&mut Self>, id: QString) {
        if self.form_id != id {
            self.as_mut().rust_mut().form_id = id;
            self.as_mut().form_id_changed();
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
        let of = form_of(&self.form_id).zip(row_of(&self.field.to_string()));
        self.as_mut().rust_mut().of = of;
        self.refresh();
    }

    /// Shows the people the desk has now; those of a closed form stay as they are.
    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        let next = self
            .of
            .and_then(|(form, row)| desk::with(|desk| desk.entries(form, row)));
        if let Some(next) = next {
            let steps = steps(&self.rows, &next, entry_text);
            replay!(self, steps);
            let count = qt_index(self.rows.len());
            if self.count != count {
                self.as_mut().rust_mut().count = count;
                self.as_mut().count_changed();
            }
        }
    }

    /// Lets the desk do something with the row, and shows it here at once: the keys go on from it.
    fn change<R: Default>(
        self: Pin<&mut Self>,
        call: impl FnOnce(&mut EventDesk, FormId, Row) -> R,
    ) -> R {
        let Some((form, row)) = self.of else {
            return R::default();
        };
        let result = run(|desk| call(desk, form, row));
        self.refresh();
        result
    }

    fn typed(self: Pin<&mut Self>, text: &QString) -> QString {
        let text = text.to_string();
        QString::from(&self.change(|desk, form, row| desk.typed(form, row, &text)))
    }

    fn commit(self: Pin<&mut Self>, text: &QString) {
        let text = text.to_string();
        self.change(|desk, form, row| desk.add(form, row, &text));
    }

    fn remove_row(self: Pin<&mut Self>, row: i32) {
        self.take_back(row);
    }

    fn take_back(self: Pin<&mut Self>, row: i32) -> QString {
        let Ok(at) = usize::try_from(row) else {
            return QString::default();
        };
        QString::from(&self.change(|desk, form, row| desk.remove(form, row, at)))
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let row = usize::try_from(index.row()).ok();
        let Some(entry) = row.and_then(|row| self.rows.get(row)) else {
            return QVariant::default();
        };
        let person = entry.recipient();
        match role - FIRST_ROLE {
            0 => text(&clean(entry.label())),
            1 => text(&person.map_or_else(String::new, |person| clean(person.address().as_str()))),
            2 => QVariant::from(&person.is_none()),
            3 => text(&spoken_entry(entry)),
            // Mails about meetings can't be encrypted.
            4 => text(""),
            // A group is invited as its people.
            5 => QVariant::from(&false),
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
