//! `NextMeeting`: the QML singleton for the card under the folders (ARCHITECTURE §9.10). What it says is
//! worked out in `next_meeting_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use my_mail_core::calendar::{CalendarCommand, CalendarEvent};
use my_mail_core::{Command, Event, Timestamp};

use super::agenda::qobject::Agenda;
use super::calendar::{self, qobject::CalendarView};
use super::desktop::parent_window;
use super::hub;
use super::next_meeting_view::{CardView, Face};
use super::sign_in::send;
use super::when::Calendar;
use crate::context;
use crate::dispatch::Delivery;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(QString, state, READ, NOTIFY)]
        #[qproperty(QString, headline, READ, NOTIFY)]
        #[qproperty(QString, title, READ, NOTIFY)]
        #[qproperty(QString, detail, READ, NOTIFY)]
        #[qproperty(bool, joinable, READ, NOTIFY)]
        #[qproperty(QString, overlap, READ, NOTIFY)]
        #[qproperty(QString, age_text, READ, NOTIFY)]
        #[qproperty(QString, spoken_name, READ, NOTIFY)]
        #[qproperty(i32, ring, READ, NOTIFY)]
        type NextMeeting = super::NextMeetingRust;

        /// Shows the card's meeting, or what the reminder is of, in the calendar.
        #[qinvokable]
        fn open(self: &NextMeeting);

        /// Shows the agenda at the present time.
        #[qinvokable]
        fn open_today(self: &NextMeeting);

        /// Joins the meeting.
        #[qinvokable]
        fn join(self: &NextMeeting);
    }

    impl cxx_qt::Threading for NextMeeting {}
    impl cxx_qt::Initialize for NextMeeting {}
}

/// The Rust side of `NextMeeting`.
pub struct NextMeetingRust {
    state: QString,
    headline: QString,
    title: QString,
    detail: QString,
    joinable: bool,
    overlap: QString,
    age_text: QString,
    spoken_name: QString,
    ring: i32,
    face: Face,
    view: CardView,
}

impl Default for NextMeetingRust {
    fn default() -> Self {
        let view = CardView::default();
        let face = view.face(&Calendar::system(Timestamp::now()));
        Self {
            state: QString::from(face.state),
            headline: QString::default(),
            title: QString::default(),
            detail: QString::default(),
            joinable: false,
            overlap: QString::default(),
            age_text: QString::default(),
            spoken_name: QString::default(),
            ring: 0,
            face,
            view,
        }
    }
}

impl cxx_qt::Initialize for qobject::NextMeeting {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_next_meeting(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!("NextMeeting created without an application context; it stays hidden");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            let shown = match event {
                Event::Calendar(CalendarEvent::Card(card)) => {
                    let card = card.clone();
                    thread.queue(move |mut next| {
                        next.as_mut().rust_mut().view.told(card);
                        next.show();
                    })
                }
                Event::Calendar(CalendarEvent::Reminder(reminder)) => {
                    let reminder = reminder.clone();
                    thread.queue(move |mut next| {
                        next.as_mut().rust_mut().view.told_reminder(reminder);
                        next.show();
                    })
                }
                _ => return Delivery::Delivered,
            };
            match shown {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        send(Command::Calendar(CalendarCommand::TellAhead));
    }
}

impl qobject::NextMeeting {
    /// Copies the view's words into the properties and notifies those that changed; the state last.
    fn show(mut self: Pin<&mut Self>) {
        let next = self.view.face(&Calendar::system(Timestamp::now()));
        let before = std::mem::replace(&mut self.as_mut().rust_mut().face, next.clone());
        if before == next {
            return;
        }
        macro_rules! text {
            ($field:ident, $notify:ident) => {
                if before.$field != next.$field {
                    self.as_mut().rust_mut().$field = QString::from(&*next.$field);
                    self.as_mut().$notify();
                }
            };
        }
        text!(headline, headline_changed);
        text!(title, title_changed);
        text!(detail, detail_changed);
        if before.joinable != next.joinable {
            self.as_mut().rust_mut().joinable = next.joinable;
            self.as_mut().joinable_changed();
        }
        text!(overlap, overlap_changed);
        text!(age_text, age_text_changed);
        text!(spoken_name, spoken_name_changed);
        text!(state, state_changed);
        if before.ring != next.ring {
            self.as_mut().rust_mut().ring = next.ring;
            self.as_mut().ring_changed();
        }
        tracing::debug!(
            state = next.state,
            joinable = next.joinable,
            overlaps = !next.overlap.is_empty(),
            old = !next.age_text.is_empty(),
            "next meeting shown"
        );
    }

    /// A minute went by: the clock's conventions or its time zone may be others now.
    pub(crate) fn minute(self: Pin<&mut Self>) {
        self.show();
    }

    fn open(&self) {
        let now = Timestamp::now();
        match self.view.event(now, &Calendar::system(now)) {
            Some((key, day)) => calendar::show_event(key, day),
            None => self.open_today(),
        }
    }

    fn open_today(&self) {
        hub::calendar_view(CalendarView::show_agenda);
        hub::agenda(Agenda::open_today);
        hub::run_command("show-calendar");
    }

    fn join(&self) {
        if let Some(command) = self.view.join(parent_window()) {
            send(Command::Calendar(command));
        }
    }
}
