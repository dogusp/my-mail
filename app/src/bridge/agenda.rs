//! `Agenda`: the QML singleton list model of today and the next 7 days (ARCHITECTURE §9.10). What it
//! shows and asks is worked out in `agenda_view.rs`; this object keeps the rows Qt sees and changes them
//! range by range, never all at once.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{
    QByteArray, QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant, QVector,
};
use my_mail_core::calendar::CalendarEvent;
use my_mail_core::{AgendaCommand, AgendaEvent, Command, Event, EventKey, Timestamp};

use super::agenda_view::{AgendaView, Effect, Face, Row, next};
use super::desktop::parent_window;
use super::hub;
use super::list_rows::{Step, plan};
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
        #[qproperty(QString, state, READ, NOTIFY)]
        #[qproperty(QString, date_text, READ, NOTIFY)]
        #[qproperty(QString, page_title, READ, NOTIFY)]
        #[qproperty(QString, page_note, READ, NOTIFY)]
        #[qproperty(QString, page_action, READ, NOTIFY)]
        #[qproperty(QString, widest_time, READ, NOTIFY)]
        #[qproperty(i32, current_row, READ, NOTIFY)]
        type Agenda = super::AgendaRust;

        /// Somebody sees the agenda, or no longer does.
        #[qinvokable]
        fn set_shown(self: Pin<&mut Agenda>, shown: bool);

        /// Reads every calendar again.
        #[qinvokable]
        fn try_again(self: Pin<&mut Agenda>);

        /// Chooses a row; a heading and the like cannot be.
        #[qinvokable]
        fn select_row(self: Pin<&mut Agenda>, row: i32);

        /// The next row that can be chosen, up (`step` -1) or down (1); -1 for none.
        #[qinvokable]
        fn next_row(self: &Agenda, row: i32, step: i32) -> i32;

        /// Whether the row is "2 more".
        #[qinvokable]
        fn is_more(self: &Agenda, row: i32) -> bool;

        /// Puts the events behind "2 more" in its place.
        #[qinvokable]
        fn show_more(self: Pin<&mut Agenda>, row: i32);

        /// Joins the meeting of a row that has "Join".
        #[qinvokable]
        fn join(self: Pin<&mut Agenda>, row: i32);

        /// Bring `row` a third from the top.
        #[qsignal]
        fn reveal_requested(self: Pin<&mut Agenda>, row: i32);

        /// Words for screen readers.
        #[qsignal]
        fn announcement(self: Pin<&mut Agenda>, text: QString);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut Agenda>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut Agenda>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut Agenda>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut Agenda>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut Agenda>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &Agenda, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &Agenda, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &Agenda) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &Agenda, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for Agenda {}
    impl cxx_qt::Initialize for Agenda {}
}

/// The roles, from `Qt::UserRole` (256) on, with their QML names.
const ROLES: [&str; 12] = [
    "kind",
    "title",
    "start",
    "end",
    "place",
    "online",
    "overlap",
    "past",
    "joinable",
    "current",
    "groupEnd",
    "spokenName",
];
const FIRST_ROLE: i32 = 256;

/// The Rust side of `Agenda`.
pub struct AgendaRust {
    state: QString,
    date_text: QString,
    page_title: QString,
    page_note: QString,
    page_action: QString,
    widest_time: QString,
    current_row: i32,
    /// The rows as Qt knows them.
    rows: Vec<Row>,
    face: Face,
    /// What the status bar was told.
    status: Option<String>,
    open: bool,
    view: AgendaView,
}

impl Default for AgendaRust {
    fn default() -> Self {
        let view = AgendaView::default();
        let face = view.face(&Calendar::system(Timestamp::now()));
        Self {
            state: QString::from(face.state),
            date_text: QString::from(&face.date_text),
            page_title: QString::from(&face.page_title),
            page_note: QString::from(&face.page_note),
            page_action: QString::from(face.page_action),
            widest_time: QString::from(face.widest_time),
            current_row: -1,
            rows: Vec::new(),
            face,
            status: None,
            open: false,
            view,
        }
    }
}

impl cxx_qt::Initialize for qobject::Agenda {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_agenda(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!("Agenda created without an application context; it stays empty");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !matches!(
                event,
                Event::Accounts(_)
                    | Event::Calendar(CalendarEvent::Card(_) | CalendarEvent::LinkFailed { .. })
                    | Event::Agenda(
                        AgendaEvent::Agenda(_)
                            | AgendaEvent::Now(_)
                            | AgendaEvent::LinkFailed { .. }
                    )
            ) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            let shown = thread.queue(move |agenda| {
                agenda.with(|view, calendar| {
                    view.apply(&event, calendar);
                });
            });
            match shown {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        send(Command::QueryAccounts);
        send(Command::Agenda(AgendaCommand::Query));
    }
}

fn qt_index(index: usize) -> i32 {
    i32::try_from(index).unwrap_or(i32::MAX)
}

impl qobject::Agenda {
    /// Lets the view logic do something, then shows what came of it.
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut AgendaView, &Calendar)) {
        let calendar = Calendar::system(Timestamp::now());
        call(&mut self.as_mut().rust_mut().view, &calendar);
        self.show(&calendar);
    }

    fn row(&self, row: i32) -> Option<&Row> {
        self.rows.get(usize::try_from(row).ok()?)
    }

    /// Shows what the view logic has now: the rows, the properties, and last what it asks for, so
    /// that whoever hears of it sees everything in place.
    fn show(mut self: Pin<&mut Self>, calendar: &Calendar) {
        let new = self.view.rows(calendar);
        for step in plan(&self.rows, &new, |row| row.key.clone()) {
            self.as_mut().replay(step);
        }
        debug_assert_eq!(self.rows, new, "Qt sees the view's rows");
        let current = new.iter().position(|row| row.current).map_or(-1, qt_index);
        let moved = self.current_row != current;
        if moved {
            self.as_mut().rust_mut().current_row = current;
            self.as_mut().current_row_changed();
        }
        if self.as_mut().show_face(calendar) || moved {
            let now = new.iter().any(|row| row.kind == "now");
            let joinable = new.iter().filter(|row| row.joinable).count();
            tracing::debug!(
                state = self.face.state,
                rows = new.len(),
                current,
                now,
                joinable,
                "agenda shown"
            );
        }
        let status = self.view.status_text(calendar);
        if self.status != status {
            self.as_mut().rust_mut().status.clone_from(&status);
            hub::status(move |bar| bar.show_agenda(status));
        }
        let effects = self.as_mut().rust_mut().view.take_effects();
        for effect in effects {
            match effect {
                Effect::Send(command) => send(Command::Agenda(command)),
                Effect::Choose(event) => {
                    hub::agenda_details(move |details| details.choose(event));
                }
                Effect::Reveal(row) => {
                    // The view may be on its way to the screen: it hears of it when it is there.
                    let reveal = self.qt_thread().queue(move |agenda| {
                        tracing::debug!(row, "agenda row revealed");
                        agenda.reveal_requested(qt_index(row));
                    });
                    if reveal.is_err() {
                        tracing::debug!("the agenda is going away; nothing is revealed");
                    }
                }
                Effect::Announce(text) => self.as_mut().announcement(QString::from(&text)),
                Effect::Tell(notice) => hub::tell(notice),
            }
        }
    }

    /// Makes one step, with Qt's notifications around it.
    fn replay(mut self: Pin<&mut Self>, step: Step<Row>) {
        let root = QModelIndex::default();
        // SAFETY: each begin call is paired with its end call right after the rows change; a step's
        // range is not empty and is in the rows (tested).
        unsafe {
            match step {
                Step::Remove { first, count } => {
                    let last = qt_index(first + count - 1);
                    self.as_mut()
                        .begin_remove_rows(&root, qt_index(first), last);
                    self.as_mut().rust_mut().rows.drain(first..first + count);
                    self.end_remove_rows();
                }
                Step::Insert { first, rows } => {
                    let last = qt_index(first + rows.len() - 1);
                    self.as_mut()
                        .begin_insert_rows(&root, qt_index(first), last);
                    self.as_mut().rust_mut().rows.splice(first..first, rows);
                    self.end_insert_rows();
                }
                Step::Change { at, row } => {
                    self.as_mut().rust_mut().rows[at] = row;
                    let at = self.index(qt_index(at), 0, &root);
                    self.data_changed(&at, &at, &QVector::default());
                }
            }
        }
    }

    /// Copies the view's words into the properties and notifies those that changed, the state last;
    /// false when none did.
    fn show_face(mut self: Pin<&mut Self>, calendar: &Calendar) -> bool {
        let next = self.view.face(calendar);
        let before = std::mem::replace(&mut self.as_mut().rust_mut().face, next.clone());
        if before == next {
            return false;
        }
        macro_rules! text {
            ($field:ident, $notify:ident) => {
                if before.$field != next.$field {
                    self.as_mut().rust_mut().$field = QString::from(&*next.$field);
                    self.as_mut().$notify();
                }
            };
        }
        text!(date_text, date_text_changed);
        text!(page_title, page_title_changed);
        text!(page_note, page_note_changed);
        text!(page_action, page_action_changed);
        text!(widest_time, widest_time_changed);
        text!(state, state_changed);
        true
    }

    /// A minute went by: the clock's conventions or its time zone may be others now.
    pub(crate) fn minute(self: Pin<&mut Self>) {
        if self.open {
            self.with(|_, _| {});
        }
    }

    /// The card opened the agenda at this meeting.
    pub(crate) fn open_at(self: Pin<&mut Self>, event: &EventKey) {
        self.with(|view, calendar| view.open_at(event, calendar));
    }

    /// The card opened the agenda at the present time.
    pub(crate) fn open_today(self: Pin<&mut Self>) {
        self.with(AgendaView::open_today);
    }

    /// The calendar stands in the place of mail, in whichever view: no key acts on the mail behind it.
    pub(crate) fn calendar_open(mut self: Pin<&mut Self>, open: bool) {
        self.as_mut().rust_mut().open = open;
        self.with(|view, _| view.set_open(open));
        hub::set_agenda_shown(open);
    }

    fn set_shown(self: Pin<&mut Self>, shown: bool) {
        self.with(|view, calendar| view.set_shown(shown, calendar));
        hub::agenda_details(move |details| details.set_seen(shown));
    }

    fn try_again(self: Pin<&mut Self>) {
        self.with(|view, _| view.try_again());
    }

    fn select_row(self: Pin<&mut Self>, row: i32) {
        if let Some(key) = self.row(row).map(|row| row.key.clone()) {
            self.with(|view, _| view.select(&key));
        }
    }

    fn next_row(&self, row: i32, step: i32) -> i32 {
        next(&self.rows, row, step).map_or(-1, qt_index)
    }

    fn is_more(&self, row: i32) -> bool {
        self.row(row).is_some_and(|row| row.kind == "more")
    }

    fn show_more(self: Pin<&mut Self>, row: i32) {
        if let Some(key) = self.row(row).map(|row| row.key.clone()) {
            self.with(|view, _| view.show_more(&key));
        }
    }

    fn join(self: Pin<&mut Self>, row: i32) {
        if let Some(row) = self.row(row).cloned() {
            self.with(|view, _| view.join(&row, parent_window()));
        }
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let Some(row) = self.row(index.row()) else {
            return QVariant::default();
        };
        let text = |text: &str| QVariant::from(&QString::from(text));
        match role - FIRST_ROLE {
            0 => text(row.kind),
            1 => text(&row.title),
            2 => text(&row.start),
            3 => text(&row.end),
            4 => text(&row.place),
            5 => QVariant::from(&row.online),
            6 => text(&row.overlap),
            7 => QVariant::from(&row.past),
            8 => QVariant::from(&row.joinable),
            9 => QVariant::from(&row.current),
            10 => QVariant::from(&row.group_end),
            11 => text(&row.spoken_name),
            _ => QVariant::default(),
        }
    }

    fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        let mut roles = QHash::<QHashPair_i32_QByteArray>::default();
        for (offset, name) in (0..).zip(ROLES) {
            roles.insert(FIRST_ROLE + offset, QByteArray::from(name));
        }
        roles
    }

    fn row_count(&self, parent: &QModelIndex) -> i32 {
        if parent.is_valid() {
            0
        } else {
            qt_index(self.rows.len())
        }
    }
}
