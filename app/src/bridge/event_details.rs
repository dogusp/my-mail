//! `EventDetails`: an event that is looked at (ARCHITECTURE §9.14), in the quick look or, with a `windowId`, in a window of its own. `Main`
//! makes one for each. What it says and offers is worked out in `event_details_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::calendar::{CalendarCommand, CalendarEvent, Key, Wall};
use my_mail_core::{
    AppCommand, CalendarId, Command, Event, OccurrenceTime, Timestamp, category_colour_id,
};

use super::acting;
use super::calendar::menu_value;
use super::calendar_change_text::Route;
use super::calendar_view::editing::first_day;
use super::compose;
use super::desktop::ffi::copy_to_clipboard;
use super::desktop::parent_window;
use super::event_details_view::{
    Button, Effect, EventLogic, Face, Fact, Person, Said, Setting, Whose,
};
use super::event_files_view::FileCard;
use super::event_forms;
use super::event_windows;
use super::event_windows_view::{QUICK, window_of, with as windows};
use super::hub;
use super::sign_in::send;
use super::values::{list, object, text};
use super::when::Calendar;
use crate::context;
use crate::dispatch::Delivery;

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
        #[qproperty(QString, window_id, READ, WRITE = put_window_id, NOTIFY)]
        #[qproperty(QString, state, READ, NOTIFY)]
        #[qproperty(QString, title, READ, NOTIFY)]
        #[qproperty(bool, struck, READ, NOTIFY)]
        #[qproperty(QString, shape, READ, NOTIFY)]
        #[qproperty(QString, colour, READ, NOTIFY)]
        #[qproperty(QVariant, categories, READ, NOTIFY)]
        #[qproperty(QVariant, facts, READ, NOTIFY)]
        #[qproperty(QString, preview, READ, NOTIFY)]
        #[qproperty(QString, description, READ, NOTIFY)]
        #[qproperty(QString, people_text, READ, NOTIFY)]
        #[qproperty(QVariant, people, READ, NOTIFY)]
        #[qproperty(QString, remind_text, READ, NOTIFY)]
        #[qproperty(QVariant, rows, READ, NOTIFY)]
        #[qproperty(QVariant, files, READ, NOTIFY)]
        #[qproperty(QVariant, notice, READ, NOTIFY)]
        #[qproperty(QVariant, proposal, READ, CONSTANT)]
        #[qproperty(QVariant, actions, READ, NOTIFY)]
        #[qproperty(QVariant, foot, READ, NOTIFY)]
        #[qproperty(QString, spoken_name, READ, NOTIFY)]
        #[qproperty(QVariant, menu, READ, NOTIFY)]
        type EventDetails = super::EventDetailsRust;

        /// The window it belongs to. It looks at the event of that one from then on.
        fn put_window_id(self: Pin<&mut EventDetails>, id: QString);

        /// A button was pressed.
        #[qinvokable]
        fn act(self: Pin<&mut EventDetails>, id: &QString);

        /// Fills `menu` for "More".
        #[qinvokable]
        fn open_menu(self: Pin<&mut EventDetails>, id: &QString);

        /// A line of it was chosen.
        #[qinvokable]
        fn run_menu(self: Pin<&mut EventDetails>, id: &QString);

        /// `Ctrl+Shift+V`.
        #[qinvokable]
        fn move_to_calendar(self: Pin<&mut EventDetails>);

        /// Opens a file with the desktop's application for it, or a link in the browser.
        #[qinvokable]
        fn open_file(self: Pin<&mut EventDetails>, index: i32);

        /// Asks where a file is to be saved.
        #[qinvokable]
        fn save_file(self: Pin<&mut EventDetails>, index: i32);

        /// Opens or saves it once more, as it was asked for last.
        #[qinvokable]
        fn retry_file(self: Pin<&mut EventDetails>, index: i32);

        /// Nobody looks any more.
        #[qinvokable]
        fn close(self: Pin<&mut EventDetails>);

        /// There is nothing more to look at: whoever shows it closes.
        #[qsignal]
        fn finished(self: Pin<&mut EventDetails>);

        /// Another event is shown.
        #[qsignal]
        fn replaced(self: Pin<&mut EventDetails>);

        /// The calendars it can go to.
        #[qsignal]
        fn target_requested(self: Pin<&mut EventDetails>);

        /// Words for screen readers.
        #[qsignal]
        fn announcement(self: Pin<&mut EventDetails>, text: QString);
    }

    impl cxx_qt::Threading for EventDetails {}
    impl cxx_qt::Initialize for EventDetails {}
}

/// The Rust side of `EventDetails`.
pub struct EventDetailsRust {
    window_id: QString,
    state: QString,
    title: QString,
    struck: bool,
    shape: QString,
    colour: QString,
    categories: QVariant,
    facts: QVariant,
    preview: QString,
    description: QString,
    people_text: QString,
    people: QVariant,
    remind_text: QString,
    rows: QVariant,
    files: QVariant,
    notice: QVariant,
    /// Another time somebody proposes waits for the core, which has no answer to it yet.
    proposal: QVariant,
    actions: QVariant,
    foot: QVariant,
    spoken_name: QString,
    menu: QVariant,
    face: Face,
    logic: EventLogic,
}

fn facts_value(facts: &[Fact]) -> QVariant {
    list(facts.iter().map(|fact| {
        object([
            ("icon", text(fact.icon)),
            ("text", text(&fact.text)),
            ("tone", text(fact.tone)),
        ])
    }))
}

fn buttons_value(buttons: &[Button]) -> QVariant {
    list(buttons.iter().map(|button| {
        object([
            ("id", text(button.id)),
            ("text", text(button.text)),
            ("icon", text(button.icon)),
            ("kind", text(button.kind)),
            ("keys", text(button.keys)),
            ("note", text(button.note)),
        ])
    }))
}

fn categories_value(categories: &[(String, &'static str)]) -> QVariant {
    list(
        categories
            .iter()
            .map(|(name, colour)| object([("name", text(name)), ("colour", text(colour))])),
    )
}

fn people_value(people: &[Person]) -> QVariant {
    list(people.iter().map(|person| {
        object([
            ("name", text(&person.name)),
            ("initials", text(&person.initials)),
            ("answer", text(person.answer)),
            ("answerText", text(person.answer_text)),
            ("optional", QVariant::from(&person.optional)),
            ("words", text(&person.words)),
            ("spokenName", text(&person.spoken)),
            ("address", text(&person.address)),
        ])
    }))
}

fn settings_value(settings: &[Setting]) -> QVariant {
    list(settings.iter().map(|setting| {
        object([
            ("label", text(setting.label)),
            ("value", text(&setting.value)),
            ("shape", text(setting.shape)),
            ("colour", text(setting.colour)),
            ("dot", text(setting.dot)),
        ])
    }))
}

fn files_value(files: &[FileCard]) -> QVariant {
    list(files.iter().map(|file| {
        object([
            ("name", text(&file.name)),
            ("note", text(&file.note)),
            ("status", text(file.status)),
            (
                "progress",
                QVariant::from(&(f64::from(file.arrived) / 1000.0)),
            ),
        ])
    }))
}

fn notice_value(said: &Said) -> QVariant {
    object([
        // Where there is nothing to decide it is only said.
        (
            "icon",
            text(if said.actions.is_empty() {
                "info"
            } else {
                "warning"
            }),
        ),
        ("title", text(said.title)),
        ("text", text(&said.text)),
        ("actions", buttons_value(&said.actions)),
    ])
}

impl Default for EventDetailsRust {
    fn default() -> Self {
        Self {
            window_id: QString::default(),
            state: QString::from("none"),
            title: QString::default(),
            struck: false,
            shape: QString::default(),
            colour: QString::default(),
            categories: categories_value(&[]),
            facts: facts_value(&[]),
            preview: QString::default(),
            description: QString::default(),
            people_text: QString::default(),
            people: people_value(&[]),
            remind_text: QString::default(),
            rows: settings_value(&[]),
            files: files_value(&[]),
            notice: notice_value(&Said::default()),
            proposal: object([]),
            actions: buttons_value(&[]),
            foot: buttons_value(&[]),
            spoken_name: QString::default(),
            menu: menu_value(&[]),
            face: Face {
                state: "none",
                ..Face::default()
            },
            logic: EventLogic::default(),
        }
    }
}

impl cxx_qt::Initialize for qobject::EventDetails {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_event_details(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!("EventDetails created without an application context; it stays empty");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !matches!(
                event,
                Event::FileChosen { .. }
                    | Event::Calendar(
                        CalendarEvent::Looked { .. }
                            | CalendarEvent::Changes(_)
                            | CalendarEvent::Files { .. }
                            | CalendarEvent::File { .. }
                    )
            ) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            let told = thread.queue(move |details| {
                details.with(|logic| match &event {
                    Event::Calendar(event) => {
                        logic.apply(event);
                    }
                    Event::FileChosen { request, chosen } => logic.chosen(*request, chosen),
                    _ => {}
                });
            });
            match told {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        // What waits may have been said before this was there.
        send(Command::Calendar(CalendarCommand::TellAfter));
    }
}

impl qobject::EventDetails {
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut EventLogic)) {
        call(&mut self.as_mut().rust_mut().logic);
        self.as_mut().show_face();
        let effects = self.as_mut().rust_mut().logic.take_effects();
        let look = self.logic.number();
        let window = (look != QUICK).then_some(look);
        for effect in effects {
            match effect {
                Effect::Send(command) => send(Command::Calendar(command)),
                Effect::Replaced => self.as_mut().replaced(),
                Effect::Finished => self.as_mut().finished(),
                Effect::Announce(words) => self.as_mut().announcement(QString::from(words)),
                Effect::Say(words) => self.as_mut().announcement(QString::from(&words)),
                Effect::Choose(request, choice) => send(Command::ChooseFile {
                    request,
                    choice,
                    window: parent_window(),
                }),
                Effect::Tell(notice) => hub::tell(notice),
                Effect::Perform(key, act, doing) => {
                    hub::calendar_view(move |view| view.perform(&key, act, doing));
                }
                Effect::Ask(act, mut about, time) => {
                    about.day = Some(first_day(time, &Wall::system()));
                    hub::calendar_question(move |question| {
                        question.with(|logic| logic.act_in(act, *about, window));
                    });
                }
                Effect::CopyEvent(key, title) => {
                    hub::calendar_question(move |question| {
                        question.with(|logic| logic.copy(key, title));
                    });
                }
                Effect::Propose(mut about) => {
                    let time = OccurrenceTime::Timed(about.start, about.end);
                    about.change.day = Some(first_day(time, &Wall::system()));
                    hub::meeting_proposal(move |proposal| proposal.open_event(*about));
                }
                Effect::Resolve(change, how) => {
                    hub::calendar_question(move |question| {
                        question.with(|logic| logic.resolve(&change, how, window));
                    });
                }
                Effect::Mail(command) => {
                    hub::calendar_question(move |question| {
                        question.with(|logic| logic.mail(command, window));
                    });
                }
                Effect::Window(key) => event_windows::open(key),
                Effect::ChooseCalendar(key, calendar, goes_from_here) => {
                    let from = goes_from_here.then_some(look);
                    hub::calendar_target(move |target| target.expect(key, Some(calendar), from));
                    self.as_mut().target_requested();
                }
                Effect::Form(how) => event_forms::open(how),
                Effect::Copy(link) => copy_to_clipboard(&QString::from(&link)),
                Effect::Open(url) => send(Command::App(AppCommand::OpenLink {
                    url,
                    window: parent_window(),
                })),
                Effect::Write {
                    account,
                    to,
                    subject,
                } => compose::run(|desk| desk.write_to_people(account, to, &subject)),
            }
        }
    }

    fn show_face(mut self: Pin<&mut Self>) {
        let (calendar, wall) = (Calendar::system(Timestamp::now()), Wall::system());
        let whose = self.logic.account().map_or_else(Whose::default, |account| {
            acting::with(|acting| {
                let moved = self.logic.moved();
                let known = acting.categories(account).iter();
                let colours = known.map(|one| (one.name.clone(), category_colour_id(one.colour)));
                let summary = acting.data.account(account);
                Whose {
                    name: acting.data.name(account).to_owned(),
                    address: summary.map_or_else(String::new, |one| one.address.clone()),
                    colours: colours.collect(),
                    route: moved
                        .map_or_else(Route::default, |moved| Route::of(moved, &acting.data)),
                }
            })
        });
        let next = self.logic.face(&calendar, &wall, &whose);
        let before = std::mem::replace(&mut self.as_mut().rust_mut().face, next.clone());
        let mut told = Vec::<fn(Pin<&mut Self>)>::new();
        macro_rules! show {
            ($($field:ident of $of:ident => $changed:ident = $value:expr),+ $(,)?) => {$(
                if before.$of != next.$of {
                    self.as_mut().rust_mut().$field = $value;
                    told.push(|details| details.$changed());
                }
            )+};
        }
        show!(
            title of title => title_changed = QString::from(&next.title),
            struck of struck => struck_changed = next.struck,
            shape of shape => shape_changed = QString::from(next.shape),
            colour of colour => colour_changed = QString::from(next.colour),
            categories of categories => categories_changed = categories_value(&next.categories),
            facts of facts => facts_changed = facts_value(&next.facts),
            preview of preview => preview_changed = QString::from(&next.preview),
            description of description => description_changed = QString::from(&next.description),
            people_text of people_text => people_text_changed = QString::from(&next.people_text),
            people of people => people_changed = people_value(&next.people),
            remind_text of remind => remind_text_changed = QString::from(next.remind),
            rows of settings => rows_changed = settings_value(&next.settings),
            files of files => files_changed = files_value(&next.files),
            notice of notice => notice_changed = notice_value(&next.notice),
            actions of actions => actions_changed = buttons_value(&next.actions),
            foot of foot => foot_changed = buttons_value(&next.foot),
            spoken_name of spoken => spoken_name_changed = QString::from(&next.spoken),
            state of state => state_changed = QString::from(next.state),
        );
        for tell in told {
            tell(self.as_mut());
        }
    }

    fn put_window_id(mut self: Pin<&mut Self>, id: QString) {
        if self.window_id == id {
            return;
        }
        let look = window_of(&id.to_string());
        self.as_mut().rust_mut().window_id = id;
        self.as_mut().window_id_changed();
        let opened = look.and_then(|look| {
            windows(|desk| desk.key_of(look).map(|key| (look, key, desk.waiting())))
        });
        if let Some((look, key, waiting)) = opened {
            self.with(|logic| *logic = EventLogic::in_window(look, key, waiting));
        }
    }

    /// The quick look looks at this event; the windows keep theirs.
    pub(crate) fn look(self: Pin<&mut Self>, key: Key) {
        if self.logic.number() == QUICK {
            self.with(|logic| logic.look(key));
        }
    }

    /// The page beside the results of a search shows all of this event.
    pub(crate) fn look_in_full(self: Pin<&mut Self>, key: Key) {
        if self.logic.number() == QUICK {
            self.with(|logic| logic.look_in_full(key));
        }
    }

    /// Nothing is chosen in the results any more; the windows stay.
    pub(crate) fn look_away(self: Pin<&mut Self>) {
        if self.logic.number() == QUICK {
            self.close();
        }
    }

    /// The calendar the event that is looked at here goes to was chosen.
    pub(crate) fn move_to(self: Pin<&mut Self>, look: u64, to: CalendarId, name: &str) {
        if self.logic.number() == look {
            self.with(|logic| logic.move_to(to, name));
        }
    }

    /// Nothing came of what was asked for in this window.
    pub(crate) fn stays(self: Pin<&mut Self>, look: u64) {
        if self.logic.number() == look {
            self.with(EventLogic::stays);
        }
    }

    /// It was declined in this window, with another time.
    pub(crate) fn leaves(self: Pin<&mut Self>, look: u64) {
        if self.logic.number() == look {
            self.with(EventLogic::declined);
        }
    }

    /// A minute went by.
    pub(crate) fn minute(self: Pin<&mut Self>) {
        self.with(|_| {});
    }

    fn act(self: Pin<&mut Self>, id: &QString) {
        let id = id.to_string();
        self.with(|logic| logic.act(&id));
    }

    /// The categories have no menu yet: changing them waits for the form (`foot` offers none).
    fn open_menu(mut self: Pin<&mut Self>, id: &QString) {
        let lines = if id.to_string() == "more" {
            self.logic.menu()
        } else {
            Vec::new()
        };
        self.as_mut().rust_mut().menu = menu_value(&lines);
        self.menu_changed();
    }

    fn run_menu(self: Pin<&mut Self>, id: &QString) {
        self.act(id);
    }

    fn open_file(self: Pin<&mut Self>, index: i32) {
        if let Ok(index) = usize::try_from(index) {
            self.with(|logic| logic.open_file(index, parent_window()));
        }
    }

    fn save_file(self: Pin<&mut Self>, index: i32) {
        if let Ok(index) = usize::try_from(index) {
            self.with(|logic| logic.save_file(index));
        }
    }

    fn retry_file(self: Pin<&mut Self>, index: i32) {
        if let Ok(index) = usize::try_from(index) {
            self.with(|logic| logic.retry_file(index, parent_window()));
        }
    }

    fn move_to_calendar(self: Pin<&mut Self>) {
        self.with(EventLogic::move_to_calendar);
    }

    pub(crate) fn close(self: Pin<&mut Self>) {
        self.with(EventLogic::close);
    }
}
