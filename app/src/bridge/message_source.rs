//! `MessageSource`: the QML singleton behind "View source" and "Save as file…" (ARCHITECTURE §9.6,
//! DESIGN §3.12). What it does is worked out in `message_source_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use my_mail_core::{Event, MessageId, ReadingEvent};

use super::desktop::parent_window;
use super::message_source_view::{Effect, Face, SourceView};
use super::sign_in::send;
use super::{acting, hub};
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
        #[qproperty(QString, state, READ, NOTIFY)]
        #[qproperty(QString, text, READ, NOTIFY)]
        #[qproperty(QString, note, READ, NOTIFY)]
        #[qproperty(QString, problem, READ, NOTIFY)]
        type MessageSource = super::MessageSourceRust;

        /// Asks again after a failure.
        #[qinvokable]
        fn try_again(self: Pin<&mut MessageSource>);

        /// The window is closed: nothing of the message is kept.
        #[qinvokable]
        fn close(self: Pin<&mut MessageSource>);
    }

    impl cxx_qt::Threading for MessageSource {}
    impl cxx_qt::Initialize for MessageSource {}
}

/// The Rust side of `MessageSource`.
#[derive(Default)]
pub struct MessageSourceRust {
    state: QString,
    text: QString,
    note: QString,
    problem: QString,
    face: Face,
    /// The server of the message that was opened or saved last, for the words of what goes wrong.
    whose: String,
    view: SourceView,
}

impl cxx_qt::Initialize for qobject::MessageSource {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_message_source(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!(
                "MessageSource created without an application context: it shows nothing"
            );
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !matches!(
                event,
                Event::FileChosen { .. }
                    | Event::Reading(
                        ReadingEvent::Source { .. } | ReadingEvent::MessageSaved { .. }
                    )
            ) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            match thread.queue(move |source| {
                let whose = source.whose.clone();
                source.with(|view| view.apply(&event, &whose));
            }) {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
    }
}

impl qobject::MessageSource {
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut SourceView) -> Option<Effect>) {
        let effect = call(&mut self.as_mut().rust_mut().view);
        self.show();
        match effect {
            Some(Effect::Send(command)) => send(command),
            Some(Effect::Tell(notice)) => hub::tell(notice),
            None => {}
        }
    }

    fn show(mut self: Pin<&mut Self>) {
        let next = self.view.face().clone();
        let before = std::mem::replace(&mut self.as_mut().rust_mut().face, next.clone());
        if before.text != next.text {
            self.as_mut().rust_mut().text = QString::from(&next.text);
            self.as_mut().text_changed();
        }
        if before.note != next.note {
            self.as_mut().rust_mut().note = QString::from(next.note);
            self.as_mut().note_changed();
        }
        if before.problem != next.problem {
            self.as_mut().rust_mut().problem = QString::from(&next.problem);
            self.as_mut().problem_changed();
        }
        // Last, so that what a view shows for it is there already.
        if before.state != next.state {
            tracing::debug!(state = next.state, "message source");
            self.as_mut().rust_mut().state = QString::from(next.state);
            self.state_changed();
        }
    }

    /// Both are about a message that is chosen or read, so its account is the chosen one.
    fn note_server(self: Pin<&mut Self>) {
        self.rust_mut().whose = acting::with(|acting| {
            let account = acting.account(true);
            acting.data.server_name(account).to_owned()
        });
    }

    pub(crate) fn open(mut self: Pin<&mut Self>, message: MessageId) {
        self.as_mut().note_server();
        self.with(|view| Some(view.open(message)));
    }

    pub(crate) fn save(mut self: Pin<&mut Self>, message: MessageId, subject: &str) {
        self.as_mut().note_server();
        self.with(|view| view.save(message, subject, parent_window()));
    }

    fn try_again(self: Pin<&mut Self>) {
        self.with(SourceView::try_again);
    }

    fn close(self: Pin<&mut Self>) {
        self.with(SourceView::close);
    }
}
