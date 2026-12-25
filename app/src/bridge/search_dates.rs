//! `SearchDates`: the QML singleton behind "Between two dates…" (ARCHITECTURE §9.10). The month and the
//! rules are in `search_dates_view.rs`; the days it ends with become the date filter of `Search`, or of
//! `CalendarSearch`.

use core::pin::Pin;

use cxx_qt::CxxQtType;
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::{Day, Timestamp};

use super::search_dates_view::{Among, Cell, DatesView, Face, WEEKDAYS};
use super::when::Calendar;
use super::{hub, values};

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
        #[qproperty(QString, end, READ, NOTIFY)]
        #[qproperty(QString, first_text, READ, NOTIFY)]
        #[qproperty(QString, last_text, READ, NOTIFY)]
        #[qproperty(bool, ready, READ, NOTIFY)]
        type SearchDates = super::SearchDatesRust;

        /// Starts with the days that are set, or with today.
        #[qinvokable]
        fn open(self: Pin<&mut SearchDates>);

        /// The same for the events: a year back and ahead of today, with the days of that search.
        #[qinvokable]
        fn open_for_events(self: Pin<&mut SearchDates>);

        /// Which day is chosen next: `first` or `last`.
        #[qinvokable]
        fn set_end(self: Pin<&mut SearchDates>, end: &QString);

        /// Turns the month over.
        #[qinvokable]
        fn step_month(self: Pin<&mut SearchDates>, step: i32);

        /// Chooses a day, written as in `days`.
        #[qinvokable]
        fn choose_date(self: Pin<&mut SearchDates>, date: &QString);

        /// The keyboard moves by days.
        #[qinvokable]
        fn move_date(self: Pin<&mut SearchDates>, days: i32);

        /// To an end of the week.
        #[qinvokable]
        fn move_in_week(self: Pin<&mut SearchDates>, to_end: bool);

        /// By months.
        #[qinvokable]
        fn move_month(self: Pin<&mut SearchDates>, step: i32);

        /// Enter: chooses the day the keyboard is on, and confirms with the last.
        #[qinvokable]
        fn take_day(self: Pin<&mut SearchDates>);

        /// Searches between the two days.
        #[qinvokable]
        fn confirm(self: Pin<&mut SearchDates>);

        /// The days are set.
        #[qsignal]
        fn finished(self: Pin<&mut SearchDates>);
    }
}

/// The Rust side of `SearchDates`.
pub struct SearchDatesRust {
    month_title: QString,
    weekdays: QVariant,
    days: QVariant,
    date: QString,
    date_spoken: QString,
    can_go_back: bool,
    can_go_forward: bool,
    end: QString,
    first_text: QString,
    last_text: QString,
    ready: bool,
    face: Face,
    view: DatesView,
}

impl Default for SearchDatesRust {
    fn default() -> Self {
        let calendar = Calendar::system(Timestamp::now());
        let view = DatesView::new(&calendar);
        let face = view.face(&calendar);
        Self {
            month_title: QString::from(&face.month_title),
            weekdays: values::list(WEEKDAYS.map(values::text)),
            days: days(&face.days),
            date: QString::from(&face.date),
            date_spoken: QString::from(&face.date_spoken),
            can_go_back: face.can_go_back,
            can_go_forward: face.can_go_forward,
            end: QString::from(face.end),
            first_text: QString::from(&face.first_text),
            last_text: QString::from(&face.last_text),
            ready: face.ready,
            face,
            view,
        }
    }
}

fn days(cells: &[Cell]) -> QVariant {
    values::list(cells.iter().map(|cell| {
        values::object([
            ("date", values::text(&cell.date)),
            ("label", values::text(&cell.label)),
            ("spoken", values::text(&cell.spoken)),
            ("today", QVariant::from(&cell.today)),
            ("outside", QVariant::from(&cell.outside)),
            ("available", QVariant::from(&cell.available)),
        ])
    }))
}

impl qobject::SearchDates {
    /// Lets the view logic do something, then shows what came of it.
    fn with<R>(mut self: Pin<&mut Self>, call: impl FnOnce(&mut DatesView, &Calendar) -> R) -> R {
        let calendar = Calendar::system(Timestamp::now());
        let answer = call(&mut self.as_mut().rust_mut().view, &calendar);
        let next = self.view.face(&calendar);
        let before = std::mem::replace(&mut self.as_mut().rust_mut().face, next.clone());
        macro_rules! show {
            ($field:ident, $notify:ident, $value:expr) => {
                if before.$field != next.$field {
                    self.as_mut().rust_mut().$field = $value;
                    self.as_mut().$notify();
                }
            };
        }
        show!(
            month_title,
            month_title_changed,
            QString::from(&next.month_title)
        );
        show!(days, days_changed, days(&next.days));
        show!(date, date_changed, QString::from(&next.date));
        show!(
            date_spoken,
            date_spoken_changed,
            QString::from(&next.date_spoken)
        );
        show!(can_go_back, can_go_back_changed, next.can_go_back);
        show!(can_go_forward, can_go_forward_changed, next.can_go_forward);
        show!(end, end_changed, QString::from(next.end));
        show!(
            first_text,
            first_text_changed,
            QString::from(&next.first_text)
        );
        show!(last_text, last_text_changed, QString::from(&next.last_text));
        show!(ready, ready_changed, next.ready);
        answer
    }

    fn open(self: Pin<&mut Self>) {
        let set = hub::search_dates();
        self.with(|view, calendar| view.open(Among::Mail, set, calendar));
        tracing::debug!(set = set.is_some(), "search dates opened");
    }

    fn open_for_events(self: Pin<&mut Self>) {
        let set = hub::event_dates();
        self.with(|view, calendar| view.open(Among::Events, set, calendar));
        tracing::debug!(set = set.is_some(), "search dates opened for events");
    }

    fn set_end(self: Pin<&mut Self>, end: &QString) {
        let end = end.to_string();
        self.with(|view, calendar| view.set_end(&end, calendar));
    }

    fn step_month(self: Pin<&mut Self>, step: i32) {
        self.with(|view, calendar| view.step_month(step, calendar));
    }

    fn choose_date(self: Pin<&mut Self>, date: &QString) {
        let date = date.to_string();
        self.with(|view, calendar| view.choose(&date, calendar));
    }

    fn move_date(self: Pin<&mut Self>, days: i32) {
        self.with(|view, calendar| view.move_date(days, calendar));
    }

    fn move_in_week(self: Pin<&mut Self>, to_end: bool) {
        self.with(|view, calendar| view.move_in_week(to_end, calendar));
    }

    fn move_month(self: Pin<&mut Self>, step: i32) {
        self.with(|view, calendar| view.move_month(step, calendar));
    }

    fn take_day(mut self: Pin<&mut Self>) {
        if let Some(days) = self.as_mut().with(DatesView::take_day) {
            self.finish(days);
        }
    }

    fn confirm(self: Pin<&mut Self>) {
        if let Some(days) = self.view.chosen() {
            self.finish(days);
        }
    }

    fn finish(self: Pin<&mut Self>, (first, last): (Day, Day)) {
        match self.view.among() {
            Among::Mail => hub::search(move |search| search.set_dates(first, last)),
            Among::Events => hub::calendar_search(move |search| search.set_dates(first, last)),
        }
        self.finished();
    }
}
