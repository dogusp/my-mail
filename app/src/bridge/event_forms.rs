//! `EventForms`: the QML singleton list model of the windows in which events are written (ARCHITECTURE §9.14). It hears what the core says of
//! the forms for all their objects; what they show is the desk (`event_desk.rs`), changed only through [`run`].

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant};
use my_mail_core::calendar::{CalendarCommand, CalendarEvent, Wall};
use my_mail_core::contacts::ContactsEvent;
use my_mail_core::writing::{WritingCommand, WritingEvent};
use my_mail_core::{Command, Event, FileChoice, Timestamp, category_colour_id};

use super::acting;
use super::compose::ask_directory;
use super::event_desk::{self as desk, Around, Effect, EventDesk, FormId, Opening};
use super::hub;
use super::row_steps::{FIRST_ROLE, qt_index, replay, role_names, steps};
use super::sign_in::send;
use super::when::Calendar;
use crate::context;
use crate::dispatch::Delivery;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!(<QtCore/QAbstractListModel>);
        /// Qt's base class of list models.
        type QAbstractListModel;

        include!("cxx-qt-lib/qhash.h");
        /// Role numbers to role names.
        type QHash_i32_QByteArray = cxx_qt_lib::QHash<cxx_qt_lib::QHashPair_i32_QByteArray>;
        include!("cxx-qt-lib/qmodelindex.h");
        /// A position in a model.
        type QModelIndex = cxx_qt_lib::QModelIndex;
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qvariant.h");
        /// Any value.
        type QVariant = cxx_qt_lib::QVariant;
        include!("cxx-qt-lib/qvector.h");
        /// A list of role numbers.
        type QVector_i32 = cxx_qt_lib::QVector<i32>;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        #[qml_singleton]
        type EventForms = super::EventFormsRust;

        /// The event is written in this window already: it comes to the front.
        #[qsignal]
        fn raise_requested(self: Pin<&mut EventForms>, form_id: QString);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut EventForms>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut EventForms>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut EventForms>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut EventForms>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut EventForms>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &EventForms, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &EventForms, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &EventForms) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &EventForms, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for EventForms {}
    impl cxx_qt::Initialize for EventForms {}
}

const ROLES: [&str; 1] = ["formId"];

/// The Rust side of `EventForms`.
#[derive(Default)]
pub struct EventFormsRust {
    rows: Vec<FormId>,
}

/// A form as QML names it.
fn name(form: FormId) -> QString {
    QString::from(&form.to_string())
}

/// The form QML calls by `name`; none for an empty one.
pub(crate) fn form_of(name: &QString) -> Option<FormId> {
    name.to_string().parse().ok()
}

/// Calls `call` with what the words of a form need: the clock, the zone and the categories.
pub(crate) fn around<R>(call: impl FnOnce(&Around<'_>) -> R) -> R {
    let (calendar, wall) = (Calendar::system(Timestamp::now()), Wall::system());
    call(&Around {
        calendar: &calendar,
        wall: &wall,
        categories: &|account| {
            acting::with(|acting| {
                let known = acting.categories(account).iter();
                known
                    .map(|one| (one.name.clone(), category_colour_id(one.colour)))
                    .collect()
            })
        },
    })
}

/// Opens a form.
pub(crate) fn open(how: Opening) {
    run(|desk| desk.open(how));
}

/// Lets the desk do something, then shows what came of it on every object: windows come and go, the forms say what is so, and the rest is
/// done.
pub(crate) fn run<R>(call: impl FnOnce(&mut EventDesk) -> R) -> R {
    let (result, effects) = desk::with(|desk| {
        let result = call(desk);
        (result, desk.take_effects())
    });
    hub::event_forms(qobject::EventForms::refresh);
    hub::event_written();
    for effect in effects {
        match effect {
            Effect::Send(command) => send(Command::Calendar(command)),
            Effect::Ask(form, about) => {
                hub::calendar_question(move |question| question.send_form(form, about));
            }
            Effect::Do(form, act, about) => {
                hub::calendar_question(move |question| question.act_of_form(form, act, about));
            }
            Effect::Raise(form) => {
                hub::event_forms(move |forms| forms.raise_requested(name(form)));
            }
            Effect::Problem(form) => hub::event_drafts(move |draft| draft.show_problem(form)),
            Effect::Announce(form, words) => {
                hub::event_drafts(move |draft| draft.say(form, &words));
            }
            Effect::Choose(request, window) => send(Command::ChooseFile {
                request,
                choice: FileChoice::Open { pictures: false },
                window,
            }),
            // Through its window, which gives what was typed since then first.
            Effect::GoOn(form, sends) => {
                hub::event_drafts(move |draft| draft.go_on(form, sends));
            }
            Effect::Notice(form) => hub::event_drafts(move |draft| draft.say_notice(form)),
            Effect::Load(form) => hub::event_words(move |words| words.load(form)),
            Effect::Find {
                request,
                text,
                there,
            } => send(Command::Writing(WritingCommand::FindPeople {
                request,
                text,
                there,
            })),
            Effect::Core(command) => send(command),
            Effect::Allow(attempt, account) => ask_directory(attempt, account),
            Effect::Tell(notice) => hub::tell(notice),
        }
    }
    result
}

impl cxx_qt::Initialize for qobject::EventForms {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_event_forms(thread.clone());
        let starts = hub::settings().calendar.week_starts;
        desk::with(|desk| desk.begin_week_with(starts));
        let Some(context) = context::get() else {
            tracing::error!("EventForms created without an application context; it stays empty");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !matches!(
                event,
                Event::Accounts(_)
                    | Event::Writing(WritingEvent::PeopleFound { .. })
                    | Event::FileChosen { .. }
                    // Whether an organisation's directory may be searched, and whom it has.
                    | Event::Permissions(_)
                    | Event::SignIn { .. }
                    | Event::Contacts(ContactsEvent::Directory { .. })
                    | Event::Calendar(
                        CalendarEvent::Calendars(_)
                            | CalendarEvent::Preferences(_)
                            | CalendarEvent::Form { .. }
                            | CalendarEvent::FormWords { .. }
                            | CalendarEvent::FormEnded { .. }
                            | CalendarEvent::FreeTimes { .. }
                            | CalendarEvent::Places { .. }
                            | CalendarEvent::CameBack { .. }
                            | CalendarEvent::Written(_)
                    )
            ) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            let told = thread.queue(move |_| {
                run(|desk| desk.apply(&event));
            });
            match told {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        send(Command::QueryAccounts);
        // What was written and not sent may have been said before this was there.
        send(Command::Calendar(CalendarCommand::TellAfter));
    }
}

impl qobject::EventForms {
    /// Shows the windows the desk has now.
    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        let next = desk::with(|desk| desk.windows());
        let steps = steps(&self.rows, &next, |form| *form);
        if !steps.is_empty() {
            tracing::debug!(windows = next.len(), "windows of events shown");
        }
        replay!(self, steps);
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let row = usize::try_from(index.row()).ok();
        match row.and_then(|row| self.rows.get(row)) {
            Some(form) if role == FIRST_ROLE => QVariant::from(&name(*form)),
            _ => QVariant::default(),
        }
    }

    fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        role_names(&ROLES)
    }

    fn row_count(&self, parent: &QModelIndex) -> i32 {
        if parent.is_valid() {
            0
        } else {
            qt_index(self.rows.len())
        }
    }
}
