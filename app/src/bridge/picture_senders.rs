//! `PictureSenders`: the QML singleton list model of the senders whose pictures are always shown
//! (ARCHITECTURE §9.13). What it lists is worked out in `picture_senders_view.rs`; the core tells them
//! once Settings → Mail was opened (`Preferences.open`).

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::{AllowedSender, Event, ReadingEvent, Timestamp};

use super::hub;
use super::picture_senders_view::{Face, Row, SendersView};
use super::sign_in::send;
use super::values::{ToQt, list_model, show_face, text};
use super::when::Calendar;
use crate::context;
use crate::dispatch::Delivery;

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
        #[qproperty(QString, state, READ, NOTIFY)]
        #[qproperty(QString, empty_text, READ, NOTIFY)]
        #[qproperty(bool, can_search, READ, NOTIFY)]
        type PictureSenders = super::PictureSendersRust;

        /// Shows those whose name or address has this in it.
        #[qinvokable]
        fn search(self: Pin<&mut PictureSenders>, text: &QString);

        /// Blocks the pictures of the one in this row again; the toast has Undo.
        #[qinvokable]
        fn remove_row(self: Pin<&mut PictureSenders>, row: i32);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut PictureSenders>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut PictureSenders>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut PictureSenders>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut PictureSenders>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut PictureSenders>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &PictureSenders, row: i32, column: i32, parent: &QModelIndex)
        -> QModelIndex;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &PictureSenders, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &PictureSenders) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &PictureSenders, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for PictureSenders {}
    impl cxx_qt::Initialize for PictureSenders {}
}

const ROLES: [&str; 4] = ["name", "initials", "address", "whenText"];

/// The Rust side of `PictureSenders`.
pub struct PictureSendersRust {
    state: QString,
    empty_text: QString,
    can_search: bool,
    rows: Vec<Row>,
    face: Face,
    view: SendersView,
}

impl Default for PictureSendersRust {
    fn default() -> Self {
        let view = SendersView::default();
        let face = view.face();
        Self {
            state: face.state.to_qt(),
            empty_text: face.empty_text.to_qt(),
            can_search: face.can_search,
            rows: Vec::new(),
            face,
            view,
        }
    }
}

fn cell(row: &Row, role: &str) -> QVariant {
    text(match role {
        "name" => &row.name,
        "initials" => &row.initials,
        "address" => &row.address,
        _ => &row.when_text,
    })
}

list_model!(qobject::PictureSenders, Row, ROLES, cell);

impl cxx_qt::Initialize for qobject::PictureSenders {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        let Some(context) = context::get() else {
            tracing::error!(
                "PictureSenders created without an application context; it stays empty"
            );
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            let Event::Reading(ReadingEvent::AllowedSenders(senders)) = event else {
                return Delivery::Delivered;
            };
            let senders = senders.clone();
            match thread.queue(move |model| model.told(&senders)) {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
    }
}

impl qobject::PictureSenders {
    fn told(mut self: Pin<&mut Self>, senders: &[AllowedSender]) {
        self.as_mut().rust_mut().view.told(senders);
        self.show();
    }

    fn show(mut self: Pin<&mut Self>) {
        let rows = self.view.rows(&Calendar::system(Timestamp::now()));
        self.as_mut().show_rows(rows);
        let next = self.view.face();
        show_face!(self, next, {
            state => state_changed,
            empty_text => empty_text_changed,
            can_search => can_search_changed,
        });
    }

    fn search(mut self: Pin<&mut Self>, text: &QString) {
        self.as_mut().rust_mut().view.search(&text.to_string());
        self.show();
    }

    fn remove_row(mut self: Pin<&mut Self>, row: i32) {
        let removed = self.as_mut().rust_mut().view.remove(row);
        if let Some((command, notice)) = removed {
            send(command);
            hub::tell(notice);
            self.show();
        }
    }
}
