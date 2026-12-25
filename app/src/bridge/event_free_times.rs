//! `FreeTimes`: the QML object of "When everybody can" beside an event's form (ARCHITECTURE §9.14). What it shows and does is in
//! `event_desk_free.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QStringList, QVariant};

use super::event_desk::{
    self as desk, Around, Columns, EventDesk, FormId, FreeFace, SuggestedTimes,
};
use super::event_forms::{around, form_of, run};
use super::hub;
use super::values::{ToQt, list, object, show_face, text};

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qstringlist.h");
        /// Qt's list of strings.
        type QStringList = cxx_qt_lib::QStringList;
        include!("cxx-qt-lib/qvariant.h");
        /// Any value.
        type QVariant = cxx_qt_lib::QVariant;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qproperty(QString, form_id, READ, WRITE = put_form_id, NOTIFY)]
        #[qproperty(QVariant, suggestions, READ, NOTIFY)]
        #[qproperty(QString, note, READ, NOTIFY)]
        #[qproperty(QString, day_text, READ, NOTIFY)]
        #[qproperty(QString, widest_time, READ, NOTIFY)]
        #[qproperty(QStringList, hours, READ, NOTIFY)]
        #[qproperty(i32, work_from, READ, NOTIFY)]
        #[qproperty(QVariant, columns, READ, NOTIFY)]
        #[qproperty(i32, from, READ, NOTIFY)]
        #[qproperty(i32, until, READ, NOTIFY)]
        #[qproperty(QString, time_text, READ, NOTIFY)]
        #[qproperty(QString, spoken, READ, NOTIFY)]
        #[qproperty(QString, chosen_text, READ, NOTIFY)]
        #[qproperty(QString, short_text, READ, NOTIFY)]
        #[qproperty(bool, short_good, READ, NOTIFY)]
        #[qproperty(QString, open_text, READ, NOTIFY)]
        type FreeTimes = super::FreeTimesRust;

        /// Which form it is.
        fn put_form_id(self: Pin<&mut FreeTimes>, id: QString);

        /// The event is at a suggested time.
        #[qinvokable]
        fn choose_suggestion(self: Pin<&mut FreeTimes>, index: i32);

        /// The day before or after the one that is shown.
        #[qinvokable]
        fn go_day(self: Pin<&mut FreeTimes>, step: i32);

        /// The pointer came down at a minute of the day.
        #[qinvokable]
        fn press(self: Pin<&mut FreeTimes>, minute: f64);

        /// It went there with the button down.
        #[qinvokable]
        fn pull(self: Pin<&mut FreeTimes>, minute: f64);

        /// The button is up.
        #[qinvokable]
        fn release(self: Pin<&mut FreeTimes>);

        /// The event moves by quarters of an hour.
        #[qinvokable]
        fn nudge(self: Pin<&mut FreeTimes>, step: i32);

        /// Its end does.
        #[qinvokable]
        fn stretch(self: Pin<&mut FreeTimes>, step: i32);

        /// From now on a time is only looked for: it counts with [`Self::use`].
        #[qinvokable]
        fn begin(self: Pin<&mut FreeTimes>);

        /// The time that was found is the event's.
        #[qinvokable]
        #[cxx_name = "use"]
        fn use_time(self: Pin<&mut FreeTimes>);

        /// The event stays when it was.
        #[qinvokable]
        fn put_back(self: Pin<&mut FreeTimes>);
    }

    impl cxx_qt::Threading for FreeTimes {}
    impl cxx_qt::Initialize for FreeTimes {}
}

impl ToQt for SuggestedTimes {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        list(self.0.iter().map(|one| {
            object([
                ("title", text(&one.title)),
                ("note", text(&one.note)),
                ("chosen", QVariant::from(&one.chosen)),
            ])
        }))
    }
}

impl ToQt for Columns {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        list(self.0.iter().map(|one| {
            let blocks = one.blocks.iter().map(|block| {
                object([
                    ("from", QVariant::from(&block.from)),
                    ("until", QVariant::from(&block.until)),
                    ("kind", text(block.kind)),
                ])
            });
            object([
                ("initials", text(&one.initials)),
                ("name", text(&one.name)),
                ("known", QVariant::from(&one.known)),
                ("blocks", list(blocks)),
                ("spoken", text(&one.spoken)),
            ])
        }))
    }
}

/// The Rust side of `FreeTimes`.
pub struct FreeTimesRust {
    form_id: QString,
    suggestions: QVariant,
    note: QString,
    day_text: QString,
    widest_time: QString,
    hours: QStringList,
    work_from: i32,
    columns: QVariant,
    from: i32,
    until: i32,
    time_text: QString,
    spoken: QString,
    chosen_text: QString,
    short_text: QString,
    short_good: bool,
    open_text: QString,
    of: Option<FormId>,
    face: FreeFace,
}

impl Default for FreeTimesRust {
    fn default() -> Self {
        Self {
            form_id: QString::default(),
            suggestions: SuggestedTimes::default().to_qt(),
            note: QString::default(),
            day_text: QString::default(),
            widest_time: QString::default(),
            hours: QStringList::default(),
            work_from: 0,
            columns: Columns::default().to_qt(),
            from: -1,
            until: -1,
            time_text: QString::default(),
            spoken: QString::default(),
            chosen_text: QString::default(),
            short_text: QString::default(),
            short_good: false,
            open_text: QString::default(),
            of: None,
            face: FreeFace {
                from: -1,
                until: -1,
                ..FreeFace::default()
            },
        }
    }
}

impl cxx_qt::Initialize for qobject::FreeTimes {
    fn initialize(self: Pin<&mut Self>) {
        hub::attach_free_times(self.qt_thread());
    }
}

/// The minute the pointer is over.
#[allow(clippy::cast_possible_truncation)] // A day has 1,440 of them, and the desk keeps to that.
fn minute_at(minute: f64) -> i64 {
    minute.floor() as i64
}

impl qobject::FreeTimes {
    fn put_form_id(mut self: Pin<&mut Self>, id: QString) {
        if self.form_id != id {
            self.as_mut().rust_mut().of = form_of(&id);
            self.as_mut().rust_mut().form_id = id;
            self.as_mut().form_id_changed();
            self.refresh();
        }
    }

    /// Shows what the desk has now; of a form that is gone what was there stays until its window closes.
    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        let next = self
            .of
            .and_then(|form| around(|around| desk::with(|desk| desk.free_face(form, around))));
        let Some(next) = next.filter(|next| self.face != *next) else {
            return;
        };
        // The suggestions last: the view scrolls to the time when they change.
        show_face!(self, next, {
            note => note_changed,
            day_text => day_text_changed,
            widest_time => widest_time_changed,
            hours => hours_changed,
            work_from => work_from_changed,
            columns => columns_changed,
            from => from_changed,
            until => until_changed,
            time_text => time_text_changed,
            spoken => spoken_changed,
            chosen_text => chosen_text_changed,
            short_text => short_text_changed,
            short_good => short_good_changed,
            open_text => open_text_changed,
            suggestions => suggestions_changed,
        });
    }

    fn change(self: Pin<&mut Self>, call: impl FnOnce(&mut EventDesk, FormId, &Around<'_>)) {
        if let Some(form) = self.of {
            around(|around| run(|desk| call(desk, form, around)));
            self.refresh();
        }
    }

    fn choose_suggestion(self: Pin<&mut Self>, index: i32) {
        if let Ok(index) = usize::try_from(index) {
            self.change(|desk, form, around| desk.choose_suggestion(form, index, around.wall));
        }
    }

    fn go_day(self: Pin<&mut Self>, step: i32) {
        self.change(|desk, form, around| desk.go_day(form, step, around.wall));
    }

    fn press(self: Pin<&mut Self>, minute: f64) {
        self.change(|desk, form, around| desk.press_at(form, minute_at(minute), around.wall));
    }

    fn pull(self: Pin<&mut Self>, minute: f64) {
        self.change(|desk, form, _| desk.pull_to(form, minute_at(minute)));
    }

    fn release(self: Pin<&mut Self>) {
        self.change(|desk, form, around| desk.let_go(form, around.wall));
    }

    fn nudge(self: Pin<&mut Self>, step: i32) {
        self.change(|desk, form, around| desk.nudge(form, step, false, around.wall));
    }

    fn stretch(self: Pin<&mut Self>, step: i32) {
        self.change(|desk, form, around| desk.nudge(form, step, true, around.wall));
    }

    fn begin(self: Pin<&mut Self>) {
        self.change(|desk, form, _| desk.begin_finding(form));
    }

    fn use_time(self: Pin<&mut Self>) {
        self.change(|desk, form, _| desk.use_found(form));
    }

    fn put_back(self: Pin<&mut Self>) {
        self.change(|desk, form, around| desk.drop_found(form, around.wall));
    }
}
