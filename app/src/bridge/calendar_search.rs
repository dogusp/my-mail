//! `CalendarSearch`: the QML singleton list model of what a search among the events found (DESIGN §3.30, ARCHITECTURE §9.14). What
//! it says is worked out in `calendar_search_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QStringList, QVariant};
use my_mail_core::calendar::{CalendarEvent, Wall};
use my_mail_core::{Command, Day, Event, Timestamp};

use super::calendar::qt_index;
use super::calendar_search_view::{CalendarSearchView, Effect, FILTER_IDS, Face, Line};
use super::event_details::qobject::EventDetails;
use super::hub;
use super::sign_in::send;
use super::values::{ToQt, list_model, show_face, text};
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
        include!("cxx-qt-lib/qstringlist.h");
        /// A list of texts.
        type QStringList = cxx_qt_lib::QStringList;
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
        #[qproperty(QString, text, READ, NOTIFY)]
        #[qproperty(bool, active, READ, NOTIFY)]
        #[qproperty(QString, state, READ, NOTIFY)]
        #[qproperty(QString, title, READ, NOTIFY)]
        #[qproperty(QString, count_text, READ, NOTIFY)]
        #[qproperty(QString, foot_text, READ, NOTIFY)]
        #[qproperty(QString, page_title, READ, NOTIFY)]
        #[qproperty(QString, page_note, READ, NOTIFY)]
        #[qproperty(QString, page_action, READ, CONSTANT)]
        #[qproperty(QString, widest_time, READ, NOTIFY)]
        #[qproperty(i32, current_row, READ, NOTIFY)]
        #[qproperty(QStringList, recents, READ, NOTIFY)]
        #[qproperty(QStringList, filter_ids, READ, CONSTANT)]
        #[qproperty(QStringList, filter_texts, READ, NOTIFY)]
        #[qproperty(QStringList, filters_set, READ, NOTIFY)]
        #[qproperty(QStringList, choice_texts, READ, NOTIFY)]
        #[qproperty(QStringList, choice_notes, READ, NOTIFY)]
        type CalendarSearch = super::CalendarSearchRust;

        /// Looks for this; without a word the search is over.
        #[qinvokable]
        fn set_text(self: Pin<&mut CalendarSearch>, text: &QString);

        /// The search is over: the view is back.
        #[qinvokable]
        fn close(self: Pin<&mut CalendarSearch>);

        /// Searches again for what was looked for before.
        #[qinvokable]
        fn use_recent(self: Pin<&mut CalendarSearch>, index: i32);

        /// Forgets one of those.
        #[qinvokable]
        fn remove_recent(self: Pin<&mut CalendarSearch>, index: i32);

        /// Forgets all of them.
        #[qinvokable]
        fn clear_recents(self: Pin<&mut CalendarSearch>);

        /// The choices of this filter are wanted.
        #[qinvokable]
        fn open_filter(self: Pin<&mut CalendarSearch>, id: &QString);

        /// One of the choices is taken.
        #[qinvokable]
        fn choose_filter(self: Pin<&mut CalendarSearch>, id: &QString, index: i32);

        /// The filter is not set any more.
        #[qinvokable]
        fn clear_filter(self: Pin<&mut CalendarSearch>, id: &QString);

        /// Somebody sees the list.
        #[qinvokable]
        fn set_shown(self: Pin<&mut CalendarSearch>, shown: bool);

        /// Looks at the event of this row.
        #[qinvokable]
        fn select_row(self: Pin<&mut CalendarSearch>, row: i32);

        /// The next event, up (-1) or down (1); -1 for none.
        #[qinvokable]
        fn next_row(self: &CalendarSearch, row: i32, step: i32) -> i32;

        /// Nothing is folded here, unlike in the agenda.
        #[qinvokable]
        fn is_more(self: &CalendarSearch, row: i32) -> bool;

        /// As in the agenda; there is nothing to unfold.
        #[qinvokable]
        fn show_more(self: &CalendarSearch, row: i32);

        /// As in the agenda; one joins from the event beside the list.
        #[qinvokable]
        fn join(self: &CalendarSearch, row: i32);

        /// As in the agenda; its pages have no button.
        #[qinvokable]
        fn try_again(self: &CalendarSearch);

        /// Another search: this row comes into view.
        #[qsignal]
        fn reveal_requested(self: Pin<&mut CalendarSearch>, row: i32);

        /// For screen readers.
        #[qsignal]
        fn announcement(self: Pin<&mut CalendarSearch>, text: QString);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut CalendarSearch>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut CalendarSearch>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut CalendarSearch>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut CalendarSearch>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut CalendarSearch>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &CalendarSearch, row: i32, column: i32, parent: &QModelIndex)
        -> QModelIndex;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &CalendarSearch, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &CalendarSearch) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &CalendarSearch, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for CalendarSearch {}
    impl cxx_qt::Initialize for CalendarSearch {}
}

/// Those of the agenda, then how its calendar looks and what matched.
const ROLES: [&str; 16] = [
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
    "shape",
    "colour",
    "marks",
    "placeMarks",
];

fn cell(line: &Line, role: &str) -> QVariant {
    match role {
        "kind" => text(line.kind),
        "title" => text(&line.title),
        "start" => text(&line.start),
        "end" => text(&line.end),
        "place" => text(&line.place),
        "online" => QVariant::from(&line.online),
        // Only the agenda says it, of the days ahead.
        "overlap" => text(""),
        "past" => QVariant::from(&line.past),
        "joinable" => QVariant::from(&false),
        "current" => QVariant::from(&line.current),
        "groupEnd" => QVariant::from(&line.group_end),
        "spokenName" => text(&line.spoken_name),
        "shape" => text(line.shape),
        "colour" => text(line.colour),
        "marks" => text(&line.marks),
        "placeMarks" => text(&line.place_marks),
        _ => QVariant::default(),
    }
}

/// The Rust side of `CalendarSearch`.
pub struct CalendarSearchRust {
    text: QString,
    active: bool,
    state: QString,
    title: QString,
    count_text: QString,
    foot_text: QString,
    page_title: QString,
    page_note: QString,
    page_action: QString,
    widest_time: QString,
    current_row: i32,
    recents: QStringList,
    filter_ids: QStringList,
    filter_texts: QStringList,
    filters_set: QStringList,
    choice_texts: QStringList,
    choice_notes: QStringList,
    rows: Vec<Line>,
    face: Face,
    view: CalendarSearchView,
}

impl Default for CalendarSearchRust {
    fn default() -> Self {
        let view = CalendarSearchView::default();
        let face = view.face(&Calendar::system(Timestamp::now()));
        Self {
            text: QString::default(),
            active: false,
            state: face.state.to_qt(),
            title: QString::default(),
            count_text: QString::default(),
            foot_text: QString::default(),
            page_title: QString::default(),
            page_note: QString::default(),
            page_action: QString::default(),
            widest_time: face.widest_time.to_qt(),
            current_row: -1,
            recents: QStringList::default(),
            filter_ids: Vec::from(FILTER_IDS).to_qt(),
            filter_texts: face.filter_texts.to_qt(),
            filters_set: QStringList::default(),
            choice_texts: QStringList::default(),
            choice_notes: QStringList::default(),
            rows: Vec::new(),
            face,
            view,
        }
    }
}

list_model!(qobject::CalendarSearch, Line, ROLES, cell);

impl cxx_qt::Initialize for qobject::CalendarSearch {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_calendar_search(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!(
                "CalendarSearch created without an application context; it stays empty"
            );
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !matches!(
                event,
                Event::Accounts(_)
                    | Event::Calendar(
                        CalendarEvent::Found(_)
                            | CalendarEvent::Recents(_)
                            | CalendarEvent::Shown(_)
                            | CalendarEvent::Calendars(_)
                    )
            ) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            let told = thread.queue(move |mut search| {
                // The calendar tells its days often, and most of the time nothing here changes with them.
                if search.as_mut().rust_mut().view.apply(&event) {
                    search.with(|_| {});
                }
            });
            match told {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        send(Command::QueryAccounts);
        self.with(CalendarSearchView::tell_recents);
    }
}

impl qobject::CalendarSearch {
    /// Lets the view logic do something, then shows what came of it: the rows, the properties, and last what it asks for, so that
    /// whoever hears of it sees everything in place.
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut CalendarSearchView)) {
        call(&mut self.as_mut().rust_mut().view);
        let (calendar, wall) = (Calendar::system(Timestamp::now()), Wall::system());
        let new = self.view.rows(&calendar, &wall);
        let current = new.iter().position(|line| line.current);
        let current = current.map_or(-1, qt_index);
        if self.rows != new {
            self.as_mut().show_rows(new);
        }
        if self.current_row != current {
            self.as_mut().rust_mut().current_row = current;
            self.as_mut().current_row_changed();
        }
        self.as_mut().show_words(&calendar);
        let effects = self.as_mut().rust_mut().view.take_effects();
        for effect in effects {
            match effect {
                Effect::Send(command) => send(Command::Calendar(command)),
                Effect::Look(key) => {
                    hub::event_details(move |details| details.look_in_full(key));
                }
                Effect::LookAway => hub::event_details(EventDetails::look_away),
                Effect::FromTheTop => self.as_mut().reveal_requested(0),
                Effect::Announce(words) => self.as_mut().announcement(QString::from(&words)),
            }
        }
    }

    fn show_words(mut self: Pin<&mut Self>, calendar: &Calendar) {
        let next = self.view.face(calendar);
        if self.face.status != next.status {
            let status = next.status.clone();
            hub::status(move |bar| bar.show_event_search(status));
        }
        if self.face.dates != next.dates {
            hub::set_event_dates(next.dates);
        }
        if next.active
            && (&self.face.status, &self.face.filters_set) != (&next.status, &next.filters_set)
        {
            tracing::debug!(
                found = self.view.count(),
                filters = next.filters_set.len(),
                "events found shown"
            );
        }
        // `active` last: what it brings on the screen has its words then.
        show_face!(self, next, {
            text => text_changed,
            state => state_changed,
            title => title_changed,
            count_text => count_text_changed,
            foot_text => foot_text_changed,
            page_title => page_title_changed,
            page_note => page_note_changed,
            widest_time => widest_time_changed,
            recents => recents_changed,
            filter_texts => filter_texts_changed,
            filters_set => filters_set_changed,
            choice_texts => choice_texts_changed,
            choice_notes => choice_notes_changed,
            active => active_changed,
        });
    }

    /// A minute went by: today may be another day, and an event may be over.
    pub(crate) fn minute(self: Pin<&mut Self>) {
        if self.active {
            self.with(|_| {});
        }
    }

    /// Between these two days.
    pub(crate) fn set_dates(self: Pin<&mut Self>, first: Day, last: Day) {
        self.with(|view| view.set_dates(first, last));
    }

    fn set_text(self: Pin<&mut Self>, text: &QString) {
        let text = text.to_string();
        self.with(|view| view.set_text(&text));
    }

    pub(crate) fn close(self: Pin<&mut Self>) {
        self.with(CalendarSearchView::close);
    }

    fn use_recent(self: Pin<&mut Self>, index: i32) {
        self.with(|view| view.use_recent(index));
    }

    fn remove_recent(self: Pin<&mut Self>, index: i32) {
        self.with(|view| view.remove_recent(index));
    }

    fn clear_recents(self: Pin<&mut Self>) {
        self.with(CalendarSearchView::clear_recents);
    }

    fn open_filter(self: Pin<&mut Self>, id: &QString) {
        let id = id.to_string();
        self.with(|view| view.open_filter(&id));
    }

    fn choose_filter(self: Pin<&mut Self>, id: &QString, index: i32) {
        let id = id.to_string();
        self.with(|view| view.choose_filter(&id, index));
    }

    fn clear_filter(self: Pin<&mut Self>, id: &QString) {
        let id = id.to_string();
        self.with(|view| view.clear_filter(&id));
    }

    fn set_shown(self: Pin<&mut Self>, shown: bool) {
        self.with(|view| view.set_shown(shown));
    }

    fn select_row(self: Pin<&mut Self>, row: i32) {
        let row = usize::try_from(row).ok();
        if let Some(id) = row
            .and_then(|row| self.rows.get(row))
            .map(|line| line.id.clone())
        {
            self.with(|view| view.select(&id));
        }
    }

    fn next_row(&self, row: i32, step: i32) -> i32 {
        let mut at = row;
        loop {
            at += step.signum();
            let line = usize::try_from(at).ok().and_then(|at| self.rows.get(at));
            match line {
                Some(line) if step != 0 && !line.can_be_chosen() => {}
                Some(_) if step != 0 => return at,
                _ => return -1,
            }
        }
    }

    #[allow(clippy::unused_self, reason = "Qt calls it on the object")]
    fn is_more(&self, _row: i32) -> bool {
        false
    }

    #[allow(clippy::unused_self, reason = "Qt calls it on the object")]
    fn show_more(&self, _row: i32) {}

    #[allow(clippy::unused_self, reason = "Qt calls it on the object")]
    fn join(&self, _row: i32) {}

    #[allow(clippy::unused_self, reason = "Qt calls it on the object")]
    fn try_again(&self) {}
}
