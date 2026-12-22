//! `AgendaDetails`: the QML singleton for the event chosen in the agenda (ARCHITECTURE §9.10). What it
//! shows is worked out in `agenda_details_view.rs`.

use core::pin::Pin;

use cxx::UniquePtr;
use cxx_qt::casting::Upcast;
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use my_mail_core::{AgendaEvent, Command, Event, EventKey, Timestamp};

use super::agenda_details_view::{DetailsView, Effect, Face};
use super::agenda_text::PEOPLE;
use super::compose;
use super::desktop::ffi::copy_to_clipboard;
use super::desktop::parent_window;
use super::hub;
use super::reading_part::qobject::{ReadingPart, new_reading_part};
use super::sign_in::send;
use super::when::Calendar;
use crate::context;
use crate::dispatch::Delivery;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!(<QtCore/QAbstractListModel>);
        /// Qt's base class of list models.
        type QAbstractListModel = crate::bridge::reading_part::qobject::QAbstractListModel;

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
        #[qproperty(QString, title, READ, NOTIFY)]
        #[qproperty(QString, when_text, READ, NOTIFY)]
        #[qproperty(QString, place_text, READ, NOTIFY)]
        #[qproperty(bool, online, READ, NOTIFY)]
        #[qproperty(QString, repeats_text, READ, NOTIFY)]
        #[qproperty(bool, joinable, READ, NOTIFY)]
        #[qproperty(QString, people_text, READ, NOTIFY)]
        #[qproperty(*mut QAbstractListModel, people, READ, CONSTANT)]
        #[qproperty(QString, preview, READ, NOTIFY)]
        #[qproperty(bool, can_mail_everyone, READ, NOTIFY)]
        #[qproperty(bool, can_open_in_browser, READ, NOTIFY)]
        type AgendaDetails = super::AgendaDetailsRust;

        /// Joins the meeting.
        #[qinvokable]
        fn join(self: Pin<&mut AgendaDetails>);

        /// Puts the link to join it on the clipboard.
        #[qinvokable]
        fn copy_link(self: Pin<&mut AgendaDetails>);

        /// A new mail to everybody in it but the user.
        #[qinvokable]
        fn mail_everyone(self: Pin<&mut AgendaDetails>);

        /// Opens the event in Outlook on the web.
        #[qinvokable]
        fn open_in_browser(self: Pin<&mut AgendaDetails>);

        /// Another event is shown.
        #[qsignal]
        fn replaced(self: Pin<&mut AgendaDetails>);

        /// Words for screen readers.
        #[qsignal]
        fn announcement(self: Pin<&mut AgendaDetails>, text: QString);
    }

    impl cxx_qt::Threading for AgendaDetails {}
    impl cxx_qt::Initialize for AgendaDetails {}
}

/// The Rust side of `AgendaDetails`.
#[allow(clippy::struct_excessive_bools)] // one flag per property
pub struct AgendaDetailsRust {
    state: QString,
    title: QString,
    when_text: QString,
    place_text: QString,
    online: bool,
    repeats_text: QString,
    joinable: bool,
    people_text: QString,
    people: *mut qobject::QAbstractListModel,
    preview: QString,
    can_mail_everyone: bool,
    can_open_in_browser: bool,
    /// What `people` points at: it lives as long as this object.
    people_model: UniquePtr<ReadingPart>,
    face: Face,
    view: DetailsView,
}

impl Default for AgendaDetailsRust {
    fn default() -> Self {
        let view = DetailsView::default();
        let face = view.face(&Calendar::system(Timestamp::now()));
        let mut people_model = new_reading_part();
        let mut people = std::ptr::null_mut();
        if let Some(mut model) = people_model.as_mut() {
            model.as_mut().set_roles(PEOPLE);
            let model: &ReadingPart = &model;
            let base: *const qobject::QAbstractListModel =
                Upcast::<qobject::QAbstractListModel>::upcast(model);
            people = base.cast_mut();
        }
        Self {
            state: QString::from(face.state),
            title: QString::default(),
            when_text: QString::default(),
            place_text: QString::default(),
            online: false,
            repeats_text: QString::default(),
            joinable: false,
            people_text: QString::default(),
            people,
            preview: QString::default(),
            can_mail_everyone: false,
            can_open_in_browser: false,
            people_model,
            face,
            view,
        }
    }
}

impl cxx_qt::Initialize for qobject::AgendaDetails {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_agenda_details(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!("AgendaDetails created without an application context; it stays empty");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            let Event::Agenda(
                event @ (AgendaEvent::Agenda(_)
                | AgendaEvent::Details(_)
                | AgendaEvent::DetailsGone { .. }),
            ) = event
            else {
                return Delivery::Delivered;
            };
            let event = event.clone();
            let shown = thread.queue(move |details| {
                details.with(|view| {
                    view.apply(event);
                });
            });
            match shown {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
    }
}

impl qobject::AgendaDetails {
    /// Lets the view logic do something, then shows what came of it.
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut DetailsView)) {
        call(&mut self.as_mut().rust_mut().view);
        self.as_mut().show_face();
        let effects = self.as_mut().rust_mut().view.take_effects();
        for effect in effects {
            match effect {
                Effect::Send(command) => send(Command::Agenda(command)),
                Effect::Replaced => self.as_mut().replaced(),
                Effect::Announce(text) => self.as_mut().announcement(QString::from(text)),
                Effect::Copy(link) => copy_to_clipboard(&QString::from(&link.0)),
                Effect::Write {
                    account,
                    to,
                    subject,
                } => compose::run(|desk| desk.write_to_people(account, to, &subject)),
            }
        }
    }

    /// Copies the view's words into the properties and notifies those that changed; the state last,
    /// so that what a view shows for it is there already.
    fn show_face(mut self: Pin<&mut Self>) {
        let next = self.view.face(&Calendar::system(Timestamp::now()));
        let before = std::mem::replace(&mut self.as_mut().rust_mut().face, next.clone());
        if before == next {
            return;
        }
        macro_rules! text {
            ($field:ident, $notify:ident) => {
                if before.$field != next.$field {
                    self.as_mut().rust_mut().$field = QString::from(&*next.$field);
                    self.as_mut().$notify();
                }
            };
        }
        macro_rules! flag {
            ($field:ident, $notify:ident) => {
                if before.$field != next.$field {
                    self.as_mut().rust_mut().$field = next.$field;
                    self.as_mut().$notify();
                }
            };
        }
        text!(title, title_changed);
        text!(when_text, when_text_changed);
        text!(place_text, place_text_changed);
        flag!(online, online_changed);
        text!(repeats_text, repeats_text_changed);
        flag!(joinable, joinable_changed);
        if before.people != next.people
            && let Some(model) = self.as_mut().rust_mut().people_model.as_mut()
        {
            model.update(next.people.clone());
        }
        text!(people_text, people_text_changed);
        text!(preview, preview_changed);
        flag!(can_mail_everyone, can_mail_everyone_changed);
        flag!(can_open_in_browser, can_open_in_browser_changed);
        text!(state, state_changed);
        tracing::debug!(
            state = next.state,
            joinable = next.joinable,
            people = next.people.len(),
            "meeting shown"
        );
    }

    /// The agenda has something else chosen.
    pub(crate) fn choose(self: Pin<&mut Self>, event: Option<EventKey>) {
        self.with(|view| view.choose(event));
    }

    /// Somebody sees the agenda, or no longer does.
    pub(crate) fn set_seen(self: Pin<&mut Self>, seen: bool) {
        self.with(|view| view.set_seen(seen));
    }

    /// A minute went by: the clock's conventions or its time zone may be others now.
    pub(crate) fn minute(self: Pin<&mut Self>) {
        self.with(|_| {});
    }

    fn join(self: Pin<&mut Self>) {
        self.with(|view| view.join(parent_window()));
    }

    fn copy_link(self: Pin<&mut Self>) {
        self.with(DetailsView::copy_link);
    }

    fn mail_everyone(self: Pin<&mut Self>) {
        self.with(DetailsView::mail_everyone);
    }

    fn open_in_browser(self: Pin<&mut Self>) {
        self.with(|view| view.open_in_browser(parent_window()));
    }
}
