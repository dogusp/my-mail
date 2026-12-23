//! `TimeChoices`: the QML singleton for when to snooze to or to flag for (ARCHITECTURE §9.6, DESIGN
//! §3.13). What it offers is worked out in `time_choices_view.rs`.

use core::pin::Pin;

use cxx_qt::CxxQtType;
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::commands::{CommandId, command};
use my_mail_core::{Day, TimeZone, Timestamp};

use super::acting;
use super::commands::act_on;
use super::time_choices_view::{Cell, Choice, Face, Kind, TimesView};
use super::values::{list, object, text};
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
        #[qml_singleton]
        #[qproperty(QString, kind, READ, NOTIFY)]
        #[qproperty(QVariant, choices, READ, NOTIFY)]
        #[qproperty(bool, can_clear, READ, NOTIFY)]
        #[qproperty(QString, month_title, READ, NOTIFY)]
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
        #[qproperty(QString, page, READ, NOTIFY)]
        #[qproperty(QString, clear_keys, READ, CONSTANT)]
        #[qproperty(QVariant, weekdays, READ, CONSTANT)]
        type TimeChoices = super::TimeChoicesRust;

        /// Starts: `snooze` or `flag`.
        #[qinvokable]
        fn open(self: Pin<&mut TimeChoices>, kind: &QString);

        /// Takes a line of the menu; also `no-date` and `clear`.
        #[qinvokable]
        fn choose(self: Pin<&mut TimeChoices>, id: &QString);

        /// The step with the month.
        #[qinvokable]
        fn start_date(self: Pin<&mut TimeChoices>);

        /// One step back.
        #[qinvokable]
        fn back(self: Pin<&mut TimeChoices>);

        /// Shows another month.
        #[qinvokable]
        fn step_month(self: Pin<&mut TimeChoices>, step: i32);

        /// Chooses a day of the month shown.
        #[qinvokable]
        fn choose_date(self: Pin<&mut TimeChoices>, date: &QString);

        /// So many days on or back.
        #[qinvokable]
        fn move_date(self: Pin<&mut TimeChoices>, days: i32);

        /// To the first or the last day of the week.
        #[qinvokable]
        fn move_in_week(self: Pin<&mut TimeChoices>, to_end: bool);

        /// The same day of another month.
        #[qinvokable]
        fn move_month(self: Pin<&mut TimeChoices>, step: i32);

        /// A time as it was typed.
        #[qinvokable]
        fn set_time(self: Pin<&mut TimeChoices>, text: &QString);

        /// Does it, when it can be.
        #[qinvokable]
        fn confirm(self: Pin<&mut TimeChoices>);

        /// It is done: the menu or the calendar closes.
        #[qsignal]
        fn finished(self: Pin<&mut TimeChoices>);
    }
}

/// The Rust side of `TimeChoices`.
#[allow(clippy::struct_excessive_bools)] // The QML properties.
pub struct TimeChoicesRust {
    kind: QString,
    choices: QVariant,
    can_clear: bool,
    month_title: QString,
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
    page: QString,
    clear_keys: QString,
    weekdays: QVariant,
    face: Face,
    view: TimesView,
}

impl Default for TimeChoicesRust {
    fn default() -> Self {
        // Any week, Monday first.
        let monday = Day::from_epoch_days(4);
        let week = (0..7).filter_map(|day| Some(Calendar::weekday(monday?.plus(day))));
        let short = week.map(|day| text(&day.chars().take(3).collect::<String>()));
        let clear = command(CommandId::ToggleFlag).keys.first();
        Self {
            kind: QString::default(),
            choices: list([]),
            can_clear: false,
            month_title: QString::default(),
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
            page: QString::default(),
            clear_keys: QString::from(clear.copied().unwrap_or("")),
            weekdays: list(short),
            face: Face::default(),
            view: TimesView::new(Timestamp::now(), &TimeZone::system()),
        }
    }
}

fn choice(choice: &Choice) -> QVariant {
    object([
        ("id", text(choice.id)),
        ("text", text(choice.text)),
        ("when", text(&choice.when)),
    ])
}

pub(crate) fn cell(cell: &Cell) -> QVariant {
    object([
        ("date", text(&cell.date)),
        ("label", text(&cell.label)),
        ("spoken", text(&cell.spoken)),
        ("today", QVariant::from(&cell.today)),
        ("outside", QVariant::from(&cell.outside)),
        ("available", QVariant::from(&cell.available)),
    ])
}

impl qobject::TimeChoices {
    fn with(
        mut self: Pin<&mut Self>,
        call: impl FnOnce(&mut TimesView, &Calendar, Timestamp, &TimeZone),
    ) {
        let now = Timestamp::now();
        let zone = TimeZone::system();
        let calendar = Calendar::system(now);
        call(&mut self.as_mut().rust_mut().view, &calendar, now, &zone);
        let next = self.view.face(&calendar, now, &zone);
        self.as_mut().show_lists(&next);
        self.show_face(&next);
    }

    fn open(self: Pin<&mut Self>, kind: &QString) {
        let kind = if kind.to_string() == "flag" {
            Kind::Flag
        } else {
            Kind::Snooze
        };
        let facts = acting::with(|acting| acting.facts().clone());
        self.with(|view, calendar, now, zone| view.open(kind, &facts, calendar, now, zone));
    }

    fn choose(self: Pin<&mut Self>, id: &QString) {
        if let Some(action) = self.view.choose(&id.to_string()) {
            act_on(None, action);
            self.finished();
        }
    }

    fn start_date(self: Pin<&mut Self>) {
        self.with(|view, _, _, _| view.start_date());
    }

    fn back(self: Pin<&mut Self>) {
        self.with(|view, _, _, _| view.back());
    }

    fn step_month(self: Pin<&mut Self>, step: i32) {
        self.with(|view, _, _, _| view.step_month(step));
    }

    fn choose_date(self: Pin<&mut Self>, date: &QString) {
        let date = date.to_string();
        self.with(|view, _, _, _| view.choose_date(&date));
    }

    fn move_date(self: Pin<&mut Self>, days: i32) {
        self.with(|view, _, _, _| view.move_date(days));
    }

    fn move_in_week(self: Pin<&mut Self>, to_end: bool) {
        self.with(|view, _, _, _| view.move_in_week(to_end));
    }

    fn move_month(self: Pin<&mut Self>, step: i32) {
        self.with(|view, _, _, _| view.move_month(step));
    }

    fn set_time(self: Pin<&mut Self>, text: &QString) {
        let text = text.to_string();
        self.with(|view, calendar, _, _| view.set_time(&text, calendar));
    }

    fn confirm(mut self: Pin<&mut Self>) {
        // The moment may have gone by while it was looked at.
        self.as_mut().with(|_, _, _, _| {});
        if let Some(action) = self.view.confirm(Timestamp::now(), &TimeZone::system()) {
            act_on(None, action);
            self.finished();
        }
    }

    /// The lists, which are made anew only when they changed.
    fn show_lists(mut self: Pin<&mut Self>, next: &Face) {
        if self.face.choices != next.choices {
            self.as_mut().rust_mut().choices = list(next.choices.iter().map(choice));
            self.as_mut().choices_changed();
        }
        if self.face.days != next.days {
            self.as_mut().rust_mut().days = list(next.days.iter().map(cell));
            self.as_mut().days_changed();
        }
        if self.face.usual_times != next.usual_times {
            let times = next.usual_times.iter().map(|time| text(time));
            self.as_mut().rust_mut().usual_times = list(times);
            self.usual_times_changed();
        }
    }

    /// Copies the view's words into the properties and tells of those that changed.
    fn show_face(mut self: Pin<&mut Self>, next: &Face) {
        let before = std::mem::replace(&mut self.as_mut().rust_mut().face, next.clone());
        if before == *next {
            return;
        }
        if before.kind != next.kind {
            self.as_mut().rust_mut().kind = QString::from(next.kind);
            self.as_mut().kind_changed();
        }
        if before.can_clear != next.can_clear {
            self.as_mut().rust_mut().can_clear = next.can_clear;
            self.as_mut().can_clear_changed();
        }
        if before.month_title != next.month_title {
            self.as_mut().rust_mut().month_title = QString::from(&*next.month_title);
            self.as_mut().month_title_changed();
        }
        if before.date != next.date {
            self.as_mut().rust_mut().date = QString::from(&*next.date);
            self.as_mut().date_changed();
        }
        if before.date_spoken != next.date_spoken {
            self.as_mut().rust_mut().date_spoken = QString::from(&*next.date_spoken);
            self.as_mut().date_spoken_changed();
        }
        if before.can_go_back != next.can_go_back {
            self.as_mut().rust_mut().can_go_back = next.can_go_back;
            self.as_mut().can_go_back_changed();
        }
        if before.can_go_forward != next.can_go_forward {
            self.as_mut().rust_mut().can_go_forward = next.can_go_forward;
            self.as_mut().can_go_forward_changed();
        }
        if before.time != next.time {
            self.as_mut().rust_mut().time = QString::from(&*next.time);
            self.as_mut().time_changed();
        }
        if before.time_problem != next.time_problem {
            self.as_mut().rust_mut().time_problem = QString::from(&*next.time_problem);
            self.as_mut().time_problem_changed();
        }
        if before.summary != next.summary {
            self.as_mut().rust_mut().summary = QString::from(&*next.summary);
            self.as_mut().summary_changed();
        }
        if before.ready != next.ready {
            self.as_mut().rust_mut().ready = next.ready;
            self.as_mut().ready_changed();
        }
        if before.page != next.page {
            self.as_mut().rust_mut().page = QString::from(next.page);
            self.as_mut().page_changed();
        }
    }
}
