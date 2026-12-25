//! `SmallMonth`: the QML singleton for the month in the calendar's left pane (ARCHITECTURE §9.14, DESIGN §3.27). What it shows is worked
//! out in `small_month_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QStringList, QVariant};
use my_mail_core::calendar::CalendarEvent;
use my_mail_core::{Event, Timestamp};

use super::hub;
use super::small_month_view::{Cell, Face, MonthLogic};
use super::values::{ToQt, list, object, show_face, text};
use super::when::Calendar;
use crate::context;
use crate::dispatch::Delivery;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qstringlist.h");
        /// Qt's list of strings.
        type QStringList = cxx_qt_lib::QStringList;
        include!("cxx-qt-lib/qvariant.h");
        /// Any value.
        type QVariant = cxx_qt_lib::QVariant;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(QString, title, READ, NOTIFY)]
        #[qproperty(QStringList, weekdays, READ, NOTIFY)]
        #[qproperty(QStringList, weeks, READ, NOTIFY)]
        #[qproperty(QVariant, cells, READ, NOTIFY)]
        #[qproperty(i32, cursor, READ, NOTIFY)]
        type SmallMonth = super::SmallMonthRust;

        /// A month on or back.
        #[qinvokable]
        fn go_month(self: Pin<&mut SmallMonth>, step: i32);

        /// The keys go so many days on or back.
        #[qinvokable]
        fn move_cursor(self: Pin<&mut SmallMonth>, cells: i32);

        /// Shows the day of this cell in the view that is open.
        #[qinvokable]
        fn choose(self: Pin<&mut SmallMonth>, cell: i32);

        /// Where the keys are now, for screen readers.
        #[qsignal]
        fn announcement(self: Pin<&mut SmallMonth>, text: QString);
    }

    impl cxx_qt::Threading for SmallMonth {}
    impl cxx_qt::Initialize for SmallMonth {}
}

/// The Rust side of `SmallMonth`.
#[derive(Default)]
pub struct SmallMonthRust {
    title: QString,
    weekdays: QStringList,
    weeks: QStringList,
    cells: QVariant,
    cursor: i32,
    face: Face,
    logic: MonthLogic,
}

impl ToQt for Vec<Cell> {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        list(self.iter().map(|cell| {
            object([
                ("number", text(&cell.number)),
                ("today", QVariant::from(&cell.today)),
                ("outside", QVariant::from(&cell.outside)),
                ("shown", QVariant::from(&cell.shown)),
                ("spoken", text(&cell.spoken)),
            ])
        }))
    }
}

impl cxx_qt::Initialize for qobject::SmallMonth {
    fn initialize(mut self: Pin<&mut Self>) {
        // An array from the start, also before the first look at the clock.
        self.as_mut().rust_mut().cells = list([]);
        self.as_mut().minute();
        let thread = self.qt_thread();
        hub::attach_small_month(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!(
                "SmallMonth created without an application context; it follows no view"
            );
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            let told = match event {
                Event::Calendar(CalendarEvent::Shown(view)) => {
                    let view = view.clone();
                    thread.queue(move |month| {
                        month.with(|logic, calendar| logic.told(&view, calendar));
                    })
                }
                Event::Calendar(CalendarEvent::Preferences(preferences)) => {
                    let preferences = preferences.clone();
                    thread.queue(move |month| month.with(|logic, _| logic.follow(&preferences)))
                }
                _ => return Delivery::Delivered,
            };
            match told {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
    }
}

impl qobject::SmallMonth {
    /// Lets the month do something, then shows what came of it.
    fn with<T>(mut self: Pin<&mut Self>, call: impl FnOnce(&mut MonthLogic, &Calendar) -> T) -> T {
        let calendar = Calendar::system(Timestamp::now());
        let done = call(&mut self.as_mut().rust_mut().logic, &calendar);
        let next = self.logic.face(&calendar);
        if self.face != next {
            show_face!(self, next, {
                title => title_changed,
                weekdays => weekdays_changed,
                weeks => weeks_changed,
                cells => cells_changed,
                cursor => cursor_changed,
            });
        }
        done
    }

    /// A minute went by: it may be another day.
    pub(crate) fn minute(self: Pin<&mut Self>) {
        self.with(|_, _| ());
    }

    fn go_month(mut self: Pin<&mut Self>, step: i32) {
        self.as_mut()
            .with(|logic, calendar| logic.go_month(step, calendar));
        self.say();
    }

    fn move_cursor(mut self: Pin<&mut Self>, cells: i32) {
        self.as_mut()
            .with(|logic, calendar| logic.move_cursor(cells, calendar));
        self.say();
    }

    fn say(self: Pin<&mut Self>) {
        if let Some(words) = self.face.at_cursor().map(QString::from) {
            self.announcement(words);
        }
    }

    fn choose(self: Pin<&mut Self>, cell: i32) {
        if let Some(day) = self.with(|logic, calendar| logic.choose(cell, calendar)) {
            hub::calendar_view(move |view| view.go_to(day));
        }
    }
}
