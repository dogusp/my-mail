//! `Search`: the QML singleton list model of what a search found (ARCHITECTURE §9.10). What it asks, shows
//! and says is worked out in `search_view.rs`; this object keeps the rows Qt sees and replays each edit
//! on them between Qt's begin and end calls, as `Messages` does.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{
    QByteArray, QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QStringList, QVariant,
    QVector,
};
use my_mail_core::{Command, Day, Event, ListScope, MailCommand, Timestamp};

use super::compose::run;
use super::hub;
use super::list_rows::{Edit, Rows, Signal};
use super::message_text::{HERE, Shown};
use super::search_view::{Effect, Face, Item, SearchView, filter_ids};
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
        include!("cxx-qt-lib/qstringlist.h");
        /// A list of strings.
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
        #[qproperty(QString, empty_title, READ, NOTIFY)]
        #[qproperty(QString, empty_note, READ, NOTIFY)]
        #[qproperty(QString, foot_text, READ, NOTIFY)]
        #[qproperty(QString, server_text, READ, NOTIFY)]
        #[qproperty(bool, best_first, READ, NOTIFY)]
        #[qproperty(i32, current_row, READ, NOTIFY)]
        #[qproperty(i32, marking, READ, NOTIFY)]
        #[qproperty(QStringList, recents, READ, NOTIFY)]
        #[qproperty(QStringList, filter_ids, READ, CONSTANT)]
        #[qproperty(QStringList, filter_texts, READ, NOTIFY)]
        #[qproperty(QStringList, filters_set, READ, NOTIFY)]
        #[qproperty(QStringList, choice_texts, READ, NOTIFY)]
        #[qproperty(QStringList, choice_notes, READ, NOTIFY)]
        type Search = super::SearchRust;

        /// Searches for what was typed; nothing shows the folder again.
        #[qinvokable]
        fn set_text(self: Pin<&mut Search>, text: &QString);

        /// Ends the search.
        #[qinvokable]
        fn close(self: Pin<&mut Search>);

        /// Searches the server too, or again those that did not answer.
        #[qinvokable]
        fn search_server(self: Pin<&mut Search>);

        /// The best match first, or the newest.
        #[qinvokable]
        fn set_best_first(self: Pin<&mut Search>, best: bool);

        /// Chooses a row; a message is shown.
        #[qinvokable]
        fn select_row(self: Pin<&mut Search>, row: i32);

        /// A row was clicked: it is chosen, and a draft that only this computer has opens in the writing
        /// window.
        #[qinvokable]
        fn click_row(self: Pin<&mut Search>, row: i32);

        /// Goes on writing the draft of a row that only this computer has; false when it is none.
        #[qinvokable]
        fn open_draft(self: &Search, row: i32) -> bool;

        /// Asks for the menu of a row: its message is chosen, and `menuReady` comes once commands are about it.
        #[qinvokable]
        fn open_menu(self: Pin<&mut Search>, row: i32);

        /// The rows on screen.
        #[qinvokable]
        fn show_rows(self: Pin<&mut Search>, first: i32, last: i32);

        /// Everything from the person of a row.
        #[qinvokable]
        fn mail_from(self: Pin<&mut Search>, row: i32);

        /// Gets the choices of a filter.
        #[qinvokable]
        fn open_filter(self: Pin<&mut Search>, id: &QString);

        /// Sets a filter to one of its choices.
        #[qinvokable]
        fn choose_filter(self: Pin<&mut Search>, id: &QString, index: i32);

        /// Sets a filter that has no choices.
        #[qinvokable]
        fn set_filter(self: Pin<&mut Search>, id: &QString);

        /// Takes a filter away.
        #[qinvokable]
        fn clear_filter(self: Pin<&mut Search>, id: &QString);

        /// Searches for a recent search again.
        #[qinvokable]
        fn use_recent(self: Pin<&mut Search>, index: i32);

        /// Forgets one.
        #[qinvokable]
        fn remove_recent(self: Pin<&mut Search>, index: i32);

        /// Forgets them all.
        #[qinvokable]
        fn clear_recents(self: Pin<&mut Search>);

        /// Where the words are in the `subject` or the `body` of an open message.
        #[qinvokable]
        fn marks_of(self: &Search, field: &QString, text: &QString) -> QString;

        /// Bring `row` on screen; -1: another search, from its top.
        #[qsignal]
        fn reveal_requested(self: Pin<&mut Search>, row: i32);

        /// The menu can open over this row.
        #[qsignal]
        fn menu_ready(self: Pin<&mut Search>, row: i32);

        /// Words for screen readers.
        #[qsignal]
        fn announcement(self: Pin<&mut Search>, text: QString);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut Search>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut Search>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut Search>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut Search>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut Search>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &Search, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &Search, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &Search) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &Search, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for Search {}
    impl cxx_qt::Initialize for Search {}
}

/// The roles, from `Qt::UserRole` (256) on, with their QML names.
const ROLES: [&str; 26] = [
    "loaded",
    "kind",
    "heading",
    "sender",
    "senderMarks",
    "initials",
    "address",
    "addressMarks",
    "action",
    "when",
    "subject",
    "subjectMarks",
    "preview",
    "previewMarks",
    "unread",
    "draft",
    "importance",
    "invitation",
    "attachments",
    "flagged",
    "conversationCount",
    "selected",
    "spokenName",
    "hereText",
    "locked",
    "sealed",
];
const FIRST_ROLE: i32 = 256;

/// The Rust side of `Search`.
pub struct SearchRust {
    text: QString,
    active: bool,
    state: QString,
    title: QString,
    count_text: QString,
    empty_title: QString,
    empty_note: QString,
    foot_text: QString,
    server_text: QString,
    best_first: bool,
    current_row: i32,
    marking: i32,
    recents: QStringList,
    filter_ids: QStringList,
    filter_texts: QStringList,
    filters_set: QStringList,
    choice_texts: QStringList,
    choice_notes: QStringList,
    /// The rows as Qt knows them.
    rows: Rows<Item>,
    face: Face,
    view: SearchView,
}

fn strings<S: AsRef<str>>(texts: &[S]) -> QStringList {
    let mut list = QStringList::default();
    for text in texts {
        list.append(QString::from(text.as_ref()));
    }
    list
}

impl Default for SearchRust {
    fn default() -> Self {
        let calendar = Calendar::system(Timestamp::now());
        let view = SearchView::new(&calendar, hub::last_search());
        let face = view.face(&calendar);
        Self {
            text: QString::default(),
            active: false,
            state: QString::from(face.state),
            title: QString::default(),
            count_text: QString::default(),
            empty_title: QString::default(),
            empty_note: QString::default(),
            foot_text: QString::default(),
            server_text: QString::default(),
            best_first: false,
            current_row: -1,
            marking: face.marking,
            recents: QStringList::default(),
            filter_ids: strings(&filter_ids()),
            filter_texts: strings(&face.filter_texts),
            filters_set: QStringList::default(),
            choice_texts: QStringList::default(),
            choice_notes: QStringList::default(),
            rows: Rows::default(),
            face,
            view,
        }
    }
}

impl cxx_qt::Initialize for qobject::Search {
    fn initialize(mut self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_search(thread.clone());
        if let Some(scope) = hub::opened_list() {
            self.as_mut().rust_mut().view.set_behind(scope);
        }
        let Some(context) = context::get() else {
            tracing::error!("Search created without an application context; it finds nothing");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !matches!(
                event,
                Event::Accounts(_) | Event::Mail(_) | Event::Search(_)
            ) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            let shown = thread.queue(move |search| {
                search.with(|view, calendar| view.apply(&event, calendar));
            });
            match shown {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        send(Command::QueryAccounts);
        send(Command::Mail(MailCommand::Query));
        self.with(|_, _| {});
    }
}

fn qt_index(index: usize) -> i32 {
    i32::try_from(index).unwrap_or(i32::MAX)
}

/// The places `first..first + count` as Qt names a range.
fn range(first: usize, count: usize) -> (i32, i32) {
    (qt_index(first), qt_index(first + count - 1))
}

impl qobject::Search {
    /// Lets the view logic do something, then shows what came of it.
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut SearchView, &Calendar)) {
        let calendar = Calendar::system(Timestamp::now());
        let mut rust = self.as_mut().rust_mut();
        let room = hub::room();
        if !rust.view.active() {
            rust.view.set_over_agenda(room.agenda());
        }
        rust.view.set_room(room);
        call(&mut rust.view, &calendar);
        self.show(&calendar);
    }

    /// Shows what the view logic has now: the rows, the chosen one, the properties, and last what it
    /// asks for.
    fn show(mut self: Pin<&mut Self>, calendar: &Calendar) {
        let edits = self.as_mut().rust_mut().view.take_edits();
        for edit in &edits {
            self.as_mut().replay(edit);
        }
        debug_assert!(self.view.same_rows(&self.rows), "Qt sees the view's rows");
        self.as_mut().show_current();
        self.as_mut().show_face(calendar);
        let effects = self.as_mut().rust_mut().view.take_effects();
        for effect in effects {
            match effect {
                Effect::Send(command) => {
                    hub::searched(&command);
                    send(Command::Search(command));
                }
                Effect::Read(selection) => {
                    tracing::debug!(
                        there = selection.target.is_some(),
                        fetching = selection.fetching.is_some(),
                        "result read"
                    );
                    hub::read_instead(selection);
                }
                Effect::Act(message, known) => hub::act_on_result(message, *known),
                Effect::Menu(row) => self.as_mut().menu_ready(qt_index(row)),
                Effect::GiveBack => hub::give_reading_back(),
                Effect::Reveal(row) => {
                    self.as_mut().reveal_requested(row.map_or(-1, qt_index));
                }
                Effect::Announce(text) => {
                    self.as_mut().announcement(QString::from(&text));
                }
                Effect::Tell(notice) => hub::tell(notice),
            }
        }
    }

    /// Plays one edit on the model, with Qt's notifications around it.
    fn replay(mut self: Pin<&mut Self>, edit: &Edit<Item>) {
        let root = QModelIndex::default();
        // SAFETY: each begin call is paired with its end call right after the rows change; the
        // edit's signal names exactly the rows it touches (tested), and none is empty.
        unsafe {
            match self.rows.signal(edit) {
                Signal::Inserted { first, count } => {
                    let (first, last) = range(first, count);
                    self.as_mut().begin_insert_rows(&root, first, last);
                    self.as_mut().rust_mut().rows.apply(edit);
                    self.end_insert_rows();
                }
                Signal::Removed { first, count } => {
                    let (first, last) = range(first, count);
                    self.as_mut().begin_remove_rows(&root, first, last);
                    self.as_mut().rust_mut().rows.apply(edit);
                    self.end_remove_rows();
                }
                Signal::Changed { first, count } => {
                    let (first, last) = range(first, count);
                    self.as_mut().rust_mut().rows.apply(edit);
                    self.changed(first, last);
                }
            }
        }
    }

    fn changed(self: Pin<&mut Self>, first: i32, last: i32) {
        let root = QModelIndex::default();
        let first = self.index(first, 0, &root);
        let last = self.index(last, 0, &root);
        self.data_changed(&first, &last, &QVector::default());
    }

    fn show_current(mut self: Pin<&mut Self>) {
        let next = self.view.current().map_or(-1, qt_index);
        if next == self.current_row {
            return;
        }
        self.as_mut().rust_mut().current_row = next;
        tracing::debug!(row = next, "result chosen");
        // As in `Messages`: which row drew the selection depends on what came and went since.
        let first = self.rows.before();
        let count = self.rows.held().len();
        if count > 0 {
            let (first, last) = range(first, count);
            self.as_mut().changed(first, last);
        }
        self.current_row_changed();
    }

    /// Copies the view's words into the properties and notifies those that changed.
    fn show_face(mut self: Pin<&mut Self>, calendar: &Calendar) {
        let next = self.view.face(calendar);
        let before = std::mem::replace(&mut self.as_mut().rust_mut().face, next.clone());
        if before == next {
            return;
        }
        macro_rules! show {
            ($field:ident, $notify:ident, $value:expr) => {
                if before.$field != next.$field {
                    self.as_mut().rust_mut().$field = $value;
                    self.as_mut().$notify();
                }
            };
        }
        show!(text, text_changed, QString::from(&next.text));
        show!(title, title_changed, QString::from(&next.title));
        show!(
            count_text,
            count_text_changed,
            QString::from(&next.count_text)
        );
        show!(
            empty_title,
            empty_title_changed,
            QString::from(&next.empty_title)
        );
        show!(
            empty_note,
            empty_note_changed,
            QString::from(&next.empty_note)
        );
        show!(foot_text, foot_text_changed, QString::from(&next.foot_text));
        show!(
            server_text,
            server_text_changed,
            QString::from(&next.server_text)
        );
        show!(best_first, best_first_changed, next.best_first);
        show!(marking, marking_changed, next.marking);
        show!(recents, recents_changed, strings(&next.recents));
        show!(
            filter_texts,
            filter_texts_changed,
            strings(&next.filter_texts)
        );
        show!(filters_set, filters_set_changed, strings(&next.filters_set));
        // The notes first: a line of the menu reads its note when it is made.
        show!(
            choice_notes,
            choice_notes_changed,
            strings(&next.choice_notes)
        );
        show!(
            choice_texts,
            choice_texts_changed,
            strings(&next.choice_texts)
        );
        // The state and that it is there last, so that what a view shows for them is there already.
        show!(state, state_changed, QString::from(next.state));
        show!(active, active_changed, next.active);
        if before.active != next.active {
            hub::set_searching(next.active);
        }
        if before.status != next.status {
            let status = next.status.clone();
            hub::status(move |bar| bar.show_search(status));
        }
        if before.dates != next.dates {
            hub::set_search_dates(next.dates);
        }
        let of = |face: &Face| {
            (
                face.active,
                face.state,
                face.title.clone(),
                face.foot_text.clone(),
            )
        };
        if of(&before) != of(&next) || before.count_text != next.count_text {
            let (messages, people, on_server) = self.view.counts();
            tracing::debug!(
                active = next.active,
                state = next.state,
                messages,
                people,
                on_server,
                server = self.view.server_state(),
                // Which search it is, without its words.
                title_letters = next.title.chars().count(),
                "search shown"
            );
        }
        if before.recents.len() != next.recents.len() {
            tracing::debug!(count = next.recents.len(), "recent searches shown");
        }
        if before.choice_texts.len() != next.choice_texts.len() {
            tracing::debug!(count = next.choice_texts.len(), "filter choices shown");
        }
        if before.best_first != next.best_first {
            tracing::debug!(best = next.best_first, "search order chosen");
        }
        if before.filters_set != next.filters_set {
            tracing::debug!(set = ?next.filters_set, "search filters shown");
        }
    }

    // ----- For the other objects -----

    /// The next result, or the one before.
    pub(crate) fn step(self: Pin<&mut Self>, step: isize) {
        self.with(|view, _| view.step(step));
    }

    /// The result that couldn't be had from the server is asked for again.
    pub(crate) fn fetch_again(self: Pin<&mut Self>) {
        self.with(|view, _| view.fetch_again());
    }

    /// The folder pane opened a list: that is what is shown now.
    pub(crate) fn list_opened(self: Pin<&mut Self>, scope: ListScope) {
        self.with(|view, _| {
            view.set_behind(scope);
            view.close();
        });
    }

    /// The two days of "Between two dates…".
    pub(crate) fn set_dates(self: Pin<&mut Self>, first: Day, last: Day) {
        self.with(|view, calendar| view.set_dates(first, last, calendar));
    }

    /// A minute went by.
    pub(crate) fn minute(self: Pin<&mut Self>) {
        self.with(SearchView::tick);
    }

    // ----- For the views -----

    pub(crate) fn set_text(self: Pin<&mut Self>, text: &QString) {
        let text = text.to_string();
        self.with(|view, calendar| view.set_text(&text, calendar));
    }

    pub(crate) fn close(self: Pin<&mut Self>) {
        self.with(|view, _| view.close());
    }

    fn search_server(self: Pin<&mut Self>) {
        self.with(|view, _| view.search_server());
    }

    fn set_best_first(self: Pin<&mut Self>, best: bool) {
        self.with(|view, calendar| view.set_best_first(best, calendar));
    }

    fn select_row(self: Pin<&mut Self>, row: i32) {
        if let Ok(row) = usize::try_from(row) {
            self.with(|view, _| view.select(row));
        }
    }

    fn click_row(mut self: Pin<&mut Self>, row: i32) {
        let at = usize::try_from(row).ok();
        if let Some(row) = at {
            self.as_mut().with(|view, _| view.open(row));
        }
        if !self.open_draft(row) && at.is_some_and(|row| self.view.is_message(row)) {
            hub::open_in_place();
        }
    }

    fn open_menu(self: Pin<&mut Self>, row: i32) {
        if let Ok(row) = usize::try_from(row) {
            self.with(|view, _| view.open_menu(row));
        }
    }

    fn open_draft(&self, row: i32) -> bool {
        let row = usize::try_from(row).ok();
        let Some(draft) = row.and_then(|row| self.view.draft_here_at(row)) else {
            return false;
        };
        run(|desk| desk.go_on_here(draft));
        true
    }

    fn show_rows(self: Pin<&mut Self>, first: i32, last: i32) {
        if let (Ok(first), Ok(last)) = (usize::try_from(first), usize::try_from(last)) {
            self.with(|view, _| view.show_rows(first, last));
        }
    }

    fn mail_from(self: Pin<&mut Self>, row: i32) {
        if let Ok(row) = usize::try_from(row) {
            self.with(|view, calendar| view.mail_from(row, calendar));
        }
    }

    fn open_filter(self: Pin<&mut Self>, id: &QString) {
        let id = id.to_string();
        self.with(|view, _| view.open_filter(&id));
    }

    fn choose_filter(self: Pin<&mut Self>, id: &QString, index: i32) {
        let id = id.to_string();
        if let Ok(index) = usize::try_from(index) {
            self.with(|view, calendar| view.choose(&id, index, calendar));
        }
    }

    fn set_filter(self: Pin<&mut Self>, id: &QString) {
        let id = id.to_string();
        self.with(|view, calendar| view.set_filter(&id, calendar));
    }

    fn clear_filter(self: Pin<&mut Self>, id: &QString) {
        let id = id.to_string();
        self.with(|view, calendar| view.clear_filter(&id, calendar));
    }

    fn use_recent(self: Pin<&mut Self>, index: i32) {
        if let Ok(index) = usize::try_from(index) {
            self.with(|view, calendar| view.use_recent(index, calendar));
        }
    }

    fn remove_recent(self: Pin<&mut Self>, index: i32) {
        if let Ok(index) = usize::try_from(index) {
            self.with(|view, _| view.remove_recent(index));
        }
    }

    fn clear_recents(self: Pin<&mut Self>) {
        self.with(|view, _| view.clear_recents());
    }

    fn marks_of(&self, field: &QString, text: &QString) -> QString {
        QString::from(&self.view.marks_of(&field.to_string(), &text.to_string()))
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let Ok(at) = usize::try_from(index.row()) else {
            return QVariant::default();
        };
        let text = |text: &str| QVariant::from(&QString::from(text));
        // A place whose row is not held is a placeholder: every other role is empty.
        let row = self.rows.get(at);
        let nothing = Shown {
            count: 1,
            ..Shown::default()
        };
        let shown = row.map_or(&nothing, |row| &row.shown);
        let of = |field: fn(&Item) -> &String| text(row.map_or("", |row| field(row)));
        match role - FIRST_ROLE {
            0 => QVariant::from(&row.is_some()),
            1 => text(match row {
                Some(row) if row.person() => "person",
                _ => "message",
            }),
            2 => of(|row| &row.heading),
            3 => text(&shown.sender),
            4 => of(|row| &row.sender_marks),
            5 => text(&shown.initials),
            6 => of(|row| &row.address),
            7 => of(|row| &row.address_marks),
            8 => of(|row| &row.action),
            9 => text(&shown.time),
            10 => text(&shown.subject),
            11 => of(|row| &row.subject_marks),
            12 => text(&shown.preview),
            13 => of(|row| &row.preview_marks),
            14 => QVariant::from(&shown.unread),
            15 => QVariant::from(&shown.draft),
            16 => QVariant::from(&shown.importance),
            17 => QVariant::from(&shown.invitation),
            18 => QVariant::from(&shown.attachments),
            19 => QVariant::from(&shown.flagged),
            20 => QVariant::from(&i32::try_from(shown.count).unwrap_or(i32::MAX)),
            21 => QVariant::from(&(index.row() == self.current_row)),
            22 => text(&shown.spoken_name),
            23 => text(if shown.here { HERE } else { "" }),
            24 => QVariant::from(&shown.locked),
            25 => QVariant::from(&shown.sealed),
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
