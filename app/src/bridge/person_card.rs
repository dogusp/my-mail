//! `PersonCard`: the QML singleton of the small card of whoever has an address (DESIGN §3.38). What it shows is worked out in
//! `person_card_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::Timestamp;
use my_mail_core::contacts::ContactsEvent;

use super::contacts_doing::{Does, carry_out, hear};
use super::person_card_view::{CardView, Face};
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
        #[qproperty(QVariant, rows, READ, NOTIFY)]
        #[qproperty(QVariant, actions, READ, NOTIFY)]
        #[qproperty(QVariant, foot, READ, NOTIFY)]
        #[qproperty(QVariant, menu, READ, NOTIFY)]
        type PersonCard = super::PersonCardRust;

        /// Whoever has this address, in a message of this account.
        #[qinvokable]
        fn open_for(
            self: Pin<&mut PersonCard>,
            address: &QString,
            name: &QString,
            account: &QString,
        );

        /// A button of it, or the star.
        #[qinvokable]
        fn act(self: Pin<&mut PersonCard>, id: &QString);

        /// Fills the menu under More.
        #[qinvokable]
        fn open_menu(self: Pin<&mut PersonCard>, id: &QString);

        /// Does what the menu offers.
        #[qinvokable]
        fn run_menu(self: Pin<&mut PersonCard>, command: &QString);

        /// It is not shown any more.
        #[qinvokable]
        fn close(self: Pin<&mut PersonCard>);

        /// It is known who that is: the card opens.
        #[qsignal]
        fn ready(self: Pin<&mut PersonCard>);

        /// What was pressed leads somewhere else.
        #[qsignal]
        fn finished(self: Pin<&mut PersonCard>);
    }

    impl cxx_qt::Threading for PersonCard {}
    impl cxx_qt::Initialize for PersonCard {}
}

/// The Rust side of `PersonCard`.
#[derive(Default)]
pub struct PersonCardRust {
    initials: QString,
    name: QString,
    subtitle: QString,
    favourite: bool,
    star_text: QString,
    rows: QVariant,
    actions: QVariant,
    foot: QVariant,
    menu: QVariant,
    face: Face,
    view: CardView,
}

impl cxx_qt::Initialize for qobject::PersonCard {
    fn initialize(mut self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hear(
            "PersonCard",
            |event| matches!(event, ContactsEvent::Card(_)),
            move |event| {
                thread
                    .queue(move |object| object.with(|view| view.apply(&event)))
                    .is_ok()
            },
        );
        // Empty, not undefined: only what differs is given to Qt after this.
        let mut object = self.as_mut().rust_mut();
        let first = Face::default();
        object.rows = super::values::ToQt::to_qt(&first.rows);
        object.actions = super::values::ToQt::to_qt(&first.actions);
        object.foot = super::values::ToQt::to_qt(&first.foot);
        object.menu = super::values::ToQt::to_qt(&first.menu);
        self.refresh();
    }
}

impl qobject::PersonCard {
    /// Lets the view logic do something, then shows what came of it and does what follows.
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut CardView)) {
        call(&mut self.as_mut().rust_mut().view);
        self.as_mut().refresh();
        let effects = self.as_mut().rust_mut().view.take_effects();
        for does in effects {
            match does {
                Does::Finished => self.as_mut().finished(),
                Does::Ready => {
                    tracing::debug!(actions = self.face.actions.len(), "person card shown");
                    self.as_mut().ready();
                }
                does => carry_out(does),
            }
        }
    }

    /// Shows the view as it is now.
    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        let now = Timestamp::now();
        let face = self.view.face(now, &Calendar::system(now));
        show_face!(self, face, {
            initials => initials_changed,
            name => name_changed,
            subtitle => subtitle_changed,
            favourite => favourite_changed,
            star_text => star_text_changed,
            rows => rows_changed,
            actions => actions_changed,
            foot => foot_changed,
            menu => menu_changed,
        });
    }

    fn open_for(self: Pin<&mut Self>, address: &QString, name: &QString, account: &QString) {
        let address = address.to_string();
        let name = name.to_string();
        let account = account.to_string();
        self.with(|view| view.open_for(&address, &name, &account));
    }

    fn act(self: Pin<&mut Self>, id: &QString) {
        let id = id.to_string();
        self.with(|view| view.act(&id));
    }

    fn open_menu(self: Pin<&mut Self>, id: &QString) {
        let id = id.to_string();
        self.with(|view| view.open_menu(&id));
    }

    fn run_menu(self: Pin<&mut Self>, command: &QString) {
        let command = command.to_string();
        self.with(|view| view.run_menu(&command));
    }

    fn close(self: Pin<&mut Self>) {
        self.with(CardView::close);
    }
}
