//! `ContactDetails`: the QML singleton of the page at the right (DESIGN §3.37): a person, a group, somebody of a directory. What it shows is
//! worked out in `contact_details_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::contacts::{ContactsEvent, DirectoryPerson, Opened};
use my_mail_core::{AccountId, Timestamp};

use super::acting;
use super::contact_details_view::{DetailsView, Face};
use super::contacts_doing::{Does, carry_out, hear};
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
        #[qproperty(QString, initials, READ, NOTIFY)]
        #[qproperty(QString, name, READ, NOTIFY)]
        #[qproperty(QString, subtitle, READ, NOTIFY)]
        #[qproperty(bool, favourite, READ, NOTIFY)]
        #[qproperty(QString, star_text, READ, NOTIFY)]
        #[qproperty(QString, star_tip, READ, NOTIFY)]
        #[qproperty(QVariant, toolbar, READ, NOTIFY)]
        #[qproperty(QVariant, actions, READ, NOTIFY)]
        #[qproperty(QVariant, fields, READ, NOTIFY)]
        #[qproperty(QVariant, lately, READ, NOTIFY)]
        #[qproperty(bool, lately_known, READ, NOTIFY)]
        #[qproperty(QString, foot, READ, NOTIFY)]
        #[qproperty(QString, foot_action, READ, NOTIFY)]
        #[qproperty(QVariant, notices, READ, NOTIFY)]
        #[qproperty(bool, locked, READ, NOTIFY)]
        #[qproperty(QString, lock_text, READ, NOTIFY)]
        #[qproperty(QString, spoken_name, READ, NOTIFY)]
        #[qproperty(QVariant, menu, READ, NOTIFY)]
        #[qproperty(QString, what, READ, NOTIFY)]
        type ContactDetails = super::ContactDetailsRust;

        /// A button of the toolbar, or under the name.
        #[qinvokable]
        fn act(self: Pin<&mut ContactDetails>, id: &QString);

        /// What a field leads to: a mail, a page.
        #[qinvokable]
        fn act_field(self: Pin<&mut ContactDetails>, index: i32);

        /// Puts what a field says on the clipboard.
        #[qinvokable]
        fn copy_field(self: Pin<&mut ContactDetails>, index: i32);

        /// Opens one of the last things there were.
        #[qinvokable]
        fn open_lately(self: Pin<&mut ContactDetails>, index: i32);

        /// Fills the menu under a button of the toolbar.
        #[qinvokable]
        fn open_menu(self: Pin<&mut ContactDetails>, id: &QString);

        /// Does what the menu offers.
        #[qinvokable]
        fn run_menu(self: Pin<&mut ContactDetails>, command: &QString);

        /// A button of a notice.
        #[qinvokable]
        fn notice_acted(self: Pin<&mut ContactDetails>, notice: &QString, id: &QString);

        /// The star.
        #[qinvokable]
        fn toggle_favourite(self: Pin<&mut ContactDetails>);

        /// Shows somebody of several accounts as several again.
        #[qinvokable]
        fn separate(self: Pin<&mut ContactDetails>);

        /// Who was shown is gone.
        #[qsignal]
        fn finished(self: Pin<&mut ContactDetails>);

        /// Words for screen readers.
        #[qsignal]
        fn announcement(self: Pin<&mut ContactDetails>, text: QString);

        /// The form is filled.
        #[qsignal]
        fn edit_requested(self: Pin<&mut ContactDetails>);

        /// "Groups…" is filled.
        #[qsignal]
        fn groups_requested(self: Pin<&mut ContactDetails>);

        /// "Add people…" is filled.
        #[qsignal]
        fn people_requested(self: Pin<&mut ContactDetails>);

        /// There are duplicates to look at.
        #[qsignal]
        fn twins_requested(self: Pin<&mut ContactDetails>);
    }

    impl cxx_qt::Threading for ContactDetails {}
    impl cxx_qt::Initialize for ContactDetails {}
}

/// The Rust side of `ContactDetails`.
#[derive(Default)]
pub struct ContactDetailsRust {
    initials: QString,
    name: QString,
    subtitle: QString,
    favourite: bool,
    star_text: QString,
    star_tip: QString,
    toolbar: QVariant,
    actions: QVariant,
    fields: QVariant,
    lately: QVariant,
    lately_known: bool,
    foot: QString,
    foot_action: QString,
    notices: QVariant,
    locked: bool,
    lock_text: QString,
    spoken_name: QString,
    menu: QVariant,
    what: QString,
    face: Face,
    /// What the debug log was told last.
    told: (&'static str, usize, bool),
    view: DetailsView,
}

impl cxx_qt::Initialize for qobject::ContactDetails {
    fn initialize(mut self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_contact_details(thread.clone());
        hear(
            "ContactDetails",
            |event| matches!(event, ContactsEvent::Pane(_) | ContactsEvent::Page(_)),
            move |event| {
                thread
                    .queue(move |object| object.with(|view| view.apply(&event)))
                    .is_ok()
            },
        );
        // Empty, not undefined: only what differs is given to Qt after this.
        let mut object = self.as_mut().rust_mut();
        let first = Face::default();
        object.toolbar = super::values::ToQt::to_qt(&first.toolbar);
        object.actions = super::values::ToQt::to_qt(&first.actions);
        object.fields = super::values::ToQt::to_qt(&first.fields);
        object.lately = super::values::ToQt::to_qt(&first.lately);
        object.notices = super::values::ToQt::to_qt(&first.notices);
        object.menu = super::values::ToQt::to_qt(&first.menu);
        self.refresh();
    }
}

impl qobject::ContactDetails {
    /// Lets the view logic do something, then shows what came of it and does what follows.
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut DetailsView)) {
        call(&mut self.as_mut().rust_mut().view);
        self.as_mut().refresh();
        let effects = self.as_mut().rust_mut().view.take_effects();
        for does in effects {
            match does {
                Does::Finished => self.as_mut().finished(),
                Does::Announce(text) => self.as_mut().announcement(QString::from(&text)),
                does => carry_out(does),
            }
        }
    }

    /// Shows the view as it is now.
    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        acting::with(|acting| self.as_mut().rust_mut().view.set_data(&acting.data.names()));
        let now = Timestamp::now();
        let face = self.view.face(now, &Calendar::system(now));
        show_face!(self, face, {
            initials => initials_changed,
            name => name_changed,
            subtitle => subtitle_changed,
            favourite => favourite_changed,
            star_text => star_text_changed,
            star_tip => star_tip_changed,
            toolbar => toolbar_changed,
            actions => actions_changed,
            fields => fields_changed,
            lately => lately_changed,
            lately_known => lately_known_changed,
            foot => foot_changed,
            foot_action => foot_action_changed,
            notices => notices_changed,
            locked => locked_changed,
            lock_text => lock_text_changed,
            spoken_name => spoken_name_changed,
            menu => menu_changed,
            what => what_changed,
        });
        let told = (self.face.what, self.face.fields.len(), self.face.favourite);
        if self.told != told {
            tracing::debug!(
                what = told.0,
                fields = told.1,
                favourite = told.2,
                "contact page shown"
            );
            self.as_mut().rust_mut().told = told;
        }
    }

    fn act(self: Pin<&mut Self>, id: &QString) {
        let id = id.to_string();
        self.with(|view| view.act(&id));
    }

    fn act_field(self: Pin<&mut Self>, index: i32) {
        let calendar = Calendar::system(Timestamp::now());
        self.with(|view| view.act_field(index, &calendar));
    }

    fn copy_field(self: Pin<&mut Self>, index: i32) {
        let calendar = Calendar::system(Timestamp::now());
        self.with(|view| view.copy_field(index, &calendar));
    }

    fn open_lately(self: Pin<&mut Self>, index: i32) {
        let calendar = Calendar::system(Timestamp::now());
        self.with(|view| view.open_lately(index, &calendar));
    }

    fn open_menu(self: Pin<&mut Self>, id: &QString) {
        let id = id.to_string();
        self.with(|view| view.open_menu(&id));
    }

    fn run_menu(self: Pin<&mut Self>, command: &QString) {
        let command = command.to_string();
        self.with(|view| view.run_menu(&command));
    }

    fn notice_acted(self: Pin<&mut Self>, notice: &QString, id: &QString) {
        let notice = notice.to_string();
        let id = id.to_string();
        self.with(|view| view.notice_acted(&notice, &id));
    }

    fn toggle_favourite(self: Pin<&mut Self>) {
        self.with(DetailsView::toggle_favourite);
    }

    fn separate(self: Pin<&mut Self>) {
        self.with(DetailsView::separate);
    }

    /// Somebody else is to be shown.
    pub(crate) fn open(self: Pin<&mut Self>, opened: Opened) {
        self.with(|view| view.open(opened));
    }

    /// Somebody a directory gave.
    pub(crate) fn open_directory(
        self: Pin<&mut Self>,
        account: AccountId,
        company: String,
        person: DirectoryPerson,
    ) {
        self.with(|view| view.open_directory(account, company, person));
    }

    /// Nobody is chosen.
    pub(crate) fn leave(self: Pin<&mut Self>) {
        self.with(DetailsView::leave);
    }
}
