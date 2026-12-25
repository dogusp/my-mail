//! `RepliesDay`: the month a day of the automatic replies is chosen in, a part of `Replies` (ARCHITECTURE
//! §9.13), and one of the mail to be saved, a part of `MailSaving` (§9.16). What it shows is worked out in `replies_day_view.rs`.

use core::pin::Pin;

use cxx_qt::CxxQtType;
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::{Day, TimeZone, Timestamp, times};

use super::hub;
use super::mail_files;
use super::replies::end_of;
use super::replies_day_view::{Asked, DayView, Face};
use super::search_dates_view::WEEKDAYS;
use super::time_choices::cell;
use super::values::{ToQt, list, show_face, text};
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
        #[qml_uncreatable]
        #[qproperty(QString, month_title, READ, NOTIFY)]
        #[qproperty(QVariant, weekdays, READ, CONSTANT)]
        #[qproperty(QVariant, days, READ, NOTIFY)]
        #[qproperty(QString, date, READ, NOTIFY)]
        #[qproperty(QString, date_spoken, READ, NOTIFY)]
        #[qproperty(bool, can_go_back, READ, NOTIFY)]
        #[qproperty(bool, can_go_forward, READ, NOTIFY)]
        type RepliesDay = super::RepliesDayRust;

        /// Starts with the day of an end: `from` or `until` of the automatic replies, `first` or `last` of the mail to be saved.
        #[qinvokable]
        fn open(self: Pin<&mut RepliesDay>, end: &QString);

        /// Shows another month.
        #[qinvokable]
        fn step_month(self: Pin<&mut RepliesDay>, step: i32);

        /// Takes a day of the month shown.
        #[qinvokable]
        fn choose_date(self: Pin<&mut RepliesDay>, date: &QString);

        /// So many days on or back.
        #[qinvokable]
        fn move_date(self: Pin<&mut RepliesDay>, days: i32);

        /// To the first or the last day of the week.
        #[qinvokable]
        fn move_in_week(self: Pin<&mut RepliesDay>, to_end: bool);

        /// The same day of another month.
        #[qinvokable]
        fn move_month(self: Pin<&mut RepliesDay>, step: i32);

        /// Takes the day the keyboard is on.
        #[qinvokable]
        fn take_day(self: Pin<&mut RepliesDay>);

        /// It is chosen: the picker closes.
        #[qsignal]
        fn finished(self: Pin<&mut RepliesDay>);
    }

    #[namespace = "rust::cxxqtlib1"]
    unsafe extern "C++" {
        include!("cxx-qt-lib/common.h");

        #[cxx_name = "make_unique"]
        fn new_replies_day() -> UniquePtr<RepliesDay>;
    }
}

/// The Rust side of `RepliesDay`.
pub struct RepliesDayRust {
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

impl Default for RepliesDayRust {
    fn default() -> Self {
        Self {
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

impl ToQt for Vec<super::time_choices_view::Cell> {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        list(self.iter().map(cell))
    }
}

impl qobject::RepliesDay {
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

    fn done(self: Pin<&mut Self>, (asked, day): (Asked, Day)) {
        match asked {
            Asked::Replies(end) => {
                hub::replies(move |replies| replies.change(|view| view.set_day(end, day)));
            }
            Asked::Saving(end) => {
                hub::mail_files(move |files| {
                    files.change(|view| view.saving.set_day(end, Some(day)));
                });
            }
        }
        self.finished();
    }

    fn open(self: Pin<&mut Self>, end: &QString) {
        if let Some(asked) = Asked::of(&end.to_string()) {
            let day = match asked {
                Asked::Replies(end) => end_of(end).and_then(|(day, _)| day),
                Asked::Saving(end) => mail_files::with(|view| view.saving.day(end)),
            };
            self.change(|view| view.open(asked, day, today()));
        }
    }

    fn step_month(self: Pin<&mut Self>, step: i32) {
        self.change(|view| view.step_month(step));
    }

    fn choose_date(mut self: Pin<&mut Self>, date: &QString) {
        let mut chosen = None;
        self.as_mut()
            .change(|view| chosen = view.choose(&date.to_string()));
        if let Some(chosen) = chosen {
            self.done(chosen);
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
        let chosen = self.view.take();
        self.done(chosen);
    }
}
