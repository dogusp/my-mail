//! `EventWindows`: the QML singleton list model of the events that are open in windows of their own (ARCHITECTURE §9.14). Which there are is
//! worked out in `event_windows_view.rs`; what each shows is its `EventDetails`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant};
use my_mail_core::calendar::{CalendarCommand, CalendarEvent, Key};
use my_mail_core::{Command, Event};

use super::event_windows_view::{self as desk, Effect, EventWindowsDesk, name, window_of};
use super::hub;
use super::row_steps::{FIRST_ROLE, qt_index, replay, role_names, steps};
use super::sign_in::send;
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
        type EventWindows = super::EventWindowsRust;

        /// Its window closes.
        #[qinvokable]
        fn close(self: Pin<&mut EventWindows>, window_id: &QString);

        /// The event has this window already: it comes to the front.
        #[qsignal]
        fn raise_requested(self: Pin<&mut EventWindows>, window_id: QString);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut EventWindows>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut EventWindows>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut EventWindows>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut EventWindows>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut EventWindows>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &EventWindows, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &EventWindows, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &EventWindows) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &EventWindows, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for EventWindows {}
    impl cxx_qt::Initialize for EventWindows {}
}

const ROLES: [&str; 1] = ["windowId"];

/// The Rust side of `EventWindows`.
#[derive(Default)]
pub struct EventWindowsRust {
    rows: Vec<u64>,
}

/// Opens the event in a window of its own, or brings the one it has to the front.
pub(crate) fn open(key: Key) {
    run(|desk| desk.open(key));
}

/// Lets the desk do something, then shows what came of it: the rows first, so that a window is there before it is called.
fn run(call: impl FnOnce(&mut EventWindowsDesk)) {
    let effects = desk::with(|desk| {
        call(desk);
        desk.take_effects()
    });
    hub::event_windows(qobject::EventWindows::refresh);
    for effect in effects {
        match effect {
            Effect::Send(command) => send(Command::Calendar(command)),
            Effect::Raise(look) => {
                hub::event_windows(move |windows| {
                    windows.raise_requested(QString::from(&name(look)));
                });
            }
        }
    }
}

impl cxx_qt::Initialize for qobject::EventWindows {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_event_windows(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!("EventWindows created without an application context; it stays empty");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            let Event::Calendar(event @ CalendarEvent::Changes(_)) = event else {
                return Delivery::Delivered;
            };
            let event = event.clone();
            let told = thread.queue(move |_| desk::with(|desk| desk.apply(&event)));
            match told {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        // What waits may have been said before this was there.
        send(Command::Calendar(CalendarCommand::TellAfter));
    }
}

impl qobject::EventWindows {
    /// Shows the windows the desk has now.
    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        let next = desk::with(|desk| desk.windows());
        let steps = steps(&self.rows, &next, |look| *look);
        if !steps.is_empty() {
            tracing::debug!(windows = next.len(), "events shown in windows of their own");
        }
        replay!(self, steps);
    }

    #[allow(clippy::unused_self, reason = "Qt calls it on the object")]
    fn close(self: Pin<&mut Self>, window_id: &QString) {
        if let Some(look) = window_of(&window_id.to_string()) {
            run(|desk| desk.close(look));
            hub::calendar_question(move |question| {
                question.with(|logic| logic.window_closed(look));
            });
        }
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let row = usize::try_from(index.row()).ok();
        match row.and_then(|row| self.rows.get(row)) {
            Some(look) if role == FIRST_ROLE => QVariant::from(&QString::from(&name(*look))),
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
