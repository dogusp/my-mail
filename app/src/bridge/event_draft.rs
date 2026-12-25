//! `EventDraft`: the QML object of one event being written (ARCHITECTURE §9.14). What it shows and does is in `event_desk.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QStringList, QVariant};
use my_mail_core::Timestamp;

use super::desktop::parent_window;
use super::event_desk::{self as desk, EventDesk, Face, FormId, Places};
use super::event_form_text::{Choices, Over, Warnings};
use super::event_forms::{around, form_of, run};
use super::event_time::End;
use super::hub;
use super::values::{ToQt, list, object, show_face, text};
use super::when::Calendar;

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
        #[qproperty(QString, window_title, READ, NOTIFY)]
        #[qproperty(QString, title, READ, NOTIFY)]
        #[qproperty(bool, sends, READ, NOTIFY)]
        #[qproperty(QString, act_text, READ, NOTIFY)]
        #[qproperty(bool, held, READ, NOTIFY)]
        #[qproperty(bool, can_send, READ, NOTIFY)]
        #[qproperty(bool, can_discard, READ, NOTIFY)]
        #[qproperty(bool, is_private, READ, NOTIFY)]
        #[qproperty(bool, can_be_private, READ, NOTIFY)]
        #[qproperty(QString, kept_text, READ, NOTIFY)]
        #[qproperty(bool, waits, READ, NOTIFY)]
        #[qproperty(bool, attaches, READ, NOTIFY)]
        #[qproperty(bool, own_part, READ, NOTIFY)]
        #[qproperty(QString, starts_at, READ, NOTIFY)]
        #[qproperty(QVariant, calendars, READ, NOTIFY)]
        #[qproperty(QString, calendar_text, READ, NOTIFY)]
        #[qproperty(QString, calendar_note, READ, NOTIFY)]
        #[qproperty(QString, shape, READ, NOTIFY)]
        #[qproperty(QString, colour, READ, NOTIFY)]
        #[qproperty(bool, optional_shown, READ, NOTIFY)]
        #[qproperty(bool, people_fixed, READ, NOTIFY)]
        #[qproperty(QString, people_note, READ, NOTIFY)]
        #[qproperty(QString, date_text, READ, NOTIFY)]
        #[qproperty(QString, until_date_text, READ, NOTIFY)]
        #[qproperty(bool, all_day, READ, NOTIFY)]
        #[qproperty(QString, from_text, READ, NOTIFY)]
        #[qproperty(QString, until_text, READ, NOTIFY)]
        #[qproperty(QString, length_text, READ, NOTIFY)]
        #[qproperty(QStringList, times, READ, NOTIFY)]
        #[qproperty(QStringList, until_times, READ, NOTIFY)]
        #[qproperty(QStringList, until_notes, READ, NOTIFY)]
        #[qproperty(QString, repeat_text, READ, NOTIFY)]
        #[qproperty(QVariant, repeats, READ, NOTIFY)]
        #[qproperty(QString, zone_text, READ, NOTIFY)]
        #[qproperty(QString, place, READ, NOTIFY)]
        #[qproperty(QStringList, places, READ, CONSTANT)]
        #[qproperty(QString, place_note, READ, CONSTANT)]
        #[qproperty(bool, place_good, READ, CONSTANT)]
        #[qproperty(QString, online_text, READ, NOTIFY)]
        #[qproperty(bool, online, READ, NOTIFY)]
        #[qproperty(QString, shows_as_text, READ, NOTIFY)]
        #[qproperty(QVariant, shows_as, READ, NOTIFY)]
        #[qproperty(QString, reminder_text, READ, NOTIFY)]
        #[qproperty(QVariant, reminders, READ, NOTIFY)]
        #[qproperty(QString, category_text, READ, NOTIFY)]
        #[qproperty(QString, category_colour, READ, NOTIFY)]
        #[qproperty(QVariant, categories, READ, NOTIFY)]
        #[qproperty(QVariant, warnings, READ, NOTIFY)]
        #[qproperty(QString, problem_field, READ, NOTIFY)]
        #[qproperty(QString, problem_text, READ, NOTIFY)]
        #[qproperty(QVariant, notice, READ, NOTIFY)]
        type EventDraft = super::EventDraftRust;

        /// Which form it is.
        fn put_form_id(self: Pin<&mut EventDraft>, id: QString);

        /// Something has to be put right: its field gets the keyboard.
        #[qsignal]
        fn problem_raised(self: Pin<&mut EventDraft>);

        /// Its files are attached: what was asked of it goes on, which is to be sent, or else to be closed.
        #[qsignal]
        fn files_attached(self: Pin<&mut EventDraft>, sends: bool);

        /// Words for screen readers.
        #[qsignal]
        fn announcement(self: Pin<&mut EventDraft>, text: QString);

        /// The title was typed.
        #[qinvokable]
        fn set_title(self: Pin<&mut EventDraft>, text: &QString);

        /// Only those who are in it see what it is.
        #[qinvokable]
        fn set_private(self: Pin<&mut EventDraft>, on: bool);

        /// It goes into this calendar.
        #[qinvokable]
        fn choose_calendar(self: Pin<&mut EventDraft>, index: i32);

        /// Shows the row of the optional people.
        #[qinvokable]
        fn show_optional(self: Pin<&mut EventDraft>);

        /// Whole days, or hours again.
        #[qinvokable]
        fn set_all_day(self: Pin<&mut EventDraft>, on: bool);

        /// This was typed for the start.
        #[qinvokable]
        fn set_from(self: Pin<&mut EventDraft>, text: &QString);

        /// This was typed for the end.
        #[qinvokable]
        fn set_until(self: Pin<&mut EventDraft>, text: &QString);

        /// A line of the repeat menu; `else` is for its panel.
        #[qinvokable]
        fn choose_repeat(self: Pin<&mut EventDraft>, id: &QString);

        /// The place was typed.
        #[qinvokable]
        fn set_place(self: Pin<&mut EventDraft>, text: &QString);

        /// One of the places under it was chosen.
        #[qinvokable]
        fn choose_place(self: Pin<&mut EventDraft>, index: i32);

        /// It is held online too.
        #[qinvokable]
        fn set_online(self: Pin<&mut EventDraft>, on: bool);

        /// How others see the time.
        #[qinvokable]
        fn choose_shows_as(self: Pin<&mut EventDraft>, index: i32);

        /// When it reminds.
        #[qinvokable]
        fn choose_reminder(self: Pin<&mut EventDraft>, index: i32);

        /// Puts a category on or takes it off; the first line takes all of them.
        #[qinvokable]
        fn choose_category(self: Pin<&mut EventDraft>, index: i32);

        /// A button of the notice over the rows.
        #[qinvokable]
        fn act(self: Pin<&mut EventDraft>, id: &QString);

        /// Lets the user choose files.
        #[qinvokable]
        fn attach_files(self: Pin<&mut EventDraft>);

        /// Sends or saves it.
        #[qinvokable]
        fn send(self: Pin<&mut EventDraft>);

        /// Throws it away; the toast can bring it back.
        #[qinvokable]
        fn discard(self: Pin<&mut EventDraft>);

        /// Keeps it and closes it.
        #[qinvokable]
        fn close(self: Pin<&mut EventDraft>);
    }

    impl cxx_qt::Threading for EventDraft {}
    impl cxx_qt::Initialize for EventDraft {}
}

impl ToQt for Places {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        list(self.0.iter().map(|one| {
            object([
                ("text", text(&one.text)),
                ("shape", text(one.shape)),
                ("colour", text(one.colour)),
                ("chosen", QVariant::from(&one.chosen)),
            ])
        }))
    }
}

impl ToQt for Choices {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        list(self.0.iter().map(|one| {
            object([
                ("id", text(one.id)),
                ("text", text(&one.text)),
                ("group", text(one.group)),
                ("chosen", QVariant::from(&one.chosen)),
            ])
        }))
    }
}

impl ToQt for Warnings {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        list(self.0.iter().map(|one| {
            object([
                ("icon", text(one.icon)),
                ("text", text(&one.text)),
                ("tone", text(one.tone)),
            ])
        }))
    }
}

impl ToQt for Over {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        let actions = self.actions.iter().map(|(id, words)| {
            object([
                ("id", text(id)),
                ("text", text(words)),
                ("kind", text("link")),
            ])
        });
        object([
            ("icon", text(self.icon)),
            ("text", text(&self.text)),
            ("actions", list(actions)),
        ])
    }
}

/// The Rust side of `EventDraft`.
#[allow(clippy::struct_excessive_bools)] // one field for each QML property
pub struct EventDraftRust {
    form_id: QString,
    window_title: QString,
    title: QString,
    sends: bool,
    act_text: QString,
    held: bool,
    can_send: bool,
    can_discard: bool,
    is_private: bool,
    can_be_private: bool,
    kept_text: QString,
    waits: bool,
    attaches: bool,
    own_part: bool,
    starts_at: QString,
    calendars: QVariant,
    calendar_text: QString,
    calendar_note: QString,
    shape: QString,
    colour: QString,
    optional_shown: bool,
    people_fixed: bool,
    people_note: QString,
    date_text: QString,
    until_date_text: QString,
    all_day: bool,
    from_text: QString,
    until_text: QString,
    length_text: QString,
    times: QStringList,
    until_times: QStringList,
    until_notes: QStringList,
    repeat_text: QString,
    repeats: QVariant,
    zone_text: QString,
    place: QString,
    places: QStringList,
    place_note: QString,
    place_good: bool,
    online_text: QString,
    online: bool,
    shows_as_text: QString,
    shows_as: QVariant,
    reminder_text: QString,
    reminders: QVariant,
    category_text: QString,
    category_colour: QString,
    categories: QVariant,
    warnings: QVariant,
    problem_field: QString,
    problem_text: QString,
    notice: QVariant,
    of: Option<FormId>,
    face: Face,
}

impl Default for EventDraftRust {
    fn default() -> Self {
        Self {
            form_id: QString::default(),
            window_title: QString::default(),
            title: QString::default(),
            sends: false,
            act_text: QString::default(),
            held: false,
            can_send: false,
            can_discard: false,
            is_private: false,
            can_be_private: false,
            kept_text: QString::default(),
            waits: false,
            attaches: false,
            own_part: false,
            starts_at: QString::default(),
            calendars: Places::default().to_qt(),
            calendar_text: QString::default(),
            calendar_note: QString::default(),
            shape: QString::default(),
            colour: QString::default(),
            optional_shown: false,
            people_fixed: false,
            people_note: QString::default(),
            date_text: QString::default(),
            until_date_text: QString::default(),
            all_day: false,
            from_text: QString::default(),
            until_text: QString::default(),
            length_text: QString::default(),
            times: QStringList::default(),
            until_times: QStringList::default(),
            until_notes: QStringList::default(),
            repeat_text: QString::default(),
            repeats: Choices::default().to_qt(),
            zone_text: QString::default(),
            place: QString::default(),
            places: QStringList::default(),
            place_note: QString::default(),
            place_good: false,
            online_text: QString::default(),
            online: false,
            shows_as_text: QString::default(),
            shows_as: Choices::default().to_qt(),
            reminder_text: QString::default(),
            reminders: Choices::default().to_qt(),
            category_text: QString::default(),
            category_colour: QString::default(),
            categories: Choices::default().to_qt(),
            warnings: Warnings::default().to_qt(),
            problem_field: QString::default(),
            problem_text: QString::default(),
            notice: Over::default().to_qt(),
            of: None,
            face: Face::default(),
        }
    }
}

impl cxx_qt::Initialize for qobject::EventDraft {
    fn initialize(self: Pin<&mut Self>) {
        hub::attach_event_draft(self.qt_thread());
    }
}

impl qobject::EventDraft {
    fn put_form_id(mut self: Pin<&mut Self>, id: QString) {
        if self.form_id != id {
            self.as_mut().rust_mut().of = form_of(&id);
            self.as_mut().rust_mut().form_id = id;
            self.as_mut().form_id_changed();
            self.refresh();
        }
    }

    /// Shows the form as it is on the desk now; one that is gone stays as it was until its window closes.
    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        let next = self
            .of
            .and_then(|form| around(|around| desk::with(|desk| desk.face(form, around))));
        let Some(next) = next else {
            return;
        };
        if self.face == next {
            return;
        }
        show_face!(self, next, {
            window_title => window_title_changed,
            title => title_changed,
            sends => sends_changed,
            act_text => act_text_changed,
            can_send => can_send_changed,
            can_discard => can_discard_changed,
            is_private => is_private_changed,
            can_be_private => can_be_private_changed,
            kept_text => kept_text_changed,
            waits => waits_changed,
            attaches => attaches_changed,
            own_part => own_part_changed,
            starts_at => starts_at_changed,
            calendars => calendars_changed,
            calendar_text => calendar_text_changed,
            calendar_note => calendar_note_changed,
            shape => shape_changed,
            colour => colour_changed,
            optional_shown => optional_shown_changed,
            people_fixed => people_fixed_changed,
            people_note => people_note_changed,
            date_text => date_text_changed,
            until_date_text => until_date_text_changed,
            all_day => all_day_changed,
            from_text => from_text_changed,
            until_text => until_text_changed,
            length_text => length_text_changed,
            times => times_changed,
            until_times => until_times_changed,
            until_notes => until_notes_changed,
            repeat_text => repeat_text_changed,
            repeats => repeats_changed,
            zone_text => zone_text_changed,
            place => place_changed,
            places => places_changed,
            place_note => place_note_changed,
            place_good => place_good_changed,
            online_text => online_text_changed,
            online => online_changed,
            shows_as_text => shows_as_text_changed,
            shows_as => shows_as_changed,
            reminder_text => reminder_text_changed,
            reminders => reminders_changed,
            category_text => category_text_changed,
            category_colour => category_colour_changed,
            categories => categories_changed,
            warnings => warnings_changed,
            problem_text => problem_text_changed,
            notice => notice_changed,
            problem_field => problem_field_changed,
            held => held_changed,
        });
        if !self.face.problem_field.is_empty() {
            tracing::debug!(field = self.face.problem_field, "problem of an event shown");
        }
    }

    /// Lets the desk do something with this form, and shows it here at once: the keys go on from it.
    fn change(self: Pin<&mut Self>, call: impl FnOnce(&mut EventDesk, FormId)) {
        if let Some(form) = self.of {
            run(|desk| call(desk, form));
            self.refresh();
        }
    }

    fn at(self: Pin<&mut Self>, index: i32, call: impl FnOnce(&mut EventDesk, FormId, usize)) {
        if let Ok(index) = usize::try_from(index) {
            self.change(|desk, form| call(desk, form, index));
        }
    }

    /// The desk has something of this form that has to be put right.
    pub(crate) fn show_problem(self: Pin<&mut Self>, form: FormId) {
        if self.of == Some(form) {
            self.problem_raised();
        }
    }

    pub(crate) fn go_on(self: Pin<&mut Self>, form: FormId, sends: bool) {
        if self.of == Some(form) {
            self.files_attached(sends);
        }
    }

    pub(crate) fn say(self: Pin<&mut Self>, form: FormId, words: &str) {
        if self.of == Some(form) {
            self.announcement(QString::from(words));
        }
    }

    pub(crate) fn say_notice(self: Pin<&mut Self>, form: FormId) {
        if self.of == Some(form) {
            let calendar = Calendar::system(Timestamp::now());
            let words = desk::with(|desk| desk.notice_text(form, &calendar));
            self.announcement(QString::from(&words));
        }
    }

    fn set_title(self: Pin<&mut Self>, text: &QString) {
        let text = text.to_string();
        self.change(|desk, form| desk.set_title(form, &text));
    }

    fn set_private(self: Pin<&mut Self>, on: bool) {
        self.change(|desk, form| desk.set_private(form, on));
    }

    fn choose_calendar(self: Pin<&mut Self>, index: i32) {
        self.at(index, EventDesk::choose_calendar);
    }

    fn show_optional(self: Pin<&mut Self>) {
        self.change(EventDesk::show_optional);
    }

    fn set_all_day(self: Pin<&mut Self>, on: bool) {
        around(|around| self.change(|desk, form| desk.set_all_day(form, on, around.wall)));
    }

    fn set_from(self: Pin<&mut Self>, text: &QString) {
        let text = text.to_string();
        self.change(|desk, form| desk.type_time(form, End::Start, &text));
    }

    fn set_until(self: Pin<&mut Self>, text: &QString) {
        let text = text.to_string();
        self.change(|desk, form| desk.type_time(form, End::Finish, &text));
    }

    fn choose_repeat(self: Pin<&mut Self>, id: &QString) {
        let id = id.to_string();
        around(|around| self.change(|desk, form| desk.choose_repeat(form, &id, around.calendar)));
    }

    fn set_place(self: Pin<&mut Self>, text: &QString) {
        let text = text.to_string();
        self.change(|desk, form| desk.set_place(form, &text));
    }

    fn choose_place(self: Pin<&mut Self>, index: i32) {
        self.at(index, EventDesk::choose_place);
    }

    fn set_online(self: Pin<&mut Self>, on: bool) {
        self.change(|desk, form| desk.set_online(form, on));
    }

    fn choose_shows_as(self: Pin<&mut Self>, index: i32) {
        self.at(index, EventDesk::choose_shows_as);
    }

    fn choose_reminder(self: Pin<&mut Self>, index: i32) {
        self.at(index, EventDesk::choose_reminder);
    }

    fn choose_category(self: Pin<&mut Self>, index: i32) {
        around(|around| {
            self.at(index, |desk, form, index| {
                desk.choose_category(form, index, around);
            });
        });
    }

    fn act(self: Pin<&mut Self>, id: &QString) {
        let id = id.to_string();
        self.change(|desk, form| desk.notice(form, &id));
    }

    fn attach_files(self: Pin<&mut Self>) {
        self.change(|desk, form| desk.attach_files(form, parent_window()));
    }

    fn send(self: Pin<&mut Self>) {
        around(|around| self.change(|desk, form| desk.send(form, around)));
    }

    fn discard(self: Pin<&mut Self>) {
        self.change(EventDesk::discard);
    }

    fn close(self: Pin<&mut Self>) {
        self.change(EventDesk::close);
    }
}
