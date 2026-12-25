//! `EventWords`: the text of an event being written, as the editor of the writing window takes it (ARCHITECTURE §9.14): there is no
//! signature and no quote. The text goes to the core a moment after something was typed, and before the form is sent or closed.

use core::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QByteArray, QString};

use super::clock;
use super::event_desk::{self as desk, FormId, WordsFace};
use super::event_forms::{form_of, run};
use super::hub;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qbytearray.h");
        /// The bytes of a picture.
        type QByteArray = cxx_qt_lib::QByteArray;
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qproperty(QString, form_id, READ, WRITE = put_form_id, NOTIFY)]
        #[qproperty(QString, body_html, READ = body_html, NOTIFY)]
        #[qproperty(QString, signature_html, READ, CONSTANT)]
        #[qproperty(QString, quote_html, READ, CONSTANT)]
        #[qproperty(bool, held, READ, NOTIFY)]
        #[qproperty(bool, has_signature, READ, CONSTANT)]
        #[qproperty(bool, has_quote, READ, CONSTANT)]
        #[qproperty(bool, quote_shown, READ, CONSTANT)]
        #[qproperty(QString, quote_intro, READ, CONSTANT)]
        #[qproperty(QString, quote_missing, READ, CONSTANT)]
        type EventWords = super::EventWordsRust;

        /// Which form it is.
        fn put_form_id(self: Pin<&mut EventWords>, id: QString);

        /// What the editor starts with.
        fn body_html(self: &EventWords) -> QString;

        /// `body` is to be read again.
        #[qsignal]
        fn content_replaced(self: Pin<&mut EventWords>, part: QString);

        /// The text is wanted: the view answers with `setContent`.
        #[qsignal]
        fn content_wanted(self: Pin<&mut EventWords>);

        /// Never: the text of an event speaks of no files.
        #[qsignal]
        fn mention_found(self: Pin<&mut EventWords>, words: QString);

        /// Never: my-mail puts no pictures into an event.
        #[qsignal]
        fn picture_ready(self: Pin<&mut EventWords>, name: QString, bytes: QByteArray, place: bool);

        /// The user changed it.
        #[qinvokable]
        fn edited(self: Pin<&mut EventWords>, part: &QString);

        /// Of what was pasted only the words came.
        #[qinvokable]
        fn pasted_in_part(self: Pin<&mut EventWords>, part: &QString);

        /// The text, as the editor has it.
        #[qinvokable]
        fn set_content(
            self: Pin<&mut EventWords>,
            body: &QString,
            signature: &QString,
            quote: &QString,
        );

        /// There is no quote.
        #[qinvokable]
        fn set_quote_shown(self: Pin<&mut EventWords>, shown: bool);

        /// Files and pictures of the clipboard are not taken.
        #[qinvokable]
        fn take_clipboard(self: Pin<&mut EventWords>, primary: bool);

        /// The same.
        #[qinvokable]
        fn attach_picture(self: Pin<&mut EventWords>, name: &QString);

        /// Opens a link of the text in the browser.
        #[qinvokable]
        fn open_link(self: Pin<&mut EventWords>, target: &QString);
    }

    impl cxx_qt::Threading for EventWords {}
    impl cxx_qt::Initialize for EventWords {}
}

/// Nothing was typed for this long: the text goes to the core.
const REST: Duration = Duration::from_secs(1);

/// The Rust side of `EventWords`.
#[derive(Default)]
#[allow(clippy::struct_excessive_bools)] // one field for each QML property
pub struct EventWordsRust {
    form_id: QString,
    signature_html: QString,
    quote_html: QString,
    held: bool,
    has_signature: bool,
    has_quote: bool,
    quote_shown: bool,
    quote_intro: QString,
    quote_missing: QString,
    of: Option<FormId>,
    /// Goes up with every change, for the thread that waits until there is none.
    changes: Arc<AtomicU64>,
    is_waiting: bool,
}

impl cxx_qt::Initialize for qobject::EventWords {
    fn initialize(self: Pin<&mut Self>) {
        hub::attach_event_words(self.qt_thread());
    }
}

impl qobject::EventWords {
    fn put_form_id(mut self: Pin<&mut Self>, id: QString) {
        if self.form_id == id {
            return;
        }
        self.as_mut().rust_mut().of = form_of(&id);
        self.as_mut().rust_mut().form_id = id;
        self.as_mut().form_id_changed();
        self.as_mut().refresh();
        self.body_html_changed();
    }

    fn face(&self) -> Option<WordsFace> {
        let form = self.of?;
        desk::with(|desk| desk.words(form))
    }

    fn body_html(&self) -> QString {
        QString::from(&self.face().unwrap_or_default().html)
    }

    /// Whether it can be written to now; that of a closed form stays as it is.
    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        let Some(held) = self.face().map(|face| face.held) else {
            return;
        };
        if self.held != held {
            self.as_mut().rust_mut().held = held;
            self.held_changed();
        }
    }

    /// The core has other words for it.
    pub(crate) fn load(mut self: Pin<&mut Self>, form: FormId) {
        if self.of == Some(form) {
            self.as_mut().refresh();
            self.as_mut().body_html_changed();
            self.content_replaced(QString::from("body"));
        }
    }

    fn edited(mut self: Pin<&mut Self>, _part: &QString) {
        let Some(form) = self.of else {
            return;
        };
        if !desk::with(|desk| desk.edited(form)) {
            return;
        }
        self.changes.fetch_add(1, Ordering::Relaxed);
        if !std::mem::replace(&mut self.as_mut().rust_mut().is_waiting, true) {
            self.wait_for_rest();
        }
    }

    /// Asks for the text once nothing was typed for a moment.
    fn wait_for_rest(self: Pin<&mut Self>) {
        let (thread, changes) = (self.qt_thread(), Arc::clone(&self.changes));
        let mut last = (changes.load(Ordering::Relaxed), Instant::now());
        let started = clock::every_second(move || {
            let now = changes.load(Ordering::Relaxed);
            if now != last.0 {
                last = (now, Instant::now());
                return true;
            }
            if last.1.elapsed() < REST {
                return true;
            }
            let asked = thread.queue(Self::rested);
            if asked.is_err() {
                tracing::debug!("the window of an event is gone; its text was taken before");
            }
            false
        });
        if let Err(error) = started {
            tracing::warn!(%error, "the text of an event is kept only when its window closes");
        }
    }

    fn rested(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().is_waiting = false;
        let is_edited = self
            .of
            .is_some_and(|form| desk::with(|desk| desk.is_edited(form)));
        if is_edited {
            self.content_wanted();
        }
    }

    fn pasted_in_part(self: Pin<&mut Self>, part: &QString) {
        self.edited(part);
    }

    fn set_content(self: Pin<&mut Self>, body: &QString, _signature: &QString, _quote: &QString) {
        if let Some(form) = self.of {
            let body = body.to_string();
            run(|desk| desk.content(form, &body));
        }
    }

    fn set_quote_shown(self: Pin<&mut Self>, _shown: bool) {}

    fn take_clipboard(self: Pin<&mut Self>, _primary: bool) {
        tracing::debug!("an event takes no pictures and files from the clipboard yet");
    }

    fn attach_picture(self: Pin<&mut Self>, _name: &QString) {
        tracing::debug!("an event has no files yet");
    }

    fn open_link(self: Pin<&mut Self>, target: &QString) {
        hub::open_web_link(target.to_string());
    }
}
