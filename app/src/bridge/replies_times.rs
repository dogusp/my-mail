//! `RepliesTimes`: the times of a day for the automatic replies, a part of `Replies` (ARCHITECTURE §9.13).
//! What it lists and reads is worked out in `replies_view.rs`.

use core::pin::Pin;

use cxx_qt::CxxQtType;
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::Timestamp;

use super::hub;
use super::replies::end_of;
use super::replies_view::{End, TimesFace, TimesView};
use super::values::{list_model, show_face, text};
use super::when::Calendar;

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
        #[qml_uncreatable]
        #[qproperty(QString, value, READ, NOTIFY)]
        #[qproperty(QString, problem, READ, NOTIFY)]
        #[qproperty(i32, marked_row, READ, NOTIFY)]
        #[qproperty(QString, marked_text, READ, NOTIFY)]
        type RepliesTimes = super::RepliesTimesRust;

        /// Starts with the time of an end: `from` or `until`.
        #[qinvokable]
        fn open(self: Pin<&mut RepliesTimes>, end: &QString);

        /// Reads what is typed.
        #[qinvokable]
        #[cxx_name = "type"]
        fn typed(self: Pin<&mut RepliesTimes>, text: &QString);

        /// Moves the mark over the rows; the field follows.
        #[qinvokable]
        fn move_mark(self: Pin<&mut RepliesTimes>, step: i32);

        /// Takes the time of a row.
        #[qinvokable]
        fn choose(self: Pin<&mut RepliesTimes>, row: i32);

        /// Takes the time in the field, when it is one.
        #[qinvokable]
        fn take(self: Pin<&mut RepliesTimes>);

        /// It is chosen: the picker closes.
        #[qsignal]
        fn finished(self: Pin<&mut RepliesTimes>);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut RepliesTimes>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut RepliesTimes>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut RepliesTimes>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut RepliesTimes>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut RepliesTimes>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &RepliesTimes, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &RepliesTimes, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &RepliesTimes) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &RepliesTimes, parent: &QModelIndex) -> i32;
    }

    #[namespace = "rust::cxxqtlib1"]
    unsafe extern "C++" {
        include!("cxx-qt-lib/common.h");

        #[cxx_name = "make_unique"]
        fn new_replies_times() -> UniquePtr<RepliesTimes>;
    }
}

const ROLES: [&str; 1] = ["time"];

/// The Rust side of `RepliesTimes`.
#[derive(Default)]
pub struct RepliesTimesRust {
    value: QString,
    problem: QString,
    marked_row: i32,
    marked_text: QString,
    rows: Vec<String>,
    face: TimesFace,
    view: TimesView,
}

fn cell(row: &str, _role: &str) -> QVariant {
    text(row)
}

list_model!(qobject::RepliesTimes, String, ROLES, cell);

impl qobject::RepliesTimes {
    fn change(mut self: Pin<&mut Self>, call: impl FnOnce(&mut TimesView)) {
        call(&mut self.as_mut().rust_mut().view);
        let next = self.view.face(&Calendar::system(Timestamp::now()));
        show_face!(self, next, {
            value => value_changed,
            problem => problem_changed,
            marked_row => marked_row_changed,
            marked_text => marked_text_changed,
        });
    }

    fn done(self: Pin<&mut Self>, chosen: Option<(End, (u8, u8))>) {
        if let Some((end, time)) = chosen {
            hub::replies(move |replies| replies.change(|view| view.set_time(end, time)));
            self.finished();
        }
    }

    fn open(mut self: Pin<&mut Self>, end: &QString) {
        let Some(end) = End::of(&end.to_string()) else {
            return;
        };
        let rows = TimesView::rows(&Calendar::system(Timestamp::now()));
        self.as_mut().show_rows(rows);
        let time = end_of(end).map_or((8, 0), |(_, time)| time);
        self.change(|view| view.open(end, time));
    }

    fn typed(self: Pin<&mut Self>, text: &QString) {
        self.change(|view| view.typed(&text.to_string()));
    }

    fn move_mark(self: Pin<&mut Self>, step: i32) {
        self.change(|view| view.move_mark(step));
    }

    fn choose(self: Pin<&mut Self>, row: i32) {
        let chosen = self.view.choose(row);
        self.done(chosen);
    }

    fn take(self: Pin<&mut Self>) {
        let chosen = self.view.take();
        self.done(chosen);
    }
}
