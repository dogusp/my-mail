//! `Calendars`: the QML singleton list model of the calendars in the calendar's left pane (ARCHITECTURE §9.14, DESIGN §3.27). What it shows
//! is worked out in `calendars_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::calendar::{CalendarCommand, CalendarEvent};
use my_mail_core::{CalendarId, Command, Event, MailEvent, Timestamp};

use super::calendar_change::Resolve;
use super::calendars_view::{CalendarsView, Effect, Entry, Face, Line, swatches};
use super::hub;
use super::sign_in::send;
use super::values::{ToQt, list, list_model, object, show_face, text};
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
        #[qproperty(i32, edit_row, READ, NOTIFY)]
        #[qproperty(QString, edit_text, READ, NOTIFY)]
        #[qproperty(QString, edit_problem, READ, NOTIFY)]
        #[qproperty(QVariant, menu, READ, NOTIFY)]
        #[qproperty(QVariant, swatches, READ, CONSTANT)]
        #[qproperty(QString, swatch, READ, NOTIFY)]
        #[qproperty(QString, question_title, READ, NOTIFY)]
        #[qproperty(QString, question_text, READ, NOTIFY)]
        #[qproperty(QString, question_details, READ, NOTIFY)]
        #[qproperty(QString, question_remark, READ, NOTIFY)]
        type Calendars = super::CalendarsRust;

        /// Shows the events of a calendar, or hides them.
        #[qinvokable]
        fn set_shown(self: Pin<&mut Calendars>, row: i32, shown: bool);

        /// Folds the calendars of an account away, or back.
        #[qinvokable]
        fn set_expanded(self: Pin<&mut Calendars>, row: i32, open: bool);

        /// Fills the menu of a row.
        #[qinvokable]
        fn open_menu(self: Pin<&mut Calendars>, row: i32);

        /// Does what the menu offers; with the keyboard, what opens then has a ring where the keys go.
        #[qinvokable]
        fn run_menu(self: Pin<&mut Calendars>, id: &QString, by_keyboard: bool);

        /// Gives the calendar of the menu another colour.
        #[qinvokable]
        fn set_colour(self: Pin<&mut Calendars>, colour: &QString);

        /// The name of a calendar is typed where it stands.
        #[qinvokable]
        fn rename(self: Pin<&mut Calendars>, row: i32);

        /// That is its name now.
        #[qinvokable]
        fn accept_name(self: Pin<&mut Calendars>, text: &QString);

        /// It keeps the one it has; a new one isn't made.
        #[qinvokable]
        fn cancel_name(self: Pin<&mut Calendars>);

        /// Deletes a calendar, takes a colleague's out of the list, or says why not.
        #[qinvokable]
        fn delete_row(self: Pin<&mut Calendars>, row: i32);

        /// The answer to the question before a calendar is deleted.
        #[qinvokable]
        fn answer(self: Pin<&mut Calendars>, yes: bool);

        /// Signs an account in again.
        #[qinvokable]
        fn sign_in_again(self: Pin<&mut Calendars>, row: i32);

        /// Whether an event that is dragged can go there.
        #[qinvokable]
        fn takes(self: &Calendars, row: i32) -> bool;

        /// The calendar, for `CalendarView.dropOnCalendar`.
        #[qinvokable]
        fn id_of(self: &Calendars, row: i32) -> QString;

        /// "Move to Team events".
        #[qinvokable]
        fn drop_text(self: &Calendars, row: i32) -> QString;

        /// The marks for the calendar's name in it.
        #[qinvokable]
        fn drop_marks(self: &Calendars, row: i32) -> QString;

        /// The row of a calendar is wanted: the calendar is shown, and the row has the keyboard.
        #[qsignal]
        fn row_wanted(self: Pin<&mut Calendars>, row: i32);

        /// The question before a calendar is deleted is to be shown.
        #[qsignal]
        fn question_asked(self: Pin<&mut Calendars>);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut Calendars>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut Calendars>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut Calendars>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut Calendars>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut Calendars>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &Calendars, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
        #[qinvokable]
        #[cxx_override]
        fn data(self: &Calendars, index: &QModelIndex, role: i32) -> QVariant;
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &Calendars) -> QHash_i32_QByteArray;
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &Calendars, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for Calendars {}
    impl cxx_qt::Initialize for Calendars {}
}

const ROLES: [&str; 14] = [
    "kind",
    "name",
    "provider",
    "shape",
    "colour",
    "shown",
    "readOnly",
    "expandable",
    "expanded",
    "needsSignIn",
    "waits",
    "failed",
    "closed",
    "spokenName",
];

/// The Rust side of `Calendars`.
pub struct CalendarsRust {
    edit_row: i32,
    edit_text: QString,
    edit_problem: QString,
    menu: QVariant,
    swatches: QVariant,
    swatch: QString,
    question_title: QString,
    question_text: QString,
    question_details: QString,
    question_remark: QString,
    rows: Vec<Line>,
    face: Face,
    view: CalendarsView,
}

impl ToQt for Vec<Entry> {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        list(self.iter().map(|entry| {
            object([
                ("command", text(entry.command)),
                ("text", text(&entry.text)),
                ("keys", text(entry.keys)),
                ("icon", text("")),
                ("group", text(entry.group)),
                ("destructive", QVariant::from(&entry.destructive)),
                ("available", QVariant::from(&true)),
                ("reason", text(&entry.reason)),
                ("special", QVariant::from(&entry.special)),
                // `undefined` in QML: it has no place for a check mark.
                (
                    "marked",
                    entry
                        .marked
                        .map_or_else(QVariant::default, |marked| QVariant::from(&marked)),
                ),
            ])
        }))
    }
}

impl Default for CalendarsRust {
    fn default() -> Self {
        let face = Face::default();
        Self {
            edit_row: face.edit_row,
            edit_text: QString::default(),
            edit_problem: QString::default(),
            menu: face.menu.to_qt(),
            swatches: list(
                swatches()
                    .map(|(colour, name)| object([("colour", text(colour)), ("name", text(name))])),
            ),
            swatch: QString::default(),
            question_title: QString::default(),
            question_text: QString::default(),
            question_details: QString::default(),
            question_remark: QString::default(),
            rows: Vec::new(),
            face,
            view: CalendarsView::default(),
        }
    }
}

list_model!(qobject::Calendars, Line, ROLES, cell);

/// What a row says of a role.
fn cell(row: &Line, role: &str) -> QVariant {
    match role {
        "kind" => text(row.kind),
        "name" => text(&row.name),
        "provider" => text(row.provider),
        "shape" => text(row.shape),
        "colour" => text(row.colour),
        "shown" => QVariant::from(&row.shown),
        "readOnly" => QVariant::from(&row.read_only),
        "expandable" => QVariant::from(&(row.kind == "account")),
        "expanded" => QVariant::from(&row.expanded),
        "needsSignIn" => QVariant::from(&row.needs_sign_in),
        "waits" => QVariant::from(&row.waits),
        "failed" => QVariant::from(&row.failed),
        "closed" => text(row.closed),
        "spokenName" => text(&row.spoken_name),
        _ => QVariant::default(),
    }
}

/// What the list has to do with.
fn concerns(event: &Event) -> bool {
    matches!(
        event,
        Event::Accounts(_)
            | Event::Mail(MailEvent::Sync(_))
            | Event::Calendar(
                CalendarEvent::Calendars(_)
                    | CalendarEvent::Changes(_)
                    | CalendarEvent::ListAnswer { .. }
            )
    )
}

impl cxx_qt::Initialize for qobject::Calendars {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_calendars(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!("Calendars created without an application context; it stays empty");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !concerns(event) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            let told = thread.queue(move |calendars| {
                calendars.with(|view| {
                    view.apply(&event, &Calendar::system(Timestamp::now()));
                });
            });
            match told {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        send(Command::QueryAccounts);
        // What waits may have been said before this was there.
        send(Command::Calendar(CalendarCommand::TellAfter));
    }
}

impl qobject::Calendars {
    /// Lets the view logic do something, then shows what came of it, its rows before its words, and does what follows.
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut CalendarsView)) {
        call(&mut self.as_mut().rust_mut().view);
        let (lines, face) = (self.view.lines(), self.view.face());
        if self.rows != lines {
            let hidden = lines
                .iter()
                .filter(|line| line.kind == "calendar" && !line.shown);
            tracing::debug!(
                rows = lines.len(),
                hidden = hidden.count(),
                "calendars shown"
            );
        }
        self.as_mut().show_rows(lines);
        show_face!(self, face, {
            edit_text => edit_text_changed,
            edit_problem => edit_problem_changed,
            edit_row => edit_row_changed,
            menu => menu_changed,
            swatch => swatch_changed,
            question_title => question_title_changed,
            question_text => question_text_changed,
            question_details => question_details_changed,
            question_remark => question_remark_changed,
        });
        let effects = self.as_mut().rust_mut().view.take_effects();
        for effect in effects {
            match effect {
                Effect::Send(command) => send(Command::Calendar(command)),
                Effect::Tell(notice) => hub::tell(notice),
                Effect::SignIn(account) => hub::sign_in_again(account),
                Effect::OpenShared(account, by_keyboard) => {
                    hub::shared_calendar(move |shared| shared.begin(Some(account), by_keyboard));
                }
                Effect::Write(letter) => letter.open(),
                Effect::Reveal(row) => {
                    tracing::debug!(row, "row of a calendar wanted");
                    self.as_mut().row_wanted(row);
                }
                Effect::Ask => self.as_mut().question_asked(),
                Effect::LetGo(change) => hub::calendar_question(move |question| {
                    question.with(|logic| logic.resolve(&change, Resolve::LetGo, None));
                }),
            }
        }
    }

    fn set_shown(self: Pin<&mut Self>, row: i32, shown: bool) {
        self.with(|view| view.set_shown(row, shown));
    }

    fn set_expanded(self: Pin<&mut Self>, row: i32, open: bool) {
        self.with(|view| view.set_expanded(row, open));
    }

    fn open_menu(self: Pin<&mut Self>, row: i32) {
        self.with(|view| view.open_menu(row));
    }

    fn run_menu(self: Pin<&mut Self>, id: &QString, by_keyboard: bool) {
        let id = id.to_string();
        self.with(|view| view.run_menu(&id, by_keyboard));
    }

    fn set_colour(self: Pin<&mut Self>, colour: &QString) {
        let colour = colour.to_string();
        self.with(|view| view.set_colour(&colour));
    }

    fn rename(self: Pin<&mut Self>, row: i32) {
        self.with(|view| view.rename(row));
    }

    fn accept_name(self: Pin<&mut Self>, text: &QString) {
        let text = text.to_string();
        self.with(|view| view.accept_name(&text));
    }

    fn cancel_name(self: Pin<&mut Self>) {
        self.with(CalendarsView::cancel_name);
    }

    fn delete_row(self: Pin<&mut Self>, row: i32) {
        self.with(|view| view.delete_row(row));
    }

    fn answer(self: Pin<&mut Self>, yes: bool) {
        self.with(|view| view.answer(yes));
    }

    fn sign_in_again(self: Pin<&mut Self>, row: i32) {
        self.with(|view| view.sign_in_again(row));
    }

    fn takes(&self, row: i32) -> bool {
        self.view.takes(row)
    }

    fn id_of(&self, row: i32) -> QString {
        QString::from(&self.view.id_of(row))
    }

    fn drop_text(&self, row: i32) -> QString {
        QString::from(&self.view.drop_text(row).0)
    }

    fn drop_marks(&self, row: i32) -> QString {
        QString::from(&self.view.drop_text(row).1)
    }

    /// The row of this calendar is wanted.
    pub(crate) fn go_to(self: Pin<&mut Self>, calendar: CalendarId) {
        self.with(|view| view.go_to(calendar));
    }

    /// New events go there, chosen in Settings.
    pub(crate) fn use_for_new(self: Pin<&mut Self>, calendar: CalendarId) {
        self.with(|view| view.use_for_new(calendar));
    }
}
