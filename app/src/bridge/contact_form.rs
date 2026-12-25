//! `ContactForm`: the QML singleton of "New contact" and "Edit" (DESIGN §3.37). What it shows is worked out in `contact_form_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::Timestamp;
use my_mail_core::contacts::{ContactId, ContactsEvent};

use super::acting;
use super::contact_form_view::{ClosedForm, Face, FormView};
use super::contacts_doing::{Does, NewContact, carry_out, hear};
use super::hub;
use super::values::show_face;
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
        #[qproperty(QString, window_title, READ, NOTIFY)]
        #[qproperty(bool, is_new, READ, NOTIFY)]
        #[qproperty(QString, starts_at, READ, NOTIFY)]
        #[qproperty(QString, keep_in, READ, NOTIFY)]
        #[qproperty(QVariant, places, READ, NOTIFY)]
        #[qproperty(QString, place_problem, READ, NOTIFY)]
        #[qproperty(QString, shared_text, READ, NOTIFY)]
        #[qproperty(QString, given, READ, NOTIFY)]
        #[qproperty(QString, family, READ, NOTIFY)]
        #[qproperty(QString, company, READ, NOTIFY)]
        #[qproperty(QString, job, READ, NOTIFY)]
        #[qproperty(QString, name_problem, READ, NOTIFY)]
        #[qproperty(QVariant, emails, READ, NOTIFY)]
        #[qproperty(bool, can_add_email, READ, NOTIFY)]
        #[qproperty(QString, email_note, READ, NOTIFY)]
        #[qproperty(QVariant, phones, READ, NOTIFY)]
        #[qproperty(bool, can_add_phone, READ, NOTIFY)]
        #[qproperty(QString, phone_note, READ, NOTIFY)]
        #[qproperty(QVariant, chips, READ, NOTIFY)]
        #[qproperty(QVariant, shown, READ, NOTIFY)]
        #[qproperty(QVariant, postals, READ, NOTIFY)]
        #[qproperty(QString, birthday, READ, NOTIFY)]
        #[qproperty(QString, birthday_problem, READ, NOTIFY)]
        #[qproperty(QString, nickname, READ, NOTIFY)]
        #[qproperty(QVariant, websites, READ, NOTIFY)]
        #[qproperty(QString, notes, READ, NOTIFY)]
        #[qproperty(QString, groups_text, READ, NOTIFY)]
        #[qproperty(QVariant, groups, READ, NOTIFY)]
        #[qproperty(QString, locked_note, READ, NOTIFY)]
        #[qproperty(QString, problem_field, READ, NOTIFY)]
        #[qproperty(QString, problem_id, READ, NOTIFY)]
        #[qproperty(QVariant, notice, READ, NOTIFY)]
        #[qproperty(bool, can_save, READ, NOTIFY)]
        #[qproperty(bool, changed, READ, NOTIFY)]
        #[qproperty(QString, state, READ, NOTIFY)]
        type ContactForm = super::ContactFormRust;

        /// Where somebody new is kept.
        #[qinvokable]
        fn set_place(self: Pin<&mut ContactForm>, index: i32);

        /// What a single field says.
        #[qinvokable]
        fn set_text(self: Pin<&mut ContactForm>, field: &QString, text: &QString);

        /// What a line of a list says.
        #[qinvokable]
        fn set_entry(self: Pin<&mut ContactForm>, list: &QString, id: &QString, text: &QString);

        /// What it is for.
        #[qinvokable]
        fn set_kind(self: Pin<&mut ContactForm>, list: &QString, id: &QString, kind: &QString);

        /// Another line.
        #[qinvokable]
        fn add_entry(self: Pin<&mut ContactForm>, list: &QString);

        /// One less.
        #[qinvokable]
        fn remove_entry(self: Pin<&mut ContactForm>, list: &QString, id: &QString);

        /// A part of a postal address.
        #[qinvokable]
        fn set_postal(self: Pin<&mut ContactForm>, id: &QString, part: &QString, text: &QString);

        /// Shows a field that was not there.
        #[qinvokable]
        fn add_field(self: Pin<&mut ContactForm>, chip: &QString);

        /// Into a group, or out of it.
        #[qinvokable]
        fn set_group(self: Pin<&mut ContactForm>, index: i32, on: bool);

        /// Saves it.
        #[qinvokable]
        fn save(self: Pin<&mut ContactForm>);

        /// Closes it; what was typed can be brought back from the toast.
        #[qinvokable]
        fn close(self: Pin<&mut ContactForm>);

        /// What is to become of a change from elsewhere.
        #[qinvokable]
        fn notice_acted(self: Pin<&mut ContactForm>, id: &QString);

        /// It is saved.
        #[qsignal]
        fn finished(self: Pin<&mut ContactForm>);

        /// Something is in the way: the keyboard goes there.
        #[qsignal]
        fn problem_raised(self: Pin<&mut ContactForm>);
    }

    impl cxx_qt::Threading for ContactForm {}
    impl cxx_qt::Initialize for ContactForm {}
}

/// The Rust side of `ContactForm`.
#[derive(Default)]
#[allow(clippy::struct_excessive_bools)] // one flag per property
pub struct ContactFormRust {
    window_title: QString,
    is_new: bool,
    starts_at: QString,
    keep_in: QString,
    places: QVariant,
    place_problem: QString,
    shared_text: QString,
    given: QString,
    family: QString,
    company: QString,
    job: QString,
    name_problem: QString,
    emails: QVariant,
    can_add_email: bool,
    email_note: QString,
    phones: QVariant,
    can_add_phone: bool,
    phone_note: QString,
    chips: QVariant,
    shown: QVariant,
    postals: QVariant,
    birthday: QString,
    birthday_problem: QString,
    nickname: QString,
    websites: QVariant,
    notes: QString,
    groups_text: QString,
    groups: QVariant,
    locked_note: QString,
    problem_field: QString,
    problem_id: QString,
    notice: QVariant,
    can_save: bool,
    changed: bool,
    state: QString,
    face: Face,
    /// What the debug log was told last.
    told: (&'static str, bool, bool),
    view: FormView,
}

impl cxx_qt::Initialize for qobject::ContactForm {
    fn initialize(mut self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_contact_form(thread.clone());
        hear(
            "ContactForm",
            |event| {
                matches!(
                    event,
                    ContactsEvent::Form(_)
                        | ContactsEvent::Saved { .. }
                        | ContactsEvent::NotSaved { .. }
                )
            },
            move |event| {
                thread
                    .queue(move |object| object.with(|view| view.apply(&event)))
                    .is_ok()
            },
        );
        // Empty, not undefined: only what differs is given to Qt after this.
        let mut object = self.as_mut().rust_mut();
        let first = Face::default();
        object.places = super::values::ToQt::to_qt(&first.places);
        object.emails = super::values::ToQt::to_qt(&first.emails);
        object.phones = super::values::ToQt::to_qt(&first.phones);
        object.chips = super::values::ToQt::to_qt(&first.chips);
        object.shown = super::values::ToQt::to_qt(&first.shown);
        object.postals = super::values::ToQt::to_qt(&first.postals);
        object.websites = super::values::ToQt::to_qt(&first.websites);
        object.groups = super::values::ToQt::to_qt(&first.groups);
        object.notice = super::values::ToQt::to_qt(&first.notice);
        self.refresh();
    }
}

impl qobject::ContactForm {
    /// Lets the view logic do something, then shows what came of it and does what follows.
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut FormView)) {
        call(&mut self.as_mut().rust_mut().view);
        self.as_mut().refresh();
        let effects = self.as_mut().rust_mut().view.take_effects();
        for does in effects {
            match does {
                Does::Finished => self.as_mut().finished(),
                Does::Raise => self.as_mut().problem_raised(),
                does => carry_out(does),
            }
        }
    }

    /// Shows the view as it is now.
    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        acting::with(|acting| self.as_mut().rust_mut().view.set_data(&acting.data.names()));
        let face = self.view.face(&Calendar::system(Timestamp::now()));
        show_face!(self, face, {
            window_title => window_title_changed,
            is_new => is_new_changed,
            starts_at => starts_at_changed,
            keep_in => keep_in_changed,
            places => places_changed,
            place_problem => place_problem_changed,
            shared_text => shared_text_changed,
            given => given_changed,
            family => family_changed,
            company => company_changed,
            job => job_changed,
            name_problem => name_problem_changed,
            emails => emails_changed,
            can_add_email => can_add_email_changed,
            email_note => email_note_changed,
            phones => phones_changed,
            can_add_phone => can_add_phone_changed,
            phone_note => phone_note_changed,
            chips => chips_changed,
            shown => shown_changed,
            postals => postals_changed,
            birthday => birthday_changed,
            birthday_problem => birthday_problem_changed,
            nickname => nickname_changed,
            websites => websites_changed,
            notes => notes_changed,
            groups_text => groups_text_changed,
            groups => groups_changed,
            locked_note => locked_note_changed,
            problem_field => problem_field_changed,
            problem_id => problem_id_changed,
            notice => notice_changed,
            can_save => can_save_changed,
            changed => changed_changed,
            state => state_changed,
        });
        let told = (
            self.face.state,
            self.face.can_save,
            !self.face.notice.text.is_empty(),
        );
        if self.told != told {
            tracing::debug!(
                state = told.0,
                can_save = told.1,
                notice = told.2,
                "contact form shown"
            );
            self.as_mut().rust_mut().told = told;
        }
    }

    fn set_place(self: Pin<&mut Self>, index: i32) {
        self.with(|view| view.set_place(index));
    }

    fn set_text(self: Pin<&mut Self>, field: &QString, text: &QString) {
        let field = field.to_string();
        let text = text.to_string();
        let calendar = Calendar::system(Timestamp::now());
        self.with(|view| view.set_text(&field, &text, &calendar));
    }

    fn set_entry(self: Pin<&mut Self>, list: &QString, id: &QString, text: &QString) {
        let list = list.to_string();
        let id = id.to_string();
        let text = text.to_string();
        self.with(|view| view.set_entry(&list, &id, &text));
    }

    fn set_kind(self: Pin<&mut Self>, list: &QString, id: &QString, kind: &QString) {
        let list = list.to_string();
        let id = id.to_string();
        let kind = kind.to_string();
        self.with(|view| view.set_kind(&list, &id, &kind));
    }

    fn add_entry(self: Pin<&mut Self>, list: &QString) {
        let list = list.to_string();
        self.with(|view| view.add_entry(&list));
    }

    fn remove_entry(self: Pin<&mut Self>, list: &QString, id: &QString) {
        let list = list.to_string();
        let id = id.to_string();
        self.with(|view| view.remove_entry(&list, &id));
    }

    fn set_postal(self: Pin<&mut Self>, id: &QString, part: &QString, text: &QString) {
        let id = id.to_string();
        let part = part.to_string();
        let text = text.to_string();
        self.with(|view| view.set_postal(&id, &part, &text));
    }

    fn add_field(self: Pin<&mut Self>, chip: &QString) {
        let chip = chip.to_string();
        self.with(|view| view.add_field(&chip));
    }

    fn set_group(self: Pin<&mut Self>, index: i32, on: bool) {
        self.with(|view| view.set_group(index, on));
    }

    fn save(self: Pin<&mut Self>) {
        let calendar = Calendar::system(Timestamp::now());
        self.with(|view| view.save(&calendar));
    }

    fn close(self: Pin<&mut Self>) {
        self.with(FormView::close);
    }

    fn notice_acted(self: Pin<&mut Self>, id: &QString) {
        let id = id.to_string();
        self.with(|view| view.notice_acted(&id));
    }

    /// The form of somebody, with the keyboard in a field.
    pub(crate) fn edit(self: Pin<&mut Self>, contact: ContactId, at: &'static str) {
        self.with(|view| view.edit(contact, at));
    }

    /// The form for somebody new.
    pub(crate) fn start_new(self: Pin<&mut Self>, new: NewContact) {
        self.with(|view| view.start_new(new));
    }

    /// Undo of "Changes discarded": the form again, with what was typed.
    pub(crate) fn again(self: Pin<&mut Self>, closed: ClosedForm) {
        self.with(|view| view.again(closed));
    }
}
