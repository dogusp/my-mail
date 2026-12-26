//! `ChipPeople`: the QML list model of the panel under the chip of a group while a mail is written (DESIGN §3.38, ARCHITECTURE §9.7): who
//! gets the mail, or who is left out. It has the members of `GroupPeople`, so the same panel shows both. What it shows is worked out in
//! `chip_people_view.rs`, which the desk of the mails holds.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::writing::ComposeId;

use super::chip_people_view::{ChipPeopleView, Face};
use super::compose::{draft_of, run};
use super::group_people_view::Line;
use super::hub;
use super::values::{list_model, show_face, text};
use super::writing_desk as desk;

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
        #[qproperty(QString, title, READ, NOTIFY)]
        #[qproperty(bool, can_search, READ, CONSTANT)]
        #[qproperty(bool, boxes, READ, NOTIFY)]
        #[qproperty(i32, marked_row, READ, NOTIFY)]
        #[qproperty(QString, marked_text, READ, NOTIFY)]
        #[qproperty(QString, empty_text, READ, CONSTANT)]
        #[qproperty(QString, act_text, READ, NOTIFY)]
        #[qproperty(QString, back_text, READ, NOTIFY)]
        type ChipPeople = super::ChipPeopleRust;

        /// Which draft it is.
        fn put_draft_id(self: Pin<&mut ChipPeople>, id: QString);

        /// They are few enough to be seen: nothing is looked for.
        #[qinvokable]
        fn search(self: Pin<&mut ChipPeople>, text: &QString);

        /// Moves the mark.
        #[qinvokable]
        fn move_mark(self: Pin<&mut ChipPeople>, step: i32);

        /// Sets the box of a row, or takes it away.
        #[qinvokable]
        fn toggle(self: Pin<&mut ChipPeople>, row: i32);

        /// Leaves out those without a tick.
        #[qinvokable]
        fn act(self: Pin<&mut ChipPeople>);

        /// It is not shown any more.
        #[qinvokable]
        fn close(self: Pin<&mut ChipPeople>);

        /// They are left out.
        #[qsignal]
        fn finished(self: Pin<&mut ChipPeople>);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut ChipPeople>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut ChipPeople>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut ChipPeople>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut ChipPeople>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut ChipPeople>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &ChipPeople, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
        #[qinvokable]
        #[cxx_override]
        fn data(self: &ChipPeople, index: &QModelIndex, role: i32) -> QVariant;
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &ChipPeople) -> QHash_i32_QByteArray;
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &ChipPeople, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for ChipPeople {}
    impl cxx_qt::Initialize for ChipPeople {}
}

const ROLES: [&str; 7] = [
    "name",
    "secondLine",
    "initials",
    "box",
    "marks",
    "secondMarks",
    "spokenName",
];

/// The Rust side of `ChipPeople`.
#[derive(Default)]
pub struct ChipPeopleRust {
    draft_id: QString,
    title: QString,
    can_search: bool,
    boxes: bool,
    marked_row: i32,
    marked_text: QString,
    empty_text: QString,
    act_text: QString,
    back_text: QString,
    of: Option<ComposeId>,
    rows: Vec<Line>,
    face: Face,
}

impl cxx_qt::Initialize for qobject::ChipPeople {
    fn initialize(self: Pin<&mut Self>) {
        hub::attach_chip_people(self.qt_thread());
    }
}

list_model!(qobject::ChipPeople, Line, ROLES, cell);

/// What a row says of a role.
fn cell(row: &Line, role: &str) -> QVariant {
    match role {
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

impl qobject::ChipPeople {
    fn put_draft_id(mut self: Pin<&mut Self>, id: QString) {
        if self.draft_id != id {
            self.as_mut().rust_mut().of = draft_of(&id);
            self.as_mut().rust_mut().draft_id = id;
            self.as_mut().draft_id_changed();
            self.refresh();
        }
    }

    /// Shows the panel the desk has now. Once it is closed the last one stays: it is still seen while it fades.
    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        let shown = self.of.and_then(|id| {
            desk::with(|desk| {
                let view = desk.chip_people(id)?;
                Some((view.lines(), view.face()))
            })
        });
        let Some((lines, face)) = shown else {
            return;
        };
        self.as_mut().show_rows(lines);
        show_face!(self, face, {
            title => title_changed,
            boxes => boxes_changed,
            marked_row => marked_row_changed,
            marked_text => marked_text_changed,
            act_text => act_text_changed,
            back_text => back_text_changed,
        });
    }

    fn change(self: Pin<&mut Self>, call: impl FnOnce(&mut ChipPeopleView)) {
        if let Some(id) = self.of {
            desk::with(|desk| desk.change_chip_people(id, call));
            self.refresh();
        }
    }

    #[allow(clippy::unused_self, reason = "the panel asks every list the same")]
    fn search(self: Pin<&mut Self>, _text: &QString) {}

    fn move_mark(self: Pin<&mut Self>, step: i32) {
        self.change(|view| view.move_mark(step));
    }

    fn toggle(self: Pin<&mut Self>, row: i32) {
        self.change(|view| view.toggle(row));
    }

    fn act(self: Pin<&mut Self>) {
        if let Some(id) = self.of
            && run(|desk| desk.leave_out(id))
        {
            self.finished();
        }
    }

    fn close(self: Pin<&mut Self>) {
        if let Some(id) = self.of {
            desk::with(|desk| desk.close_chip_people(id));
        }
    }
}
