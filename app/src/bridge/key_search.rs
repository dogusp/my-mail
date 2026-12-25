//! `KeySearch`: the QML singleton of "Find a key for…" (ARCHITECTURE §9.18). What it shows and does is worked out in
//! `key_search_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use my_mail_core::{Event, Timestamp};

use super::desktop::parent_window;
use super::hub;
use super::key_search_view::{Effect, Face, KeySearchView};
use super::sign_in::send;
use super::values::{ToQt, show_face};
use super::when::Calendar;
use crate::context;
use crate::dispatch::Delivery;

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
        #[qproperty(QString, title, READ, NOTIFY)]
        #[qproperty(QString, message, READ, NOTIFY)]
        #[qproperty(QString, places, READ, NOTIFY)]
        #[qproperty(bool, busy, READ, NOTIFY)]
        #[qproperty(QString, result, READ, NOTIFY)]
        #[qproperty(QString, result_note, READ, NOTIFY)]
        #[qproperty(bool, found, READ, NOTIFY)]
        #[qproperty(QString, look_text, READ, NOTIFY)]
        #[qproperty(QString, file_problem, READ, NOTIFY)]
        type KeySearch = super::KeySearchRust;

        /// For this person. Asks nobody.
        #[qinvokable]
        fn open(self: Pin<&mut KeySearch>, address: &QString, name: &QString);

        /// The panel is closed.
        #[qinvokable]
        fn close(self: Pin<&mut KeySearch>);

        /// Asks the person's mail domain and the public list.
        #[qinvokable]
        fn look(self: Pin<&mut KeySearch>);

        /// Keeps the key that was found.
        #[qinvokable]
        fn use_found(self: Pin<&mut KeySearch>);

        /// Lets the user choose a file with the person's key.
        #[qinvokable]
        fn choose_file(self: Pin<&mut KeySearch>);

        /// The key is here: the panel closes.
        #[qsignal]
        fn finished(self: Pin<&mut KeySearch>);
    }

    impl cxx_qt::Threading for KeySearch {}
    impl cxx_qt::Initialize for KeySearch {}
}

/// The Rust side of `KeySearch`.
pub struct KeySearchRust {
    title: QString,
    message: QString,
    places: QString,
    busy: bool,
    result: QString,
    result_note: QString,
    found: bool,
    look_text: QString,
    file_problem: QString,
    face: Face,
    view: KeySearchView,
}

impl Default for KeySearchRust {
    fn default() -> Self {
        let face = Face::default();
        Self {
            title: face.title.to_qt(),
            message: face.message.to_qt(),
            places: face.places.to_qt(),
            busy: face.busy.to_qt(),
            result: face.result.to_qt(),
            result_note: face.result_note.to_qt(),
            found: face.found.to_qt(),
            look_text: face.look_text.to_qt(),
            file_problem: face.file_problem.to_qt(),
            face,
            view: KeySearchView::default(),
        }
    }
}

impl cxx_qt::Initialize for qobject::KeySearch {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        let Some(context) = context::get() else {
            tracing::error!("KeySearch created without an application context; it stays empty");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !matches!(event, Event::Keys(_) | Event::FileChosen { .. }) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            match thread.queue(move |search| search.with(|view, now| view.apply(&event, now))) {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
    }
}

impl qobject::KeySearch {
    /// Lets the view logic do something, then shows what came of it.
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut KeySearchView, &Calendar)) {
        let calendar = Calendar::system(Timestamp::now());
        call(&mut self.as_mut().rust_mut().view, &calendar);
        let effects = self.as_mut().rust_mut().view.take_effects();
        let next = self.view.face();
        show_face!(self, next, {
            title => title_changed,
            message => message_changed,
            places => places_changed,
            busy => busy_changed,
            result => result_changed,
            result_note => result_note_changed,
            found => found_changed,
            look_text => look_text_changed,
            file_problem => file_problem_changed,
        });
        for effect in effects {
            match effect {
                Effect::Send(command) => send(command),
                Effect::Tell(notice) => hub::tell(notice),
                Effect::Finished => self.as_mut().finished(),
            }
        }
    }

    fn open(self: Pin<&mut Self>, address: &QString, name: &QString) {
        let (address, name) = (address.to_string(), name.to_string());
        self.with(|view, _| view.open(&address, &name));
    }

    fn close(self: Pin<&mut Self>) {
        self.with(|view, _| view.close());
    }

    fn look(self: Pin<&mut Self>) {
        self.with(|view, _| view.look());
    }

    fn use_found(self: Pin<&mut Self>) {
        self.with(|view, _| view.use_found());
    }

    fn choose_file(self: Pin<&mut Self>) {
        self.with(|view, _| view.choose_file(parent_window()));
    }
}
