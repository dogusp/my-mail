//! `MeetingReminder`: the QML singleton for what can be done with the reminder on the card (ARCHITECTURE §9.10, DESIGN §3.28). What the
//! card says is `NextMeeting`'s; the words here come from `reminders_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::calendar::{CalendarCommand, CalendarEvent};
use my_mail_core::{Command, Event, Timestamp};

use super::hub;
use super::reminders_view::{Choice, ReminderView};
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
        #[qproperty(QVariant, snoozes, READ, NOTIFY)]
        type MeetingReminder = super::MeetingReminderRust;

        /// Puts the reminder off, by a line of the menu.
        #[qinvokable]
        fn snooze(self: &MeetingReminder, id: &QString);

        /// The user is done with it.
        #[qinvokable]
        fn done(self: &MeetingReminder);
    }

    impl cxx_qt::Threading for MeetingReminder {}
    impl cxx_qt::Initialize for MeetingReminder {}
}

/// The Rust side of `MeetingReminder`.
pub struct MeetingReminderRust {
    snoozes: QVariant,
    choices: Vec<Choice>,
    view: ReminderView,
}

impl Default for MeetingReminderRust {
    fn default() -> Self {
        Self {
            snoozes: choice_values(&[]),
            choices: Vec::new(),
            view: ReminderView::default(),
        }
    }
}

fn choice_values(choices: &[Choice]) -> QVariant {
    list(choices.iter().map(|choice| {
        object([
            ("id", text(choice.id)),
            ("text", text(choice.text)),
            ("note", text(&choice.note)),
        ])
    }))
}

fn act(command: Option<CalendarCommand>) {
    if let Some(command) = command {
        send(Command::Calendar(command));
    }
}

impl cxx_qt::Initialize for qobject::MeetingReminder {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_meeting_reminder(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!("MeetingReminder created without an application context: no reminders");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            let Event::Calendar(CalendarEvent::Reminder(reminder)) = event else {
                return Delivery::Delivered;
            };
            let reminder = reminder.clone();
            let told = thread.queue(move |mut shown| {
                shown.as_mut().rust_mut().view.told(reminder);
                shown.show();
            });
            match told {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        send(Command::Calendar(CalendarCommand::TellAhead));
    }
}

impl qobject::MeetingReminder {
    fn show(mut self: Pin<&mut Self>) {
        let choices = self.view.snoozes(&Calendar::system(Timestamp::now()));
        if self.choices != choices {
            self.as_mut().rust_mut().snoozes = choice_values(&choices);
            self.as_mut().rust_mut().choices = choices;
            self.snoozes_changed();
        }
    }

    /// A minute went by: the system may write times in another way now.
    pub(crate) fn minute(self: Pin<&mut Self>) {
        self.show();
    }

    fn snooze(&self, id: &QString) {
        act(self.view.snooze(&id.to_string()));
    }

    fn done(&self) {
        act(self.view.done());
    }
}
