//! `Reminders`: the QML singleton for the list of reminders: those that came while my-mail was closed, and those the desktop was only told
//! the number of (ARCHITECTURE §9.10, DESIGN §3.28). Its words come from `reminders_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::calendar::{CalendarCommand, CalendarEvent};
use my_mail_core::{Command, Event, Timestamp};

use super::desktop::parent_window;
use super::hub;
use super::reminders_view::{MissedRow, MissedView};
use super::sign_in::send;
use super::values::{list, object, text};
use super::when::Calendar;
use crate::context;
use crate::dispatch::Delivery;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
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
        #[qml_element]
        #[qml_singleton]
        #[qproperty(QString, title, READ, NOTIFY)]
        #[qproperty(QString, kind, READ, NOTIFY)]
        #[qproperty(QVariant, rows, READ, NOTIFY)]
        type Reminders = super::RemindersRust;

        /// Joins the meeting of a row.
        #[qinvokable]
        fn join(self: &Reminders, row: i32);

        /// Shows the day of the first in the calendar, and puts the list away.
        #[qinvokable]
        fn show_day(self: &Reminders);

        /// Puts the list away.
        #[qinvokable]
        fn got_it(self: &Reminders);
    }

    impl cxx_qt::Threading for Reminders {}
    impl cxx_qt::Initialize for Reminders {}
}

/// The Rust side of `Reminders`.
pub struct RemindersRust {
    title: QString,
    /// Which list it is: `missed` or `more`.
    kind: QString,
    rows: QVariant,
    shown: Vec<MissedRow>,
    view: MissedView,
}

impl Default for RemindersRust {
    fn default() -> Self {
        let view = MissedView::default();
        Self {
            title: QString::default(),
            kind: QString::from(view.kind()),
            rows: row_values(&[]),
            shown: Vec::new(),
            view,
        }
    }
}

fn row_values(rows: &[MissedRow]) -> QVariant {
    list(rows.iter().map(|row| {
        object([
            ("shape", text(row.shape)),
            ("colour", text(row.colour)),
            ("title", text(&row.title)),
            ("time", text(&row.time)),
            ("joinable", QVariant::from(&row.joinable)),
        ])
    }))
}

impl cxx_qt::Initialize for qobject::Reminders {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_reminders(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!("Reminders created without an application context: there are none");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            let (list, is_more) = match event {
                Event::Calendar(CalendarEvent::Missed(missed)) => (missed.clone(), false),
                Event::Calendar(CalendarEvent::MoreReminders(more)) => (more.clone(), true),
                _ => return Delivery::Delivered,
            };
            let told = thread.queue(move |mut reminders| {
                let mut this = reminders.as_mut().rust_mut();
                if is_more {
                    this.view.told_more(list);
                } else {
                    this.view.told(list);
                }
                reminders.show();
            });
            match told {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        send(Command::Calendar(CalendarCommand::TellAhead));
    }
}

impl qobject::Reminders {
    /// The title first: the list opens with its rows, and is read out then.
    fn show(mut self: Pin<&mut Self>) {
        let rows = self.view.rows(&Calendar::system(Timestamp::now()));
        let title = QString::from(&self.view.title());
        let kind = QString::from(self.view.kind());
        if self.shown == rows && self.title == title {
            return;
        }
        tracing::debug!(count = rows.len(), "a list of reminders shown");
        if self.title != title {
            self.as_mut().rust_mut().title = title;
            self.as_mut().title_changed();
        }
        if self.kind != kind {
            self.as_mut().rust_mut().kind = kind;
            self.as_mut().kind_changed();
        }
        self.as_mut().rust_mut().rows = row_values(&rows);
        self.as_mut().rust_mut().shown = rows;
        self.rows_changed();
    }

    /// A minute went by: "Tomorrow" may be "Today" now.
    pub(crate) fn minute(self: Pin<&mut Self>) {
        self.show();
    }

    fn join(&self, row: i32) {
        if let Some(command) = self.view.join(row, parent_window()) {
            send(Command::Calendar(command));
        }
    }

    fn show_day(&self) {
        let now = Timestamp::now();
        if let Some(day) = self.view.day(now, &Calendar::system(now)) {
            hub::calendar_view(move |view| view.go_to(day));
            hub::run_command("show-calendar");
        }
        self.got_it();
    }

    fn got_it(&self) {
        send(Command::Calendar(self.view.got_it()));
    }
}
