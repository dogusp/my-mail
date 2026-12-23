//! `MeetingProposal`: the QML singleton behind "Propose a new time" (ARCHITECTURE §9.6, DESIGN §3.13).
//! What it shows is worked out in `meeting_proposal_view.rs`; the `Reading` the invitation is shown in
//! opens it, and sends what was chosen, so it is an answer like the others.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::{Event, ReadingCommand, ReadingEvent, TimeZone, Timestamp};

use super::hub;
use super::meeting_proposal_view::{About, Face, ProposalView};
use super::search_dates_view::WEEKDAYS;
use super::sign_in::send;
use super::time_choices::cell;
use super::time_choices_view::TimesView;
use super::values::{list, text};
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
        #[qproperty(QString, month_title, READ, NOTIFY)]
        #[qproperty(QVariant, weekdays, READ, CONSTANT)]
        #[qproperty(QVariant, days, READ, NOTIFY)]
        #[qproperty(QString, date, READ, NOTIFY)]
        #[qproperty(QString, date_spoken, READ, NOTIFY)]
        #[qproperty(bool, can_go_back, READ, NOTIFY)]
        #[qproperty(bool, can_go_forward, READ, NOTIFY)]
        #[qproperty(QVariant, usual_times, READ, NOTIFY)]
        #[qproperty(QString, time, READ, NOTIFY)]
        #[qproperty(QString, time_problem, READ, NOTIFY)]
        #[qproperty(QString, summary, READ, NOTIFY)]
        #[qproperty(bool, ready, READ, NOTIFY)]
        #[qproperty(QString, availability, READ, NOTIFY)]
        #[qproperty(QString, availability_text, READ, NOTIFY)]
        #[qproperty(QString, answer, READ, NOTIFY)]
        #[qproperty(QString, note, READ, NOTIFY)]
        type MeetingProposal = super::MeetingProposalRust;

        /// Shows another month.
        #[qinvokable]
        fn step_month(self: Pin<&mut MeetingProposal>, step: i32);

        /// Chooses a day of the month shown.
        #[qinvokable]
        fn choose_date(self: Pin<&mut MeetingProposal>, date: &QString);

        /// So many days on or back.
        #[qinvokable]
        fn move_date(self: Pin<&mut MeetingProposal>, days: i32);

        /// To the first or the last day of the week.
        #[qinvokable]
        fn move_in_week(self: Pin<&mut MeetingProposal>, to_end: bool);

        /// The same day of another month.
        #[qinvokable]
        fn move_month(self: Pin<&mut MeetingProposal>, step: i32);

        /// A time as it was typed.
        #[qinvokable]
        fn set_time(self: Pin<&mut MeetingProposal>, text: &QString);

        /// The answer it is sent with: `tentative` or `declined`.
        #[qinvokable]
        fn set_answer(self: Pin<&mut MeetingProposal>, answer: &QString);

        /// A few words to the organiser.
        #[qinvokable]
        fn set_note(self: Pin<&mut MeetingProposal>, note: &QString);

        /// Sends it, when it can be.
        #[qinvokable]
        fn confirm(self: Pin<&mut MeetingProposal>);

        /// It is on its way: the panel closes.
        #[qsignal]
        fn finished(self: Pin<&mut MeetingProposal>);
    }

    impl cxx_qt::Threading for MeetingProposal {}
    impl cxx_qt::Initialize for MeetingProposal {}
}

/// The Rust side of `MeetingProposal`.
pub struct MeetingProposalRust {
    month_title: QString,
    weekdays: QVariant,
    days: QVariant,
    date: QString,
    date_spoken: QString,
    can_go_back: bool,
    can_go_forward: bool,
    usual_times: QVariant,
    time: QString,
    time_problem: QString,
    summary: QString,
    ready: bool,
    availability: QString,
    availability_text: QString,
    answer: QString,
    note: QString,
    face: Face,
    view: ProposalView,
}

impl Default for MeetingProposalRust {
    fn default() -> Self {
        Self {
            month_title: QString::default(),
            weekdays: list(WEEKDAYS.map(text)),
            days: list([]),
            date: QString::default(),
            date_spoken: QString::default(),
            can_go_back: false,
            can_go_forward: false,
            usual_times: list([]),
            time: QString::default(),
            time_problem: QString::default(),
            summary: QString::default(),
            ready: false,
            availability: QString::default(),
            availability_text: QString::default(),
            answer: QString::default(),
            note: QString::default(),
            face: Face::default(),
            view: ProposalView::new(Timestamp::now(), &TimeZone::system()),
        }
    }
}

impl cxx_qt::Initialize for qobject::MeetingProposal {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_meeting_proposal(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!(
                "MeetingProposal created without an application context: it knows no calendar"
            );
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            let Event::Reading(event @ ReadingEvent::Calendar { .. }) = event else {
                return Delivery::Delivered;
            };
            let event = event.clone();
            let told = thread.queue(move |proposal| {
                proposal.with(|view, _, _, _| {
                    view.apply(event);
                    None
                });
            });
            match told {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
    }
}

impl qobject::MeetingProposal {
    /// Lets the view logic do something, shows what came of it, and asks the calendar what it asks.
    fn with(
        mut self: Pin<&mut Self>,
        call: impl FnOnce(&mut ProposalView, &Calendar, Timestamp, &TimeZone) -> Option<ReadingCommand>,
    ) {
        let now = Timestamp::now();
        let zone = TimeZone::system();
        let calendar = Calendar::system(now);
        let asked = call(&mut self.as_mut().rust_mut().view, &calendar, now, &zone);
        let next = self.view.face(&calendar, now, &zone);
        self.show(&next);
        if let Some(command) = asked {
            send(my_mail_core::Command::Reading(command));
        }
    }

    fn change(self: Pin<&mut Self>, change: impl FnOnce(&mut TimesView, &Calendar)) {
        self.with(|view, calendar, now, zone| {
            view.change(|times| change(times, calendar), now, zone)
        });
    }

    /// Starts for this meeting.
    pub(crate) fn open(self: Pin<&mut Self>, about: About) {
        self.with(|view, _, now, zone| view.open(about, now, zone));
    }

    fn step_month(self: Pin<&mut Self>, step: i32) {
        self.change(|times, _| times.step_month(step));
    }

    fn choose_date(self: Pin<&mut Self>, date: &QString) {
        let date = date.to_string();
        self.change(|times, _| times.choose_date(&date));
    }

    fn move_date(self: Pin<&mut Self>, days: i32) {
        self.change(|times, _| times.move_date(days));
    }

    fn move_in_week(self: Pin<&mut Self>, to_end: bool) {
        self.change(|times, _| times.move_in_week(to_end));
    }

    fn move_month(self: Pin<&mut Self>, step: i32) {
        self.change(|times, _| times.move_month(step));
    }

    fn set_time(self: Pin<&mut Self>, text: &QString) {
        let text = text.to_string();
        self.change(|times, calendar| times.set_time(&text, calendar));
    }

    fn set_answer(self: Pin<&mut Self>, answer: &QString) {
        let answer = answer.to_string();
        self.with(|view, _, _, _| {
            view.set_answer(&answer);
            None
        });
    }

    fn set_note(self: Pin<&mut Self>, note: &QString) {
        let note = note.to_string();
        self.with(|view, _, _, _| {
            view.set_note(&note);
            None
        });
    }

    fn confirm(mut self: Pin<&mut Self>) {
        let mut taken = None;
        // The moment may have gone by while it was looked at.
        self.as_mut().with(|view, _, now, zone| {
            taken = view.take(now, zone);
            None
        });
        if let Some(proposal) = taken {
            hub::reading_in_front(move |reading| reading.propose(proposal));
            self.finished();
        }
    }

    /// Copies the view's words into the properties and tells of those that changed.
    fn show(mut self: Pin<&mut Self>, next: &Face) {
        let before = std::mem::replace(&mut self.as_mut().rust_mut().face, next.clone());
        macro_rules! show {
            ($field:ident, $notify:ident, $old:expr, $new:expr, $value:expr) => {
                if $old != $new {
                    self.as_mut().rust_mut().$field = $value;
                    self.as_mut().$notify();
                }
            };
        }
        macro_rules! words {
            ($field:ident, $notify:ident, $($path:ident).+) => {
                show!($field, $notify, before.$($path).+, next.$($path).+, QString::from(&*next.$($path).+));
            };
        }
        let (old, new) = (&before.times, &next.times);
        words!(month_title, month_title_changed, times.month_title);
        show!(
            days,
            days_changed,
            old.days,
            new.days,
            list(new.days.iter().map(cell))
        );
        words!(date, date_changed, times.date);
        words!(date_spoken, date_spoken_changed, times.date_spoken);
        show!(
            can_go_back,
            can_go_back_changed,
            old.can_go_back,
            new.can_go_back,
            new.can_go_back
        );
        show!(
            can_go_forward,
            can_go_forward_changed,
            old.can_go_forward,
            new.can_go_forward,
            new.can_go_forward
        );
        show!(
            usual_times,
            usual_times_changed,
            old.usual_times,
            new.usual_times,
            list(new.usual_times.iter().map(|time| text(time)))
        );
        words!(time, time_changed, times.time);
        words!(time_problem, time_problem_changed, times.time_problem);
        words!(summary, summary_changed, summary);
        show!(ready, ready_changed, before.ready, next.ready, next.ready);
        words!(availability, availability_changed, availability);
        words!(
            availability_text,
            availability_text_changed,
            availability_text
        );
        words!(answer, answer_changed, answer);
        words!(note, note_changed, note);
    }
}
