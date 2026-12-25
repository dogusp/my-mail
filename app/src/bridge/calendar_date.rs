//! `CalendarDate`: the QML singleton behind "Go to a date" (DESIGN §3.27). The core reads what was typed.

use core::pin::Pin;

use cxx_qt::CxxQtType;
use cxx_qt_lib::QString;
use my_mail_core::calendar::{WorkWeek, day_named};
use my_mail_core::{Day, Timestamp};

use super::hub;
use super::when::Calendar;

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
        #[qproperty(QString, understood, READ, NOTIFY)]
        #[qproperty(QString, problem, READ, NOTIFY)]
        #[qproperty(bool, can_go, READ, NOTIFY)]
        type CalendarDate = super::CalendarDateRust;

        /// It opens, and is empty.
        #[qinvokable]
        fn open_with(self: Pin<&mut CalendarDate>);

        /// This was typed.
        #[qinvokable]
        fn set_text(self: Pin<&mut CalendarDate>, text: &QString);

        /// Shows the day.
        #[qinvokable]
        fn go(self: Pin<&mut CalendarDate>);

        /// It closes.
        #[qsignal]
        fn finished(self: Pin<&mut CalendarDate>);
    }
}

/// The Rust side of `CalendarDate`.
#[derive(Default)]
pub struct CalendarDateRust {
    understood: QString,
    problem: QString,
    can_go: bool,
    day: Option<Day>,
}

/// The day `text` names, and what is said under it: the day in full, or that there is none.
fn read(text: &str, calendar: &Calendar) -> (Option<Day>, String, String) {
    let text = text.trim();
    if text.is_empty() {
        return (None, String::new(), String::new());
    }
    let week = WorkWeek::default();
    let day = calendar
        .today()
        .and_then(|today| day_named(text, today, calendar.date_order(), &week));
    match day {
        Some(day) => (Some(day), calendar.in_full(day), String::new()),
        None => (None, String::new(), format!("No date matches “{text}”")),
    }
}

impl qobject::CalendarDate {
    fn open_with(self: Pin<&mut Self>) {
        self.set_text(&QString::default());
    }

    fn set_text(mut self: Pin<&mut Self>, text: &QString) {
        let calendar = Calendar::system(Timestamp::now());
        let (day, understood, problem) = read(&text.to_string(), &calendar);
        let (understood, problem) = (QString::from(&understood), QString::from(&problem));
        self.as_mut().rust_mut().day = day;
        if self.understood != understood {
            self.as_mut().rust_mut().understood = understood;
            self.as_mut().understood_changed();
        }
        if self.problem != problem {
            self.as_mut().rust_mut().problem = problem;
            self.as_mut().problem_changed();
        }
        if self.can_go != day.is_some() {
            self.as_mut().rust_mut().can_go = day.is_some();
            self.as_mut().can_go_changed();
        }
    }

    fn go(self: Pin<&mut Self>) {
        if let Some(day) = self.day {
            hub::calendar_view(move |view| view.go_to(day));
            self.finished();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::when::tests::{NOW, calendar};
    use super::*;

    #[test]
    fn a_date_is_said_in_full_before_one_goes_there() {
        let read = |text| read(text, &calendar(NOW));
        assert_eq!(read("  "), (None, String::new(), String::new()));
        let day = Day::new(2027, 1, 4).unwrap();
        assert_eq!(
            read("4 jan"),
            (Some(day), "Monday 4 January 2027".to_owned(), String::new())
        );
        assert_eq!(read(" xyz ").2, "No date matches “xyz”");
    }
}
