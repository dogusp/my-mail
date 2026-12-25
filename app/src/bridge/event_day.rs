//! `EventDay`: the month a day of an event is chosen in: its first, its last, or the last one of its series (ARCHITECTURE §9.14). What it
//! shows is worked out in `replies_day_view.rs`, as for the automatic replies.

use core::pin::Pin;

use cxx_qt::CxxQtType;
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::{Day, TimeZone, Timestamp, times};

use super::event_desk as desk;
use super::event_forms::{form_of, run};
use super::event_time::End;
use super::replies_day_view::{DayView, Face};
use super::search_dates_view::WEEKDAYS;
use super::values::{list, show_face, text};
use super::when::Calendar;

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
        #[qproperty(QString, form_id, READ, WRITE = put_form_id, NOTIFY)]
        #[qproperty(QString, end, READ, WRITE = put_end, NOTIFY)]
        #[qproperty(QString, month_title, READ, NOTIFY)]
        #[qproperty(QVariant, weekdays, READ, CONSTANT)]
        #[qproperty(QVariant, days, READ, NOTIFY)]
        #[qproperty(QString, date, READ, NOTIFY)]
        #[qproperty(QString, date_spoken, READ, NOTIFY)]
        #[qproperty(bool, can_go_back, READ, NOTIFY)]
        #[qproperty(bool, can_go_forward, READ, NOTIFY)]
        type EventDay = super::EventDayRust;

        /// Which form it is.
        fn put_form_id(self: Pin<&mut EventDay>, id: QString);

        /// Which day: `start`, `end`, or `until` for that of the series.
        fn put_end(self: Pin<&mut EventDay>, end: QString);

        /// Starts with the day there is.
        #[qinvokable]
        fn open(self: Pin<&mut EventDay>);

        /// Shows another month.
        #[qinvokable]
        fn step_month(self: Pin<&mut EventDay>, step: i32);

        /// Takes a day of the month shown.
        #[qinvokable]
        fn choose_date(self: Pin<&mut EventDay>, date: &QString);

        /// So many days on or back.
        #[qinvokable]
        fn move_date(self: Pin<&mut EventDay>, days: i32);

        /// To the first or the last day of the week.
        #[qinvokable]
        fn move_in_week(self: Pin<&mut EventDay>, to_end: bool);

        /// The same day of another month.
        #[qinvokable]
        fn move_month(self: Pin<&mut EventDay>, step: i32);

        /// Takes the day the keyboard is on.
        #[qinvokable]
        fn take_day(self: Pin<&mut EventDay>);

        /// It is chosen: the picker closes.
        #[qsignal]
        fn finished(self: Pin<&mut EventDay>);
    }
}

/// The Rust side of `EventDay`.
pub struct EventDayRust {
    form_id: QString,
    end: QString,
    month_title: QString,
    weekdays: QVariant,
    days: QVariant,
    date: QString,
    date_spoken: QString,
    can_go_back: bool,
    can_go_forward: bool,
    face: Face,
    view: DayView,
}

fn today() -> Day {
    times::today(Timestamp::now(), &TimeZone::system())
}

impl Default for EventDayRust {
    fn default() -> Self {
        Self {
            form_id: QString::default(),
            end: QString::default(),
            month_title: QString::default(),
            weekdays: list(WEEKDAYS.map(text)),
            days: list([]),
            date: QString::default(),
            date_spoken: QString::default(),
            can_go_back: false,
            can_go_forward: false,
            face: Face::default(),
            view: DayView::new(today()),
        }
    }
}

impl qobject::EventDay {
    fn put_form_id(mut self: Pin<&mut Self>, id: QString) {
        if self.form_id != id {
            self.as_mut().rust_mut().form_id = id;
            self.form_id_changed();
        }
    }

    fn put_end(mut self: Pin<&mut Self>, end: QString) {
        if self.end != end {
            self.as_mut().rust_mut().end = end;
            self.end_changed();
        }
    }

    fn change(mut self: Pin<&mut Self>, call: impl FnOnce(&mut DayView)) {
        call(&mut self.as_mut().rust_mut().view);
        let next = self.view.face(&Calendar::system(Timestamp::now()));
        show_face!(self, next, {
            month_title => month_title_changed,
            days => days_changed,
            date => date_changed,
            date_spoken => date_spoken_changed,
            can_go_back => can_go_back_changed,
            can_go_forward => can_go_forward_changed,
        });
    }

    fn open(self: Pin<&mut Self>) {
        let Some(form) = form_of(&self.form_id) else {
            return;
        };
        // An event can be of long ago; a series can't end before it begins, and an event neither.
        let day = desk::with(|desk| {
            let first = desk.day(form, End::Start)?;
            Some(match self.end.to_string().as_str() {
                "start" => (first, None),
                "end" => (desk.day(form, End::Finish)?, Some(first)),
                _ => (desk.repeat_view(form)?.until(), Some(first)),
            })
        });
        if let Some((day, first)) = day {
            self.change(|view| view.open_from(day, first, today()));
        }
    }

    fn done(self: Pin<&mut Self>, day: Day) {
        if let Some(form) = form_of(&self.form_id) {
            let end = self.end.to_string();
            run(|desk| match end.as_str() {
                "start" => desk.set_day(form, End::Start, day),
                "end" => desk.set_day(form, End::Finish, day),
                _ => {
                    if let Some(view) = desk.repeat_view(form) {
                        view.set_until(day);
                    }
                }
            });
        }
        self.finished();
    }

    fn step_month(self: Pin<&mut Self>, step: i32) {
        self.change(|view| view.step_month(step));
    }

    fn choose_date(mut self: Pin<&mut Self>, date: &QString) {
        let mut chosen = None;
        self.as_mut()
            .change(|view| chosen = view.choose(&date.to_string()));
        if let Some((_, day)) = chosen {
            self.done(day);
        }
    }

    fn move_date(self: Pin<&mut Self>, days: i32) {
        self.change(|view| view.move_date(days));
    }

    fn move_in_week(self: Pin<&mut Self>, to_end: bool) {
        self.change(|view| view.move_in_week(to_end));
    }

    fn move_month(self: Pin<&mut Self>, step: i32) {
        self.change(|view| view.move_month(step));
    }

    fn take_day(self: Pin<&mut Self>) {
        let (_, day) = self.view.take();
        self.done(day);
    }
}
