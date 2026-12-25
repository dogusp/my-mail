//! `CalendarZones`: the QML singleton that finds the second time zone of the calendar (ARCHITECTURE §9.14, DESIGN §3.27, §3.31). The core finds
//! the zones; how they are listed is worked out in `replies_view.rs`, as for the automatic replies, with "None" before one's own.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::calendar::{CalendarCommand, CalendarEvent};
use my_mail_core::{Command, Event, Zone};

use super::calendar_settings::change;
use super::calendar_settings_view::CalendarSettingsView;
use super::replies_view::{ZoneRow, ZonesFace, ZonesView};
use super::sign_in::send;
use super::values::{list_model, show_face, text};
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
        #[qproperty(QString, empty_text, READ, NOTIFY)]
        #[qproperty(i32, marked_row, READ, NOTIFY)]
        #[qproperty(QString, marked_text, READ, NOTIFY)]
        type CalendarZones = super::CalendarZonesRust;

        /// Starts with this computer's zone and the mailbox's.
        #[qinvokable]
        fn open(self: Pin<&mut CalendarZones>);

        /// Finds the zones that match.
        #[qinvokable]
        fn search(self: Pin<&mut CalendarZones>, text: &QString);

        /// Moves the mark over the rows.
        #[qinvokable]
        fn move_mark(self: Pin<&mut CalendarZones>, step: i32);

        /// Takes the zone of a row.
        #[qinvokable]
        fn choose(self: Pin<&mut CalendarZones>, row: i32);

        /// It is chosen: the picker closes.
        #[qsignal]
        fn finished(self: Pin<&mut CalendarZones>);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut CalendarZones>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut CalendarZones>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut CalendarZones>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut CalendarZones>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut CalendarZones>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &CalendarZones, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &CalendarZones, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &CalendarZones) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &CalendarZones, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for CalendarZones {}
    impl cxx_qt::Initialize for CalendarZones {}
}

const ROLES: [&str; 5] = ["heading", "separated", "city", "marks", "note"];

/// The Rust side of `CalendarZones`.
pub struct CalendarZonesRust {
    empty_text: QString,
    marked_row: i32,
    marked_text: QString,
    rows: Vec<ZoneRow>,
    face: ZonesFace,
    view: ZonesView,
}

impl Default for CalendarZonesRust {
    fn default() -> Self {
        let view = ZonesView::with_none();
        let face = view.face();
        Self {
            empty_text: QString::default(),
            marked_row: face.marked_row,
            marked_text: QString::default(),
            rows: Vec::new(),
            face,
            view,
        }
    }
}

fn cell(row: &ZoneRow, role: &str) -> QVariant {
    match role {
        "heading" => text(row.heading),
        "separated" => QVariant::from(&row.separated),
        "city" => text(&row.city),
        "marks" => text(&row.marks),
        _ => text(&row.note),
    }
}

list_model!(qobject::CalendarZones, ZoneRow, ROLES, cell);

impl cxx_qt::Initialize for qobject::CalendarZones {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        let Some(context) = context::get() else {
            tracing::error!("CalendarZones created without an application context; it stays empty");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            let Event::Calendar(CalendarEvent::Zones(zones)) = event else {
                return Delivery::Delivered;
            };
            let zones = zones.clone();
            match thread.queue(move |model| model.told(&zones)) {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
    }
}

impl qobject::CalendarZones {
    fn told(mut self: Pin<&mut Self>, zones: &[Zone]) {
        self.as_mut().rust_mut().view.told(zones);
        let rows = self.view.rows().to_vec();
        tracing::debug!(rows = rows.len(), "second time zones found");
        self.as_mut().show_rows(rows);
        self.show();
    }

    fn show(mut self: Pin<&mut Self>) {
        let next = self.view.face();
        show_face!(self, next, {
            empty_text => empty_text_changed,
            marked_row => marked_row_changed,
            marked_text => marked_text_changed,
        });
    }

    fn find(mut self: Pin<&mut Self>, text: &str) {
        let text = self.as_mut().rust_mut().view.query(text);
        send(Command::Calendar(CalendarCommand::FindZone { text }));
    }

    fn open(self: Pin<&mut Self>) {
        self.find("");
    }

    fn search(self: Pin<&mut Self>, text: &QString) {
        self.find(&text.to_string());
    }

    fn move_mark(mut self: Pin<&mut Self>, step: i32) {
        self.as_mut().rust_mut().view.move_mark(step);
        self.show();
    }

    fn choose(self: Pin<&mut Self>, row: i32) {
        let Some(zone) = self.view.choose(row).map(str::to_owned) else {
            return;
        };
        change(CalendarSettingsView::zone(&zone));
        self.finished();
    }
}
