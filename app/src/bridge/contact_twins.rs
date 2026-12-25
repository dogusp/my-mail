//! `ContactTwins`: the QML singleton of "Find duplicates…" (DESIGN §3.38). What it shows is worked out in `contact_twins_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::Timestamp;
use my_mail_core::contacts::ContactsEvent;

use super::acting;
use super::contact_twins_view::{Face, TwinsView};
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
        #[qproperty(QString, title, READ, NOTIFY)]
        #[qproperty(QString, count_text, READ, NOTIFY)]
        #[qproperty(QVariant, left, READ, NOTIFY)]
        #[qproperty(QVariant, right, READ, NOTIFY)]
        #[qproperty(QString, together_text, READ, NOTIFY)]
        #[qproperty(QString, loss_text, READ, NOTIFY)]
        type ContactTwins = super::ContactTwinsRust;

        /// Makes one of the two.
        #[qinvokable]
        fn join(self: Pin<&mut ContactTwins>);

        /// They are two, and are not offered again.
        #[qinvokable]
        fn keep_apart(self: Pin<&mut ContactTwins>);

        /// Not now.
        #[qinvokable]
        fn later(self: Pin<&mut ContactTwins>);

        /// There are no more of them.
        #[qsignal]
        fn finished(self: Pin<&mut ContactTwins>);

        /// There are none; the toast says so.
        #[qsignal]
        fn nothing_found(self: Pin<&mut ContactTwins>);
    }

    impl cxx_qt::Threading for ContactTwins {}
    impl cxx_qt::Initialize for ContactTwins {}
}

/// The Rust side of `ContactTwins`.
#[derive(Default)]
pub struct ContactTwinsRust {
    title: QString,
    count_text: QString,
    left: QVariant,
    right: QVariant,
    together_text: QString,
    loss_text: QString,
    face: Face,
    view: TwinsView,
}

impl cxx_qt::Initialize for qobject::ContactTwins {
    fn initialize(mut self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_contact_twins(thread.clone());
        hear(
            "ContactTwins",
            |event| matches!(event, ContactsEvent::Twins(_)),
            move |event| {
                thread
                    .queue(move |object| object.with(|view| view.apply(&event)))
                    .is_ok()
            },
        );
        // Empty, not undefined: only what differs is given to Qt after this.
        let mut object = self.as_mut().rust_mut();
        let first = Face::default();
        object.left = super::values::ToQt::to_qt(&first.left);
        object.right = super::values::ToQt::to_qt(&first.right);
        self.refresh();
    }
}

impl qobject::ContactTwins {
    /// Lets the view logic do something, then shows what came of it and does what follows.
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut TwinsView)) {
        call(&mut self.as_mut().rust_mut().view);
        self.as_mut().refresh();
        let effects = self.as_mut().rust_mut().view.take_effects();
        for does in effects {
            match does {
                Does::Finished => self.as_mut().finished(),
                Does::NoTwins => {
                    carry_out(Does::NoTwins);
                    self.as_mut().nothing_found();
                }
                does => carry_out(does),
            }
        }
    }

    /// Shows the view as it is now.
    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        acting::with(|acting| self.as_mut().rust_mut().view.set_data(&acting.data.names()));
        let face = self.view.face(&Calendar::system(Timestamp::now()));
        show_face!(self, face, {
            title => title_changed,
            count_text => count_text_changed,
            left => left_changed,
            right => right_changed,
            together_text => together_text_changed,
            loss_text => loss_text_changed,
        });
    }

    fn join(self: Pin<&mut Self>) {
        self.with(TwinsView::join);
    }

    fn keep_apart(self: Pin<&mut Self>) {
        self.with(TwinsView::keep_apart);
    }

    fn later(self: Pin<&mut Self>) {
        self.with(TwinsView::later);
    }

    /// Looks for them.
    pub(crate) fn open(self: Pin<&mut Self>) {
        self.with(TwinsView::open);
    }
}
