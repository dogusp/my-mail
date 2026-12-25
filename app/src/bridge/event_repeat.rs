//! `EventRepeat`: the QML object of the panel in which one says how an event repeats (ARCHITECTURE §9.14). What it shows is worked out in
//! `event_repeat_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::Timestamp;

use super::event_desk::{self as desk, FormId};
use super::event_form_text::Choices;
use super::event_forms::{form_of, run};
use super::event_repeat_view::{Days, Face, RepeatView};
use super::hub;
use super::values::{ToQt, list, object, show_face, text};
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
        #[qproperty(QString, every_text, READ, NOTIFY)]
        #[qproperty(QVariant, everies, READ, NOTIFY)]
        #[qproperty(QString, unit_text, READ, NOTIFY)]
        #[qproperty(QVariant, units, READ, NOTIFY)]
        #[qproperty(bool, days_shown, READ, NOTIFY)]
        #[qproperty(QVariant, days, READ, NOTIFY)]
        #[qproperty(QString, ends, READ, NOTIFY)]
        #[qproperty(i32, times, READ, NOTIFY)]
        #[qproperty(i32, most_times, READ, NOTIFY)]
        #[qproperty(QString, until_text, READ, NOTIFY)]
        #[qproperty(QVariant, untils, READ, NOTIFY)]
        #[qproperty(QString, summary, READ, NOTIFY)]
        #[qproperty(QString, problem, READ, NOTIFY)]
        type EventRepeat = super::EventRepeatRust;

        /// Which form it is of.
        fn put_form_id(self: Pin<&mut EventRepeat>, id: QString);

        /// Every so many.
        #[qinvokable]
        fn set_every(self: Pin<&mut EventRepeat>, index: i32);

        /// Days, weeks, months or years.
        #[qinvokable]
        fn set_unit(self: Pin<&mut EventRepeat>, index: i32);

        /// Puts a day of the week on or takes it off.
        #[qinvokable]
        fn toggle_day(self: Pin<&mut EventRepeat>, index: i32);

        /// `never`, `on` a day or `after` some times.
        #[qinvokable]
        fn set_ends(self: Pin<&mut EventRepeat>, id: &QString);

        /// After so many.
        #[qinvokable]
        fn set_times(self: Pin<&mut EventRepeat>, count: i32);

        /// It repeats like this.
        #[qinvokable]
        fn confirm(self: Pin<&mut EventRepeat>);

        /// It doesn't repeat.
        #[qinvokable]
        fn clear(self: Pin<&mut EventRepeat>);

        /// It is said: the panel closes.
        #[qsignal]
        fn finished(self: Pin<&mut EventRepeat>);
    }

    impl cxx_qt::Threading for EventRepeat {}
    impl cxx_qt::Initialize for EventRepeat {}
}

impl ToQt for Days {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        list(self.0.iter().map(|day| {
            object([
                ("letter", text(day.letter)),
                ("name", text(day.name)),
                ("on", QVariant::from(&day.on)),
            ])
        }))
    }
}

/// The Rust side of `EventRepeat`.
pub struct EventRepeatRust {
    form_id: QString,
    every_text: QString,
    everies: QVariant,
    unit_text: QString,
    units: QVariant,
    days_shown: bool,
    days: QVariant,
    ends: QString,
    times: i32,
    most_times: i32,
    until_text: QString,
    untils: QVariant,
    summary: QString,
    problem: QString,
    of: Option<FormId>,
    face: Face,
}

impl Default for EventRepeatRust {
    fn default() -> Self {
        Self {
            form_id: QString::default(),
            every_text: QString::default(),
            everies: Choices::default().to_qt(),
            unit_text: QString::default(),
            units: Choices::default().to_qt(),
            days_shown: false,
            days: Days::default().to_qt(),
            ends: QString::default(),
            times: 0,
            most_times: 0,
            until_text: QString::default(),
            untils: Choices::default().to_qt(),
            summary: QString::default(),
            problem: QString::default(),
            of: None,
            face: Face::default(),
        }
    }
}

impl cxx_qt::Initialize for qobject::EventRepeat {
    fn initialize(self: Pin<&mut Self>) {
        hub::attach_event_repeat(self.qt_thread());
    }
}

impl qobject::EventRepeat {
    fn put_form_id(mut self: Pin<&mut Self>, id: QString) {
        if self.form_id != id {
            self.as_mut().rust_mut().of = form_of(&id);
            self.as_mut().rust_mut().form_id = id;
            self.as_mut().form_id_changed();
            self.refresh();
        }
    }

    /// Shows the rule as it is put together now; nothing before the panel was opened.
    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        let calendar = Calendar::system(Timestamp::now());
        let next = self
            .of
            .and_then(|form| desk::with(|desk| desk.repeat_face(form, &calendar)));
        let Some(next) = next else {
            return;
        };
        show_face!(self, next, {
            every_text => every_text_changed,
            everies => everies_changed,
            unit_text => unit_text_changed,
            units => units_changed,
            days_shown => days_shown_changed,
            days => days_changed,
            ends => ends_changed,
            times => times_changed,
            most_times => most_times_changed,
            until_text => until_text_changed,
            untils => untils_changed,
            summary => summary_changed,
            problem => problem_changed,
        });
    }

    fn change(self: Pin<&mut Self>, call: impl FnOnce(&mut RepeatView)) {
        if let Some(form) = self.of {
            run(|desk| {
                if let Some(view) = desk.repeat_view(form) {
                    call(view);
                }
            });
            self.refresh();
        }
    }

    fn set_every(self: Pin<&mut Self>, index: i32) {
        if let Ok(index) = usize::try_from(index) {
            self.change(|view| view.set_every(index));
        }
    }

    fn set_unit(self: Pin<&mut Self>, index: i32) {
        if let Ok(index) = usize::try_from(index) {
            self.change(|view| view.set_unit(index));
        }
    }

    fn toggle_day(self: Pin<&mut Self>, index: i32) {
        if let Ok(index) = usize::try_from(index) {
            self.change(|view| view.toggle_day(index));
        }
    }

    fn set_ends(self: Pin<&mut Self>, id: &QString) {
        let id = id.to_string();
        self.change(|view| view.set_ends(&id));
    }

    fn set_times(self: Pin<&mut Self>, count: i32) {
        self.change(|view| view.set_times(count));
    }

    fn confirm(self: Pin<&mut Self>) {
        let Some(form) = self.of else {
            return;
        };
        let is_said = run(|desk| {
            let rule = desk.repeat_view(form).and_then(|view| view.take());
            if rule.is_some() {
                desk.repeat(form, rule);
            }
            rule.is_some()
        });
        if is_said {
            self.finished();
        }
    }

    fn clear(self: Pin<&mut Self>) {
        if let Some(form) = self.of {
            run(|desk| desk.repeat(form, None));
        }
        self.finished();
    }
}
