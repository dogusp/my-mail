//! `CalendarDay`: the QML singleton list model of everything one day has, for "+2" and "+3 more" (DESIGN §3.27). What it says is
//! worked out in `calendar_day_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use my_mail_core::calendar::{CalendarCommand, CalendarEvent, Wall};
use my_mail_core::{Command, Day, Event, Timestamp};

use super::calendar::qobject::CalendarView;
use super::calendar::{ROLES, cell, qt_index};
use super::calendar_day_view::DayLogic;
use super::calendar_rows::Piece;
use super::hub;
use super::sign_in::send;
use super::values::list_model;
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
        #[qml_singleton]
        #[qproperty(QString, title, READ, NOTIFY)]
        #[qproperty(i32, current_row, READ, NOTIFY)]
        type CalendarDay = super::CalendarDayRust;

        /// So many events on or back; it stops at the ends.
        #[qinvokable]
        #[cxx_name = "move"]
        fn move_keys(self: Pin<&mut CalendarDay>, step: i32);

        /// Chooses an event.
        #[qinvokable]
        fn open(self: Pin<&mut CalendarDay>, row: i32);

        /// Shows the day alone.
        #[qinvokable]
        fn open_day(self: Pin<&mut CalendarDay>);

        /// The list left the screen.
        #[qinvokable]
        fn close(self: Pin<&mut CalendarDay>);

        /// The list closes.
        #[qsignal]
        fn finished(self: Pin<&mut CalendarDay>);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut CalendarDay>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut CalendarDay>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut CalendarDay>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut CalendarDay>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut CalendarDay>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &CalendarDay, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &CalendarDay, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &CalendarDay) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &CalendarDay, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for CalendarDay {}
    impl cxx_qt::Initialize for CalendarDay {}
}

/// The Rust side of `CalendarDay`.
pub struct CalendarDayRust {
    title: QString,
    current_row: i32,
    rows: Vec<Piece>,
    logic: DayLogic,
}

impl Default for CalendarDayRust {
    fn default() -> Self {
        Self {
            title: QString::default(),
            current_row: -1,
            rows: Vec::new(),
            logic: DayLogic::default(),
        }
    }
}

list_model!(qobject::CalendarDay, Piece, ROLES, cell);

impl cxx_qt::Initialize for qobject::CalendarDay {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_calendar_day(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!("CalendarDay created without an application context; it stays empty");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !matches!(
                event,
                Event::Accounts(_)
                    | Event::Calendar(CalendarEvent::DayList(_) | CalendarEvent::Calendars(_))
            ) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            match thread.queue(move |day| {
                day.with(|logic| {
                    logic.apply(&event, &Calendar::system(Timestamp::now()), &Wall::system());
                });
            }) {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        send(Command::QueryAccounts);
    }
}

impl qobject::CalendarDay {
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut DayLogic)) {
        call(&mut self.as_mut().rust_mut().logic);
        let calendar = Calendar::system(Timestamp::now());
        let new = self.logic.rows().to_vec();
        let current = new
            .iter()
            .position(|piece| piece.current)
            .map_or(-1, qt_index);
        if self.rows != new {
            self.as_mut().show_rows(new);
        }
        let title = QString::from(&self.logic.title(&calendar));
        if self.title != title {
            self.as_mut().rust_mut().title = title;
            self.as_mut().title_changed();
        }
        if self.current_row != current {
            self.as_mut().rust_mut().current_row = current;
            self.as_mut().current_row_changed();
        }
    }

    /// The list of this day was asked for: until it comes there is nothing of another one.
    pub(crate) fn expect(self: Pin<&mut Self>, day: Day) {
        self.with(|logic| logic.expect(day));
    }

    fn move_keys(self: Pin<&mut Self>, step: i32) {
        self.with(|logic| logic.go(step));
    }

    fn open(mut self: Pin<&mut Self>, row: i32) {
        let row = usize::try_from(row).ok();
        let chosen = row.and_then(|row| self.logic.event_at(row));
        if let Some(pointed) = chosen {
            send(Command::Calendar(CalendarCommand::Point(pointed)));
            self.as_mut().finished();
        }
    }

    fn open_day(mut self: Pin<&mut Self>) {
        if let Some(day) = self.logic.day() {
            hub::calendar_view(move |view| view.show_day(day));
            self.as_mut().finished();
        }
    }

    fn close(self: Pin<&mut Self>) {
        CalendarView::list_closed();
        self.with(DayLogic::close);
    }
}
